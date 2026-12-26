//! Draws, clears and load operations, read back and asserted.

use super::*;

/// Bytes one full copy of [`TARGET`] occupies: `Rgba8Unorm` is four bytes a
/// texel, tightly packed.
const TARGET_BYTES: usize = 64 * 4 * 4;

/// A whole copy of the [`TARGET`]-sized image the clear tests use, via
/// [`whole_image_copy_of`].
fn whole_image_copy(image: ImageHandle, into: BufferHandle) -> BufferImageCopy {
    whole_image_copy_of(image, into, TARGET)
}

/// A second colour, for the load/store pair. Same derivation as [`CLEAR`].
const OTHER: [f32; 4] = [204.0 / 255.0, 187.0 / 255.0, 170.0 / 255.0, 1.0];

/// What [`OTHER`] must read back as.
const OTHER_TEXEL: [u8; 4] = [0xCC, 0xBB, 0xAA, 0xFF];

/// One texel repeated across a whole [`TARGET`]-sized copy.
fn expected(texel: [u8; 4]) -> Vec<u8> {
    texel.iter().copied().cycle().take(TARGET_BYTES).collect()
}

/// Clears to `first`, then runs a second pass with `load` and the clear
/// value `second`, and returns what the image holds afterwards.
fn two_passes(device: &MetalDevice, first: [f32; 4], load: LoadOp, second: [f32; 4]) -> Vec<u8> {
    let (image, view) = color_target(device);
    let readback = readback_buffer(device, TARGET_BYTES as u64);
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl-mtl load/clear"),
        queue,
    });
    for (colour, load) in [(first, LoadOp::Clear), (second, load)] {
        encoder.begin_render_pass(&RenderPassDesc {
            label: None,
            color_attachments: &[ColorAttachment {
                view,
                resolve: None,
                load,
                store: StoreOp::Store,
                clear: ClearValue::color(colour),
            }],
            depth_stencil_attachment: None,
            render_area: Rect2d::from_size(TARGET.width, TARGET.height),
            timestamp_writes: None,
            statistics_writes: None,
        });
        encoder.end_render_pass();
    }
    encoder.copy_image_to_buffer(&whole_image_copy(image, readback));
    let commands = encoder.finish().expect("the recording is complete");
    device
        .submit(queue, &SubmitInfo::new(&[commands]))
        .expect("the queue accepts it");
    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: TARGET_BYTES as u64,
            after: None,
        })
        .expect("a HostReadback buffer, in range");
    let bytes = drain(device, request, TARGET_BYTES);
    device.destroy_readback(request);
    device.destroy_command_buffer(commands);
    device.destroy_image_view(view);
    device.destroy_image(image);
    device.destroy_buffer(readback);
    bytes
}

/// **`LoadOp::Load` keeps what `LoadOp::Clear` replaces**, which is the
/// pair that catches a load action wired to the wrong constant.
///
/// Two runs differing in exactly one field, so neither result can be
/// explained by anything else. **What turns it red:** mapping
/// [`LoadOp::Load`] onto `MTLLoadAction::Clear` makes the first assertion
/// return `OTHER_TEXEL`; mapping [`LoadOp::Clear`] onto
/// `MTLLoadAction::Load` makes the second return `CLEAR_TEXEL`; collapsing
/// both onto one action makes the two runs agree, which either assertion
/// then catches.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_metal_load_action_preserves_what_clear_replaces() {
    let (_instance, device) = open_device();
    assert_ne!(
        CLEAR_TEXEL, OTHER_TEXEL,
        "the two colours must differ or neither assertion means anything"
    );
    assert_eq!(
        two_passes(&device, CLEAR, LoadOp::Load, OTHER),
        expected(CLEAR_TEXEL),
        "a Load pass must keep the first pass's clear, not apply its own clear value"
    );
    assert_eq!(
        two_passes(&device, CLEAR, LoadOp::Clear, OTHER),
        expected(OTHER_TEXEL),
        "a Clear pass must replace what the first pass left"
    );
}

