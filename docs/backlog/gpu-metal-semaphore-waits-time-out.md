# Metal timeline waits time out after about five seconds

2026-12-27

**Finding:** on Metal a query read behind a timeline gate nobody opens returns
after about 5.01 s with `Ok` and real ordered timestamps, not forever. Measured
at `7582beec8` on an M3 Pro (macOS 26.7.1), three runs with API validation on
and three with it off: 5.01 s each, the same on a second read; `crcbl-mtl`'s
`fault.rs` logged
`Caused GPU Timeout Error (00000002:kIOGPUCommandBufferCallbackErrorTimeout)`.
Other macOS versions and GPUs were not measured. The gated pass ran although its
gate was never signalled.

**HYPOTHESIS, not tested:** from `submit.rs`, the submission's wait is encoded
on a leading command buffer of its own; the driver kills that command buffer
after about 5 s and the work behind it runs. A timeline wait longer than about 5
s is therefore dropped, with only a log line.

What a fix needs: first prove the mechanism on hardware. Then keep the wait and
the work in one command buffer, hold the work on the CPU until the semaphore
value is reached, or report the device as lost instead of silently proceeding.
No fix is chosen.
