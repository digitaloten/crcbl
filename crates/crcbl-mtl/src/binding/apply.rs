//! Writing a resolved bind group to a Metal encoder.

use crcbl_hal::ShaderStages;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{
    MTLComputeCommandEncoder,
    MTLRenderCommandEncoder,
    MTLRenderStages,
    MTLResourceUsage,
};

#[cfg(doc)]
use super::plan::plan_layout;

use crate::bind_cache::{
    BindCache,
    ResourceId,
    Stage,
};
use crate::binding_mask::BindingMask;
use crate::device::to_ns;

use super::{
    BoundBinding,
    BoundResource,
};

/// The identity [`crate::bind_cache`] keys an argument-table slot on.
///
/// The object's own address, which is what makes two `Retained` handles to one
/// Metal object compare equal — the same thing `crcbl_mtl::device`'s
/// `a_pipeline_without_depth_state_binds_the_devices_default_rather_than_nil`
/// asks `std::ptr::eq` for. Why an address cannot be recycled under the cache is
/// on [`ResourceId`].
fn identity<P: ?Sized>(object: &Retained<ProtocolObject<P>>) -> ResourceId {
    ResourceId::new(Retained::as_ptr(object).addr())
}

/// Sets every binding of a resolved group on the open **compute** encoder,
/// skipping the slots that already hold what the bind would put there.
///
/// Metal gives the compute stage one set of three argument tables rather than
/// the render encoder's two sets, so this is `setBuffer:offset:atIndex:` and
/// its two siblings with no per-stage fan-out — and the *index* is the one
/// [`plan_layout`] already computed, because the flattening rule counts
/// declarations per table and knows nothing about which stage reads them. A
/// binding not visible to [`ShaderStages::COMPUTE`] sets nothing, mirroring
/// what [`apply`] does with a compute-only one.
///
/// `binds` is the caller's mirror of this encoder's tables; [`crate::bind_cache`]
/// argues what it is for and why it belongs to the encoder rather than to the
/// command buffer. `useResource:usage:` is **not** cached: it declares
/// residency rather than filling a table slot, and the debug layer has no
/// "redundant" finding for it.
///
/// `mask` is the bound pipeline's, as [`apply`] takes it and on the same terms:
/// a slot the compiled kernel does not read is not set, and the cache is not
/// told it was. `useResource:usage:` is outside the mask for the reason it is
/// outside the cache — residency is not an argument-table entry, and a
/// descriptor array's contents have to be resident whether or not this
/// pipeline reads the table pointing at them.
pub(crate) fn apply_compute(
    bindings: &[BoundBinding],
    encoder: &ProtocolObject<dyn MTLComputeCommandEncoder>,
    binds: &mut BindCache,
    mask: BindingMask,
) {
    for binding in bindings {
        if !binding.visibility.contains(ShaderStages::COMPUTE) {
            continue;
        }
        let slot = binding.index;
        let table = binding.resource.table();
        let index = to_ns(u64::from(slot));
        match &binding.resource {
            BoundResource::Buffer { raw, offset, .. } => {
                if mask.issue(Stage::Compute, table, slot, || {
                    binds.buffer_changed(Stage::Compute, slot, identity(raw), *offset)
                }) {
                    // SAFETY: as `apply` — the index was bounded by
                    // `Table::capacity` when the pipeline layout was planned,
                    // the offset was checked against the buffer's own length
                    // when the group was created and again against the dynamic
                    // offset in `bind_group_raw`, and every resource is kept
                    // alive by the `Retained` the group holds.
                    unsafe {
                        encoder.setBuffer_offset_atIndex(Some(raw), to_ns(*offset), index);
                    }
                }
            }
            BoundResource::Texture(raw) => {
                if mask.issue(Stage::Compute, table, slot, || {
                    binds.texture_changed(Stage::Compute, slot, identity(raw))
                }) {
                    // SAFETY: as above, minus the offset.
                    unsafe {
                        encoder.setTexture_atIndex(Some(raw), index);
                    }
                }
            }
            BoundResource::Sampler(raw) => {
                if mask.issue(Stage::Compute, table, slot, || {
                    binds.sampler_changed(Stage::Compute, slot, identity(raw))
                }) {
                    // SAFETY: as above, against the sampler table's capacity.
                    unsafe {
                        encoder.setSamplerState_atIndex(Some(raw), index);
                    }
                }
            }
            BoundResource::Bindless {
                raw,
                resident,
                writable,
            } => {
                // Before the buffer that points at them, and before the
                // dispatch either way: Metal cannot follow the raw addresses
                // inside the table, so nothing here is resident or hazard-
                // tracked until it is named. See binding.rs's module docs.
                for resource in resident {
                    encoder.useResource_usage(
                        ProtocolObject::from_ref(&**resource),
                        table_usage(*writable),
                    );
                }
                if mask.issue(Stage::Compute, table, slot, || {
                    binds.buffer_changed(Stage::Compute, slot, identity(raw), 0)
                }) {
                    // SAFETY: as the buffer arm above — the index was bounded
                    // by `Table::capacity` when the pipeline layout was
                    // planned, the table is bound whole so there is no offset
                    // to check, and it is kept alive by the `Retained` this
                    // binding holds.
                    unsafe {
                        encoder.setBuffer_offset_atIndex(Some(raw), 0, index);
                    }
                }
            }
        }
    }
}