/// **The triangle.** A real `MTLRenderPipelineState`, a real
/// `drawPrimitives:`, and the exact texels read back.
///
/// Every pipeline stage is on the path: MSL compiled into an `MTLLibrary`,
/// both entry points resolved by name, a pipeline layout, a render pipeline
/// descriptor with a colour format, the viewport and scissor calls,
/// `setRenderPipelineState:` with the rasteriser state replayed beside it,
/// and `drawPrimitives:` — on top of the pass, blit, submission and
/// readback.
///
/// **What turns it red.** Dropping the draw, or binding no pipeline, or
/// failing the pipeline creation — the centre comes back [`CLEAR_TEXEL`],
/// which is asserted against explicitly rather than merely differing from
/// [`INK_TEXEL`]. Rasterising the whole target instead of a triangle — the
/// four corner assertions. A channel swizzle in
/// [`conv::color_write_mask`](crate::conv) or the clear colour — both
/// texels are asymmetric in every channel. Writing only some channels —
/// the write mask is `ALL` and the alpha assertion is part of the texel
/// comparison. Never running the copy, or reading before the command buffer
/// completes — every texel comes back [`POISON`], which is neither of the
/// two colours the last assertion admits.
/// **Needs a device that executes a shader.** Feature-gated *and*
/// `#[ignore]`d, the shape `crcbl-vk` and `crcbl-dx12` already use for the
/// same reason: `--all-features` on a machine that cannot run it must stay
/// green, and `tests/run-mtl-e2e.sh` is the only thing that turns it on —
/// and that script fails when the suite reports zero tests run, because
/// `docs/process.md` calls a silently-skipped e2e job a known trap.
///
/// **That gate used to say CI could never satisfy it, and that was wrong.**
/// A paravirtual device was long assumed to execute nothing at all, which
/// was generalised from macos-14 — the one hosted image whose
/// `MTLCreateSystemDefaultDevice()` returns nil. macos-15 and macos-26 both
/// run a standalone Swift compute dispatch and triangle draw correctly, and
/// `macos-latest` resolves to macos-26, so the script has a CI job now.
/// `docs/backends.md` carries what was found per image.
///
/// **This test still faults there**, with
/// `kIOGPUCommandBufferCallbackErrorHang`, every encoder reported
/// `completed` and none faulted — one of four draws that do, which
/// `.github/workflows/ci.yml` holds out by name so the rest of the suite
/// stays a gate. The probe's own draw succeeding on that same image is what
/// makes this a defect in this backend's command stream rather than a
/// property of the device, and
/// [`a_triangle_draw_into_a_bgra_target_paints_the_same_image`] is the
/// controlled experiment that narrows which part of it.
///
/// What a person on a real Mac still adds is an unvirtualised GPU: Metal
/// has no lavapipe to cross-check against, and a paravirtual device is one
/// implementation with one set of tolerances.
#[cfg(feature = "mtl-e2e")]
#[test]
#[ignore = "executes a shader on a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_metal_triangle_draw_paints_the_centre_and_leaves_the_corners_clear() {
    let (_instance, device) = open_device();
    assert_ne!(
        INK_TEXEL, CLEAR_TEXEL,
        "the two colours must differ or no assertion below means anything"
    );

    let ink = ink_msl();
    let module = device
        .create_shader_module(&msl_module(&ink, "crcbl-mtl ink.metal"))
        .expect("a shader with no bindings compiles");
    let layout = empty_layout(&device);
    let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
    let pipeline = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("crcbl-mtl triangle"),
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
        .expect("a colour-only pipeline over an Rgba8Unorm target");

    let bytes = draw_canvas(&device, Format::Rgba8Unorm, |encoder| {
        encoder.bind_graphics_pipeline(pipeline);
        encoder.draw(0..3, 0..1);
    });
    assert_ink_triangle(&bytes, Format::Rgba8Unorm);

    device.destroy_graphics_pipeline(pipeline);
    device.destroy_pipeline_layout(layout);
    device.destroy_shader_module(module);
}

