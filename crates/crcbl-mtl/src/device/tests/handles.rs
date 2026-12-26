//! Handle tagging: whose handle it is, checked with no device.

use super::*;

use crate::handle::POOL_INDEX_MASK;

// --- handle tagging, with no device in it -------------------------------
//
// Every other device test goes through a live `MTLDevice`, which
// cannot construct the case the tagging exists for: two owners whose pools
// issue *identical bits*. Live devices allocate at their own pace and drift
// apart immediately, so a foreign-handle check made through them passes on
// the pool index and proves nothing about the tag. Two fresh `Pool`s here do
// issue identical bits, and that is asserted before it is relied on.

/// A stand-in owner, so the rules `handle.rs`'s handle-tagging module docs
/// state are testable without a device or an instance — the two things that
/// implement [`Owner`] for real.
#[derive(Clone, Copy, Debug)]
struct TestOwner {
    id: u64,
    tag: u32,
}

impl TestOwner {
    /// An owner with `id`, tagged exactly as a device with that id would be.
    fn new(id: u64) -> Self {
        Self {
            id,
            tag: device_tag(id),
        }
    }
}

impl Owner for TestOwner {
    fn owner_id(&self) -> u64 {
        self.id
    }

    fn tag(&self) -> u32 {
        self.tag
    }
}

/// A stand-in table entry, so the lookup rules do not need a real
/// `MTLBuffer` to be checked.
#[derive(Debug)]
struct TestEntry {
    owner: u64,
}

owned!(TestEntry);

/// A tag is never zero, because zero is what a handle nobody issued carries.
///
/// The wrap is asserted rather than assumed: it is the residual hole
/// `handle.rs`'s handle-tagging module docs describe, and a `%` that produced
/// a zero tag would make the wrapping owner accept every hand-made handle.
#[test]
fn every_metal_owner_id_gets_a_non_zero_tag_and_ids_wrap_rather_than_collide_at_zero() {
    for id in [1u64, 2, 254, 255, 256, 1_000_000] {
        assert_ne!(
            device_tag(id),
            0,
            "owner {id} would accept an untagged handle"
        );
    }
    // Neighbouring ids must differ, or two devices opened back to back would
    // share a tag and fall through to the id check.
    assert_ne!(device_tag(1), device_tag(2));
}

/// A stamped handle round-trips: the tag comes back out and the pool index
/// and generation survive untouched.
///
/// The generation is the half that must not move — `Pool` keys its staleness
/// on it, so a stamp that disturbed it would make every handle stale on its
/// first use.
#[test]
fn stamping_a_metal_handle_preserves_the_pool_index_and_the_generation() {
    let owner = TestOwner::new(7);
    let mut pool: Pool<TestEntry> = Pool::new();
    let raw = pool.insert(TestEntry { owner: owner.id });

    let stamped: Handle<crcbl_hal::Buffer> = stamp(&owner, raw);
    assert_eq!(handle_tag(stamped), owner.tag, "the tag did not survive");
    assert_eq!(
        stamped.generation(),
        raw.generation(),
        "the generation moved, which would make the handle stale at once"
    );
    assert_eq!(
        stamped.index() & POOL_INDEX_MASK,
        raw.index(),
        "the pool index did not survive"
    );

    let back: Handle<TestEntry> =
        local_handle("entry", stamped, &owner).expect("this owner's own handle");
    assert_eq!(
        back, raw,
        "the round trip did not recover the pool's handle"
    );
    assert_eq!(
        lookup(&pool, "entry", stamped, &owner)
            .expect("the entry is live")
            .owner,
        owner.id
    );
}

/// **The three outcomes are three errors.** This is the property the tagging
/// exists for, and it is checked on handles whose *bits are identical* — two
/// fresh pools issue the same index and generation, so the tag is the only
/// thing that can tell them apart.
#[test]
fn a_foreign_metal_handle_is_foreign_a_stale_one_is_stale_and_an_untagged_one_is_neither() {
    let a = TestOwner::new(1);
    let b = TestOwner::new(2);
    let mut pool_a: Pool<TestEntry> = Pool::new();
    let mut pool_b: Pool<TestEntry> = Pool::new();
    let raw_a = pool_a.insert(TestEntry { owner: a.id });
    let raw_b = pool_b.insert(TestEntry { owner: b.id });
    assert_eq!(
        raw_a, raw_b,
        "two fresh pools must issue identical bits, or this test proves nothing"
    );

    let on_a: Handle<crcbl_hal::Buffer> = stamp(&a, raw_a);
    let on_b: Handle<crcbl_hal::Buffer> = stamp(&b, raw_b);
    assert_ne!(on_a, on_b, "the tag is the only difference and it vanished");

    let error = lookup(&pool_b, "entry", on_a, &b).expect_err("A's handle is not B's");
    assert!(
        matches!(error, HalError::ForeignObject { kind, .. } if kind == "entry"),
        "{error:?}"
    );
    // B's own still resolves, so the check is not simply refusing
    // everything.
    lookup(&pool_b, "entry", on_b, &b).expect("B's own handle");
    // The mutable path answers the same three ways, and it is the one the
    // swapchain slice reaches for.
    let error = lookup_mut(&mut pool_b, "entry", on_a, &b).expect_err("A's handle is not B's");
    assert!(
        matches!(error, HalError::ForeignObject { kind, .. } if kind == "entry"),
        "{error:?}"
    );
    lookup_mut(&mut pool_b, "entry", on_b, &b).expect("B's own handle");

    // A destroy with a foreign handle must not take the local object that
    // shares its bits.
    assert!(
        !take_owned(&mut pool_b, on_a, &b),
        "a foreign handle removed a local entry"
    );
    lookup(&pool_b, "entry", on_b, &b).expect("B's entry survived a foreign destroy");

    // Destroyed, then stale — a different error from foreign.
    assert!(
        remove_owned(&mut pool_b, on_b, &b).is_some(),
        "B's own handle names B's own entry"
    );
    let error = lookup(&pool_b, "entry", on_b, &b).expect_err("the entry was removed");
    assert!(matches!(error, HalError::InvalidHandle { .. }), "{error:?}");

    // A hand-made handle carries no tag at all, so no owner ever issued it.
    let untagged: Handle<crcbl_hal::Buffer> =
        Handle::from_bits(1 << 32).expect("generation 1 is non-zero");
    assert_eq!(handle_tag(untagged), 0);
    let error =
        local_handle::<TestEntry, _>("entry", untagged, &a).expect_err("nobody issued that");
    assert!(matches!(error, HalError::InvalidHandle { .. }), "{error:?}");
}

/// Queue handles are per owner and per kind, and carry the tag so a queue
/// from another device is detectable.
#[test]
fn metal_queue_handles_differ_by_device_and_by_kind() {
    let kinds = [QueueKind::Graphics, QueueKind::Compute, QueueKind::Transfer];
    let mut seen: Vec<QueueHandle> = Vec::new();
    for owner in [TestOwner::new(1), TestOwner::new(2)] {
        for kind in kinds {
            let handle = queue_handle(owner.tag, kind);
            assert_eq!(handle_tag(handle), owner.tag, "{kind:?}");
            assert!(
                !seen.contains(&handle),
                "{kind:?} on owner {} duplicates an earlier queue handle",
                owner.id
            );
            seen.push(handle);
        }
    }
    assert_eq!(seen.len(), kinds.len() * 2);
}