/// What a descriptor array's contents are declared as on the encoder.
///
/// Minimal by class rather than uniformly read-write: Apple's own note on
/// `useResource:usage:` is that "declaring a minimal usage (i.e. read-only) may
/// prevent color attachments from becoming decompressed on some devices", so a
/// read-only array asking for write access costs a render pass and buys
/// nothing.
const fn table_usage(writable: bool) -> MTLResourceUsage {
    if writable {
        MTLResourceUsage::Read.union(MTLResourceUsage::Write)
    } else {
        MTLResourceUsage::Read
    }
}

/// The Metal render stages a binding's [`ShaderStages`] name.
///
/// `useResource:usage:stages:` takes them because a render encoder declares
/// residency per stage, where the compute encoder's twin has one stage to
/// declare for. Task visibility maps to Metal's object stage; mesh visibility
/// maps to its mesh stage. Layout validation still gates both on device caps.
const fn render_stages(visibility: ShaderStages) -> MTLRenderStages {
    let mut stages = MTLRenderStages::empty();
    if visibility.contains(ShaderStages::VERTEX) {
        stages = stages.union(MTLRenderStages::Vertex);
    }
    if visibility.contains(ShaderStages::FRAGMENT) {
        stages = stages.union(MTLRenderStages::Fragment);
    }
    if visibility.contains(ShaderStages::TASK) {
        stages = stages.union(MTLRenderStages::Object);
    }
    if visibility.contains(ShaderStages::MESH) {
        stages = stages.union(MTLRenderStages::Mesh);
    }
    stages
}