/// **The same triangle, into a [`Format::Bgra8Unorm`] target.** Worth having
/// on its own — `CAMetalLayer` refuses RGBA8, so BGRA8 is the format a real
/// Metal application actually renders to — and it began as a controlled
/// experiment whose answer is recorded below.
///
/// # The experiment, and what it settled
///
/// [`a_metal_triangle_draw_paints_the_centre_and_leaves_the_corners_clear`] faults
/// on the CI runner (`macos-latest`, an Apple Paravirtual device) with
/// `kIOGPUCommandBufferCallbackErrorHang`, every encoder reported
/// `completed` and none faulted — one of four draws that do, which
/// `.github/workflows/ci.yml` holds out by name. A standalone Swift script
/// drawing a triangle into a `Bgra8Unorm` texture on that same image
/// produced a correct image, so the fault is in this backend's command
/// stream rather than in the device. The two streams differed in more than
/// one way.
///
/// This test isolated one of them. **The render-target format is the only
/// difference between it and its twin above** — same MSL from [`ink_msl`],
/// same [`CANVAS`], same [`CLEAR`], same [`draw_canvas`] helper and so the
/// same command-buffer construction, same `drawPrimitives:`, same assertions
/// through [`assert_ink_triangle`] with the channel order the format
/// implies.
///
/// **It faults too**, byte-identically: run 31080128007 reported
/// `kIOGPUCommandBufferCallbackErrorHang`, `canvas` and `crcbl copies` both
/// `completed`, neither faulted. So the render-target format is **ruled
/// out**, and the remaining candidate is the command buffer itself: every
/// one in this backend comes from
/// [`command_buffer`](crate::fault::command_buffer), which sets
/// `MTLCommandBufferErrorOption::EncoderExecutionStatus`, where the Swift
/// probe used a plain `makeCommandBuffer()`. That is the next thing to test.
/// This test is quarantined alongside the other four until it is.
///
/// **What turns it red for ordinary reasons**, as for its twin: a dropped
/// draw or a failed pipeline leaves the centre at [`CLEAR_TEXEL`], a
/// full-target rasterisation trips the corner assertions, and a channel
/// swizzle trips the byte comparison — which on this format is a stricter
/// check than on RGBA8, because the expected bytes are the reordered ones.
///
/// **Needs a device that executes a shader**, like every other gated draw.
#[cfg(feature = "mtl-e2e")]
#[test]
#[ignore = "executes a shader on a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_triangle_draw_into_a_bgra_target_paints_the_same_image() {
    const FORMAT: Format = Format::Bgra8Unorm;

    let (_instance, device) = open_device();
    assert_ne!(
        INK_TEXEL, CLEAR_TEXEL,
        "the two colours must differ or no assertion below means anything"
    );
    assert_ne!(
        texel_in(FORMAT, INK_TEXEL),
        INK_TEXEL,
        "a BGRA readback must expect different bytes from an RGBA one, or this test is not \
         checking the channel order it claims to"
    );

    let ink = ink_msl();
    let module = device
        .create_shader_module(&msl_module(&ink, "crcbl-mtl ink.metal"))
        .expect("a shader with no bindings compiles");
    let layout = empty_layout(&device);
    let targets = [ColorTargetState::opaque(FORMAT)];
    let pipeline = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("crcbl-mtl bgra triangle"),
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
        .expect("a colour-only pipeline over a Bgra8Unorm target");

    let bytes = draw_canvas(&device, FORMAT, |encoder| {
        encoder.bind_graphics_pipeline(pipeline);
        encoder.draw(0..3, 0..1);
    });
    assert_ink_triangle(&bytes, FORMAT);

    device.destroy_graphics_pipeline(pipeline);
    device.destroy_pipeline_layout(layout);
    device.destroy_shader_module(module);
}

