# CI gaps found by reading

2026-12-23

None reproduced or fixed.

- **A failed `audit` or `win32-ime` job opens no issue**: `report` in
  `.github/workflows/cron.yml` needs only `deny` and `miri`, and its issue text
  names only those.
- **`apt-packages` can be cut off before its last retry**: its worst case is 600
  s, past the 8-minute step cap of several callers; its comment and error
  message name other budgets. Callers capped at 10 minutes have no margin.
- **`run-metal-stage-link.sh` cannot pass**: it requires `slangc` 2026.14 while
  `compile-shaders.sh` and CI pin 2026.18.2. Nothing runs it.
- **No macOS job runs the demo browser gates:** they are steps of `probe-macos`,
  which is `if: false` (W7 in the [Metal plan](../plan/metal.md)).
- **Nothing runs `web/tools/error-scope-bench.mjs`**, so commit `7a0d6ee`'s
  figures for per-flush error scopes are the only ones.
- **The fuzz run installs ALSA headers it has no use for:** `ci.yml`'s comment
  says the fuzz crate reaches `crcbl-audio`, and
  `crates/crcbl-net/fuzz/Cargo.lock` holds no `crcbl-audio`, `cpal` or `alsa`.
  Not checked: that the job passes without the step (the `nightly` job's Miri
  steps need none either).
- **The lavapipe pin reaches no reader** on the `vk e2e` steps that run bare
  `cargo` (the headless sample runs and the viewer's suite) and on `coverage`:
  only `vulkan-icd.sh` reads `CRCBL_VK_ICD`. It holds while the runner has one
  ICD. A small `tools/` wrapper calling `crcbl_pin_vk_icd`, then `exec`, fixes
  it.
- `run-dx12-e2e.sh` only warns on objects alive at device teardown; the mtl, vk,
  browser and shared runners fail.
- **`web/run-browser-e2e.sh` reads a grep error as no leaks:** its teardown grep
  uses `|| true`, so grep exit 2 (an unreadable or missing plain log) looks like
  zero matches; `crcbl_nextest_teardown_leaks` treats anything above 1 as red.
- **CI's viewer step does not look for the line, and logs one on Vulkan:** in
  `apps/viewer/src/app.rs`,
  `the_turntable_turns_until_someone_takes_hold_and_then_never_again` and
  `the_cursor_is_an_open_hand_over_the_turntable_and_closes_on_a_drag` never
  call `engine.finish`.
- `crcbl-webgpu`'s `js_mirror` is `cfg(test)`, so rustdoc checks none of its
  links.
- Doc links across a feature seam are checked for a few crates only (CI's doc
  runs use all features plus some defaults).
- A Pages run that cannot deploy, because one shard failed, says so nowhere in
  its summary.
- **A dropped CI job takes its coverage with it:** `crcbl-mtl`'s and
  `crcbl-dx12`'s device tests run only in the `macos` job and the `windows`
  job's D3D12 steps. Removing one of those, or its step, leaves every remaining
  job green, since a harness nobody calls cannot report zero tests.
