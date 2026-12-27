//! Set and layout planning: which argument table slot each binding takes.

use crcbl_hal::{
    BindGroupLayoutDesc,
    BindGroupLayoutEntry,
    BindGroupLayoutHandle,
    BindingFlags,
    BindingKind,
    HalError,
    Limits,
    ShaderStages,
};

#[cfg(doc)]
use crate::device::DeviceInner;
#[cfg(doc)]
use objc2_metal::MTLBuffer;

use crate::binding_mask::{
    TABLES,
    Table,
};

impl Table {
    /// The table a binding kind lands in.
    ///
    /// Metal has one texture table for sampled and storage images alike — the
    /// read/write distinction is the texture's own `MTLTextureUsage`, set at
    /// creation, not a second argument table — and a uniform and a storage
    /// buffer are both `MTLBuffer` bound to the same slots. Both collapses are
    /// Metal's, not this backend's.
    ///
    /// [`BindingKind::SampledImage`]'s `view_type` and `sample_type` are both
    /// dropped here and nothing else in this backend reads either: an
    /// `MTLTexture` carries its own `textureType` and `pixelFormat`, set by
    /// `conv::view_texture_type` and `conv::pixel_format` when the view was
    /// created, and binding one into an argument table takes neither a dimension
    /// nor a format. [`BindingKind::StorageImage`]'s `view_type` and `format`
    /// are dropped in the same place and for the same reason — a
    /// `RWTexture2D<float4>` is bound with `setComputeTexture:atIndex:`, which
    /// takes a texture and a slot and nothing else, and the texture already
    /// knows both. [`BindingKind::Sampler`]'s `comparison` goes the same way: an
    /// `MTLSamplerState` decides whether it compares through its descriptor's
    /// `compareFunction`, which is where `SamplerDesc::compare` lands. Only
    /// WebGPU wants any of the five in the layout.
    const fn of(kind: BindingKind) -> Self {
        match kind {
            BindingKind::UniformBuffer { .. } | BindingKind::StorageBuffer { .. } => Self::Buffer,
            BindingKind::SampledImage { .. } | BindingKind::StorageImage { .. } => Self::Texture,
            BindingKind::Sampler { .. } => Self::Sampler,
        }
    }

    /// What to call this table in an error message.
    const fn name(self) -> &'static str {
        match self {
            Self::Buffer => "buffer",
            Self::Texture => "texture",
            Self::Sampler => "sampler",
        }
    }
}

/// How many entries of each table something occupies, indexed by
/// [`Table::slot`].
pub(crate) type TableCounts = [u32; TABLES];

/// One binding of a set, placed in its table.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Slot {
    pub(crate) binding: u32,
    pub(crate) kind: BindingKind,
    pub(crate) table: Table,
    /// Index of this binding's first descriptor **within its own set**.
    pub(crate) first: u32,
    pub(crate) count: u32,
    pub(crate) visibility: ShaderStages,
    /// Whether this binding takes one of
    /// [`bind_group`](crcbl_hal::CommandEncoder::bind_group)'s dynamic offsets.
    pub(crate) dynamic: bool,
    /// Whether this binding is a **descriptor array**: [`count`](Self::count)
    /// device addresses inside one argument buffer, occupying a single entry of
    /// [`Table::Buffer`] rather than `count` of them.
    ///
    /// So [`first`](Self::first) is the index of the *table*, and an entry's
    /// [`array_index`](crcbl_hal::BindGroupEntry::array_index) is a position
    /// inside the buffer rather than an offset from it.
    pub(crate) bindless: bool,
}

/// A bind-group layout, placed: every binding's table and index within the set,
/// plus what the set occupies as a whole.
#[derive(Clone, Debug)]
pub(crate) struct SetPlan {
    /// Ascending by [`Slot::binding`], which is the order the flattening rule
    /// assigns indices in and the order dynamic offsets arrive in.
    pub(crate) slots: Vec<Slot>,
    pub(crate) totals: TableCounts,
}

impl SetPlan {
    /// The binding a [`Slot`] with this number describes, if the set has one.
    pub(super) fn slot(&self, binding: u32) -> Option<&Slot> {
        self.slots.iter().find(|slot| slot.binding == binding)
    }

