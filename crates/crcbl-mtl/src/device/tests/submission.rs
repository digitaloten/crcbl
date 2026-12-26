//! Submitting, waiting, and what a completion point releases.

use super::*;

/// A timeline semaphore carries its initial value, is signalled by a
/// submission, and is observable and waitable from the CPU.
///
/// **What turns it red.** Dropping the `setSignaledValue:` for
/// `initial_value` — the first assertion. Not encoding the signal, or
/// encoding it onto a command buffer that is never committed — the wait
/// times out and the value never moves. Returning `Ok(true)` from a wait
/// that timed out — the second assertion, which is made *before* anything
/// signals. Dropping the monotonicity check — the last one.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_metal_timeline_semaphore_signals_from_a_submission_and_the_cpu_sees_it() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let semaphore = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("crcbl-mtl timeline"),
            kind: crcbl_hal::SemaphoreKind::Timeline { initial_value: 5 },
        })
        .expect("this device reports TIMELINE_SEMAPHORE");
    assert_eq!(
        device.semaphore_value(semaphore).expect("a timeline value"),
        5,
        "initial_value must reach MTLSharedEvent::setSignaledValue:"
    );

    // Nothing has signalled 9 yet, so this must time out — and a timeout is
    // a normal outcome the seam spells `Ok(false)`, not an error.
    assert!(
        !device
            .wait_semaphores(
                &[SemaphoreWait {
                    semaphore,
                    value: 9
                }],
                1_000_000
            )
            .expect("a timeout is not a failure"),
        "a wait for a value nothing has signalled must not be satisfied"
    );

    device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[],
                signals: &[SemaphoreSignal {
                    semaphore,
                    value: 9,
                }],
            },
        )
        .expect("a signal-only submission is legal");
    assert!(
        device
            .wait_semaphores(
                &[SemaphoreWait {
                    semaphore,
                    value: 9
                }],
                10_000_000_000
            )
            .expect("the wait resolves"),
        "the submission's signal never reached the event"
    );
    assert_eq!(
        device.semaphore_value(semaphore).expect("a timeline value"),
        9
    );

    // Backwards is refused. Without this the event would never reach the
    // value a later waiter is blocked on, and the process would hang with
    // nothing to point at.
    let error = device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[],
                signals: &[SemaphoreSignal {
                    semaphore,
                    value: 9,
                }],
            },
        )
        .expect_err("9 has already been signalled");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    device.destroy_semaphore(semaphore);
}

/// **`poll_readback` is a poll**: pending before its completion point and
/// ready after, with the right bytes.
///
/// The pending half is deterministic rather than a race, and that is the
/// whole design of this test: the request names an explicit timeline value
/// that **nothing has signalled yet**, so a correct implementation cannot
/// report `Ready` however fast the GPU is.
///
/// **What turns it red.** Returning `Ready` unconditionally, or reading the
/// `Shared` buffer without observing the completion point at all — the
/// first assertion. Never reaching `Ready` — `drain`'s deadline. Copying
/// from the wrong offset — the byte comparison.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_readback_is_pending_before_its_completion_point_and_ready_after() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let semaphore = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("crcbl-mtl readback gate"),
            kind: crcbl_hal::SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("this device reports TIMELINE_SEMAPHORE");

    let source = [0x11u8, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
    let upload = device
        .create_buffer(&buffer(source.len() as u64, MemoryLocation::HostUpload))
        .expect("an upload buffer");
    device
        .write_buffer(upload, 0, &source)
        .expect("HostUpload is writable");
    let readback = readback_buffer(&device, source.len() as u64);

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl-mtl gated copy"),
        queue,
    });
    encoder.copy_buffer_to_buffer(&BufferCopy {
        src: upload,
        src_offset: 0,
        dst: readback,
        dst_offset: 0,
        size: source.len() as u64,
    });
    let commands = encoder.finish().expect("the recording is complete");
    device
        .submit(queue, &SubmitInfo::new(&[commands]))
        .expect("the queue accepts it");

    let request = device
        .request_readback(&ReadbackDesc {
            label: Some("gated"),
            buffer: readback,
            offset: 0,
            size: source.len() as u64,
            after: Some(SemaphoreWait {
                semaphore,
                value: 1,
            }),
        })
        .expect("a HostReadback buffer and a timeline semaphore");
    let mut out = vec![0u8; source.len()];
    assert_eq!(
        device
            .poll_readback(request, &mut out)
            .expect("the readback resolves"),
        ReadbackState::Pending,
        "nothing has signalled value 1, so this cannot be ready"
    );
    assert!(
        out.iter().all(|byte| *byte == 0),
        "a pending poll must leave the output slice untouched"
    );

    device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[],
                waits: &[],
                signals: &[SemaphoreSignal {
                    semaphore,
                    value: 1,
                }],
            },
        )
        .expect("a signal-only submission is legal");
    assert_eq!(drain(&device, request, source.len()), source);

    // The wrong output length is a caller bug with its own contract.
    let mut wrong = vec![0u8; source.len() + 1];
    let error = device
        .poll_readback(request, &mut wrong)
        .expect_err("the slice must be exactly ReadbackDesc::size");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    device.destroy_readback(request);
    device.destroy_command_buffer(commands);
    device.destroy_semaphore(semaphore);
    device.destroy_buffer(upload);
    device.destroy_buffer(readback);
}

