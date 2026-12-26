//! The fixtures the other modules build on: a device, targets, shaders and readbacks.

use super::*;

/// Every [`MemoryLocation`] the seam has, so the buffer tests cover all
/// three rather than the one that was convenient.
pub(super) const LOCATIONS: &[MemoryLocation] = &[
    MemoryLocation::DeviceLocal,
    MemoryLocation::HostUpload,
    MemoryLocation::HostReadback,
];

/// A device, opened through this crate's own type so a test can reach the
/// pools underneath it.
///
/// **The instance comes back wrapped in [`crate::fault::Validated`], and
/// that is the teardown every device test in this crate now has.** It
/// derefs to [`MetalInstance`], so a caller reads exactly as before; what it
/// adds is a `Drop` that asserts Metal's validation layer was interposed and
/// that no command buffer this device submitted failed. Wiring it here
/// rather than at the end of each test is the only version that cannot be
/// forgotten by the seventy-second one.
///
/// [`MetalInstance`]: crate::MetalInstance
pub(crate) fn open_device() -> (crate::fault::Validated, MetalDevice) {
    let instance = open_instance();
    let adapters = instance.adapters();
    assert!(!adapters.is_empty(), "a Mac has at least one adapter");
    let device = instance
        .open_device(&device_desc(adapters[0].id))
        .expect("a Metal device opens with no required features");
    let validated = crate::fault::Validated::new(instance, &device);
    (validated, device)
}

pub(super) fn buffer(size: u64, memory: MemoryLocation) -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-mtl test buffer"),
        size,
        usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST,
        memory,
    }
}

/// Reads a host-visible buffer's bytes straight out of Metal, bypassing the
/// seam — which has no read path yet, and which is exactly why this is the
/// only way to observe that `write_buffer` wrote anything.
pub(super) fn read_back(device: &MetalDevice, handle: BufferHandle, len: usize) -> Vec<u8> {
    let state = device.state();
    let entry = lookup(&state.buffers, "buffer", handle, &*device.inner)
        .expect("the buffer is live and this device's");
    assert!(entry.location.is_mappable(), "not a readable buffer");
    assert!(len as u64 <= entry.size, "reading past the buffer");
    let contents = entry.raw.contents();
    // SAFETY: `contents` covers `entry.size` bytes of a live `Shared`
    // allocation, `len` was just asserted to be within it, and the read
    // happens under the device lock with no GPU work in flight.
    unsafe { core::slice::from_raw_parts(contents.as_ptr().cast::<u8>(), len) }.to_vec()
}

/// Fills the first `len` bytes of a host-visible buffer with `byte`,
/// straight through the same mapped pointer [`read_back`] reads.
///
/// **This is how a readback buffer gets its poison, and why it is not
/// `write_buffer`.** That call takes [`MemoryLocation::HostUpload`] only —
/// see its own guard for the whole argument — because a `HostReadback`
/// buffer is the *destination* of a device-side copy, which Metal reaches by
/// a blit. Priming the poison with a recorded `copy_buffer_to_buffer` would
/// answer the guard and lose the point: every readback test would then
/// depend on the copy path it exists to observe. So the poison goes in the
/// one way that is neither, and is available because the buffer is `Shared`
/// and mappable — exactly the property `read_back` already relies on.
///
/// The fill is read back and asserted rather than trusted. A poison that
/// silently wrote nothing would leave every test using it asserting against
/// whatever Metal happened to leave in a fresh allocation, which is a check
/// that passes whether or not the GPU work it guards ever ran.
pub(crate) fn fill_mapped(device: &MetalDevice, handle: BufferHandle, byte: u8, len: usize) {
    {
        let state = device.state();
        let entry = lookup(&state.buffers, "buffer", handle, &*device.inner)
            .expect("the buffer is live and this device's");
        assert!(entry.location.is_mappable(), "not a writable buffer");
        assert!(len as u64 <= entry.size, "writing past the buffer");
        let contents = entry.raw.contents();
        // SAFETY: `contents` covers `entry.size` bytes of a live `Shared`
        // allocation, `len` was just asserted to be within it, and the write
        // happens under the device lock before anything is submitted. The
        // pointer does not escape this block.
        unsafe { core::ptr::write_bytes(contents.as_ptr().cast::<u8>(), byte, len) };
    }
    // The lock is released above, because `read_back` takes it again.
    assert!(
        read_back(device, handle, len).iter().all(|&at| at == byte),
        "the fill did not land, so nothing asserted against it would be a check"
    );
}

