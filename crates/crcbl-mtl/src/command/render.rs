//! Render passes: opening the descriptor, recording the commands, and
//! encoding them.

use core::ptr::NonNull;

use crcbl_hal::{
    CommandEncoder,
    DepthStencilAttachment,
    HalError,
    Rect2d,
    RenderPassDesc,
    Viewport,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{
    NSString,
    NSUInteger,
};
use objc2_metal::{
    MTLBuffer,
    MTLCommandBuffer,
    MTLCommandEncoder as _,
    MTLComputeCommandEncoder,
    MTLRenderPassDescriptor,
    MTLScissorRect,
    MTLTexture,
    MTLViewport,
};

use crate::conv;
use crate::device::to_ns;

use super::replay::{
    RenderCommand,
    RenderReplay,
    replay,
};
use super::{
    MetalCommandEncoder,
    Open,
    PACK_PASS,
    UNLABELLED_RENDER_PASS,
};

/// A render pass being recorded: everything `end_render_pass` needs to open an
/// `MTLRenderCommandEncoder` and drive it.
///
/// The descriptor is built — and every attachment handle resolved — when the
/// pass begins, so it is an already-validated Objective-C object held here
/// rather than a plan to be re-checked at replay.
pub(super) struct RenderRecording {
    /// The dispatches that must run **before** the render encoder exists, in
    /// the order the seam recorded the draws that need them.
    ///
    /// Empty for every pass but one that called
    /// [`draw_indirect_count`](CommandEncoder::draw_indirect_count) or its
    /// indexed sibling — this is the whole reason the pass is deferred, and
    /// `command.rs`'s module docs say why. Each entry packs the argument
    /// structures one count-limited draw will read; `crcbl_mtl::indirect_count`
    /// is the design.
    pub(super) prologue: Vec<PackDispatch>,
    descriptor: Retained<MTLRenderPassDescriptor>,
    /// `setLabel:`, which the fault reporter reads a faulting encoder back out
    /// by; see [`UNLABELLED_RENDER_PASS`].
    label: Retained<NSString>,
    /// The seam's render area as a scissor rectangle, or `None` when Metal
    /// should be told nothing. See [`crate::pass::plan_scissor`].
    scissor: Option<MTLScissorRect>,
    /// The pass's commands, in the order the seam recorded them.
    commands: Vec<RenderCommand>,
}

/// One count-limited draw's packing dispatch, held until the render pass is
/// encoded.
///
/// Retains what it references for [`RenderCommand`]'s reason, and one more
/// besides: the buffer the kernel writes is created here rather than handed
/// over by the seam, so nothing else is keeping it alive between the seam call
/// and the replay.
pub(super) struct PackDispatch {
    /// `crcbl_mtl::indirect_count`'s kernel, compiled once per device.
    pub(super) pipeline: Retained<ProtocolObject<dyn objc2_metal::MTLComputePipelineState>>,
    /// The caller's count buffer, read at a word index the block carries.
    pub(super) count: Retained<ProtocolObject<dyn MTLBuffer>>,
    /// The caller's argument buffer, **read and never written**; see
    /// `crcbl_mtl::indirect_count` for why the kernel copies rather than
    /// patching in place.
    pub(super) source: Retained<ProtocolObject<dyn MTLBuffer>>,
    /// The packed copy the draws read, owned by this backend.
    pub(super) packed: Retained<ProtocolObject<dyn MTLBuffer>>,
    /// The kernel's uniform block, sent inline with `setBytes:length:atIndex:`.
    pub(super) params: [u8; crate::indirect_count::PARAMS_BYTES],
    /// Threadgroups to dispatch, which is one for every bound
    /// `crcbl_mtl::indirect_count`'s ceiling permits.
    pub(super) groups: NSUInteger,
}

/// Dispatches one count-limited draw's packing kernel.
///
/// The argument-table indices are the ones the compiled MSL declares —
/// `[[buffer(0)]]` through `[[buffer(3)]]`, in the order
/// `indirect_count_args.slang` declares its bindings — and **not** anything
/// `crcbl_mtl::binding` computed: this pipeline has no seam-side layout, no
/// bind group and no push-constant block, so the flattening rule that module
/// owns has nothing to say about it.
///
/// Both caller-owned buffers are bound at offset **zero**. Every offset the
/// seam passed travels in the uniform block as a word index instead, which is
/// what keeps this free of any question about what offset alignment a `device`
/// buffer binding requires on the device it is running on.
fn encode_pack(
    encoder: &ProtocolObject<dyn MTLComputeCommandEncoder>,
    dispatch: &PackDispatch,
    previous: Option<&PackDispatch>,
) {
    // Every packing dispatch uses these same four slots. The previous dispatch
    // is therefore the encoder's complete binding state, and the recording
    // retains all of its objects until replay ends. Start with None on each
    // new encoder; no state survives endEncoding.
    if previous.is_none_or(|held| !core::ptr::eq(&*held.pipeline, &*dispatch.pipeline)) {
        encoder.setComputePipelineState(&dispatch.pipeline);
    }
    // SAFETY: `objc2` marks these unsafe because Metal bounds-checks neither
    // the argument-table index nor the offset. The indices are the ones the
    // compiled MSL declares — `crcbl_mtl::indirect_count`'s embedded artifact
    // is the record of them, and its
    // `the_embedded_kernel_is_the_committed_artifact` is what keeps that record
    // true — and all three are far below the buffer table's capacity. The
    // offset is zero on all three by construction: every offset the seam passed
    // travels in the uniform block as a word index instead, and
    // `plan_indirect_count` bounded each of those against the buffer it indexes.
    // Every buffer is kept alive by the `Retained` this dispatch holds.
    unsafe {
        if previous.is_none_or(|held| !core::ptr::eq(&*held.count, &*dispatch.count)) {
            encoder.setBuffer_offset_atIndex(Some(&dispatch.count), 0, 1);
        }
        if previous.is_none_or(|held| !core::ptr::eq(&*held.source, &*dispatch.source)) {
            encoder.setBuffer_offset_atIndex(Some(&dispatch.source), 0, 2);
        }
        if previous.is_none_or(|held| !core::ptr::eq(&*held.packed, &*dispatch.packed)) {
            encoder.setBuffer_offset_atIndex(Some(&dispatch.packed), 0, 3);
        }
    }
    let length = to_ns(dispatch.params.len() as u64);
    let source = NonNull::from(&dispatch.params).cast::<core::ffi::c_void>();
    // SAFETY: `objc2` marks this unsafe because Metal bounds-checks neither the
    // pointer nor the argument-table index. `source` points at `length`
    // initialised bytes of an array this command owns and nothing mutates for
    // the duration of the call, and Metal copies them before returning. Index
    // `0` is the slot the compiled MSL puts the uniform block at, which
    // `crcbl_mtl::indirect_count`'s embedded artifact is the record of.
    if previous.is_none_or(|held| held.params != dispatch.params) {
        unsafe { encoder.setBytes_length_atIndex(source, length, 0) };
    }
    // `groups` is at least one: `plan_indirect_count` answers `None` for a draw
    // of nothing, so a recorded dispatch always has a structure to pack. Metal
    // raises on a zero threadgroup count, and a raise aborts the process.
    encoder.dispatchThreadgroups_threadsPerThreadgroup(
        objc2_metal::MTLSize {
            width: dispatch.groups,
            height: 1,
            depth: 1,
        },
        objc2_metal::MTLSize {
            width: to_ns(u64::from(crate::indirect_count::WORKGROUP_SIZE)),
            height: 1,
            depth: 1,
        },
    );
}

impl MetalCommandEncoder {
    /// Opens the render encoder a recorded pass has been waiting for, replays
    /// the pass into it, and ends it — after running the pass's prologue.
    ///
    /// The order is the one a straight-through encoder produced: the label and
    /// the scissor rectangle `begin_render_pass` would have set on the fresh
    /// encoder, then every command in the order the seam recorded it, then
    /// `endEncoding`.
    ///
    /// **What a straight-through encoder could not have produced is the
    /// prologue**, and that is the whole reason for deferring. Every
    /// [`PackDispatch`] runs on a compute encoder of its own, opened and ended
    /// before the render encoder exists, so the arguments the pass draws from
    /// are written before the pass is recorded onto the command buffer at all.
    /// The hazard between the two is Metal's own: every buffer this backend
    /// allocates is a tracked resource, and Metal orders a write on one encoder
    /// against a read on the next without being told to.
    ///
    /// This runs whether or not recording has failed, for the reason
    /// `end_render_pass` gives: the encoder must exist and be ended before
    /// `commit`, and a failed encoder's command buffer is thrown away
    /// regardless.
    pub(super) fn encode_render_pass(&mut self, recording: &RenderRecording) {
        // Cloned rather than borrowed — one retain — because `fail` below needs
        // `&mut self` and a borrow of `self.raw` held across it is a second one.
        let Some(raw) = self.raw.clone() else {
            return;
        };
        if !recording.prologue.is_empty() {
            let Some(encoder) = raw.computeCommandEncoder() else {
                self.fail(HalError::DeviceLost(
                    "MTLCommandBuffer::computeCommandEncoder returned nil for a count-limited \
                     draw's packing pass"
                        .to_string(),
                ));
                return;
            };
            encoder.setLabel(Some(&NSString::from_str(PACK_PASS)));
            let mut previous = None;
            for dispatch in &recording.prologue {
                encode_pack(&encoder, dispatch, previous);
                previous = Some(dispatch);
            }
            encoder.endEncoding();
        }
        let encoder = raw.renderCommandEncoderWithDescriptor(&recording.descriptor);
        let Some(encoder) = encoder else {
            self.fail(HalError::DeviceLost(
                "MTLCommandBuffer::renderCommandEncoderWithDescriptor: returned nil".to_string(),
            ));
            return;
        };
        encoder.setLabel(Some(&recording.label));
        // Opened empty with the encoder and dropped with it, which is what
        // `crate::bind_cache` requires of a mirror of Metal's argument tables:
        // they belong to the `MTLRenderCommandEncoder` and `endEncoding` takes
        // them with it. Local rather than `self.binds` for that reason — this
        // encoder's life begins and ends inside this call, where the compute
        // encoder's spans seam calls. The bind groups in force and the bound
        // pipeline's mask are the encoder's for the same reason; see
        // `RenderArguments`.
        let mut state = RenderReplay::new();
        state.scissor = recording.scissor;
        for command in &recording.commands {
            replay(&encoder, command, &mut state);
        }
        encoder.endEncoding();
    }

    /// Whether a render pass is recording.
    pub(super) const fn recording(&self) -> bool {
        matches!(self.open, Open::Render(_))
    }

    /// Appends a command to the open render pass.
    ///
    /// Every caller has already established that one is open — the seam's
    /// scope rules make "outside a render pass" a refusal with its own sentence
    /// rather than a silent drop, so the check belongs at the call site where
    /// that sentence is written. Nothing is recorded if there is no pass, which
    /// is what that refusal already reported.
    pub(super) fn record(&mut self, command: RenderCommand) {
        if let Open::Render(recording) = &mut self.open {
            recording.commands.push(command);
        }
    }

    /// Populates `descriptor`'s colour attachments and returns the first
    /// attachment's extent.
    fn populate_color_attachments(
        &self,
        desc: &RenderPassDesc<'_>,
        descriptor: &MTLRenderPassDescriptor,
    ) -> Result<Option<(NSUInteger, NSUInteger)>, HalError> {
        // The attachment extent every scissor is clamped against, taken from
        // the first attachment. Metal derives the render target size from the
        // attachments the same way.
        let mut target: Option<(NSUInteger, NSUInteger)> = None;
        for (index, attachment) in desc.color_attachments.iter().enumerate() {
            let view = match self.device.view_raw(attachment.view) {
                Ok((view, _)) => view,
                Err(error) => return Err(error),
            };
            target.get_or_insert((view.width(), view.height()));
            // `MTLRenderPassDescriptor`'s colour array has a fixed number of
            // slots and subscripting past them raises, so the index is bounded
            // first. This backend leaves `max_color_attachments` at the seam's
            // floor, which is below Metal's array length — a ceiling lower than
            // the truth is always safe, and `crcbl_mtl::adapter` says why every
            // unqueried limit stays at the floor.
            let ceiling = self.device.caps.limits.max_color_attachments as usize;
            if index >= ceiling {
                return Err(HalError::InvalidDescriptor(format!(
                    "{} colour attachments exceed this device's limit of {ceiling}",
                    desc.color_attachments.len()
                )));
            }
            // SAFETY: `objc2` marks the subscript unsafe because Metal does not
            // bounds-check the attachment index. It was just checked against
            // `ceiling`, which is at or below the array's own length.
            let slot = unsafe {
                descriptor
                    .colorAttachments()
                    .objectAtIndexedSubscript(index)
            };
            slot.setTexture(Some(&view));
            slot.setLoadAction(conv::load_action(attachment.load));
            slot.setClearColor(conv::clear_color(attachment.clear.color));
            match attachment.resolve {
                Some(handle) => {
                    let resolve = match self.device.view_raw(handle) {
                        Ok((resolve, _)) => resolve,
                        Err(error) => return Err(error),
                    };
                    slot.setResolveTexture(Some(&resolve));
                    slot.setStoreAction(conv::resolve_store_action(attachment.store));
                }
                None => slot.setStoreAction(conv::store_action(attachment.store)),
            }
        }
        Ok(target)
    }

    /// Populates `descriptor`'s depth/stencil attachment and returns its extent.
    fn populate_depth_stencil_attachment(
        &self,
        attachment: &DepthStencilAttachment,
        descriptor: &MTLRenderPassDescriptor,
    ) -> Result<(NSUInteger, NSUInteger), HalError> {
        let (view, format) = self.device.view_raw(attachment.view)?;
        let target = (view.width(), view.height());
        let depth = descriptor.depthAttachment();
        depth.setTexture(Some(&view));
        depth.setLoadAction(conv::load_action(attachment.depth_load));
        depth.setStoreAction(conv::depth_store_action(
            attachment.read_only,
            attachment.depth_store,
        ));
        // Reversed-Z: the seam's default is `depth::CLEAR`, which is 0.0,
        // and this backend widens it and passes it on. Clearing to 1.0 with
        // the engine's `Greater` depth test renders nothing at all.
        depth.setClearDepth(f64::from(attachment.clear.depth));
        // Keyed off the **format**, not the ops: a `D32Float` attachment has
        // no stencil plane to load or store however the caller filled
        // `stencil_load`/`stencil_store`, and giving Metal a stencil
        // attachment whose texture has no stencil raises.
        if format.has_stencil() {
            let stencil = descriptor.stencilAttachment();
            stencil.setTexture(Some(&view));
            stencil.setLoadAction(conv::load_action(attachment.stencil_load));
            stencil.setStoreAction(conv::depth_store_action(
                attachment.read_only,
                attachment.stencil_store,
            ));
            stencil.setClearStencil(attachment.clear.stencil);
        }
        // `DepthStencilAttachment::read_only` selects an image *layout* on
        // Vulkan and DX12 and has no Metal counterpart — Metal has no
        // layouts. What it does decide here is the store action:
        // `conv::depth_store_action` keeps the contents of an attachment
        // the pass only tested, however the caller filled `depth_store`,
        // because Metal's `DontCare` would discard an image nothing wrote.
        // Whether the pass writes depth is otherwise carried by the
        // pipeline's own depth-write flag.
        Ok(target)
    }

    pub(super) fn begin_render_pass_impl(&mut self, desc: &RenderPassDesc<'_>) {
        if !self.ok() {
            return;
        }
        if self.in_render_pass {
            self.fail(HalError::InvalidDescriptor(
                "begin_render_pass inside a render pass; passes do not nest".to_string(),
            ));
            return;
        }
        if desc.statistics_writes.is_some() {
            self.fail(HalError::Unsupported {
                backend: crcbl_hal::BackendKind::Metal,
                what: crcbl_hal::NO_PIPELINE_STATISTICS,
            });
            return;
        }
        let Ok(samples) = self.pass_timestamps("begin_render_pass", desc.timestamp_writes) else {
            return;
        };
        if desc.color_attachments.is_empty() && desc.depth_stencil_attachment.is_none() {
            // Metal raises on a descriptor with no attachment at all, and the
            // pass would render nowhere in any case.
            self.fail(HalError::InvalidDescriptor(
                "a render pass with no colour and no depth/stencil attachment".to_string(),
            ));
            return;
        }

        let descriptor = MTLRenderPassDescriptor::new();
        if let Some(samples) = &samples {
            samples.attach_render(&descriptor);
        }
        let mut target = match self.populate_color_attachments(desc, &descriptor) {
            Ok(target) => target,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        if let Some(attachment) = desc.depth_stencil_attachment {
            match self.populate_depth_stencil_attachment(&attachment, &descriptor) {
                Ok((width, height)) => {
                    target.get_or_insert((width, height));
                }
                Err(error) => {
                    self.fail(error);
                    return;
                }
            }
        }

        // The blit encoder a preceding upload left open, which Metal will not
        // let the render encoder coexist with — and which is also this
        // backend's barrier. Closed when the pass *begins* rather than when it
        // is encoded, so the command buffer's encoder order is the one a
        // straight-through backend produced.
        self.close_open();
        if self.raw.is_none() {
            return;
        }
        // Set only for a genuine sub-rectangle, and clamped to the attachment;
        // `crate::pass::plan_scissor` holds the rule and its tests.
        let scissor = target
            .and_then(|(width, height)| {
                crate::pass::plan_scissor(desc.render_area, width as u64, height as u64)
            })
            .map(|scissor| MTLScissorRect {
                x: to_ns(scissor.x),
                y: to_ns(scissor.y),
                width: to_ns(scissor.width),
                height: to_ns(scissor.height),
            });
        self.epoch += 1;
        self.open = Open::Render(RenderRecording {
            prologue: Vec::new(),
            descriptor,
            label: NSString::from_str(desc.label.unwrap_or(UNLABELLED_RENDER_PASS)),
            scissor,
            commands: Vec::new(),
        });
        self.in_render_pass = true;
        if let Some(label) = desc.label {
            self.begin_debug_label(label);
            self.render_pass_label = true;
        }
    }

    pub(super) fn end_render_pass_impl(&mut self) {
        if !self.in_render_pass {
            return;
        }
        if core::mem::take(&mut self.render_pass_label) {
            self.end_debug_label();
        }
        // Not gated on `ok`: an already-failed encoder still has to encode and
        // end its render encoder, because `commit` with one still encoding
        // raises — and the recorded list is what the straight-through form had
        // already put on the encoder by this point, so replaying it is what
        // keeps the two identical.
        self.close_open();
        self.in_render_pass = false;
    }

    pub(super) fn set_viewport_impl(&mut self, viewport: &Viewport) {
        if !self.recording() {
            return;
        }
        // No Y flip and no depth inversion. Metal's clip space already matches
        // the seam's convention — unlike Vulkan, whose inverted Y is why
        // `crcbl-vk` passes a negative height — and reversed-Z comes from the
        // projection matrix, so touching `znear`/`zfar` here would apply it
        // twice.
        self.record(RenderCommand::SetViewport(MTLViewport {
            originX: f64::from(viewport.x),
            originY: f64::from(viewport.y),
            width: f64::from(viewport.width),
            height: f64::from(viewport.height),
            znear: f64::from(viewport.depth_min),
            zfar: f64::from(viewport.depth_max),
        }));
    }

    pub(super) fn set_scissor_impl(&mut self, rect: &Rect2d) {
        if !self.recording() {
            return;
        }
        self.record(RenderCommand::SetScissor(MTLScissorRect {
            x: to_ns(rect.x.max(0) as u64),
            y: to_ns(rect.y.max(0) as u64),
            width: to_ns(u64::from(rect.width)),
            height: to_ns(u64::from(rect.height)),
        }));
    }

    pub(super) fn set_stencil_reference_impl(&mut self, reference: u32) {
        if !self.recording() {
            return;
        }
        self.record(RenderCommand::SetStencilReference(reference));
    }
}