/// **A device that reports [`Features::DEPTH_CLAMP`] has to clamp, and one
/// that does not has to be refused.** Half measurement and half assertion,
/// because the measurement this started as has been made and its answer is
/// now `crate::quirk`.
///
/// # The question it settled
///
/// `crates/crcbl/tests/hal_seam_e2e.rs`'s `exercise_depth_clamp` draws a
/// triangle past the far plane at `w = 1` with
/// [`PrimitiveState::depth_clamp`] set, into a pass carrying **no depth
/// attachment at all**, so nothing but the clipper can discard it: drawn
/// means the clamp replaced the clip, background means the primitive was
/// clipped anyway. It is drawn on Vulkan, on WebGPU and on D3D12's WARP.
/// It was *not* drawn on CI's `Apple Paravirtual device`, and the parity
/// report there read "declares it supported, accepted the call and changed
/// nothing".
///
/// Two explanations survived reading the code, and they needed opposite
/// fixes: either the device ignores `setDepthClipMode:`, or Metal's clip
/// mode needs a depth attachment to apply — Metal describes `depthClipMode`
/// in terms of *fragments* where Vulkan defines a *primitive* clip, and
/// Dawn's Metal backend only ever exercises it against a pass that has one.
/// A third, that something in this crate defeats the call, was ruled out by
/// reading: `setDepthClipMode:` has exactly one call site
/// (`crate::command`'s `bind_graphics_pipeline`), nothing between it and
/// `drawPrimitives:` touches encoder state, and `RasterState::clip` has one
/// producer.
///
/// **The two printed lines separate them, because the passes behind them
/// differ in the depth attachment and in nothing else** — same MSL but for
/// its Z literal, same [`CANVAS`], same clear, same submission, same
/// readback. On that runner both came back `false` with every control
/// passing, which is the first explanation and kills the second.
///
/// # So what it does now, and it is different on the two kinds of device
///
/// * **The flag is reported** — every Metal GPU that is not the one above.
///   The two lines are printed exactly as they were, and a `false` on
///   either is a second device needing the same treatment rather than a
///   settled question re-opening.
/// * **The flag is withheld** — the paravirtual runner, by
///   `crate::quirk`. Then both clamped pipelines must come back
///   [`HalError::Unsupported`], and that assertion is the half of the parity
///   contract the withholding would otherwise break: a backend that takes
///   the flag off and encodes the clip mode anyway has moved the untruth
///   from the adapter to the encoder rather than fixed it.
///
/// # What it fails on
///
/// A printed measurement whose fixture is broken is a green light wired to
/// nothing, so both halves of the comparison are backed by controls that
/// assert, once with a depth attachment and once without. They ask for no
/// clamp at all, so they run on both kinds of device:
///
/// * a triangle **inside** the clip volume must be drawn, or the pass, the
///   pipeline or the readback is what is being measured rather than the
///   clip mode;
/// * the same triangle past the far plane under `MTLDepthClipMode::Clip`
///   must **not** be drawn, or this device clips nothing and "it was
///   clipped" is not a reading either printed line could report.
///
/// A centre texel that is neither colour fails on the spot rather than
/// being folded into "not drawn".
///
/// The controls run **after** the measurement is printed, on purpose:
/// a device that cannot render the depth-attached control at all is a
/// finding of its own, and it should not also cost this run the two lines it
/// came for.
///
/// nextest captures a passing test's stdout, so read this with
/// `--success-output immediate`, which is what `tests/run-mtl-e2e.sh`
/// passes.
#[cfg(feature = "mtl-e2e")]
#[test]
#[ignore = "executes a shader on a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_device_says_whether_it_clamps_depth_without_a_depth_attachment() {
    /// Past the far plane at `w = 1`, the depth `hal_seam_e2e.rs` draws its
    /// own clamp triangle at.
    const BEYOND_FAR: f32 = 1.5;
    /// A depth inside the clip volume, for the control that must be drawn.
    const INSIDE: f32 = 0.5;

    let (_instance, device) = open_device();

    // Whether the centre of the canvas came back the triangle's colour,
    // for one triangle at `depth` under one clip mode and one attachment
    // set. Everything else about the draw is held fixed.
    //
    // The pipeline's refusal is handed back rather than unwrapped, because
    // on a device `crate::quirk` withheld the flag from it is the answer
    // this test came for and not a failure to build a fixture.
    let drew = |depth: f32, clamp: bool, attachment: Option<Format>| -> Result<bool, HalError> {
        let msl = ink_msl_at(depth);
        let module = device
            .create_shader_module(&msl_module(&msl, "crcbl-mtl depth clip.metal"))
            .expect("a shader with no bindings compiles");
        let layout = empty_layout(&device);
        let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
        let built = device.create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("crcbl-mtl depth clip"),
            layout,
            vertex: ShaderEntry {
                module,
                entry_point: "vertexMain",
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: "fragmentMain",
            }),
            primitive: PrimitiveState {
                depth_clamp: clamp,
                ..PrimitiveState::default()
            },
            // Always, and no writes: the depth attachment is here to
            // exist, not to test anything, so it cannot become the
            // reason a fragment vanished.
            depth_stencil: attachment.map(|format| DepthStencilState {
                format,
                depth_write: false,
                depth_compare: CompareOp::Always,
                stencil: None,
                bias: DepthBias::default(),
            }),
            multisample: MultisampleState::default(),
            color_targets: &targets,
        });
        let pipeline = match built {
            Ok(pipeline) => pipeline,
            Err(error) => {
                device.destroy_pipeline_layout(layout);
                device.destroy_shader_module(module);
                return Err(error);
            }
        };

        let bytes = draw_canvas_over(&device, Format::Rgba8Unorm, attachment, |encoder| {
            encoder.bind_graphics_pipeline(pipeline);
            encoder.draw(0..3, 0..1);
        });

        device.destroy_graphics_pipeline(pipeline);
        device.destroy_pipeline_layout(layout);
        device.destroy_shader_module(module);

        let centre = texel_at(&bytes, CANVAS.width / 2, CANVAS.height / 2);
        assert!(
            centre == INK_TEXEL || centre == CLEAR_TEXEL,
            "the centre of the canvas is {centre:02X?}, which is neither the triangle's \
             colour nor the clear's, so this pass did not run the way the controls assume"
        );
        Ok(centre == INK_TEXEL)
    };

    // The measurement runs and is printed **before** the controls, so a
    // control that fails on this device leaves the two numbers on the log
    // rather than taking them down with it.
    if device.caps().features.contains(Features::DEPTH_CLAMP) {
        let colour_only = drew(BEYOND_FAR, true, None)
            .expect("a device reporting DEPTH_CLAMP builds a clamped pipeline");
        let with_depth = drew(BEYOND_FAR, true, Some(Format::D32Float))
            .expect("a device reporting DEPTH_CLAMP builds a clamped pipeline");
        println!(
            "crcbl-mtl depth clip: Clamp at z={BEYOND_FAR}, no depth attachment, drew = \
             {colour_only}"
        );
        println!(
            "crcbl-mtl depth clip: Clamp at z={BEYOND_FAR}, D32Float depth attachment, drew = \
             {with_depth}"
        );
        println!(
            "crcbl-mtl depth clip: this device {}",
            match (colour_only, with_depth) {
                (true, true) => "honours MTLDepthClipMode::Clamp",
                (false, true) =>
                    "honours MTLDepthClipMode::Clamp only when the pass has a \
                                  depth attachment",
                (false, false) => "ignores MTLDepthClipMode::Clamp entirely",
                (true, false) =>
                    "clamped without an attachment and not with one, which neither \
                                  explanation predicts",
            }
        );
    } else {
        // `crate::quirk` took the flag off, so the backend owes a refusal
        // rather than a clip mode — the half that makes the withholding
        // honest instead of merely quieter.
        for attachment in [None, Some(Format::D32Float)] {
            let error = drew(BEYOND_FAR, true, attachment)
                .expect_err("a device without DEPTH_CLAMP must refuse a clamped pipeline");
            assert!(
                matches!(
                    error,
                    HalError::Unsupported { backend, .. } if backend == BackendKind::Metal
                ),
                "the clamped pipeline was refused with {error} and attachment \
                 {attachment:?}, which is not the HalError::Unsupported a caller branches on \
                 to take the fallback"
            );
        }
        println!(
            "crcbl-mtl depth clip: this device reports no DEPTH_CLAMP — crcbl_mtl::quirk \
             withholds it — and refused both clamped pipelines"
        );
    }

    for attachment in [None, Some(Format::D32Float)] {
        assert!(
            drew(INSIDE, false, attachment)
                .expect("a pipeline that asks for no clamp needs no feature"),
            "a triangle at z={INSIDE} was not drawn with attachment {attachment:?}, so this \
             fixture reports nothing about any clip mode"
        );
        assert!(
            !drew(BEYOND_FAR, false, attachment)
                .expect("a pipeline that asks for no clamp needs no feature"),
            "a triangle at z={BEYOND_FAR} survived MTLDepthClipMode::Clip with attachment \
             {attachment:?}, so this device clips nothing and \"it was clipped\" is not a \
             reading the lines above could report"
        );
    }
}

