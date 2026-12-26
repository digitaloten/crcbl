# Metal keeps query sets alive in an undrained autorelease pool

2026-12-27

Probe on an M3 Pro: a single process creating and destroying timestamp query
sets failed creating the 33rd set with `OutOfDeviceMemory`, although earlier
sets were destroyed and at most 2 were live. Wrapping each round in
`objc2::rc::autoreleasepool` made 100 of 100 sets succeed; without it the 33rd
failed in three identical runs. Sets the GPU never wrote were freed at once. So
autoreleased objects from recording or submission keep sample buffers alive, and
`crcbl-mtl` never drains a pool of its own (`git grep autoreleasepool` finds
none at `19e89b97`).

What is open: whether a normal frame loop leaks the same way, and where the
pools belong (recording, submission, or both). The Mac measures the frame loop
first; if it leaks too, this moves ahead of other slices. It is planned as its
own slice, fix/mtl-autorelease-pools, after N11 v2, the query-read wait fix and
H1.
