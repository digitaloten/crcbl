# Timestamp reads: what the dx12, vk and mtl fixes left open

2026-09-22

- dx12 resolves each list's timestamps at `finish`, one `ResolveQueryData` per
  contiguous run, not priced alone; no test has two encoders write disjoint
  queries of one set in one submission.
- On an offscreen ring `PassTimers` reads wait for the frame on vk, dx12 and mtl
  (correct), so the timers' "latency is the synchronisation" argument holds only
  on a presented ring.
- **Metal's `query_results` now waits** for the last command buffer that names
  the set. A set no submission named, including one only recorded, reads without
  waiting; a failed command buffer naming the set is `DeviceLost`. The
  fresh/reused regression test holds the timed submission behind a gate and
  polls it in flight just before the read. It does not cure the grass price
  flake: with this fix in, on the M3 Pro, `grass::the_price_of_the_blade_passes`
  failed 3 of 10 full mesh suites, against 1 of 5 on N7 and N8 — too few runs to
  compare rates — while the occlusion price test failed 0 of 10. The three grass
  failure pairs were 3.908333 / 14.938667, 7.895625 / 8.068416 and 3.513958 /
  5.467791 ms near / far. The cause of the grass failure is still open.
- The vk barrier after `vkCmdCopyQueryPoolResults` rests on one AMD driver; see
  [driver bugs](driver-bugs-to-report.md).
- **`crcbl-vk`'s `resolve_query_set` waits over its whole range**, so resolving
  a query that was reset and never written blocks for ever. The settled fix
  (written-slot tracking, zero fill) and the hang test's shape are in
  [the backends notes](../backends.md).
- **A Metal timestamp check could tie on a fast GPU.**
  `render_timestamps_include_fragments_and_refresh_after_a_clear_only_pass`
  asserts that the closing sample is above the opening one, and its clear-only
  encoder has only an empty vertex stage between them. No tie has been seen.
  `>=` there would still reject a stale closing sample, which belongs to the
  earlier encoder, and the draw case is held strict by its other assertion.
  Loosen it on evidence of a tie.
- Nobody has seen the HAL seam's empty compute timestamp pair fail on a real
  Apple GPU with `timestamp_noop` taken out of `crcbl-mtl`.
