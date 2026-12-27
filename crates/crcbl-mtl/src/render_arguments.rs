//! The ordered argument-table writes of a deferred render pass.
//!
//! Bind groups and inline bytes share the buffer table, and a later write can
//! overwrite an earlier one before a draw consumes it. This list holds the final
//! writes in last-write order and selects which physical slots each draw needs.
//! It holds no Objective-C type — only slot numbers, masks and borrowed payloads
//! — so off macOS it exists in the test build alone and `cargo test` on any host
//! checks it. A wrong surviving winner is silent: no Metal call fails and no
//! layer reports the wrong value, although strict validation can report an
//! overwritten write left unused.

#[cfg(doc)]
use crcbl_hal::CommandEncoder;

use crate::bind_cache::Stage;
use crate::binding_mask::{
    BindingMask,
    Table,
};

/// Selects the physical writes each logical argument contributes to one draw.
fn final_argument_writes(
    candidates: impl DoubleEndedIterator<Item = BindingMask>,
    selected: &mut Vec<BindingMask>,
) {
    selected.clear();
    let mut claimed = BindingMask::none();
    for candidate in candidates.rev() {
        selected.push(claimed.claim(candidate));
    }
    selected.reverse();
}

/// One argument-table value in force for the next draw.
///
/// Bind groups and inline bytes share Metal's buffer table, so they live in
/// one ordered list. Replacing an entry moves it to the end, preserving which
/// write wins even when the caller switches between incompatible layouts whose
/// table slots overlap.
// Group masks cover five independent native stages. Boxing them would add an
// allocation to every remembered group in this render replay hot path.
#[allow(clippy::large_enum_variant)]
pub(crate) enum RenderArgument<'a, G> {
    Group {
        slot: u32,
        bindings: &'a [G],
        /// Every physical slot permitted by the group's stage visibility.
        slots: BindingMask,
    },
    Bytes {
        stage: Stage,
        slot: u32,
        bytes: &'a [u8],
    },
}

impl<G> RenderArgument<'_, G> {
    /// Physical slots this logical value would write for `pipeline`.
    fn candidates(&self, pipeline: BindingMask) -> BindingMask {
        let mut candidates = BindingMask::none();
        match self {
            Self::Group { slots, .. } => return slots.intersection(pipeline),
            Self::Bytes { stage, slot, .. } => {
                candidates.insert(*stage, Table::Buffer, *slot);
            }
        }
        // Keep inactive-stage bytes in the logical state, but do not send them
        // through native setters until a pipeline reads that table. A shared
        // raster/mesh layout can declare both stages while only one is active.
        candidates.intersection(pipeline)
    }
}

/// The argument list a render pass's replay carries, in last-write order.
///
/// # Why the arguments are kept
///
/// `crcbl_hal::CommandEncoder` does not require a pipeline to be bound before
/// [`bind_group`](CommandEncoder::bind_group) — it takes a *pipeline layout*,
/// as `vkCmdBindDescriptorSets` does, and every other backend behind this seam
/// accepts the two calls in either order. So the mask that decides which of a
/// group's bindings reach the argument tables may not exist yet when the group
/// arrives, and it changes under the group whenever a pipeline with a different
/// one is bound.
///
/// The answer is to keep the final values in force and apply them at the draw
/// that consumes them, after that draw's pipeline has reached the native
/// encoder. A pass opens holding [`BindingMask::none`], so a group bound ahead
/// of its pipeline is simply remembered until a pipeline and draw arrive.
///
/// This is also what strict Metal validation requires. An argument write made
/// while the preceding pipeline is native is checked against that pipeline,
/// while an argument write eagerly re-applied for a new mask can be overwritten
/// by a later bind before any draw consumes it. Metal reports both as unused
/// bindings. Keeping one ordered final state removes both calls rather than
/// weakening validation.
pub(crate) struct RenderArguments<'a, G> {
    /// The groups and inline bytes in force, in last-write order.
    arguments: Vec<RenderArgument<'a, G>>,
    /// Scratch masks parallel to [`Self::arguments`], retained across draws so
    /// selecting physical winners allocates only when the list first grows.
    selected_arguments: Vec<BindingMask>,
    /// Whether [`Self::arguments`] changed, or a new mask may expose one of
    /// their entries. False after a draw materializes the list.
    arguments_dirty: bool,
    /// The bound pipeline's mask, or [`BindingMask::none`] before one is bound.
    mask: BindingMask,
}

impl<'a, G> RenderArguments<'a, G> {
    pub(crate) fn new() -> Self {
        Self {
            arguments: Vec::new(),
            selected_arguments: Vec::new(),
            arguments_dirty: false,
            mask: BindingMask::none(),
        }
    }

    /// Replaces one set's value and makes it the last effective write.
    pub(crate) fn remember_group(&mut self, slot: u32, bindings: &'a [G], slots: BindingMask) {
        self.arguments.retain(
            |argument| !matches!(argument, RenderArgument::Group { slot: held, .. } if *held == slot),
        );
        self.arguments.push(RenderArgument::Group {
            slot,
            bindings,
            slots,
        });
        self.arguments_dirty = true;
    }