/// **The milestone this phase exists for: the engine's own
/// `triangle.slang`, drawn.**
///
/// The pipelines alone could compile `msl/triangle.metal` and build an
/// `MTLRenderPipelineState` from it and could not *draw* with it, because
/// the shader pulls its vertices from a `StructuredBuffer` that Slang
/// lowers to `[[buffer(0)]]` on **both** stages and nothing could bind a
/// buffer. This is the same artifact, the same entry points, and a real
/// bind group carrying real vertices — so what it paints is produced by the
/// engine's shader rather than by one written for the test.
///
/// The three vertices carry **the same colour**, which is deliberate: the
/// shader interpolates `color` across the triangle, and identical inputs
/// interpolate to exactly that value at every covered pixel. An
/// interpolated *gradient* would make the expected centre texel depend on
/// the exact rasterisation of the vertices, which is not a thing to assert.
///
/// The layout declares the buffer visible to vertex **and** fragment for
/// the same reason: Slang emitted the argument on both stages, and a
/// vertex-only layout would leave the fragment stage's copy unbound.
///
/// **What turns it red.** Binding nothing, or binding at the wrong
/// argument-table index — the vertex stage reads an unbound buffer and the
/// draw produces no triangle, so the centre comes back [`CLEAR_TEXEL`],
/// which is asserted against explicitly. Losing the fragment-stage bind —
/// same. Rasterising the whole target — the four corner assertions.
/// Swapping a channel anywhere — [`INK_TEXEL`] is asymmetric in all four.
/// Never running the copy — every texel comes back [`POISON`], which the
/// last assertion admits nowhere.
///
/// **Needs a real GPU, and CI does not have one** — see
/// `a_metal_triangle_draw_paints_the_centre_and_leaves_the_corners_clear`, whose
/// gating argument and measured evidence apply unchanged.
#[cfg(feature = "mtl-e2e")]
#[test]
#[ignore = "executes a shader on a real Metal device; run tests/run-mtl-e2e.sh"]
fn the_engines_own_triangle_draws_through_a_bind_group() {
    use crcbl_shaders::{
        Stage as ShaderStage,
        TRIANGLE,
    };

    let (_instance, device) = open_device();
    assert_ne!(
        INK_TEXEL, CLEAR_TEXEL,
        "the two colours must differ or no assertion below means anything"
    );

    // `triangle.slang`'s `Vertex` is two `float4`s: clip-space position
    // then colour. The three positions are the ones `ink_msl` uses, so both
    // triangles cover the centre and leave every corner clear.
    let mut vertices = Vec::new();
    for position in [[0.0f32, 0.8], [-0.8, -0.8], [0.8, -0.8]] {
        for value in [position[0], position[1], 0.0, 1.0] {
            vertices.extend_from_slice(&value.to_ne_bytes());
        }
        for value in INK {
            vertices.extend_from_slice(&value.to_ne_bytes());
        }
    }
    let geometry = device
        .create_buffer(&BufferDesc {
            label: Some("triangle.slang vertices"),
            size: vertices.len() as u64,
            usage: BufferUsage::STORAGE,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a storage buffer for three vertices");
    device
        .write_buffer(geometry, 0, &vertices)
        .expect("HostUpload is what write_buffer is for");

    let msl = TRIANGLE.msl().expect("the triangle ships an MSL artifact");
    let module = device
        .create_shader_module(&msl_module(msl, "triangle.slang"))
        .expect("the committed MSL compiles on a real Metal compiler");
    let set = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("triangle.slang set 0"),
            entries: &[crcbl_hal::BindGroupLayoutEntry {
                binding: 0,
                visibility: crcbl_hal::ShaderStages::VERTEX | crcbl_hal::ShaderStages::FRAGMENT,
                kind: crcbl_hal::BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: 4,
                },
                count: 1,
                flags: crcbl_hal::BindingFlags::empty(),
            }],
        })
        .expect("one read-only storage buffer, which is what the shader declares");
    let layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("triangle.slang"),
            bind_group_layouts: &[set],
            push_constants: None,
        })
        .expect("one set");
    let group = device
        .create_bind_group(&BindGroupDesc {
            label: Some("triangle.slang vertices"),
            layout: set,
            entries: &[BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: crcbl_hal::BindingResource::whole_buffer(geometry),
            }],
            variable_count: None,
        })
        .expect("the geometry buffer in binding 0");

    let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
    let pipeline = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("triangle.slang"),
            layout,
            vertex: ShaderEntry {
                module,
                entry_point: TRIANGLE
                    .entry_point(ShaderStage::Vertex)
                    .expect("one vertex entry point"),
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: TRIANGLE
                    .entry_point(ShaderStage::Fragment)
                    .expect("one fragment entry point"),
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &targets,
        })
        .expect("the engine's own triangle over an Rgba8Unorm target");

    let bytes = draw_canvas(&device, Format::Rgba8Unorm, |encoder| {
        encoder.bind_graphics_pipeline(pipeline);
        encoder.bind_group(0, group, &[], layout);
        encoder.draw(0..3, 0..1);
    });
    assert_ink_triangle(&bytes, Format::Rgba8Unorm);

    device.destroy_graphics_pipeline(pipeline);
    device.destroy_bind_group(group);
    device.destroy_pipeline_layout(layout);
    device.destroy_bind_group_layout(set);
    device.destroy_shader_module(module);
    device.destroy_buffer(geometry);
}

