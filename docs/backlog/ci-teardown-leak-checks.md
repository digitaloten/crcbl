# Teardown leaks: runs that do not look

2026-12-28

The backends only log objects that are still alive when a device is destroyed.
`crcbl_nextest_teardown_leaks` in `tools/nextest-summary.sh` fails a run on that
line (#117); most suites that run on a device call it. Open:

- `run-cli-e2e.sh`: `cli_e2e.rs` captures what the scaffolded game prints and
  shows it only on a failure, so the check belongs in that test.
- `run-lantern-golden.sh` looks, but `live_frame` in lantern's `golden.rs`
  captures its child's stderr the same way, so that one run is not covered.
- `run-alcove-views.sh` reads each run's log for validation only.
- `web/run-cross-backend-e2e.sh` keeps no log of its native `crcbl screenshot`
  runs.
- `web/run-probe-e2e.sh`, `web/run-render-harness-e2e.sh` and
  `web/run-horde-threads-e2e.sh` do not look. Not checked: whether their pages
  end the command stream, which is when the browser reports.
- `run-wayland-e2e.sh` looks at the sandbox's and its sample's logs, and
  `run-x11-e2e.sh` looks at the sandbox's; neither looks at their
  `wayland_transparency` runs, and that test installs no logger, so the warning
  is never printed.
- CI's DX12 adapter report step runs `crcbl-dx12`'s ignored tests with plain
  `cargo nextest` and keeps no log.
- CI's viewer step, its `crcbl-app` read-back step and its headless sample runs
  are plain `cargo` commands that keep no log. `readback.rs` and nearly all
  viewer tests install no logger either, so a log alone would not help.
- `run-mtl-mesh-e2e.sh` checks its log now, but no CI job runs it: a run on a
  Metal 3 Mac is owed before that check and the native mesh proofs count as
  seen.