    /// Replaces the pipeline's mask, marking the argument list for rebuild only
    /// when the mask actually changed.
    pub(crate) fn set_mask(&mut self, mask: BindingMask) {
        if self.mask != mask {
            self.arguments_dirty = true;
            self.mask = mask;
        }
    }

    /// Replaces one stage's inline block and makes it the last effective write.
    pub(crate) fn remember_bytes(&mut self, stage: Stage, slot: u32, bytes: &'a [u8]) {
        self.arguments.retain(|argument| {
            !matches!(
                argument,
                RenderArgument::Bytes {
                    stage: held_stage,
                    slot: held_slot,
                    ..
                } if *held_stage == stage && *held_slot == slot
            )
        });
        self.arguments
            .push(RenderArgument::Bytes { stage, slot, bytes });
        self.arguments_dirty = true;
    }

    /// Selects the last logical writer of every physical argument-table slot.
    pub(crate) fn select_arguments(&mut self) {
        final_argument_writes(
            self.arguments
                .iter()
                .map(|argument| argument.candidates(self.mask)),
            &mut self.selected_arguments,
        );
    }

    /// Whether the final values need selecting again for the next draw.
    #[cfg_attr(
        not(target_os = "macos"),
        expect(
            dead_code,
            reason = "the macOS replay and the next test commit call these"
        )
    )]
    pub(crate) fn is_dirty(&self) -> bool {
        self.arguments_dirty
    }

    /// The logical writes in last-write order.
    pub(crate) fn entries(&self) -> &[RenderArgument<'a, G>] {
        &self.arguments
    }

    /// The selected physical masks parallel to [`Self::entries`].
    pub(crate) fn selected(&self) -> &[BindingMask] {
        &self.selected_arguments
    }

    /// Records that the selected values have been applied to the encoder.
    #[cfg_attr(
        not(target_os = "macos"),
        expect(
            dead_code,
            reason = "the macOS replay and the next test commit call these"
        )
    )]
    pub(crate) fn mark_applied(&mut self) {
        self.arguments_dirty = false;
    }
}

#[cfg(test)]
mod render_replay_tests {
    use super::*;

    #[derive(Debug, PartialEq, Eq)]
    enum Key {
        Group(u32),
        Bytes(Stage, u32),
    }

    /// A state setter overwritten before a draw must disappear, and each
    /// surviving setter must retain its order relative to the others. The
    /// latter matters because bind groups and inline constants share Metal's
    /// buffer argument table when incompatible layouts reuse a slot.
    #[test]
    fn overwritten_arguments_leave_one_final_write_in_last_write_order() {
        let mut replay = RenderArguments::<()>::new();
        replay.remember_group(0, &[], BindingMask::none());
        replay.remember_bytes(Stage::Vertex, 7, &[1]);
        replay.remember_group(1, &[], BindingMask::none());
        replay.remember_group(0, &[], BindingMask::none());
        replay.remember_bytes(Stage::Fragment, 7, &[2]);
        replay.remember_bytes(Stage::Vertex, 7, &[3]);

        let keys = replay
            .entries()
            .iter()
            .map(|argument| match argument {
                RenderArgument::Group { slot, bindings, .. } => {
                    assert!(bindings.is_empty());
                    Key::Group(*slot)
                }
                RenderArgument::Bytes { stage, slot, .. } => Key::Bytes(*stage, *slot),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            keys,
            [
                Key::Group(1),
                Key::Group(0),
                Key::Bytes(Stage::Fragment, 7),
                Key::Bytes(Stage::Vertex, 7),
            ]
        );
        let RenderArgument::Bytes { bytes, .. } = replay.entries().last().unwrap() else {
            panic!("the final argument is the last vertex write");
        };
        assert_eq!(*bytes, [3]);
    }

    /// A logical group remains in force when a later layout places push
    /// constants over its physical slot, but only the final physical value may
    /// be written. Replaying the group before each changed constant would turn
    /// the last draw into A then B1 even though B0 already occupies the cache,
    /// and strict Metal validation rejects A as overwritten without use.
    #[test]
    fn each_draw_selects_only_the_final_physical_slot_writer() {
        let mut buffer_zero = BindingMask::none();
        buffer_zero.insert(Stage::Vertex, Table::Buffer, 0);
        let mut replay = RenderArguments::<()>::new();
        replay.set_mask(buffer_zero);
        replay.arguments.push(RenderArgument::Group {
            slot: 0,
            bindings: &[],
            slots: buffer_zero,
        });

        replay.select_arguments();
        assert_eq!(replay.selected(), [buffer_zero]);

        replay.remember_bytes(Stage::Vertex, 0, &[0]);
        replay.select_arguments();
        assert_eq!(
            replay.selected(),
            [BindingMask::none(), buffer_zero],
            "B0 is the only write to buffer 0 on its draw"
        );

        replay.remember_bytes(Stage::Vertex, 0, &[1]);
        replay.select_arguments();
        assert_eq!(
            replay.selected(),
            [BindingMask::none(), buffer_zero],
            "B1 remains the only write after B0 occupies the native cache"
        );
        let RenderArgument::Bytes { bytes, .. } = replay.entries().last().unwrap() else {
            panic!("the final argument is B1");
        };
        assert_eq!(*bytes, [1]);
    }
}
