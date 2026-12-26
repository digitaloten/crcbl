//! What an encoder and its command buffer accept and refuse.

use super::*;

/// A buffer-to-buffer copy moves the bytes, at the offsets it was given.
///
/// **What turns it red.** Dropping the copy, or swapping source and
/// destination — the poison survives. Ignoring either offset — the moved
/// window lands in the wrong place, which the untouched head and tail
/// assertions catch. Ignoring the size — the tail is overwritten.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_metal_buffer_to_buffer_copy_moves_the_bytes_at_both_offsets() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");

    // A source whose bytes are all distinct within the copied window, so a
    // copy that is off by one lands somewhere the assertion notices.
    let source: Vec<u8> = (0..64u8).map(|byte| byte.wrapping_add(1)).collect();
    let upload = device
        .create_buffer(&buffer(64, MemoryLocation::HostUpload))
        .expect("an upload buffer");
    device
        .write_buffer(upload, 0, &source)
        .expect("HostUpload is what write_buffer is for");
    let readback = readback_buffer(&device, 64);

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl-mtl b2b"),
        queue,
    });
    encoder.copy_buffer_to_buffer(&BufferCopy {
        src: upload,
        src_offset: 8,
        dst: readback,
        dst_offset: 16,
        size: 32,
    });
    let commands = encoder.finish().expect("the recording is complete");
    device
        .submit(queue, &SubmitInfo::new(&[commands]))
        .expect("the queue accepts it");
    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: 64,
            after: None,
        })
        .expect("a HostReadback buffer, in range");

    let bytes = drain(&device, request, 64);
    let mut want = vec![POISON; 64];
    want[16..48].copy_from_slice(&source[8..40]);
    assert_eq!(bytes, want, "the copy moved the wrong window");

    device.destroy_readback(request);
    device.destroy_command_buffer(commands);
    device.destroy_buffer(upload);
    device.destroy_buffer(readback);
}

/// An encoder made against another device's queue refuses at `finish`
/// rather than recording onto the wrong device.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_metal_encoder_built_on_a_foreign_queue_refuses() {
    let (_instance, device) = open_device();
    let (_other_instance, other) = open_device();
    let foreign = other
        .queue(QueueKind::Graphics)
        .expect("the other device has a queue");
    let encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: None,
        queue: foreign,
    });
    let error = encoder
        .finish()
        .expect_err("that queue is not this device's");
    assert!(
        matches!(error, HalError::ForeignObject { kind, .. } if kind == "queue"),
        "{error:?}"
    );
}