    /// The set's descriptor-array bindings, in the order [`plan_set`] placed
    /// them. Empty for every layout with no [`BindingFlags::VARIABLE_COUNT`]
    /// entry, which is every layout this backend had before argument buffers.
    pub(super) fn bindless(&self) -> impl Iterator<Item = &Slot> + '_ {
        self.slots.iter().filter(|slot| slot.bindless)
    }

    /// The bindings that take a dynamic offset, ascending — which is the order
    /// [`bind_group`](crcbl_hal::CommandEncoder::bind_group) documents its
    /// `dynamic_offsets` in.
    pub(super) fn dynamic_bindings(&self) -> impl Iterator<Item = u32> + '_ {
        self.slots
            .iter()
            .filter(|slot| slot.dynamic)
            .map(|slot| slot.binding)
    }
}

/// Places one set's bindings in the argument tables, or says why it cannot be
/// placed at all.
///
/// Pure, and separated from every pool and every driver call for the reason
/// `crcbl_mtl::conv` is: these are the *decisions* — the flattening rule and
/// which layouts this backend can honour — and they deserve a unit test rather
/// than a GPU.
///
/// # Errors
///
/// * [`HalError::InvalidDescriptor`] for a layout the seam already forbids: a
///   binding with `count` 0, or a binding number declared twice.
/// * [`HalError::InvalidDescriptor`] for a dynamic binding with `count` other
///   than 1. The seam gives one offset per dynamic binding, so an array of them
///   has no offset per element to be given.
/// * [`HalError::InvalidDescriptor`] when the set needs more entries of one
///   table than Metal has.
/// * [`HalError::Unsupported`] for [`BindingFlags::UPDATE_AFTER_BIND`], which
///   `binding.rs`'s module docs give the residency reason for, and for a
///   descriptor array of anything but buffers — a Metal argument buffer of
///   textures or samplers is a table of
///   `MTLTexture::gpuResourceID`/`MTLSamplerState::gpuResourceID` values
///   rather than of [`MTLBuffer::gpuAddress`] ones, which is a different
///   width, a different residency call and a different artifact to be proved
///   against. Both are loud because `crcbl_hal::pipeline` requires it: "a
///   bindless array quietly downgraded to a fixed one reads garbage at index
///   4097".
/// * [`HalError::InvalidDescriptor`] for a descriptor array that also takes a
///   dynamic offset. The seam gives one offset per dynamic binding, and a table
///   is a whole array of buffers behind one binding.
///
/// `limits` is read for one thing: [`BindGroupLayoutEntry::resolved_count`]
/// turns the [`u32::MAX`] "as many as this device can" sentinel into
/// [`Limits::max_bindless_descriptors`], and a table is *allocated* at that
/// length — so a plan that kept the sentinel would ask for an argument buffer of
/// four billion addresses.
pub(crate) fn plan_set(
    desc: &BindGroupLayoutDesc<'_>,
    limits: &Limits,
) -> Result<SetPlan, HalError> {
    let mut ordered: Vec<&BindGroupLayoutEntry> = desc.entries.iter().collect();
    ordered.sort_by_key(|entry| entry.binding);

    let mut slots: Vec<Slot> = Vec::with_capacity(ordered.len());
    let mut totals: TableCounts = [0; TABLES];
    let mut previous: Option<u32> = None;
    for entry in ordered {
        if entry.count == 0 {
            return Err(HalError::InvalidDescriptor(format!(
                "binding {} has count 0; a binding must hold at least one descriptor",
                entry.binding
            )));
        }
        // The list is sorted, so a repeat is adjacent.
        if previous == Some(entry.binding) {
            return Err(HalError::InvalidDescriptor(format!(
                "binding {} is declared twice",
                entry.binding
            )));
        }
        previous = Some(entry.binding);

        if entry.flags.contains(BindingFlags::UPDATE_AFTER_BIND) {
            return Err(crate::MetalInstance::not_yet(
                "BindingFlags::UPDATE_AFTER_BIND: this backend copies a flat binding's values \
                 onto the encoder and declares a table's residency there, so a write after the \
                 bind reaches only a table's shared address buffer: flat values do not reach a \
                 pending command buffer and a table's new descriptors are not resident",
            ));
        }
        // `PARTIALLY_BOUND` needs no arm of its own, and that is a statement
        // rather than an omission: it says the group may leave descriptors
        // unwritten as long as the shader does not read them, and this backend
        // already accepts a partially filled group (see binding.rs's module
        // docs) and zeroes the entries of a table nothing filled.
        let bindless = entry.flags.contains(BindingFlags::VARIABLE_COUNT);
        let table = Table::of(entry.kind);
        if bindless && table != Table::Buffer {
            return Err(crate::MetalInstance::not_yet(
                "a VARIABLE_COUNT array of textures or samplers: this backend's argument buffer \
                 is a table of MTLBuffer::gpuAddress values, and an image or a sampler is reached \
                 through an MTLResourceID instead (the Metal bindless-texture slice)",
            ));
        }
        let dynamic = matches!(
            entry.kind,
            BindingKind::UniformBuffer { dynamic: true }
                | BindingKind::StorageBuffer { dynamic: true, .. }
        );
        if dynamic && (bindless || entry.count != 1) {
            return Err(HalError::InvalidDescriptor(format!(
                "binding {} is a dynamic-offset buffer with count {}{}; bind_group carries one \
                 offset per dynamic binding, so an array of them has no offset per element",
                entry.binding,
                entry.count,
                if bindless { " and VARIABLE_COUNT" } else { "" }
            )));
        }

        // The whole of the argument-buffer road, in one number: a descriptor
        // array is *one* buffer argument holding `count` addresses, where a
        // flat array is `count` argument-table entries. `BUFFER_TABLE_ENTRIES`
        // is what makes that difference decisive — a table of hundreds of
        // descriptors is not expressible any other way here.
        let count = entry.resolved_count(limits);
        let occupies = if bindless { 1 } else { count };
        let used = &mut totals[table.slot()];
        let Some(next) = used.checked_add(occupies) else {
            return Err(table_overflow(table, entry.binding, occupies, *used));
        };
        if next > table.capacity() {
            return Err(table_overflow(table, entry.binding, occupies, *used));
        }
        slots.push(Slot {
            binding: entry.binding,
            kind: entry.kind,
            table,
            first: *used,
            count,
            visibility: entry.visibility,
            dynamic,
            bindless,
        });
        *used = next;
    }
    Ok(SetPlan { slots, totals })
}