/// A submission carrying a wait runs, and a wait nothing can satisfy is
/// refused instead of stopping the queue.
///
/// The two halves are the two things that matter about
/// `encodeWaitForEvent:value:` on this backend. The first is that a wait on
/// an already-signalled value does not **wedge** the submission it gates —
/// the failure that would otherwise appear as a hang with nothing to point
/// at. The second is that the gate can be opened from the **host**: the
/// submission waits for a value nothing on the queue will ever produce, and
/// [`Device::signal_semaphore`] produces it, which is the whole of
/// [`Capability::TimelineWaitBeforeSignal`](crcbl_hal::Capability::TimelineWaitBeforeSignal)
/// on a one-queue backend.
///
/// **What turns it red.** A wait encoded onto a command buffer that is
/// never committed, or encoded after the work rather than before it, leaves
/// the copy's completion point unreachable and `drain` hits its deadline. So
/// does a `signal_semaphore` that does not reach the event — which is the
/// failure this half exists for, and the reason the gate value is one no
/// submission here signals: if the copy ran anyway, the wait was dropped.
///
/// It deliberately does **not** claim to prove the wait *gated* anything at
/// a particular instant. Proving that needs an observation taken between two
/// submissions, and every such observation is a race rather than an
/// assertion.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_wait_runs_and_a_host_signal_is_what_opens_a_gate_nothing_submitted_will() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let semaphore = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("crcbl-mtl gate"),
            kind: crcbl_hal::SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("this device reports TIMELINE_SEMAPHORE");

    let source = [0xDEu8, 0xAD, 0xBE, 0xEF];
    let upload = device
        .create_buffer(&buffer(4, MemoryLocation::HostUpload))
        .expect("an upload buffer");
    device.write_buffer(upload, 0, &source).expect("writable");
    let readback = readback_buffer(&device, 4);

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl-mtl gated"),
        queue,
    });
    encoder.copy_buffer_to_buffer(&BufferCopy {
        src: upload,
        src_offset: 0,
        dst: readback,
        dst_offset: 0,
        size: 4,
    });
    let commands = encoder.finish().expect("the recording is complete");
    // Nothing has encoded a signal onto this semaphore, and nothing will:
    // the only thing that can ever move it to 1 is the host call below.
    device
        .submit(
            queue,
            &SubmitInfo {
                command_buffers: &[commands],
                waits: &[SemaphoreWait {
                    semaphore,
                    value: 1,
                }],
                signals: &[],
            },
        )
        .expect("a wait for a value the host will signal");
    let request = device
        .request_readback(&ReadbackDesc {
            label: None,
            buffer: readback,
            offset: 0,
            size: 4,
            after: None,
        })
        .expect("a HostReadback buffer, in range");

    device
        .signal_semaphore(semaphore, 1)
        .expect("the host opens the gate");
    assert_eq!(device.semaphore_value(semaphore).expect("a timeline"), 1);
    assert_eq!(drain(&device, request, 4), source);

    // And the forwards-only rule, on the host side of the same event.
    // `MTLSharedEvent` would take either of these without a word.
    for backwards in [0, 1] {
        let error = device
            .signal_semaphore(semaphore, backwards)
            .expect_err("a timeline only moves forwards");
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "signalling {backwards} over 1: {error:?}"
        );
    }

    device.destroy_readback(request);
    device.destroy_command_buffer(commands);
    device.destroy_semaphore(semaphore);
    device.destroy_buffer(upload);
    device.destroy_buffer(readback);
}

