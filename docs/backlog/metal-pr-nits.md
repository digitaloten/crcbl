# Metal pull requests: nits still to fix

2026-12-27

Small points from reviewing Metal pull requests. None is about behaviour.
Whoever next edits one of these files fixes its points and deletes them here.

## From #115 (stale comments, second round)

- `crcbl-mtl/src/adapter.rs`, module doc: "a short feature set" is no longer
  true; `features_of` reports nearly every flag.
- `crates/crcbl/tests/hal_seam_e2e.rs`, `exercise_update_bind_group`: it quotes
  a sentence of `binding.rs` that has changed, and "only at the next bind" holds
  for flat bindings only.
- The Metal `GpuClock` claim has two more copies: the blocker list in the tests
  of `crcbl-hal/src/capability.rs` ("nothing here binds it") and C2 in
  `docs/plan/metal.md`, which still lists converting the counter units.
- `crcbl-mtl/src/lib.rs`, on
  `the_default_device_desc_opens_and_the_rest_degrades`: the macOS version, not
  the device, decides `DESCRIPTOR_INDEXING`, and the test also asserts that
  `BindingModel` agrees with it.
- `run-mtl-e2e.sh` calls itself the one place that explains why warnings stay on
  the log, but the unused bindings are only in `hal_seam_e2e.rs`. The pointers
  to it (`ci.yml`, `fault.rs`, `docs/metal-local-baseline.md`) no longer say
  that the warnings come from empty encoders.
- Pipeline statistics: "the seam has no verb" in `device/seam.rs`, `device.rs`
  and `device/support.rs` is wrong, as `PassStatisticsWrites` exists; `lib.rs`
  has it right ("not built yet").
- `device/support.rs`, `supports_impl`: `DivergenceKind` sorts the `DIVERGENCES`
  rows, not the `Support::No` answers.
- `device/tests/raster.rs`, `device/seam.rs`, `device/support.rs`: history,
  dates and a commit hash in comments; link `docs/backends.md` ("Settled") or
  `docs/metal-local-baseline.md` instead. `binding.rs` explains the half update
  twice.
- `docs/backends.md`, "Metal binds by reflection": "now asserts ... it ran with
  `nslog` at this measurement" reads as a contradiction, and the intro promises
  "what is still owed to a device".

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
