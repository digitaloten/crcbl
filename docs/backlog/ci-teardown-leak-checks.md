# Teardown leaks: runs that do not look, and nits of the check

2026-12-28

The backends only log objects that are still alive when a device is destroyed.
`crcbl_nextest_teardown_leaks` in `tools/nextest-summary.sh` fails a run on that
line (#117); most suites that run on a device call it.

## Runs that do not look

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
  logs, not at that of their `wayland_transparency` runs, and that test installs
  no logger, so the warning is never printed.
- CI's DX12 adapter report step runs `crcbl-dx12`'s ignored tests with plain
  `cargo nextest` and keeps no log.
- CI's viewer step, its `crcbl-app` read-back step and its headless sample runs
  are plain `cargo` commands that keep no log. `readback.rs` and nearly all
  viewer tests install no logger either, so a log alone would not help.

## Greps that can miss a leak

- **Four runners read a grep error as no leaks:** the teardown grep in
  `web/run-browser-e2e.sh`, `run-wayland-e2e.sh`, `run-x11-e2e.sh` and
  `tools/run-samples-windowed.sh` ends in `|| true`, so grep exit 2 (an
  unreadable or missing log) looks like zero matches. They also lack `-a`, so a
  NUL byte in the log can hide a leak.

## Nits from #117

- `run-windowed-e2e.sh`, header: "each of these prints the server log tail" does
  not hold when Xvfb is not installed or no display number is free, since there
  is no server log yet.
- `tools/nextest-summary.sh`: the first line calls the leak report nextest's; it
  is the backends'. The grep in `crcbl_nextest_summary` has no `-a`, so a NUL
  byte in the log ends the run with "no test count", which hides the reason.
- `run-wayland-e2e.sh` and `tools/run-samples-windowed.sh` say that
  `run-vk-e2e.sh` reads the line itself; it calls the helper now.
