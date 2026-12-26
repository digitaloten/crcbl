# Report the `rust-lld` heap corruption to LLVM?

2026-12-26

`rust-lld` 1.98.1 corrupts its heap when the number of CPUs it may use grows
while it links: `realloc(): invalid pointer`, or a crash in `addRelativeReloc`.
It reads its CPU affinity three times per link and sizes per-thread vectors from
an earlier read. Three workspace test builds failed that way in one day, each on
a different crate, while a job runner was changing CPU masks. That the runner
widened the mask at that moment is inferred; the crash itself was reproduced 12
of 12 times by faking the CPU count, and never with `--threads=8`.

gatr 0.3.0 no longer changes a running job's CPUs outside `gatr mode`, so builds
here should not meet it. Elsewhere, a `cc` wrapper early on `PATH` that adds
`-Wl,--threads=8` to lld links avoids it, without changing `RUSTFLAGS`.

Decision: file it with LLVM, or leave it. A reproducer needs none of this
repository: link 64 C objects full of initialised pointer arrays (many relative
relocations) as a position-independent executable, under an `LD_PRELOAD` shim
whose `sched_getaffinity` reports two CPUs for the first two calls and all of
them from the third.