/// **An indexed draw**, reading the index buffer
/// [`bind_index_buffer`](crcbl_hal::CommandEncoder::bind_index_buffer)
/// recorded — which is the whole of what Metal takes at the draw call
/// rather than as encoder state.
///
/// The index buffer names the same three vertices as
/// `a_metal_triangle_draw_paints_the_centre_and_leaves_the_corners_clear`, in a
/// **rotated** order and from a non-zero first index, so a draw that
/// ignored the binding and drew `0..3` directly would still cover the
/// centre — and would fail the offset arithmetic that this exercises:
/// there are six indices, the draw reads `3..6`, and only the second half
/// spells the triangle.
///
/// **What turns it red.** Ignoring `indices.start` — the draw reads
/// indices `0..3`, which are all vertex 0, so nothing is covered and the
/// centre comes back [`CLEAR_TEXEL`]. Scaling the first index by the wrong
/// width — same. Dropping the bind entirely — `draw_indexed` refuses and
/// `finish` fails.
///
/// **Needs a real GPU**; see the other gated draw for the evidence.
#[cfg(feature = "mtl-e2e")]
#[test]
#[ignore = "executes a shader on a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_metal_indexed_draw_reads_the_bound_index_range() {
    let (_instance, device) = open_device();
    let ink = ink_msl();
    let module = device
        .create_shader_module(&msl_module(&ink, "crcbl-mtl ink.metal"))
        .expect("a shader with no bindings compiles");
    let layout = empty_layout(&device);
    let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
    let pipeline = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("crcbl-mtl indexed"),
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

    // Six indices: three degenerate ones first, then the triangle.
    let indices: [u32; 6] = [0, 0, 0, 0, 1, 2];
    let mut bytes = Vec::new();
    for index in indices {
        bytes.extend_from_slice(&index.to_ne_bytes());
    }
    let index_buffer = device
        .create_buffer(&BufferDesc {
            label: Some("crcbl-mtl indices"),
            size: bytes.len() as u64,
            usage: BufferUsage::INDEX,
            memory: MemoryLocation::HostUpload,
        })
        .expect("an index buffer");
    device
        .write_buffer(index_buffer, 0, &bytes)
        .expect("HostUpload is writable");

    let painted = draw_canvas(&device, Format::Rgba8Unorm, |encoder| {
        encoder.bind_graphics_pipeline(pipeline);
        encoder.bind_index_buffer(index_buffer, 0, crcbl_hal::IndexFormat::Uint32);
        encoder.draw_indexed(3..6, 0, 0..1);
    });
    assert_ink_triangle(&painted, Format::Rgba8Unorm);

    device.destroy_buffer(index_buffer);
    device.destroy_graphics_pipeline(pipeline);
    device.destroy_pipeline_layout(layout);
    device.destroy_shader_module(module);
}

