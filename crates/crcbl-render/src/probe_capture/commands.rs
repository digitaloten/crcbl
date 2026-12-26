//! The commands a capture records: each chunk's cube pass and resolve, then
//! the copy into the image.

use crcbl_frame::texture::color_range;
use crcbl_hal::{
    Barriers,
    BufferBarrier,
    BufferHandle,
    BufferImageCopy,
    ClearValue,
    ColorAttachment,
    CommandEncoder,
    CommandEncoderDesc,
    ComputePassDesc,
    ComputePipelineHandle,
    DepthStencilAttachment,
    Device,
    Extent3d,
    GraphicsPipelineHandle,
    HalError,
    ImageAspect,
    ImageBarrier,
    ImageHandle,
    ImageSubresourceLayers,
    LoadOp,
    Offset3d,
    QueueHandle,
    Rect2d,
    RenderPassDesc,
    ResourceState,
    StoreOp,
    SubmitInfo,
    Viewport,
};
use crcbl_shaders::probe_visibility::EXTENT;

use super::Layout;
use super::geometry::{
    FACES,
    tile_rect,
};
use super::images::{
    Atlas,
    depth_range,
};
use super::pipelines::{
    Bound,
    WORKGROUP,
};
use super::uploads::Inputs;

/// Everything [`encode`] needs, which is more than an argument list should
/// be.
pub(super) struct Recording<'a> {
    pub(super) layout: Layout,
    pub(super) inputs: Inputs,
    pub(super) atlas: Atlas,
    pub(super) raster: Bound<GraphicsPipelineHandle>,
    pub(super) resolve: Bound<ComputePipelineHandle>,
    pub(super) moments: BufferHandle,
    /// The image the copy fills. Not the whole [`UploadedTexture`], because a
    /// copy names an image and this function has no business with the view.
    ///
    /// [`UploadedTexture`]: crate::texture::UploadedTexture
    pub(super) image: ImageHandle,
    /// Layers that image has, which is every row of the volume — the range the
    /// barriers around the copy cover, whether or not this call fills them all.
    pub(super) image_layers: u32,
    /// The state [`Recording::image`] is already in, which decides what the
    /// barrier before the copy has to order against.
    pub(super) from: ResourceState,
    /// Which layer of [`Recording::image`] each of the moments buffer's layers
    /// belongs in — the table rows this call captured, in the order it drew
    /// them.
    pub(super) rows: &'a [u32],
}

/// Records every chunk's cube pass and resolve, copies the moments into the
/// image, submits, and waits.
pub(super) fn encode(
    device: &dyn Device,
    queue: QueueHandle,
    plan: &Recording<'_>,
) -> Result<(), HalError> {
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("probe visibility capture"),
        queue,
    });

    // The atlas is reused chunk by chunk, so it re-enters `ColorAttachment`
    // from wherever the previous chunk's resolve left it. The first pass
    // discards its contents instead, which is what `Undefined` means.
    let mut atlas_state = ResourceState::Undefined;
    let mut depth_state = ResourceState::Undefined;
    for chunk in 0..plan.layout.chunks {
        let (base, count) = plan.layout.chunk(chunk);
        encoder.pipeline_barrier(&Barriers {
            images: &[
                ImageBarrier::new(
                    plan.atlas.colour,
                    color_range(1, 1),
                    atlas_state,
                    ResourceState::ColorAttachment,
                ),
                ImageBarrier::new(
                    plan.atlas.depth,
                    depth_range(),
                    depth_state,
                    ResourceState::DepthStencilWrite,
                ),
            ],
            ..Default::default()
        });
        atlas_state = ResourceState::ColorAttachment;
        depth_state = ResourceState::DepthStencilWrite;

        draw_cubes(&mut encoder, plan, base, count);

        encoder.pipeline_barrier(&Barriers {
            images: &[ImageBarrier::new(
                plan.atlas.colour,
                color_range(1, 1),
                atlas_state,
                ResourceState::ShaderRead,
            )],
            ..Default::default()
        });
        atlas_state = ResourceState::ShaderRead;

        encoder.begin_compute_pass(&ComputePassDesc {
            label: Some("probe octahedral"),
            timestamp_writes: None,
            statistics_writes: None,
        });
        encoder.bind_compute_pipeline(plan.resolve.pipeline);
        encoder.bind_group(
            0,
            plan.resolve.group,
            &[chunk * plan.inputs.params_stride],
            plan.resolve.layout,
        );
        let threads = count * EXTENT * EXTENT;
        encoder.dispatch(threads.div_ceil(WORKGROUP), 1, 1);
        encoder.end_compute_pass();
    }

    copy_moments(&mut encoder, plan);

    let commands = encoder.finish()?;
    let submitted = device
        .submit(queue, &SubmitInfo::new(&[commands]))
        .and_then(|()| device.wait_idle());
    device.destroy_command_buffer(commands);
    submitted
}

