# Metal pull requests: nits still to fix

2026-12-27

Small points from reviewing Metal pull requests. None is about behaviour.
Whoever next edits one of these files fixes its points and deletes them here.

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

## From #110 (price tests run alone)

- `.config/nextest.toml`: the comment on the price tests' override carries
  measurements and commit hashes, which belong in `ci-flaky-tests.md`, and says
  only by implication that the tests are alone within one nextest run, not
  beside a second one. "Ten parallel full mesh suites" does not say whether they
  ran at the same time.
- The same override names ten tests by exact name, so a renamed one drops out
  silently. Add `binary_id(crcbl::mesh_e2e) &`, and have
  `docs/plan/file-splits.md` say that a move of these modules updates it. Four
  of the ten (`debug_draw`, `grass_passes`, `water`, occlusion `in_the_open`)
  compare no times and may not need it.
- The older comment on `[profile.ci]` says profiles do not inherit
  `slow-timeout`; the new one says the settings are inherited. Settle it with
  the item in `ci-speed.md`.
- `crates/crcbl/tests/mesh_e2e/area_light.rs` still speaks of "the sixty-two
  tests running beside it", which no longer run beside it.
