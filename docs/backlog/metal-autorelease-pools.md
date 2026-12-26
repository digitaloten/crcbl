# Metal keeps query sets alive in an undrained autorelease pool

2026-12-27

Probe on an M3 Pro: a process creating, writing and destroying one timestamp
query set per round failed creating the 33rd set with `OutOfDeviceMemory`; at
most one set was live at a time. Wrapping each round in
`objc2::rc::autoreleasepool` made 100 of 100 sets succeed; without it the 33rd
failed in three identical runs. Sets the GPU never wrote were freed at once. So
autoreleased objects from recording or submission keep sample buffers alive, and
`crcbl-mtl` never drains a pool of its own
(`git grep autoreleasepool -- crates/crcbl-mtl` finds none at `19e89b97`).

A normal headless frame loop leaks too, per crcbl-mac's report of 2026-12-27: on
an M3 Pro at `19e89b97`, release, validation off, 1280x720 with `--fps 0`, one
run per count, peak footprint at 1000, 5000 and 10000 frames was 491, 538 and
585 MB for sandbox (about 10 KB a frame) and 573, 670 and 791 MB for lantern
(about 24 KB a frame). The `mtl-leak-probe/` files are snapshots of a separate
long run. Graphics memory stays flat; growth is in small heap objects: command
buffers, compute contexts, encoder infos and label strings.

What is open: where the pools belong (recording, submission, or both) and
whether windowed runs leak too; the AppKit shell opens pools per call, not
around the frame, so they probably do, but no windowed run has been measured. It
is planned as its own slice, fix/mtl-autorelease-pools, right after the
query-read wait fix and before H1.
