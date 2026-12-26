//! What an opened device reports about itself.

use super::*;

#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_count_capable_device_prefers_unpacked_bucket_draws() {
    let (_validated, device) = open_device();
    assert!(
        device
            .caps()
            .features
            .contains(Features::DRAW_INDIRECT_COUNT)
    );
    // Stated as the backend's rule rather than gated on one ceiling: the
    // preference is the per-batch tail whether the device's strongest path
    // is a count draw or the mesh one that now sits above it. Gating on
    // `geometry_path() == IndirectCount` made this vacuous on exactly the
    // Metal 3 hardware the mesh change concerns. `geometry_path()` is the
    // ceiling and is deliberately not asserted here; see
    // `docs/metal-geometry-preference.md`.
    assert_eq!(
        device.preferred_geometry_path(),
        crcbl_hal::GeometryPath::IndirectPerBatch,
        "per-bucket zero-instance arguments need no packing pass, and the mesh tail measured no faster"
    );
}

/// The device opens, says which backend it is, and has exactly the queue
/// Metal has.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_device_reports_metal_and_one_graphics_queue() {
    let (_instance, device) = open_device();
    assert_eq!(device.backend(), BackendKind::Metal);
    assert!(
        device.queue(QueueKind::Graphics).is_some(),
        "every MTLDevice has a command queue"
    );
    assert!(
        device.queue(QueueKind::Compute).is_none(),
        "Metal has no queue families, so there is no separate compute queue"
    );
    assert!(device.queue(QueueKind::Transfer).is_none());
    // A queue handle is per device, not per process.
    let (_second_instance, other) = open_device();
    assert_ne!(
        device.queue(QueueKind::Graphics),
        other.queue(QueueKind::Graphics),
        "two devices must not issue the same queue handle"
    );
}

/// A device asked for every feature reports its adapter's caps whole:
/// Metal enables nothing, so there is nothing for opening it to lose.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn metal_device_caps_match_the_adapter_they_came_from() {
    let instance = open_instance();
    let adapters = instance.adapters();
    assert!(!adapters.is_empty(), "nothing to check");
    let device = instance
        .open_device(&device_desc(adapters[0].id))
        .expect("a Metal device opens with no required features");
    let offered = instance
        .adapter_caps(adapters[0].id)
        .expect("a listed adapter describes itself");
    assert_eq!(device.caps().features, offered.features);
    assert_eq!(device.caps().limits, offered.limits);
}

/// A device is granted only what it asked for, though Metal enables
/// nothing: asked for timestamps or compute alone it reports that alone,
/// with the limits of a device that has nothing else, and asked for nothing
/// it reports nothing.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_metal_device_reports_only_what_it_asked_for() {
    let instance = open_instance();
    let adapter = instance.adapters()[0].id;
    let offered = instance
        .adapter_caps(adapter)
        .expect("a listed adapter describes itself");
    for asked in [
        Features::TIMESTAMP_QUERY,
        Features::COMPUTE,
        Features::empty(),
    ] {
        let device = instance
            .open_device(&DeviceDesc {
                optional_features: asked,
                ..device_desc(adapter)
            })
            .expect("a Metal device opens with no required features");
        // Intersected, because a paravirtual device has no timestamps.
        let granted = asked & offered.features;
        let caps = device.caps();
        assert_eq!(caps.features, granted);
        assert_eq!(
            caps.limits,
            crate::adapter::limits_of(&device.inner.raw, granted)
        );
        assert_ne!(
            caps.limits.max_push_constant_size, offered.limits.max_push_constant_size,
            "push constants were not asked for, so their limit is the floor's"
        );
        assert_eq!(
            caps.limits.max_storage_buffer_range, offered.limits.max_storage_buffer_range,
            "a limit no feature gates is still the adapter's"
        );
    }
}
