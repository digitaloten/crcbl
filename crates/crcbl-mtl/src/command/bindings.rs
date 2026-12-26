//! Graphics pipeline, index buffer, bind group and push-constant bindings.

use super::*;

/// Which pass a command with no bind point of its own belongs to.
///
/// See [`MetalCommandEncoder::pass_target`]. The render arm carries nothing
/// because a recording render pass has no Metal object yet; the compute arm
/// carries its encoder, which is what the call is made on.
enum Target {
    Render,
    Compute(Retained<ProtocolObject<dyn MTLComputeCommandEncoder>>),
}

/// Replaces the group at `slot`, or appends it, keeping the list in the order
/// the surviving binds were issued in.
///
/// Order matters because two sets of one pipeline layout occupy disjoint ranges
/// of the argument tables but two *layouts* need not: a group re-applied out of
/// order could overwrite a slot a later bind had claimed. Moving a re-bound
/// slot to the end keeps the list in exactly the order the still-effective
/// binds were made in.
fn remember<T>(groups: &mut Vec<(u32, T, BindingMask)>, slot: u32, bindings: T, mask: BindingMask) {
    groups.retain(|(bound, ..)| *bound != slot);
    groups.push((slot, bindings, mask));
}

impl MetalCommandEncoder {
    /// Which kind of pass is open, or the failure that says none is.
    ///
    /// The two commands the seam gives no bind point — `bind_group` and
    /// `push_constants` — read the open pass to decide where they go, and each
    /// has its own sentence for the case where there is none. A render pass
    /// carries no encoder here (see [`Open::Render`]), so this answers *which*
    /// and the caller records or encodes accordingly.
    fn pass_target(&mut self, refusal: &str) -> Option<Target> {
        match &self.open {
            Open::Render(_) => Some(Target::Render),
            Open::Compute(encoder) => Some(Target::Compute(encoder.clone())),
            _ => {
                self.fail(HalError::InvalidDescriptor(refusal.to_string()));
                None
            }
        }
    }
}