/// **A multi-draw indirect**, which on Metal is one
/// `drawPrimitives:indirectBuffer:indirectBufferOffset:` per argument
/// structure — the call that earns
/// [`Features::MULTI_DRAW_INDIRECT`].
///
/// Two structures, and only the **second** draws anything: the first has an
/// `instanceCount` of zero, which is how a culling pass suppresses a draw
/// it decided against. So a backend that read one structure and stopped, or
/// that read the first one twice, paints nothing at all.
///
/// **What turns it red.** Emitting one draw instead of `draw_count` — the
/// centre comes back [`CLEAR_TEXEL`]. Ignoring the stride — the second read
/// lands on the first structure and again draws nothing. Ignoring the base
/// offset — likewise.
///
/// **Needs a real GPU**; see the other gated draws for the evidence.
#[cfg(feature = "mtl-e2e")]
#[test]
#[ignore = "executes a shader on a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_multi_draw_indirect_emits_every_argument_structure() {
    let (_instance, device) = open_device();
    let ink = ink_msl();
    let module = device
        .create_shader_module(&msl_module(&ink, "crcbl-mtl ink.metal"))
        .expect("a shader with no bindings compiles");
    let layout = empty_layout(&device);
    let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
    let pipeline = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("crcbl-mtl indirect"),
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

    // `MTLDrawPrimitivesIndirectArguments`: vertexCount, instanceCount,
    // vertexStart, baseInstance — the same four fields, in the same order,
    // as Vulkan's `VkDrawIndirectCommand`.
    let structures: [[u32; 4]; 2] = [[3, 0, 0, 0], [3, 1, 0, 0]];
    let mut bytes = Vec::new();
    for structure in structures {
        for field in structure {
            bytes.extend_from_slice(&field.to_ne_bytes());
        }
    }
    let args = device
        .create_buffer(&BufferDesc {
            label: Some("crcbl-mtl indirect args"),
            size: bytes.len() as u64,
            usage: BufferUsage::INDIRECT,
            memory: MemoryLocation::HostUpload,
        })
        .expect("an indirect argument buffer");
    device
        .write_buffer(args, 0, &bytes)
        .expect("HostUpload is writable");

    let painted = draw_canvas(&device, Format::Rgba8Unorm, |encoder| {
        encoder.bind_graphics_pipeline(pipeline);
        encoder.draw_indirect(&crcbl_hal::DrawIndirect {
            args,
            offset: 0,
            draw_count: 2,
            stride: 16,
        });
    });
    assert_ink_triangle(&painted, Format::Rgba8Unorm);

    device.destroy_buffer(args);
    device.destroy_graphics_pipeline(pipeline);
    device.destroy_pipeline_layout(layout);
    device.destroy_shader_module(module);
}