// --- the clear rung ----------------------------------------------------

/// The attachment every render-pass test clears.
///
/// 64 texels wide so a row of `Rgba8Unorm` is 256 bytes, which clears every
/// buffer-row alignment any Metal implementation asks for by a wide margin;
/// four rows so the row stride is exercised at all rather than being the
/// whole copy.
pub(super) const TARGET: Extent3d = Extent3d::d2(64, 4);

/// Bytes one full copy of [`TARGET`] occupies: `Rgba8Unorm` is four bytes a
/// texel, tightly packed.
pub(super) const TARGET_BYTES: usize = 64 * 4 * 4;

/// **The clear colour, and why the expected bytes are what they are.**
///
/// [`Format::Rgba8Unorm`] is a plain UNORM format: **no sRGB transfer
/// function on either read or write**, so the hardware stores a clear
/// component `c` as `round(c × 255)` and nothing else happens to it. Every
/// component here is written as `n / 255`, so `round((n / 255) × 255)` is
/// exactly `n` — the round trip is exact for all 256 values, and the
/// half-ulp of `f32` division is nowhere near the 0.5 that would round to a
/// neighbour.
///
/// The four values are chosen so that **no byte of the result is zero** and
/// no two channels are equal. A clear to black asserting zeroes passes just
/// as well against a buffer nothing ever wrote, and equal channels pass
/// against a channel swizzle.
///
/// The linear/sRGB trap this avoids is real and this repo has hit it: had
/// the attachment been `Rgba8UnormSrgb`, a clear of `0.5` would land as
/// `188`, not `128`, because the hardware encodes on write. See
/// `crcbl_mtl::conv`.
pub(super) const CLEAR: [f32; 4] = [17.0 / 255.0, 34.0 / 255.0, 51.0 / 255.0, 1.0];

/// What [`CLEAR`] must read back as, per the derivation above.
pub(super) const CLEAR_TEXEL: [u8; 4] = [0x11, 0x22, 0x33, 0xFF];

/// A byte pattern that appears nowhere in any expected result, written into
/// every readback buffer before it is used.
///
/// Without it "the copy never ran" and "the copy ran" are indistinguishable
/// on a buffer Metal happened to hand back zeroed.
pub(super) const POISON: u8 = 0xA5;

/// A colour target of `extent` in `format`, with a whole-image view of it.
///
/// The image, the view and the view's subresource range all take the one
/// `format`: Metal permits a view to reinterpret a texture's format, and a
/// test that reinterpreted one here by accident would be asserting about a
/// pair of formats rather than the one it named.
pub(super) fn color_target_of(
    device: &MetalDevice,
    extent: Extent3d,
    format: Format,
) -> (ImageHandle, ImageViewHandle) {
    let image = device
        .create_image(&ImageDesc {
            label: Some("crcbl-mtl clear target"),
            image_type: ImageType::D2,
            extent,
            format,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::COLOR_ATTACHMENT | ImageUsage::TRANSFER_SRC,
        })
        .expect("a colour attachment");
    let view = device
        .create_image_view(&ImageViewDesc {
            label: Some("crcbl-mtl clear view"),
            image,
            view_type: ImageViewType::D2,
            format,
            range: ImageSubresourceRange::all(format),
        })
        .expect("a whole-image view");
    (image, view)
}