/// The refusal for a layout that asks for more of one table than Metal has.
fn table_overflow(table: Table, binding: u32, count: u32, used: u32) -> HalError {
    HalError::InvalidDescriptor(format!(
        "binding {binding} asks for {count} more entries of Metal's {} argument table, which has \
         {} and already holds {used}",
        table.name(),
        table.capacity()
    ))
}

/// Where one set's tables start inside a pipeline layout's flattened space.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SetPlacement {
    /// The layout this set was placed from. A bind group built against a
    /// *different* layout has its own within-set indices and cannot be added to
    /// this base; see [`DeviceInner::bind_group_raw`].
    pub(crate) layout: BindGroupLayoutHandle,
    /// The first index of each table this set's bindings are offset by.
    pub(crate) base: TableCounts,
}

/// Places every set of a pipeline layout, one after another.
///
/// This is the "earlier sets first" half of the flattening rule; [`plan_set`]
/// is the "lower binding numbers first" half.
///
/// Returns the placements **and** what the sets occupy in total, because the
/// running counts are what a push-constant block's index is: it lands one past
/// the last binding, so [`crate::argument::plan`] needs the buffer total this
/// walk ends on. Handing it back rather than letting the caller re-sum the
/// per-set totals keeps one arithmetic instead of two that can disagree.
///
/// # Errors
///
/// [`HalError::InvalidDescriptor`] when the sets together need more entries of
/// one table than Metal has — the same ceiling [`plan_set`] applies to one set,
/// applied to their sum, because the tables are per *stage* and every set
/// competes for them.
pub(crate) fn plan_layout(
    sets: &[(BindGroupLayoutHandle, TableCounts)],
) -> Result<(Vec<SetPlacement>, TableCounts), HalError> {
    let mut base: TableCounts = [0; TABLES];
    let mut out = Vec::with_capacity(sets.len());
    for (index, (layout, totals)) in sets.iter().enumerate() {
        out.push(SetPlacement {
            layout: *layout,
            base,
        });
        for table in Table::ALL {
            let slot = table.slot();
            let Some(next) = base[slot].checked_add(totals[slot]) else {
                return Err(layout_overflow(table, index, base[slot]));
            };
            if next > table.capacity() {
                return Err(layout_overflow(table, index, base[slot]));
            }
            base[slot] = next;
        }
    }
    Ok((out, base))
}

/// The refusal for a pipeline layout whose sets together overrun a table.
fn layout_overflow(table: Table, set: usize, used: u32) -> HalError {
    HalError::InvalidDescriptor(format!(
        "bind group layout {set} does not fit Metal's {} argument table, which has {} entries and \
         already holds {used} from the sets before it",
        table.name(),
        table.capacity()
    ))
}