/// One render pass over the atlas, with a viewport and a draw per tile.
///
/// **A draw per tile rather than one instanced draw over all of them**: a tile
/// is a viewport, and remapping six frusta into one clip space instead would
/// leave each face's triangles clipped against the whole atlas rather than
/// against its own tile, so a wall running off the edge of one face would be
/// drawn across its neighbour.
fn draw_cubes(encoder: &mut Box<dyn CommandEncoder>, plan: &Recording<'_>, base: u32, count: u32) {
    encoder.begin_render_pass(&RenderPassDesc {
        label: Some("probe capture cube"),
        color_attachments: &[ColorAttachment {
            view: plan.atlas.colour_view,
            resolve: None,
            load: LoadOp::Clear,
            store: StoreOp::Store,
            // **The open-space texel.** A pixel no triangle covers keeps
            // `crcbl_shaders::probe_visibility::FAR`, which no surface is
            // further away than, so the probe occludes nothing in that
            // direction — which is what "the capture saw open space" means.
            clear: ClearValue::color([crcbl_shaders::probe_visibility::FAR, 0.0, 0.0, 0.0]),
        }],
        depth_stencil_attachment: Some(DepthStencilAttachment {
            view: plan.atlas.depth_view,
            read_only: false,
            depth_load: LoadOp::Clear,
            // Nothing reads it after the pass: the distance is in the colour
            // target and this only decided which fragment wrote it.
            depth_store: StoreOp::Discard,
            stencil_load: LoadOp::DontCare,
            stencil_store: StoreOp::Discard,
            clear: ClearValue::default(),
        }),
        render_area: Rect2d {
            x: 0,
            y: 0,
            width: plan.layout.atlas_width,
            height: plan.layout.atlas_height,
        },
        timestamp_writes: None,
        statistics_writes: None,
    });
    encoder.bind_graphics_pipeline(plan.raster.pipeline);
    for tile in 0..count * FACES {
        let rect = tile_rect(tile);
        encoder.set_viewport(&Viewport {
            x: rect.x as f32,
            y: rect.y as f32,
            width: rect.width as f32,
            height: rect.height as f32,
            ..Viewport::from_size(rect.width, rect.height)
        });
        encoder.set_scissor(&rect);
        let offset = (base * FACES + tile) * plan.inputs.face_stride;
        encoder.bind_group(0, plan.raster.group, &[offset], plan.raster.layout);
        encoder.draw(0..plan.inputs.vertices, 0..1);
    }
    encoder.end_render_pass();
}

/// Moves the finished moments out of the buffer the resolve wrote and into the
/// layers of the image the frame binds — one copy per layer, because a copy
/// region's extent is a 2D extent on every backend here.
///
/// **A copy per captured row, into the layer that row names.** A first capture
/// draws every row in order and this is the identity; a recapture draws the rows
/// a scroll exposed and this is what puts each of them back where the table
/// addresses it.
fn copy_moments(encoder: &mut Box<dyn CommandEncoder>, plan: &Recording<'_>) {
    let every_layer = color_range(1, plan.image_layers);
    encoder.pipeline_barrier(&Barriers {
        buffers: &[BufferBarrier::new(
            plan.moments,
            ResourceState::ShaderWrite,
            ResourceState::TransferSrc,
        )],
        images: &[ImageBarrier::new(
            plan.image,
            every_layer,
            plan.from,
            ResourceState::TransferDst,
        )],
        ..Default::default()
    });
    for (layer, &row) in plan.rows.iter().enumerate() {
        encoder.copy_buffer_to_image(&BufferImageCopy {
            buffer: plan.moments,
            buffer_offset: layer as u64 * plan.layout.layer_pitch,
            buffer_row_length: plan.layout.row_texels(),
            buffer_image_height: EXTENT,
            image: plan.image,
            image_subresource: ImageSubresourceLayers {
                aspect: ImageAspect::COLOR,
                mip: 0,
                base_layer: row,
                layer_count: 1,
            },
            image_offset: Offset3d { x: 0, y: 0, z: 0 },
            image_extent: Extent3d::d2(EXTENT, EXTENT),
        });
    }
    encoder.pipeline_barrier(&Barriers {
        images: &[ImageBarrier::new(
            plan.image,
            every_layer,
            ResourceState::TransferDst,
            ResourceState::ShaderRead,
        )],
        ..Default::default()
    });
}