/// The [`TARGET`]-sized colour target every clear test uses.
pub(super) fn color_target(device: &MetalDevice) -> (ImageHandle, ImageViewHandle) {
    color_target_of(device, TARGET, Format::Rgba8Unorm)
}

/// A host-readable buffer, poisoned so an absent copy cannot pass.
///
/// The poison arrives through [`fill_mapped`] rather than `write_buffer`,
/// which refuses a `HostReadback` buffer outright; that helper carries why
/// the mapped write is the right answer here and a recorded copy is not.
pub(super) fn readback_buffer(device: &MetalDevice, size: u64) -> BufferHandle {
    let handle = device
        .create_buffer(&buffer(size, MemoryLocation::HostReadback))
        .expect("a readback buffer");
    fill_mapped(device, handle, POISON, size as usize);
    handle
}

/// The whole of an `extent`-sized image, copied into the start of a buffer.
pub(super) fn whole_image_copy_of(
    image: ImageHandle,
    into: BufferHandle,
    extent: Extent3d,
) -> BufferImageCopy {
    BufferImageCopy {
        buffer: into,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: extent,
    }
}

/// The same, for the [`TARGET`]-sized image the clear tests use.
pub(super) fn whole_image_copy(image: ImageHandle, into: BufferHandle) -> BufferImageCopy {
    whole_image_copy_of(image, into, TARGET)
}

/// Polls a readback to completion, with a deadline rather than a sleep.
///
/// This is the loop `crcbl_hal::readback` sanctions for "callers that
/// genuinely have nothing else to do"; the deadline is what turns a
/// completion point that is never reached into a failed test instead of a
/// hung one.
pub(super) fn drain(device: &MetalDevice, readback: ReadbackHandle, size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size];
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let state = device
            .poll_readback(readback, &mut out)
            .expect("the readback resolves");
        if state.is_ready() {
            return out;
        }
        assert!(
            Instant::now() < deadline,
            "the readback never became ready; the submission it waits on has not completed"
        );
        std::thread::yield_now();
    }
}

// --- the triangle rung -------------------------------------------------

#[cfg(feature = "mtl-e2e")]
/// The image the triangle is drawn into: square, so "the centre" and "a
/// corner" are far apart, and 64 texels wide so a row is 256 bytes — the
/// same comfortable stride [`TARGET`] was chosen for.
pub(super) const CANVAS: Extent3d = Extent3d::d2(64, 64);

#[cfg(feature = "mtl-e2e")]
/// Bytes one full copy of [`CANVAS`] occupies, at four bytes a texel.
pub(super) const CANVAS_BYTES: usize = 64 * 64 * 4;

/// **The triangle's colour, derived exactly as [`CLEAR`] is.**
///
/// [`Format::Rgba8Unorm`] applies no transfer function, so a component
/// written as `n / 255` is stored as `round((n / 255) × 255)` = `n`. The
/// four values are mutually distinct, none is zero, and none matches a
/// channel of [`CLEAR`] — so a channel swizzle, a dropped draw and a clear
/// that leaked into the triangle are three different failures.
///
/// A fragment shader returns this as a literal rather than interpolating
/// it, because an interpolated colour would make the expected value at the
/// centre depend on the exact rasterisation of the triangle's vertices.
pub(super) const INK: [f32; 4] = [64.0 / 255.0, 128.0 / 255.0, 192.0 / 255.0, 1.0];

#[cfg(feature = "mtl-e2e")]
/// What [`INK`] must read back as, per the derivation above.
pub(super) const INK_TEXEL: [u8; 4] = [0x40, 0x80, 0xC0, 0xFF];

