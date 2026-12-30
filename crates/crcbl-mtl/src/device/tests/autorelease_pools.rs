//! Repeated timestamp query-set creation and destruction does not exhaust memory.

use super::*;
use crcbl_hal::{
    PassTimestampWrites,
    QueryKind,
};

/// More than the 33 sets one M3 Pro's undrained-autorelease probe reached
/// before `OutOfDeviceMemory`, short enough to run in the hardware suite.
const ROUNDS: u32 = 40;

/// **Repeated timestamp query sets created, written and destroyed in one
/// process stay within memory without any caller-side autorelease pool.**
///
/// **What turns it red.** On one M3 Pro with no pool draining the objects
/// recording and submission autorelease, the 33rd set fails creation with
/// `OutOfDeviceMemory`; forty rounds with each call draining its own pool all
/// succeed. It guards the pools where an encoder closes: removing the pools
/// around submit and acquire still passes, while also removing close_open and
/// end_render_pass fails. A device without timestamp counters skips with a
/// reason because the set cannot be created there.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn timestamp_query_sets_are_created_and_freed_through_submitted_passes() {
    let (_validated, device) = open_device();
    let raw = &device.inner.raw;
    if !raw.supportsCounterSampling(crate::adapter::TIMESTAMP_SAMPLING_POINT)
        || crate::adapter::counter_set(raw, QueryKind::Timestamp).is_none()
    {
        eprintln!("query set limit regression: this device cannot sample timestamp counters");
        return;
    }
    let (image, view) = color_target(&device);
    let queue = device.queue(QueueKind::Graphics).expect("a queue");
    for round in 1..=ROUNDS {
        let set = device
            .create_query_set(&QuerySetDesc {
                label: Some("query set limit regression"),
                kind: QueryKind::Timestamp,
                count: 2,
            })
            .unwrap_or_else(|error| {
                panic!("round {round}: creating a timestamp set failed: {error}")
            });
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc { label: None, queue });
        encoder.reset_query_set(set, 0..2);
        encoder.begin_render_pass(&RenderPassDesc {
            label: Some("limit pass"),
            color_attachments: &[ColorAttachment {
                view,
                resolve: None,
                load: LoadOp::Clear,
                store: StoreOp::Store,
                clear: ClearValue::color(CLEAR),
            }],
            depth_stencil_attachment: None,
            render_area: Rect2d::from_size(TARGET.width, TARGET.height),
            timestamp_writes: Some(PassTimestampWrites {
                set,
                beginning_of_pass: 0,
                end_of_pass: 1,
            }),
            statistics_writes: None,
        });
        encoder.end_render_pass();
        let commands = encoder.finish().expect("recorded");
        device
            .submit(queue, &SubmitInfo::new(&[commands]))
            .expect("submitted");
        device.wait_idle().expect("idle");
        device.destroy_command_buffer(commands);
        device.destroy_query_set(set);
    }
    device.destroy_image_view(view);
    device.destroy_image(image);
}
