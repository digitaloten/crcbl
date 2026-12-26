# Known issues

Faults in software we depend on and cannot fix here: compilers, linkers,
drivers, operating systems, CI runners. Each entry says what is affected, what
it looks like, what causes it, how to avoid it, where it stands upstream, and
what lets us delete the entry. Work of ours that follows from one is a
[backlog](backlog/README.md) item. Driver bugs are still in
[driver bugs to report](backlog/driver-bugs-to-report.md).

## `rust-lld` 22 corrupts its heap when its CPU affinity grows

- **Affects:** Rust 1.98.1 (lld 22.1.8) on Linux.
- **Looks like:** a link that fails at random, on any crate, with
  `realloc(): invalid pointer` or a segmentation fault in `rust-lld`.
- **Cause:** lld reads the CPUs it may use three times per link. It sizes
  per-thread vectors (`relocsVec`) from an earlier read and indexes them by the
  threads started after the last, so a process whose CPU mask is widened in
  between writes past their end. Seen on 2026-12-26 in three workspace test
  builds, while gatr 0.2.0 was moving running jobs between CPUs; that the two
  met is inferred.
- **Reproduced** the same day by faking the CPU count, two for the first two
  reads and the real one after: 10 crashes in 10 links with lld 22.1.8, none in
  10 with `--threads=8`, and none in 10 with lld 23.1.1.
- **Avoid it:** don't widen the CPU mask of a running build (gatr 0.3.0 no
  longer does), or pass `-Wl,--threads=8` to the linker.
- **Upstream:** fixed in lld 23, which gives each worker its own index below the
  count it sized the vectors with. Rust 1.99.0 ships it.
- **Delete when** the toolchain pin is 1.99.0 or later
  ([backlog](backlog/tooling-rust-1-99.md)).
