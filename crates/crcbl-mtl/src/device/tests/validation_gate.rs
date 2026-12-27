//! The validation gate's failure path: a deliberate copy overrun in a child.

use super::*;
use objc2_metal::{
    MTLBlitCommandEncoder as _,
    MTLCommandEncoder as _,
};
use std::os::unix::process::ExitStatusExt;

/// Set on the child re-execution to make the test record the overrun.
const PROVOKE_ENV_VAR: &str = "CRCBL_MTL_VALIDATION_PROVOKE";

/// The exact test name passed to the child's `--exact` filter.
const CHILD_TEST: &str =
    "device::tests::validation_gate::the_validation_layer_aborts_a_deliberate_copy_overrun";

/// A short stable slice of Metal's own copy-size complaint; the rest names the
/// specific offsets and buffer lengths.
const LAYER_COMPLAINT: &str = "must be <= [sourceBuffer length]";

/// POSIX `SIGABRT`; the standard library exposes no signal constants.
const SIGABRT_SIGNAL: i32 = 6;

/// Both buffers are deliberately far smaller than the copy.
const SIZE_BYTES: u64 = 64;

/// The copy size, which fits in neither buffer. That is the violation.
const COPY_BYTES: u64 = 4096;

/// **A deliberate out-of-bounds copy ends the process under assert.**
///
/// The API validation layer is the only gate that can fail an API error, and
/// the run's environment must set `MTL_DEBUG_LAYER_ERROR_MODE=assert` for it.
/// This test re-executes its own binary as a child, passing the parent's
/// environment on unchanged apart from the variable that arms the
/// provocation, and requires the child to die of `SIGABRT` with Metal's own
/// copy-size complaint on its stderr.
///
/// The parent never opens a device, so it adds no teardown report to the run.
/// A caller who turned validation off through `CRCBL_MTL_VALIDATION` gets a
/// printed skip; a caller with the error mode set to anything but `assert`
/// fails with that mode named. If the layer is missing the child refuses to
/// record the violation at all.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn the_validation_layer_aborts_a_deliberate_copy_overrun() {
    if std::env::var_os(PROVOKE_ENV_VAR).is_some() {
        provoke_copy_overrun();
        return;
    }
    if !crate::fault::validation_required() {
        println!(
            "crcbl mtl e2e: validation is off ({}={:?}); skipping the deliberate copy overrun",
            crate::fault::VALIDATION_ENV_VAR,
            std::env::var(crate::fault::VALIDATION_ENV_VAR).ok(),
        );
        return;
    }
    let mode =
        std::env::var(crate::fault::ERROR_MODE_ENV_VAR).unwrap_or_else(|_| "<unset>".to_string());
    assert_eq!(
        mode, "assert",
        "MTL_DEBUG_LAYER_ERROR_MODE is {mode:?}, not \"assert\": API errors do not stop \
         this run, so a deliberate API violation cannot prove the validation gate. Run \
         through crates/crcbl-mtl/tests/run-mtl-e2e.sh, which sets it to assert."
    );

    let output =
        crcbl_spawn::command(std::env::current_exe().expect("a test binary knows its own path"))
            .args([
                "--exact",
                CHILD_TEST,
                "--include-ignored",
                "--test-threads",
                "1",
            ])
            .env(PROVOKE_ENV_VAR, "1")
            .output()
            .expect("the test binary re-executes");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.signal(),
        Some(SIGABRT_SIGNAL),
        "the child did not die of SIGABRT (status {:?}): the validation layer did not stop \
         an API error under this run's environment.\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status,
    );
    assert!(
        stderr.contains(LAYER_COMPLAINT),
        "the child died of SIGABRT but its stderr did not carry the layer's copy-size \
         complaint {LAYER_COMPLAINT:?}:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    println!(
        "crcbl mtl e2e: the validation layer aborted a deliberate {COPY_BYTES}-byte copy \
         with SIGABRT"
    );
}

/// The child arm: check the layer is installed, then record one overrun copy.
///
/// The command buffer is never submitted. Under assert the layer aborts at the
/// copy call; if it returns, this cleans up and fails the child rather than
/// leaving anything to run.
fn provoke_copy_overrun() {
    if !crate::fault::validation_required() {
        return;
    }
    let (instance, device) = open_device();
    let report = instance.report();
    assert!(
        report.layer_installed,
        "Metal did not wrap this device in its validation layer, so refusing to record \
         the deliberate overrun: it must be stopped by the layer, never submitted"
    );
    assert_eq!(
        report.error_mode, "assert",
        "MTL_DEBUG_LAYER_ERROR_MODE is {:?}, not \"assert\": API errors do not stop this \
         run, so refusing to record the deliberate overrun",
        report.error_mode
    );

    let desc = |label| BufferDesc {
        label: Some(label),
        size: SIZE_BYTES,
        usage: BufferUsage::TRANSFER_SRC | BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::DeviceLocal,
    };
    let source = device
        .create_buffer(&desc("deliberate overrun (src)"))
        .expect("a small buffer");
    let destination = device
        .create_buffer(&desc("deliberate overrun (dst)"))
        .expect("a small buffer");
    let source_raw = device
        .inner
        .buffer_raw(source)
        .expect("the source buffer is live");
    let destination_raw = device
        .inner
        .buffer_raw(destination)
        .expect("the destination buffer is live");

    crcbl_core::log::info!(
        "crcbl-mtl: {PROVOKE_ENV_VAR} records a deliberate {COPY_BYTES}-byte copy between \
         two {SIZE_BYTES}-byte buffers; a layer that is checking reports the violation \
         below this line"
    );
    {
        let command_buffer =
            crate::fault::command_buffer(&device.inner.queue, "crcbl-mtl validation gate")
                .expect("MTLCommandQueue::commandBufferWithDescriptor: returned nil");
        let encoder = command_buffer
            .blitCommandEncoder()
            .expect("MTLCommandBuffer::blitCommandEncoder returned nil");
        // SAFETY: `objc2` marks this unsafe because Metal bounds-checks neither
        // offset nor size. This call is the deliberate violation: the device was
        // opened with the validation layer installed and the error mode asserted
        // above, so the layer is expected to abort inside it. The command buffer
        // is never committed, so if the layer returns instead nothing reaches the
        // GPU.
        unsafe {
            encoder.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                &source_raw,
                0,
                &destination_raw,
                0,
                to_ns(COPY_BYTES),
            );
        }
        encoder.endEncoding();
    }
    device.destroy_buffer(destination);
    device.destroy_buffer(source);
    panic!(
        "the validation layer returned from a deliberate {COPY_BYTES}-byte copy between \
         {SIZE_BYTES}-byte buffers under MTL_DEBUG_LAYER_ERROR_MODE=assert; it did not \
         stop the API error"
    );
}