impl MetalCommandEncoder {
    /// Sets the pipeline state, **and the rasteriser state Metal keeps on the
    /// encoder rather than in the pipeline object**.
    ///
    /// Cull mode, winding, fill mode, depth clip, depth bias and the
    /// depth/stencil test are all encoder calls in Metal and all fields of
    /// [`GraphicsPipelineDesc`](crcbl_hal::GraphicsPipelineDesc) here, so
    /// binding replays every one of them from `crcbl_mtl::pipeline`'s
    /// `RasterState`. Leaving any of them out would make a pipeline draw with
    /// whatever the *previous* pipeline set, which is the class of bug that
    /// shows up as one pass rendering correctly and the next one inheriting its
    /// culling.
    ///
    /// **The stencil reference is the one encoder call a bind must not make.**
    /// It is pass state on the seam, set only by
    /// [`set_stencil_reference`](crcbl_hal::CommandEncoder::set_stencil_reference),
    /// and `GraphicsPipelineDesc` carries no field for it to replay.
    ///
    /// Outside a render pass this is a caller error rather than a no-op: there
    /// is no Metal object to hold the state, so silently dropping it would mean
    /// the following draw used none of it.
    pub(super) fn bind_graphics_pipeline_impl(&mut self, pipeline: GraphicsPipelineHandle) {
        if !self.ok() {
            return;
        }
        if !self.recording() {
            self.fail(HalError::InvalidDescriptor(
                "bind_graphics_pipeline outside a render pass: Metal keeps pipeline state on the \
                 render encoder, so there is nowhere to record it"
                    .to_string(),
            ));
            return;
        }
        let bound = match self.device.graphics_pipeline_raw(pipeline) {
            Ok(bound) => bound,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        // The topology is read at the *draw* rather than sent to Metal, so it
        // stays encoder state here; `replay` makes every call the rest of this
        // binding becomes. A mesh pipeline's two threadgroup sizes stay for the
        // same reason and are read by the same kind of call.
        self.bound_primitive = Some(bound.raster.primitive);
        self.bound_mesh = bound.mesh;
        self.record(RenderCommand::BindPipeline(bound));
    }

    /// Records which buffer a later indexed draw reads, because Metal takes it
    /// at the draw rather than as encoder state.
    ///
    /// `drawIndexedPrimitives:` takes the index buffer, its offset and its type
    /// as **arguments of the draw itself**, so there is no encoder call to make
    /// here and the backend carries the binding across to
    /// [`draw_indexed`](CommandEncoder::draw_indexed) itself. Two consequences,
    /// both argued in `crcbl_mtl::draw`: this is legal outside a render pass,
    /// and the binding survives a pass boundary the way Vulkan's does.
    pub(super) fn bind_index_buffer_impl(
        &mut self,
        buffer: BufferHandle,
        offset: u64,
        format: IndexFormat,
    ) {
        if !self.ok() {
            return;
        }
        let Some(raw) = self.buffer(buffer) else {
            return;
        };
        let capacity = match crate::draw::plan_index_binding(offset, format, raw.length() as u64) {
            Ok(capacity) => capacity,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        self.index = Some(crate::draw::IndexBinding {
            raw,
            offset,
            format,
            capacity,
        });
    }

    /// Sets one bind group's resources on the open encoder, whichever kind of
    /// pass it belongs to.
    ///
    /// The indices come from `crcbl_mtl::binding`'s flattening of
    /// `(set, binding)` onto Metal's three per-stage argument tables; the
    /// pipeline layout is what says where this slot's tables start, which is
    /// exactly why the seam passes one. **The open pass is what decides the
    /// bind point** — the seam has no compute-vs-graphics parameter here, and
    /// the scope is the only signal a backend gets.
    ///
    /// Outside a pass this is a caller error rather than a no-op, for the
    /// reason [`bind_graphics_pipeline`](CommandEncoder::bind_graphics_pipeline)
    /// gives: Metal keeps argument tables on the encoder, so there is nowhere
    /// to record the binding and the following draw or dispatch would use none
    /// of it.
    pub(super) fn bind_group_impl(
        &mut self,
        slot: u32,
        group: BindGroupHandle,
        dynamic_offsets: &[u32],
        layout: PipelineLayoutHandle,
    ) {
        if !self.ok() {
            return;
        }
        let target = match self.pass_target(
            "bind_group outside a render or compute pass: Metal keeps its argument tables on the \
             encoder, so there is nowhere to record it",
        ) {
            Some(target) => target,
            None => return,
        };
        let limits = self.device.caps.limits;
        match self
            .device
            .bind_group_raw(slot, group, dynamic_offsets, layout, &limits)
        {
            Ok(bindings) => match target {
                Target::Render => self.record(RenderCommand::BindGroup { slot, bindings }),
                Target::Compute(encoder) => {
                    let mask = self.compute_mask;
                    crate::binding::apply_compute(&bindings, &encoder, &mut self.binds, mask);
                    remember(&mut self.compute_groups, slot, bindings, mask);
                }
            },
            Err(error) => self.fail(error),
        }
    }

    /// Sends the push-constant block through `setBytes:length:atIndex:`, at the
    /// buffer index the pipeline layout placed it at.
    ///
    /// **The caller's `stages` are not consulted; the layout's are.** Metal's
    /// argument tables are per stage and each has its own selector — vertex,
    /// fragment, and the compute encoder's unqualified one — so which of them a
    /// write reaches has to be decided by something, and the range the layout
    /// declared is the only side that also decided the index. `crcbl-vk` passes
    /// the layout's mask rather than the caller's for a related reason:
    /// `vkCmdPushConstants` demands the declared one. A layout naming only
    /// [`ShaderStages::COMPUTE`] therefore writes nothing in a render pass,
    /// which is exactly what `crcbl_mtl::binding`'s `apply` does with a
    /// compute-only binding.
    ///
    /// **The whole block goes every time**, spliced into the shadow this encoder
    /// keeps: `setBytes:length:atIndex:` replaces the argument and has no
    /// destination offset, so sending only the caller's `data` would bind a
    /// block starting at the caller's `offset` and every member behind it would
    /// be read from the wrong bytes. `crcbl_mtl::argument` holds that arithmetic
    /// and its tests.
    ///
    /// **Outside a pass this is a caller error rather than a no-op**, for the
    /// reason [`bind_group`](CommandEncoder::bind_group) gives: Metal keeps its
    /// argument tables on the encoder, so there is nowhere to record the write
    /// and the following draw or dispatch would not see it.
    pub(super) fn push_constants_impl(
        &mut self,
        _stages: ShaderStages,
        offset: u32,
        data: &[u8],
        layout: PipelineLayoutHandle,
    ) {
        if !self.ok() {
            return;
        }
        let target = match self.pass_target(
            "push_constants outside a render or compute pass: Metal has no push constants and this \
             backend sends the block with setBytes:length:atIndex:, which writes the open \
             encoder's argument table",
        ) {
            Some(target) => target,
            None => return,
        };
        // The layout is resolved before the emptiness check, so an empty write
        // through a layout that declares no range is still the refusal the seam
        // asks for rather than a quiet no-op.
        let block = match self.device.push_constant_block(layout) {
            Ok(block) => block,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        // A shadow planned from another layout has another index and another
        // length, so it is replaced rather than spliced into.
        let mut shadow = match self.push_constants.take() {
            Some(shadow) if shadow.matches(layout) => shadow,
            _ => crate::argument::Shadow::new(layout, block),
        };
        if let Err(error) = shadow.splice(offset, data) {
            self.push_constants = Some(shadow);
            self.fail(error);
            return;
        }
        if data.is_empty() {
            // Nothing was asked for, and the layout was still checked above.
            self.push_constants = Some(shadow);
            return;
        }

        match target {
            Target::Render => {
                let vertex = block.stages.contains(ShaderStages::VERTEX);
                let fragment = block.stages.contains(ShaderStages::FRAGMENT);
                let object = block.stages.contains(ShaderStages::TASK);
                let mesh = block.stages.contains(ShaderStages::MESH);
                // A layout naming no render stage writes nothing here, and
                // recording a command that would make no call is not worth the
                // copy of the block that carrying it costs.
                if vertex || fragment || object || mesh {
                    // A **copy** of the shadow rather than a pointer into it,
                    // which is the one thing deferral changes about this call:
                    // a later `push_constants` splices the same shadow in
                    // place, and the two draws either side of it are meant to
                    // see different blocks.
                    let bytes = shadow.bytes().to_vec();
                    self.record(RenderCommand::PushConstants {
                        slot: block.index,
                        bytes,
                        vertex,
                        fragment,
                        object,
                        mesh,
                    });
                }
            }
            Target::Compute(encoder) => {
                let bytes = shadow.bytes();
                // The bytes decide, because `setBytes:` copies them; see
                // `crate::bind_cache`'s `bytes_changed` and the render arm's
                // note above. Asked only when the block would be sent at all,
                // so a layout that names no compute stage records nothing.
                if block.stages.contains(ShaderStages::COMPUTE)
                    && self.binds.bytes_changed(Stage::Compute, block.index, bytes)
                {
                    let length = to_ns(bytes.len() as u64);
                    let source = NonNull::from(bytes).cast::<core::ffi::c_void>();
                    // SAFETY: `objc2` marks this unsafe because Metal
                    // bounds-checks neither the pointer nor the argument-table
                    // index. `source` points at `length` initialised bytes of a
                    // slice this encoder owns and does not touch for the
                    // duration of the call, and Metal copies them before
                    // returning — that is what "inlined buffer contents" means.
                    // `length` is the shadow's own length, which
                    // `crate::argument::plan` bounded by
                    // `Limits::max_push_constant_size`, and the index is the
                    // buffer-table entry after the last binding, which the same
                    // call bounded by `BUFFER_TABLE_ENTRIES`. The encoder is
                    // kept alive by the `Retained` held across the call.
                    unsafe {
                        encoder.setBytes_length_atIndex(
                            source,
                            length,
                            to_ns(u64::from(block.index)),
                        );
                    }
                }
            }
        }
        self.push_constants = Some(shadow);
    }
}
