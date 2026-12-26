//! Which error the device entry points answer with.

use super::*;

/// **Every Metal slice has now arrived, and this is what replaced the last
/// two refusals.**
///
/// This test was
/// `the_metal_slices_that_have_not_arrived_still_refuse_and_name_themselves`
/// and its list emptied one slice at a time: the binding and dispatch calls
/// left for `the_binding_slice_replaced_refusals_with_real_errors`, the mesh
/// draws for `the_mesh_slice_replaced_refusals_with_real_errors`, the
/// occlusion kind when `create_query_set` built it, and the count-limited
/// draws when `crcbl_mtl::indirect_count` answered them. The last two
/// members were the counter-sampled query kinds, and they went when
/// `create_query_set` learned `MTLCounterSampleBuffer`.
///
/// **A refusal here is now the device's, never the backend's**, and that is
/// the whole claim. `QueryKind::Timestamp` and `QueryKind::PipelineStatistics`
/// depend on what `MTLDevice::counterSets` carries, so the two arms are
/// asserted against what this device actually reports rather than one of
/// them being assumed — a device reporting the kind's feature must build the
/// object, and one without it must refuse naming that feature. CI's
/// `Apple Paravirtual device` reports `counterSets=0` and takes the second
/// arm; a Metal 3 Mac takes the first, and neither is a skip.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn the_query_slice_refuses_for_the_device_or_builds_the_object() {
    let (_instance, device) = open_device();
    let features = device.caps().features;

    for (what, kind, flag, refusal) in [
        (
            "timestamp",
            QueryKind::Timestamp,
            Features::TIMESTAMP_QUERY,
            "on a device without TIMESTAMP_QUERY",
        ),
        (
            "pipeline-statistics",
            QueryKind::PipelineStatistics,
            Features::PIPELINE_STATISTICS_QUERY,
            "on a device without PIPELINE_STATISTICS_QUERY",
        ),
    ] {
        let made = device.create_query_set(&QuerySetDesc {
            label: None,
            kind,
            count: 1,
        });
        if features.contains(flag) {
            let set = made.unwrap_or_else(|error| {
                panic!("{what}: this device reports {flag:?} and refused the set: {error:?}")
            });
            device.destroy_query_set(set);
        } else {
            let error = made.err().unwrap_or_else(|| {
                panic!("{what}: this device reports no {flag:?} and built the set anyway")
            });
            assert!(
                matches!(error, HalError::Unsupported { backend, .. } if backend == BackendKind::Metal),
                "{what}: {error:?}"
            );
            let text = error.to_string();
            assert!(
                text.ends_with(refusal),
                "{what}: {text} does not end with {refusal:?}"
            );
        }
    }
}

/// The calls that bind groups took off the refusal list now fail for the
/// reasons they *should* fail for — never with
/// [`HalError::Unsupported`].
///
/// The distinction is the whole point: "this backend cannot do that" and
/// "you passed a handle nobody issued" send a caller to different places,
/// and a call that kept the first message after gaining an implementation
/// would send them to the wrong one forever.
///
/// **The mesh draws refuse for real reasons now, not for want of a slice.**
///
/// They were in
/// `the_metal_slices_that_have_not_arrived_still_refuse_and_name_themselves`
/// until `crcbl_mtl::pipeline` gained `MTLMeshRenderPipelineDescriptor`, and
/// they are here rather than merely deleted from it — the same move the
/// binding and dispatch slices made, and for the same reason: a call that
/// stops refusing has to be asserted doing something, or the suite records
/// only that it stopped saying no.
///
/// Both errors below are `InvalidDescriptor` rather than `Unsupported`,
/// which is the whole difference. `Unsupported` says this backend cannot do
/// it; these say the caller asked wrongly, and a caller that asks correctly
/// gets a draw.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn the_mesh_slice_replaced_refusals_with_real_errors() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");

    // Outside a render pass. The seam places every draw inside one, so this
    // is the caller's mistake and not a missing capability.
    for (what, record) in [
        (
            "draw_mesh_tasks",
            (|encoder: &mut dyn CommandEncoder| encoder.draw_mesh_tasks(1, 1, 1))
                as fn(&mut dyn CommandEncoder),
        ),
        ("draw_mesh_tasks_indirect", |encoder| {
            encoder.draw_mesh_tasks_indirect(&crcbl_hal::DrawIndirect {
                args: Handle::from_bits(1 << 32).expect("generation 1"),
                offset: 0,
                draw_count: 1,
                stride: 12,
            });
        }),
    ] {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        record(encoder.as_mut());
        let Err(error) = encoder.finish() else {
            panic!("{what} outside a render pass recorded successfully");
        };
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what} must be the caller's error rather than an unsupported slice: {error:?}"
        );
        let text = error.to_string();
        assert!(
            text.contains(what) && text.contains("render pass"),
            "{what}: {text}"
        );
    }
}

/// **What turns it red.** Any of these four regressing to `Unsupported`, or
/// — for the first two — succeeding against a handle no device issued.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn the_binding_slice_replaced_refusals_with_real_errors() {
    let (_instance, device) = open_device();
    let unissued = Handle::from_bits(1 << 32).expect("generation 1");

    let error = device
        .create_bind_group(&BindGroupDesc {
            label: None,
            layout: unissued,
            entries: &[],
            variable_count: None,
        })
        .expect_err("no device issued that layout handle");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "bind group layout"),
        "{error:?}"
    );

    let error = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: None,
            bind_group_layouts: &[unissued],
            push_constants: None,
        })
        .expect_err("no device issued that layout handle");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "bind group layout"),
        "{error:?}"
    );

    // The empty layout still creates, so the refusal above is about the
    // handle rather than about naming any set at all.
    let empty = empty_layout(&device);
    device.destroy_pipeline_layout(empty);

    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    for (what, record) in [
        (
            "an index buffer nobody issued",
            (|encoder: &mut dyn CommandEncoder| {
                encoder.bind_index_buffer(
                    Handle::from_bits(1 << 32).expect("generation 1"),
                    0,
                    crcbl_hal::IndexFormat::Uint32,
                );
            }) as fn(&mut dyn CommandEncoder),
        ),
        // Not a capability answer any more: `setBytes:length:atIndex:`
        // writes the open encoder's argument table, so a write with no
        // encoder open is the caller's own error and must read as one.
        ("push constants outside any pass", |encoder| {
            encoder.push_constants(
                crcbl_hal::ShaderStages::ALL,
                0,
                &[0u8; 4],
                Handle::from_bits(1 << 32).expect("generation 1"),
            );
        }),
    ] {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        record(encoder.as_mut());
        let Err(error) = encoder.finish() else {
            panic!("{what} recorded successfully, so the encoder reported a lie");
        };
        assert!(
            !matches!(error, HalError::Unsupported { .. }),
            "{what} still refuses as unsupported: {error:?}"
        );
    }
}