/// A triangle with no resources at all, in Metal Shading Language.
///
/// **This is not the engine's `triangle.slang`, and the difference is one
/// thing: bindings.** The committed shader pulls its vertices from a
/// `StructuredBuffer`, which Slang lowers to a `[[buffer(0)]]` argument on
/// *both* stages — and binding a buffer needs bind groups, which this slice
/// deliberately still refuses. So the draw test uses a shader that reads
/// nothing and builds its geometry from `[[vertex_id]]`, which is the
/// largest triangle this slice can honestly render end to end.
///
/// The engine's own artifact is still exercised, one rung lower down:
/// `the_engines_own_triangle_artifact_builds_a_real_pipeline` compiles
/// `msl/triangle.metal` and builds an `MTLRenderPipelineState` from it. What
/// is missing is the draw, not the compile.
///
/// The three positions are chosen so that **every corner of the image is
/// outside the triangle and the centre is well inside it**, whichever way up
/// clip space turns out to be — the shape is symmetric in X and its extreme
/// point in Y reaches only 0.8, so no corner at `(±1, ±1)` is covered.
///
/// Built with [`INK`] formatted in rather than written out, so the colour
/// the shader returns and the colour the assertions expect cannot drift
/// apart.
pub(super) fn ink_msl() -> String {
    ink_msl_at(0.0)
}

/// [`ink_msl`]'s triangle at an arbitrary clip-space depth.
///
/// `w` stays at 1.0, so `depth` *is* the post-divide depth and a value
/// outside `0..=1` puts the primitive outside the clip volume in Z and
/// nowhere else — which is the only thing
/// [`a_device_says_whether_it_clamps_depth_without_a_depth_attachment`]
/// varies. The fragment stage still writes nothing but colour: a shader
/// that declared `[[depth]]` would change what Metal's clip mode applies
/// to, and that is a different question from this one.
///
/// [`a_device_says_whether_it_clamps_depth_without_a_depth_attachment`]: super::raster::a_device_says_whether_it_clamps_depth_without_a_depth_attachment
pub(super) fn ink_msl_at(depth: f32) -> String {
    format!(
        "#include <metal_stdlib>\n\
         using namespace metal;\n\
         struct VertexOutput {{ float4 position [[position]]; }};\n\
         [[vertex]] VertexOutput vertexMain(uint index [[vertex_id]]) {{\n\
             const float2 corners[3] = {{ float2(0.0, 0.8), float2(-0.8, -0.8), \
                 float2(0.8, -0.8) }};\n\
             VertexOutput out;\n\
             out.position = float4(corners[index], {depth:?}, 1.0);\n\
             return out;\n\
         }}\n\
         [[fragment]] float4 fragmentMain() {{\n\
             return float4({r}, {g}, {b}, {a});\n\
         }}\n",
        r = INK[0],
        g = INK[1],
        b = INK[2],
        a = INK[3],
    )
}

/// The MSL-only descriptor a Metal caller supplies.
pub(super) fn msl_module<'a>(msl: &'a str, label: &'a str) -> ShaderModuleDesc<'a> {
    ShaderModuleDesc {
        label: Some(label),
        spirv: &[],
        wgsl: None,
        msl: Some(msl),
        dxil: &[],
    }
}

/// The empty pipeline layout, which is the only one this slice can make.
pub(super) fn empty_layout(device: &MetalDevice) -> PipelineLayoutHandle {
    device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("crcbl-mtl empty layout"),
            bind_group_layouts: &[],
            push_constants: None,
        })
        .expect("a layout naming no bind groups and no push constants")
}

#[cfg(feature = "mtl-e2e")]
/// The texel at `(x, y)` of a [`CANVAS`]-sized readback.
pub(super) fn texel_at(bytes: &[u8], x: u32, y: u32) -> [u8; 4] {
    let offset = ((y * CANVAS.width + x) * 4) as usize;
    bytes[offset..offset + 4]
        .try_into()
        .expect("four bytes of an Rgba8Unorm texel")
}

