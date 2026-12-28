# Metal pull requests: nits still to fix

2026-12-28

Small points from reviewing Metal pull requests. None is about behaviour.
Whoever next edits one of these files fixes its points and deletes them here.

## From #115 (stale comments, second round)

- `device/seam.rs`, `create_query_set`: "the seam has no other query verb" is
  wrong, as `PassStatisticsWrites` exists; `crcbl_mtl::command` refuses it with
  `NO_PIPELINE_STATISTICS`.
- `device/seam.rs` and `device/support.rs`: history and dates in comments; link
  `docs/backends.md` ("Settled") or `docs/metal-local-baseline.md` instead.

## From #105 (slice N11)

- `docs/plan/file-splits-native-gpu.md`, the `mtl` row: four module sizes were
  taken before the trait docs were split from the bodies. `wc -l` gives `draws`
  501, `queries` 515, `compute` 269 and `bindings` 292.
- `docs/backlog/ci-flaky-tests.md`, the grass price test: "with that wait in
  place" names no wait. Say it is the wait for the GPU from pull request #106,
  link [the item on it](gpu-metal-query-reads-do-not-wait.md) or, once #106
  deletes that, name the fix, and add that the test passes when run alone.
- `crates/crcbl-mtl/src/command.rs`:
  - `reset_query_set` says it is recorded outside a pass "like every other
    command". Draws and dispatches are not. The text before the split said
    "every other command that needs the blit encoder" and named the same check
    in `crcbl_hal::null`; put that back on the trait method.
  - `resolve_query_set` says "neither call's bounds" and "a rule the copy does
    not" without naming the two calls any more, the blit copy and the counter
    resolve.
  - `bind_index_buffer` lost its pointer to `crcbl_mtl::draw`, which argues both
    of its rules.
  - The docs of `resolve_query_set` and `reset_query_set` repeat parts of their
    `_impl` docs in `command/queries.rs`. Keep each fact in one of the two.
- `crates/crcbl-mtl/src/command/draws.rs`: `draw_mesh_tasks_impl` starts with
  the sizes Metal wants "beside them"; "them" was `x`, `y` and `z`, which stayed
  on the trait method.