/// Sets every binding of a resolved group on the open render encoder, skipping
/// the slots that already hold what the bind would put there.
///
/// A binding visible only to [`ShaderStages::COMPUTE`] sets nothing here, and
/// that is correct rather than a gap: a render pass has no compute stage, and
/// the same declaration is what a compute pass would read.
///
/// `binds` is the caller's mirror of this encoder's tables, on
/// [`apply_compute`]'s terms exactly — with the one difference the render
/// encoder makes: **the two raster stages are two tables**, so a binding
/// visible to both is asked about twice and can be skipped on one stage while
/// still being set on the other.
///
/// # `mask` is what the pipeline reads, where `visibility` is what the layout
/// permits
///
/// The two are not the same set and [`crate::binding_mask`] says why: Slang's
/// Metal emission materialises every module global into every entry point, so
/// `msl/mesh.metal`'s `fragmentMain` declares five buffers its body never
/// dereferences, and `crcbl_render::forward`'s layout has to name both raster
/// stages on rows only one of them reads. A bind is made when the layout
/// permits it **and** the compiled pipeline reads it.
///
/// **A skipped bind is not recorded in the cache**, and
/// [`BindingMask::issue`](crate::binding_mask::BindingMask::issue) is what
/// makes that structural rather than a spelling convention at every bind site:
/// the slot still holds whatever the last bind put there, so a later pipeline
/// that *does* read it must still be given it. `crate::binding_mask`'s
/// `a_slot_masked_out_for_one_pipeline_is_bound_for_the_next` is the check.
pub(crate) fn apply(
    bindings: &[BoundBinding],
    encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    binds: &mut BindCache,
    mask: BindingMask,
) {
    for binding in bindings {
        let slot = binding.index;
        let index = to_ns(u64::from(slot));
        let table = binding.resource.table();
        let vertex = binding.visibility.contains(ShaderStages::VERTEX);
        let fragment = binding.visibility.contains(ShaderStages::FRAGMENT);
        let object = binding.visibility.contains(ShaderStages::TASK);
        let mesh = binding.visibility.contains(ShaderStages::MESH);
        match &binding.resource {
            BoundResource::Buffer { raw, offset, .. } => {
                let id = identity(raw);
                let ns_offset = to_ns(*offset);
                // SAFETY: `objc2` marks these unsafe because Metal
                // bounds-checks neither the argument-table index nor the
                // offset. The index was bounded by `Table::capacity` when the
                // pipeline layout was planned, the offset was checked against
                // this buffer's own length when the group was created and again
                // against the dynamic offset in `bind_group_raw`, and the
                // buffer is kept alive by the `Retained` the group holds.
                if vertex
                    && mask.issue(Stage::Vertex, table, slot, || {
                        binds.buffer_changed(Stage::Vertex, slot, id, *offset)
                    })
                {
                    unsafe { encoder.setVertexBuffer_offset_atIndex(Some(raw), ns_offset, index) };
                }
                if object
                    && mask.issue(Stage::Object, table, slot, || {
                        binds.buffer_changed(Stage::Object, slot, id, *offset)
                    })
                {
                    unsafe { encoder.setObjectBuffer_offset_atIndex(Some(raw), ns_offset, index) };
                }
                if mesh
                    && mask.issue(Stage::Mesh, table, slot, || {
                        binds.buffer_changed(Stage::Mesh, slot, id, *offset)
                    })
                {
                    unsafe { encoder.setMeshBuffer_offset_atIndex(Some(raw), ns_offset, index) };
                }
                if fragment
                    && mask.issue(Stage::Fragment, table, slot, || {
                        binds.buffer_changed(Stage::Fragment, slot, id, *offset)
                    })
                {
                    unsafe {
                        encoder.setFragmentBuffer_offset_atIndex(Some(raw), ns_offset, index);
                    }
                }
            }
            BoundResource::Texture(raw) => {
                let id = identity(raw);
                // SAFETY: as above, minus the offset — the index was bounded by
                // the texture table's capacity at layout planning and the
                // texture is kept alive by the group.
                if vertex
                    && mask.issue(Stage::Vertex, table, slot, || {
                        binds.texture_changed(Stage::Vertex, slot, id)
                    })
                {
                    unsafe { encoder.setVertexTexture_atIndex(Some(raw), index) };
                }
                if object
                    && mask.issue(Stage::Object, table, slot, || {
                        binds.texture_changed(Stage::Object, slot, id)
                    })
                {
                    unsafe { encoder.setObjectTexture_atIndex(Some(raw), index) };
                }
                if mesh
                    && mask.issue(Stage::Mesh, table, slot, || {
                        binds.texture_changed(Stage::Mesh, slot, id)
                    })
                {
                    unsafe { encoder.setMeshTexture_atIndex(Some(raw), index) };
                }
                if fragment
                    && mask.issue(Stage::Fragment, table, slot, || {
                        binds.texture_changed(Stage::Fragment, slot, id)
                    })
                {
                    unsafe { encoder.setFragmentTexture_atIndex(Some(raw), index) };
                }
            }
            BoundResource::Sampler(raw) => {
                let id = identity(raw);
                // SAFETY: as above, against the sampler table's capacity.
                if vertex
                    && mask.issue(Stage::Vertex, table, slot, || {
                        binds.sampler_changed(Stage::Vertex, slot, id)
                    })
                {
                    unsafe { encoder.setVertexSamplerState_atIndex(Some(raw), index) };
                }
                if object
                    && mask.issue(Stage::Object, table, slot, || {
                        binds.sampler_changed(Stage::Object, slot, id)
                    })
                {
                    unsafe { encoder.setObjectSamplerState_atIndex(Some(raw), index) };
                }
                if mesh
                    && mask.issue(Stage::Mesh, table, slot, || {
                        binds.sampler_changed(Stage::Mesh, slot, id)
                    })
                {
                    unsafe { encoder.setMeshSamplerState_atIndex(Some(raw), index) };
                }
                if fragment
                    && mask.issue(Stage::Fragment, table, slot, || {
                        binds.sampler_changed(Stage::Fragment, slot, id)
                    })
                {
                    unsafe { encoder.setFragmentSamplerState_atIndex(Some(raw), index) };
                }
            }
            BoundResource::Bindless {
                raw,
                resident,
                writable,
            } => {
                // As `apply_compute`, with the stage mask a render encoder
                // takes. A binding visible to neither raster stage declares
                // nothing and binds nothing, exactly as the three arms above
                // leave a compute-only binding alone.
                let stages = render_stages(binding.visibility);
                if !stages.is_empty() {
                    for resource in resident {
                        encoder.useResource_usage_stages(
                            ProtocolObject::from_ref(&**resource),
                            table_usage(*writable),
                            stages,
                        );
                    }
                }
                let id = identity(raw);
                // SAFETY: as the buffer arm above, and with no offset — the
                // table is bound whole.
                if vertex
                    && mask.issue(Stage::Vertex, table, slot, || {
                        binds.buffer_changed(Stage::Vertex, slot, id, 0)
                    })
                {
                    unsafe { encoder.setVertexBuffer_offset_atIndex(Some(raw), 0, index) };
                }
                if object
                    && mask.issue(Stage::Object, table, slot, || {
                        binds.buffer_changed(Stage::Object, slot, id, 0)
                    })
                {
                    unsafe { encoder.setObjectBuffer_offset_atIndex(Some(raw), 0, index) };
                }
                if mesh
                    && mask.issue(Stage::Mesh, table, slot, || {
                        binds.buffer_changed(Stage::Mesh, slot, id, 0)
                    })
                {
                    unsafe { encoder.setMeshBuffer_offset_atIndex(Some(raw), 0, index) };
                }
                if fragment
                    && mask.issue(Stage::Fragment, table, slot, || {
                        binds.buffer_changed(Stage::Fragment, slot, id, 0)
                    })
                {
                    unsafe { encoder.setFragmentBuffer_offset_atIndex(Some(raw), 0, index) };
                }
            }
        }
    }
}