/// The compute pass **opens a Metal encoder**, and the three calls that
/// used to refuse now fail only for the reasons a caller can fix.
///
/// The half of the dispatch slice a machine with no working GPU can still
/// check: the encoder is created and closed, a well-formed empty pass
/// submits, and every misuse comes back as a descriptor or handle error
/// rather than as [`HalError::Unsupported`] — which is what "this backend
/// cannot do that" means and is now the wrong answer.
///
/// **What turns it red.** `dispatch` or `bind_compute_pipeline` regressing
/// to `Unsupported`. `begin_compute_pass` opening no encoder — a dispatch
/// with nothing bound would then be reported as "outside a compute pass",
/// and the two messages are asserted apart. Letting a copy through inside
/// the pass, which would end the pass's encoder underneath it and take the
/// argument tables with it. Leaving the encoder open at `finish` — Metal
/// raises on `commit`, which aborts this process rather than failing the
/// test, so the empty-pass submission is the check that it closes.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn the_compute_pass_opens_an_encoder_and_its_calls_fail_only_as_themselves() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let unissued = Handle::from_bits(1 << 32).expect("generation 1");
    let encoder_of = || device.create_command_encoder(&CommandEncoderDesc { label: None, queue });

    // An empty pass: the encoder opens, closes, and the command buffer
    // commits — which is the only observation available without a shader.
    let mut empty = encoder_of();
    empty.begin_compute_pass(&crcbl_hal::ComputePassDesc {
        label: Some("empty compute pass"),
        timestamp_writes: None,
        statistics_writes: None,
    });
    empty.end_compute_pass();
    let commands = empty.finish().expect("an empty compute pass records");
    device
        .submit(queue, &SubmitInfo::new(&[commands]))
        .expect("and submits");
    device.wait_idle().expect("and completes");
    device.destroy_command_buffer(commands);

    /// One recording call, and the substring its failure must contain.
    type Misuse = (&'static str, &'static str, fn(&mut dyn CommandEncoder));
    let misuses: &[Misuse] = &[
        (
            "a dispatch outside any pass",
            "outside a compute pass",
            |encoder| encoder.dispatch(1, 1, 1),
        ),
        (
            "a dispatch with no pipeline bound",
            "no compute pipeline bound",
            |encoder| {
                encoder.begin_compute_pass(&crcbl_hal::ComputePassDesc {
                    label: None,
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                encoder.dispatch(1, 1, 1);
                encoder.end_compute_pass();
            },
        ),
        (
            "an indirect dispatch with no pipeline bound",
            "no compute pipeline bound",
            |encoder| {
                encoder.begin_compute_pass(&crcbl_hal::ComputePassDesc {
                    label: None,
                    timestamp_writes: None,
                    statistics_writes: None,
                });
                encoder.dispatch_indirect(Handle::from_bits(1 << 32).expect("generation 1"), 0);
                encoder.end_compute_pass();
            },
        ),
        (
            "a pipeline bind outside any pass",
            "outside a compute pass",
            |encoder| {
                encoder.bind_compute_pipeline(Handle::from_bits(1 << 32).expect("generation 1"));
            },
        ),
    ];
    for (what, expected, record) in misuses {
        let mut encoder = encoder_of();
        record(encoder.as_mut());
        let Err(error) = encoder.finish() else {
            panic!("{what} recorded successfully, so the encoder reported a lie");
        };
        assert!(
            !matches!(error, HalError::Unsupported { .. }),
            "{what} still refuses as unsupported: {error:?}"
        );
        assert!(
            error.to_string().contains(expected),
            "{what}: expected a message naming {expected:?}, got {error}"
        );
    }

    // A copy inside the pass, against a buffer that really exists so the
    // refusal is about the scope rather than the handle. Opening a blit
    // encoder here would `endEncoding` the pass's own encoder and take its
    // argument tables with it.
    let scratch = device
        .create_buffer(&buffer(16, MemoryLocation::HostUpload))
        .expect("a small host buffer");
    let mut copying = encoder_of();
    copying.begin_compute_pass(&crcbl_hal::ComputePassDesc {
        label: None,
        timestamp_writes: None,
        statistics_writes: None,
    });
    copying.clear_buffer(scratch, 0, 4);
    copying.end_compute_pass();
    let error = copying
        .finish()
        .expect_err("a copy inside a compute pass is refused");
    assert!(error.to_string().contains("inside a pass"), "{error}");
    device.destroy_buffer(scratch);

    // A pipeline handle nobody issued, bound inside a real pass: the
    // failure is about the handle, which is only reachable because the
    // encoder exists to bind onto.
    let mut stale = encoder_of();
    stale.begin_compute_pass(&crcbl_hal::ComputePassDesc {
        label: None,
        timestamp_writes: None,
        statistics_writes: None,
    });
    stale.bind_compute_pipeline(unissued);
    stale.end_compute_pass();
    let error = stale.finish().expect_err("no device issued that pipeline");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "compute pipeline"),
        "{error:?}"
    );
}