/// Records `paint` into a [`CANVAS`]-sized pass over a `format` target,
/// copies the result back, and hands over the texels.
///
/// Shared by the gated draw tests so the pass, the barrier, the copy and
/// the readback are written once and only the recording between
/// `begin_render_pass` and `end_render_pass` — and the attachment's format
/// — differ. The readback is in `format`'s channel order, which is what
/// [`assert_ink_triangle`] takes the format for.
///
/// The viewport and the scissor are always recorded, both covering the
/// whole canvas, because that is what every draw in this backend's own
/// suite records. The retired draw-hang probes once varied them, and
/// eliminated both calls as suspects.
#[cfg(feature = "mtl-e2e")]
pub(super) fn draw_canvas(
    device: &MetalDevice,
    format: Format,
    paint: impl FnOnce(&mut dyn CommandEncoder),
) -> Vec<u8> {
    draw_canvas_over(device, format, None, paint)
}

/// [`draw_canvas`], with `depth` deciding whether the pass carries a
/// depth attachment of that format as well as the colour one.
///
/// The two exist as one function because the depth attachment is the
/// **only** difference between the halves of
/// [`a_device_says_whether_it_clamps_depth_without_a_depth_attachment`]'s
/// comparison: same canvas, same clear, same submission and same readback,
/// so a difference in what comes back is a difference the attachment made.
///
/// [`a_device_says_whether_it_clamps_depth_without_a_depth_attachment`]: super::raster::a_device_says_whether_it_clamps_depth_without_a_depth_attachment
#[cfg(feature = "mtl-e2e")]
pub(super) fn draw_canvas_over(
    device: &MetalDevice,
    format: Format,
    depth: Option<Format>,
    paint: impl FnOnce(&mut dyn CommandEncoder),
) -> Vec<u8> {
    let depth_target = depth.map(|depth_format| {
        let image = device
            .create_image(&ImageDesc {
                label: Some("crcbl-mtl canvas depth"),
                image_type: ImageType::D2,
                extent: CANVAS,
                format: depth_format,
                mip_levels: 1,
                samples: 1,
                usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT,
            })
            .expect("a depth attachment");
        let view = device
            .create_image_view(&ImageViewDesc {
                label: Some("crcbl-mtl canvas depth view"),
                image,
                view_type: ImageViewType::D2,
                format: depth_format,
                range: ImageSubresourceRange::all(depth_format),
            })
            .expect("a whole-image depth view");
        (image, view)
    });
    let (image, view) = color_target_of(device, CANVAS, format);
    let readback = readback_buffer(device, CANVAS_BYTES as u64);
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl-mtl canvas"),
        queue,
    });
    encoder.begin_render_pass(&RenderPassDesc {
        label: Some("canvas"),
        color_attachments: &[ColorAttachment {
            view,
            resolve: None,
            load: LoadOp::Clear,
            store: StoreOp::Store,
            clear: ClearValue::color(CLEAR),
        }],
        // Cleared and discarded, and the pipeline half of the pair tests
        // `Always` with writes off — so the attachment's *contents* can
        // never be why a fragment did or did not land, and the only thing
        // its presence changes is what Metal's clip mode is applied to.
        depth_stencil_attachment: depth_target.map(|(_, view)| DepthStencilAttachment {
            view,
            read_only: false,
            depth_load: LoadOp::Clear,
            depth_store: StoreOp::Discard,
            stencil_load: LoadOp::Clear,
            stencil_store: StoreOp::Discard,
            clear: ClearValue::default(),
        }),
        render_area: Rect2d::from_size(CANVAS.width, CANVAS.height),
        timestamp_writes: None,
        statistics_writes: None,
    });
    encoder.set_viewport(&Viewport::from_size(CANVAS.width, CANVAS.height));
    encoder.set_scissor(&Rect2d::from_size(CANVAS.width, CANVAS.height));
    paint(encoder.as_mut());
    encoder.end_render_pass();
    encoder.pipeline_barrier(&Barriers {
        images: &[ImageBarrier::new(
            image,
            ImageSubresourceRange::all(format),
            ResourceState::ColorAttachment,
            ResourceState::TransferSrc,
        )],
        ..Barriers::default()
    });
    encoder.copy_image_to_buffer(&whole_image_copy_of(image, readback, CANVAS));
    let commands = encoder.finish().expect("the recording is complete");
    device
        .submit(queue, &SubmitInfo::new(&[commands]))
        .expect("the queue accepts it");
    let request = device
        .request_readback(&ReadbackDesc {
            label: Some("the canvas"),
            buffer: readback,
            offset: 0,
            size: CANVAS_BYTES as u64,
            after: None,
        })
        .expect("a HostReadback buffer, in range");
    let bytes = drain(device, request, CANVAS_BYTES);

    device.destroy_readback(request);
    device.destroy_command_buffer(commands);
    device.destroy_image_view(view);
    device.destroy_image(image);
    if let Some((depth_image, depth_view)) = depth_target {
        device.destroy_image_view(depth_view);
        device.destroy_image(depth_image);
    }
    device.destroy_buffer(readback);
    bytes
}

