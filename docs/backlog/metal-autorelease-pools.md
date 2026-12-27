# Metal keeps query sets alive in an undrained autorelease pool

2026-12-27

Probe on one M3 Pro: a process creating, writing and destroying one timestamp
query set per round failed creating the 33rd set with `OutOfDeviceMemory`; at
most one set was live at a time. Wrapping each round in
`objc2::rc::autoreleasepool` made 100 of 100 sets succeed; without it the 33rd
failed in three identical runs. Sets the GPU never wrote were freed at once.
Autoreleased objects from recording and submission keep sample buffers alive,
and the fix opens an autorelease pool per seam call that sends a Metal message.

A headless frame loop, one run per count, release, validation off, 1280x720 with
`--fps 0` (peak footprint in MB at 1000 / 5000 / 10000 frames):

| Build  | Sandbox         | Lantern         |
| ------ | --------------- | --------------- |
| Before | 491 / 538 / 585 | 573 / 670 / 791 |
| Fix    | 483 / 483 / 493 | 550 / 550 / 550 |

A heap diff of two snapshots of one long run found sandbox -23 objects, -6.6 KB
and lantern +691 objects, +135 KB, nearly all one 100 KB render context.

Proofs on the fix: removing the `submit` and `acquire_next_frame` pools still
passes the 40-set test (sandbox 494 MB at 1000 frames and 483 MB at 5000, so no
growth). Removing those pools with `close_open` and `end_render_pass` fails at
round 33; with `create_command_encoder` and `fault::command_buffer` too, it
passes. Something autoreleased while an encoder closed kept the sets alive; the
object is not identified.

At 5000 frames alternating wall times: sandbox without 9.23 / 7.22 / 7.43 s,
with 7.62 / 7.23 / 7.24 s (medians 7.43 and 7.24; the first run is cold);
lantern without 20.28 / 19.50 / 19.49 s, with 19.79 / 19.52 / 19.52 s (medians
19.50 and 19.52). Three runs cannot show a cost below a few percent; pools on
record-only calls stay.

Open:

- Windowed runs are unmeasured, before and after.
- CI never exercises the fix: its Mac has no timestamp counters and the test
  returns early.
- The pools around `submit` and `acquire_next_frame` have no test that needs
  them.
- Which object kept the sets alive is unknown.
- Sandbox rose from 483 to 493 MB between 5000 and 10000 frames; one run per
  cell, so it may be noise and needs a repeat.
- In a render pass `bind_group` and `push_constants` only record state, so by
  the rule they need no pool there; they share one wrapper with the encoder arm
  and stay until a Mac run verifies removing only that arm.
- The pools in `fault.rs`'s `command_buffer`, `describe` and
  `ValidationReport::of` sit inside a seam call's pool for every production
  caller; removing them would delete two `_inner` helpers and change which calls
  drain a pool, so a Mac run is needed first.