/// The indexed and indirect draws **record**, and their descriptor errors
/// reach the caller through `finish` rather than reaching Metal.
///
/// `crcbl_mtl::draw`'s own tests check the arithmetic without a device;
/// this is the half that checks the encoder is wired to it — that a bind
/// really is remembered until the draw, that a draw with nothing bound is
/// caught, and that an out-of-range range or a bad stride comes back as an
/// error instead of as a Metal raise, which aborts the process.
///
/// **What turns it red.** `draw_indexed` succeeding with no index buffer
/// bound, or failing with one. An over-long index range or a stride below
/// one argument structure being passed through. Every case here is a
/// *recording* check, so none of them needs the GPU to execute anything —
/// which is why this one is not gated.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn indexed_and_indirect_draws_record_and_report_their_descriptor_errors() {
    let (_instance, device) = open_device();
    let ink = ink_msl();
    let module = device
        .create_shader_module(&msl_module(&ink, "crcbl-mtl ink.metal"))
        .expect("a shader with no bindings compiles");
    let layout = empty_layout(&device);
    let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
    let pipeline = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("crcbl-mtl draws"),
            layout,
            vertex: ShaderEntry {
                module,
                entry_point: "vertexMain",
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: "fragmentMain",
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &targets,
        })
        .expect("a colour-only pipeline");
    // 64 bytes: sixteen 32-bit indices, or three 16-byte argument
    // structures with room to spare.
    let data = device
        .create_buffer(&BufferDesc {
            label: Some("crcbl-mtl draw arguments"),
            size: 64,
            usage: BufferUsage::INDEX | BufferUsage::INDIRECT,
            memory: MemoryLocation::HostUpload,
        })
        .expect("an index and indirect buffer");

    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let (image, view) = color_target(&device);
    let record = |what: &str, paint: &dyn Fn(&mut dyn CommandEncoder)| {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
            label: Some("crcbl-mtl draws"),
            queue,
        });
        encoder.begin_render_pass(&RenderPassDesc {
            label: Some(what),
            color_attachments: &[ColorAttachment {
                view,
                resolve: None,
                load: LoadOp::Clear,
                store: StoreOp::Store,
                clear: ClearValue::color(CLEAR),
            }],
            depth_stencil_attachment: None,
            render_area: Rect2d::from_size(TARGET.width, TARGET.height),
            timestamp_writes: None,
            statistics_writes: None,
        });
        encoder.bind_graphics_pipeline(pipeline);
        paint(encoder.as_mut());
        encoder.end_render_pass();
        encoder.finish().map(|commands| {
            device.destroy_command_buffer(commands);
        })
    };

    record("indexed", &|encoder| {
        encoder.bind_index_buffer(data, 0, crcbl_hal::IndexFormat::Uint32);
        encoder.draw_indexed(0..3, 0, 0..1);
    })
    .expect("sixteen indices hold a range of three");
    record("indirect", &|encoder| {
        encoder.draw_indirect(&crcbl_hal::DrawIndirect {
            args: data,
            offset: 0,
            draw_count: 3,
            stride: 16,
        });
    })
    .expect("three 16-byte structures fit in 64 bytes");
    record("indexed indirect", &|encoder| {
        encoder.bind_index_buffer(data, 0, crcbl_hal::IndexFormat::Uint16);
        encoder.draw_indexed_indirect(&crcbl_hal::DrawIndirect {
            args: data,
            offset: 0,
            draw_count: 2,
            stride: 20,
        });
    })
    .expect("two 20-byte structures fit in 64 bytes");

    for (what, paint) in [
        (
            "an indexed draw with nothing bound",
            &(|encoder: &mut dyn CommandEncoder| {
                encoder.draw_indexed(0..3, 0, 0..1);
            }) as &dyn Fn(&mut dyn CommandEncoder),
        ),
        ("an index range past the end", &|encoder| {
            encoder.bind_index_buffer(data, 0, crcbl_hal::IndexFormat::Uint32);
            encoder.draw_indexed(0..17, 0, 0..1);
        }),
        ("a stride below one argument structure", &|encoder| {
            encoder.draw_indirect(&crcbl_hal::DrawIndirect {
                args: data,
                offset: 0,
                draw_count: 2,
                stride: 8,
            });
        }),
        ("an indirect span past the end", &|encoder| {
            encoder.draw_indirect(&crcbl_hal::DrawIndirect {
                args: data,
                offset: 0,
                draw_count: 5,
                stride: 16,
            });
        }),
        ("an indexed indirect draw with nothing bound", &|encoder| {
            encoder.draw_indexed_indirect(&crcbl_hal::DrawIndirect {
                args: data,
                offset: 0,
                draw_count: 1,
                stride: 20,
            });
        }),
    ] {
        let error = record(what, paint).expect_err(what);
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what}: {error:?}"
        );
    }

    device.destroy_image_view(view);
    device.destroy_image(image);
    device.destroy_buffer(data);
    device.destroy_graphics_pipeline(pipeline);
    device.destroy_pipeline_layout(layout);
    device.destroy_shader_module(module);
}
