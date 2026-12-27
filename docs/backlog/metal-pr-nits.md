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

## From #107 (strict validation in CI)

- `docs/backends.md`: "where Metal's does not yet" under "Rules the plan set"
  pointed at slice H1, which is done. In "Metal binds by reflection" the finding
  is from a job then called `mtl e2e (macos-latest)`, and "has never run" about
  the masked `apply` is outdated: the mesh step passes with warnings on assert.
- `a_compute_dispatch_writes_the_values_it_was_asked_for` (HAL seam suite) logs
  "unused binding in encoder" for buffers 0, 1 and 2 on an M3 Pro, after its
  "endEncoding without dispatchThreadgroups". It is a second reason why that
  suite keeps warnings on the log, and no comment gives it.
- Why empty encoders are legal is written out in `ci.yml`, `fault.rs`,
  `docs/metal-validation-iteration.md` and `docs/metal-local-baseline.md` too.
  The header of `run-mtl-e2e.sh` is its home.
- `docs/backlog/ci-speed.md`: the step times to measure should include
  `pages.yml`'s "Hold the browser's pixels against Metal's".
- `docs/plan/metal.md`, H15: the last half sentence is history.

## From #112 (stale comments)

- `crcbl-mtl/src/device/support.rs`, `supports_impl`: the counter-unit
  conversion is bound (`crate::query::timestamp_nanos`); only
  `Device::gpu_clock` is missing. The Metal `GpuClock` row's `why` in
  `crcbl-hal/src/capability.rs` says the same wrong thing. `DivergenceKind` is
  no longer "the same split" as the two bullets, and a caller that did not ask
  for a feature is a reason too. The `BufferFillZero` arm still speaks of three
  fill capabilities.
- `crcbl-mtl/src/lib.rs`: the causes of a refusal leave out "not built yet"
  (arrays of textures and samplers, pipeline statistics). The text on
  `the_default_device_desc_opens_and_the_rest_degrades` says it asserts three
  flags; `DESCRIPTOR_INDEXING` is only printed.
- `crcbl-mtl/src/adapter.rs`, module doc: "the same conclusion" and "the useful
  half" lost what they refer to.
- `crcbl-mtl/src/instance.rs`: "a lesser Mac withholding it" is a macOS older
  than 13.
- `crcbl-hal/src/caps.rs`: `Features::DESCRIPTOR_INDEXING` still names argument
  buffers tier 2.
- `crcbl-mtl/src/device/tests/raster.rs` says a triangle test faults on CI and
  is held out by name; the `macos` job runs the suite without a filter. The
  `TimestampQuery` arm of `support.rs` and `create_query_set` in
  `device/seam.rs` say no device has run the counter path; an M3 Pro has.
- `docs/backlog/tooling-test-hygiene.md`: the pairing test's name says nothing
  about `DESCRIPTOR_INDEXING`, so "less than its name says" is wrong.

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
