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
- **These runs do not look for objects alive at device teardown**, which the
  backends only log; `crcbl_nextest_teardown_leaks` is the check to call:
  - `run-dx12-e2e.sh` already makes the plain log it needs.
  - `run-mtl-mesh-e2e.sh` keeps no log.
  - `run-cli-e2e.sh`: `cli_e2e.rs` captures what the scaffolded game prints and
    shows it only on a failure, so the check belongs in that test.
  - `run-lantern-golden.sh` looks, but `live_frame` in lantern's `golden.rs`
    captures its child's stderr the same way, so that one run is not covered.
  - `run-alcove-views.sh` reads each run's log for validation only.
  - `run-vk-e2e.sh` looks at the suite's log, not at its headless sandbox run's.
  - `web/run-cross-backend-e2e.sh` keeps no log of its native `crcbl screenshot`
    runs.
  - `web/run-probe-e2e.sh`, `web/run-render-harness-e2e.sh` and
    `web/run-horde-threads-e2e.sh` do not look. Not checked: whether their pages
    end the command stream, which is when the browser reports.
  - `run-wayland-e2e.sh` and `run-x11-e2e.sh` look at the sandbox's and samples'
    logs, not at that of their `wayland_transparency` runs.
  - CI's DX12 adapter report step runs `crcbl-dx12`'s ignored tests with plain
    `cargo nextest` and keeps no log.
  - CI's viewer step, its `crcbl-app` read-back step and its headless sample
    runs are plain `cargo` commands that keep no log.
- **Four runners read a grep error as no leaks:** the teardown grep in
  `web/run-browser-e2e.sh`, `run-wayland-e2e.sh`, `run-x11-e2e.sh` and
  `tools/run-samples-windowed.sh` ends in `|| true`, so grep exit 2 (an
  unreadable or missing log) looks like zero matches. They also lack `-a`, so a
  NUL byte in the log can hide a leak.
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
