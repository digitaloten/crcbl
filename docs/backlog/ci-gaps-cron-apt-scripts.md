# CI gaps found by reading

2026-12-28

None fixed.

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

- **A SIGTERM can end a runner with status 0:** the shared `cleanup` trap
  (`trap cleanup EXIT INT TERM`, `local status=$?; ...; exit "$status"`) exits 0
  when the signal arrives, because `$?` is 0 in the handler; reproduced on
  `run-mtl-mesh-e2e.sh`. The runners with it are
  `apps/alcove/tests/run-alcove-views.sh`,
  `apps/quarry/tests/run-quarry-e2e.sh`,
  `crates/crcbl-cli/tests/run-cli-e2e.sh`,
  `crates/crcbl-dx12/tests/run-dx12-e2e.sh`,
  `crates/crcbl-mtl/tests/run-mtl-e2e.sh`,
  `crates/crcbl-mtl/tests/run-mtl-mesh-e2e.sh`,
  `crates/crcbl-shell/tests/run-wayland-e2e-hyprland.sh`,
  `crates/crcbl-shell/tests/run-wayland-e2e.sh`,
  `crates/crcbl-vk/tests/run-vk-e2e.sh`,
  `crates/crcbl/tests/run-draw-gen-e2e.sh`,
  `crates/crcbl/tests/run-dx12-windowed-e2e.sh`,
  `crates/crcbl/tests/run-forward-e2e.sh`, `crates/crcbl/tests/run-gltf-e2e.sh`,
  `crates/crcbl/tests/run-hal-seam-e2e.sh`,
  `crates/crcbl/tests/run-mesh-e2e.sh`, `crates/crcbl/tests/run-render-e2e.sh`,
  `crates/crcbl/tests/run-sprite-e2e.sh`,
  `crates/crcbl/tests/run-tiling-e2e.sh`,
  `crates/crcbl/tests/run-windowed-e2e.sh`, `web/run-browser-e2e.sh`,
  `web/run-horde-threads-e2e.sh`, `web/run-jobs-e2e.sh` and
  `web/run-probe-e2e.sh`. The shared `tools/x11-display.sh` trap reaches
  `run-x11-e2e.sh`, `run-x11-xorg-e2e.sh`, `run-samples-windowed.sh` and
  `run-windowed-e2e.sh` on Linux, and `tools/run-sample-golden.sh`'s
  `crcbl_sample_golden_cleanup` has the same shape.