/// An RGBA-ordered texel as a `format` attachment stores it.
///
/// [`CLEAR_TEXEL`] and [`INK_TEXEL`] are written in R, G, B, A order
/// because that is the order [`Format::Rgba8Unorm`] lays them out in
/// memory; a [`Format::Bgra8Unorm`] readback of the same colour comes back
/// B, G, R, A. Reordering here rather than relaxing the comparison is what
/// keeps the assertion able to catch a channel swizzle: both texels are
/// asymmetric in every channel, so the expected bytes for one format are
/// wrong for the other.
///
/// Panics on any other format rather than passing one through, because a
/// silent identity for a format whose layout is neither of these two would
/// be an assertion that no longer knows what it is comparing.
#[cfg(feature = "mtl-e2e")]
pub(super) fn texel_in(format: Format, rgba: [u8; 4]) -> [u8; 4] {
    match format {
        Format::Rgba8Unorm => rgba,
        Format::Bgra8Unorm => [rgba[2], rgba[1], rgba[0], rgba[3]],
        other => panic!("{other:?} has no RGBA byte reordering defined here"),
    }
}

/// The assertions every gated draw makes about a [`CANVAS`] readback in
/// `format`: the centre is the triangle's colour, all four corners are the
/// clear's, and nothing else is anywhere.
///
/// Taking the format means the comparison is against the exact bytes that
/// attachment must hold, so it proves the channel *order* as well as the
/// coverage — see [`texel_in`].
#[cfg(feature = "mtl-e2e")]
pub(super) fn assert_ink_triangle(bytes: &[u8], format: Format) {
    assert_eq!(bytes.len(), CANVAS_BYTES, "the readback is the wrong size");
    let ink = texel_in(format, INK_TEXEL);
    let clear = texel_in(format, CLEAR_TEXEL);
    let (centre_x, centre_y) = (CANVAS.width / 2, CANVAS.height / 2);
    assert_eq!(
        texel_at(bytes, centre_x, centre_y),
        ink,
        "the centre of the image is not the triangle's colour, so nothing was drawn"
    );
    let last = (CANVAS.width - 1, CANVAS.height - 1);
    for (x, y) in [(0, 0), (last.0, 0), (0, last.1), (last.0, last.1)] {
        assert_eq!(
            texel_at(bytes, x, y),
            clear,
            "corner ({x}, {y}) is not the clear colour, so the draw covered the whole target \
             rather than a triangle"
        );
    }
    // And nothing else is in the image at all: with one sample per pixel
    // and no blending, every texel is exactly one of the two colours. This
    // is what rules out the poison pattern surviving anywhere, and any
    // stray content the point checks would step over.
    for (index, texel) in bytes.as_chunks::<4>().0.iter().enumerate() {
        assert!(
            *texel == ink || *texel == clear,
            "texel {index} is {texel:02X?}, which is neither the triangle nor the clear colour"
        );
    }
}
