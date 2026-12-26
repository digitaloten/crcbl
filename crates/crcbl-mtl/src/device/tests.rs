//! The device tests of the Metal backend.

mod caps;
mod commands;
mod handles;
mod harness;
#[cfg(feature = "mtl-e2e")]
mod indirect_commands;
mod pipelines;
mod raster;
mod refusals;
mod resources;
mod submission;

#[cfg(feature = "mtl-mesh-e2e")]
mod native_mesh_proof;

use super::*;
use std::time::Duration;

use crcbl_hal::{
    BufferCopy,
    BufferImageCopy,
    ClearValue,
    ColorAttachment,
    ColorTargetState,
    DepthStencilState,
    Extent3d,
    ImageAspect,
    ImageSubresourceLayers,
    ImageSubresourceRange,
    ImageUsage,
    ImageViewType,
    Instance,
    LoadOp,
    MultisampleState,
    Offset3d,
    PrimitiveState,
    Rect2d,
    RenderPassDesc,
    SemaphoreSignal,
    ShaderEntry,
    StoreOp,
};
// Only `draw_canvas_over` transitions an image, and it draws — so these
// three follow the hardware suite exactly as the four below do. Ungated,
// they made `cargo clippy -p crcbl-mtl` without `--all-features` fail on
// three unused imports, in a configuration no CI job runs and every
// developer can.
#[cfg(feature = "mtl-e2e")]
use crcbl_hal::{
    Barriers,
    ImageBarrier,
    ResourceState,
};
use objc2_metal::MTLHazardTrackingMode;

use crate::instance::tests::{
    desc as device_desc,
    open as open_instance,
};
// Only the hardware suite draws, and only a draw sets a viewport, carries a
// depth attachment or names a comparison for one.
#[cfg(feature = "mtl-e2e")]
use crcbl_hal::{
    CompareOp,
    DepthBias,
    DepthStencilAttachment,
    Viewport,
};
// The indirect-command-buffer draw is the one test in this crate that
// hand-encodes a render pass rather than going through the seam, because
// neither `executeCommandsInBuffer:withRange:` nor a pipeline built with
// `supportIndirectCommandBuffers` has a seam verb — see
// [`an_indirect_command_buffer_executes_the_triangle_the_direct_draw_paints`].
//
// The kernel-encoded sibling,
// [`a_compute_kernel_encodes_the_draw_an_indirect_command_buffer_executes`],
// adds the rest: a blit encoder for the GPU-side ICB reset a `Private`
// buffer needs, a compute encoder for the dispatch that writes it, and
// `MTLResourceID` for the handle the argument buffer carries.
#[cfg(feature = "mtl-e2e")]
use objc2_metal::{
    MTLBlitCommandEncoder,
    MTLCommandEncoder as _,
    MTLComputeCommandEncoder,
    MTLComputePipelineState,
    MTLGPUFamily,
    MTLIndirectCommandBuffer,
    MTLIndirectCommandBufferDescriptor,
    MTLIndirectCommandType,
    MTLIndirectRenderCommand,
    MTLLibrary,
    MTLPrimitiveType,
    MTLRenderCommandEncoder,
    MTLRenderPassDescriptor,
    MTLRenderPipelineDescriptor,
    MTLRenderPipelineState,
    MTLResourceID,
    MTLResourceUsage,
    MTLScissorRect,
    MTLSize,
    MTLViewport,
};

use harness::*;
pub(crate) use harness::{
    fill_mapped,
    open_device,
};