/// A command buffer is submitted once. Metal raises on a second `commit`,
/// and a raise aborts the process, so the guard has to be here.
///
/// **What turns it red:** dropping `CommandBufferEntry::committed` — the
/// second submit would then reach the driver, and this test would abort the
/// whole run rather than fail, which is itself the loudest possible signal.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_command_buffer_cannot_be_submitted_twice() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("crcbl-mtl empty"),
        queue,
    });
    let commands = encoder.finish().expect("an empty recording is complete");
    device
        .submit(queue, &SubmitInfo::new(&[commands]))
        .expect("the first submission");
    let error = device
        .submit(queue, &SubmitInfo::new(&[commands]))
        .expect_err("the second submission must not reach commit");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    device.wait_idle().expect("the queue drains");
    device.destroy_command_buffer(commands);
    // And the handle stops resolving once released.
    let error = device
        .submit(queue, &SubmitInfo::new(&[commands]))
        .expect_err("the handle was destroyed");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "command buffer"),
        "{error:?}"
    );
}

/// **`wait_idle` waits for work committed before it, and something says so.**
///
/// Two `Ok`s and nothing else is exactly what a `wait_idle` that returned
/// without waiting would also produce, so the observable is a timeline
/// semaphore signalled by a submission committed *before* the wait. An
/// `MTLCommandQueue` runs its command buffers in commit order — the property
/// `wait_idle`'s own documentation rests on — so its empty buffer cannot
/// complete until that submission has, and the signal encoded on that
/// submission has therefore fired by the time the call returns.
///
/// The submission carries a real blit rather than being empty, so a
/// `wait_idle` that dropped `waitUntilCompleted` has actual GPU work to
/// outrun instead of a signal that may already have landed while it was
/// being asked about.
///
/// **What turns it red.** Dropping the `waitUntilCompleted` — the value read
/// back is the one the previous line asserted, not the one the submission
/// signals. Committing `wait_idle`'s buffer to something other than the
/// device's own queue — the ordering it relies on is between buffers on one
/// queue, and across two the wait says nothing about the blit. The second
/// round is what a queue that works exactly once fails.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn wait_idle_waits_for_the_work_committed_before_it() {
    let (_instance, device) = open_device();
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let semaphore = device
        .create_semaphore(&SemaphoreDesc {
            label: Some("crcbl-mtl wait_idle observer"),
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })
        .expect("this device reports TIMELINE_SEMAPHORE");

    /// Bytes moved by the blit each round.
    ///
    /// Large enough that a `wait_idle` which did not wait would have to
    /// outrun a real copy rather than a command buffer with nothing in it,
    /// and small enough to allocate twice on the smallest Mac this runs on.
    const COPIED: u64 = 16 << 20;

    let source = device
        .create_buffer(&BufferDesc {
            label: Some("crcbl-mtl wait_idle source"),
            size: COPIED,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("a device-local blit source");
    let destination = device
        .create_buffer(&BufferDesc {
            label: Some("crcbl-mtl wait_idle destination"),
            size: COPIED,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("a device-local blit destination");

    let mut submitted = Vec::new();
    for round in 1..=2u64 {
        assert_ne!(
            device.semaphore_value(semaphore).expect("a timeline value"),
            round,
            "round {round} is being observed with the value it is about to signal"
        );

        let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
            label: Some("crcbl-mtl wait_idle work"),
            queue,
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: source,
            src_offset: 0,
            dst: destination,
            dst_offset: 0,
            size: COPIED,
        });
        let commands = encoder.finish().expect("the recording is complete");
        device
            .submit(
                queue,
                &SubmitInfo {
                    command_buffers: &[commands],
                    waits: &[],
                    signals: &[SemaphoreSignal {
                        semaphore,
                        value: round,
                    }],
                },
            )
            .expect("the queue accepts it");
        submitted.push(commands);

        device
            .wait_idle()
            .unwrap_or_else(|error| panic!("round {round}: {error:?}"));

        let observed = device.semaphore_value(semaphore).expect("a timeline value");
        assert_eq!(
            observed, round,
            "round {round}: wait_idle returned with the timeline at {observed}, so it did \
             not wait for the blit committed before it"
        );
    }

    for commands in submitted {
        device.destroy_command_buffer(commands);
    }
    device.destroy_semaphore(semaphore);
    device.destroy_buffer(source);
    device.destroy_buffer(destination);
}
