# Parked branch: `refactor/file-splits-shell`

2026-12-29

The actionable slices of [Splits: shell](../plan/file-splits-shell.md) are
parked on `origin/refactor/file-splits-shell` at `c49f7065` (branched from
`f3c060b7`).

## What is done on the branch

Reviewed to zero blockers and zero nits (not yet CI-tested, since the plan is
batched into one PR once finished):

- `S1`–`S17` (`ea73f7b4` through `c49f7065`): six `mod.rs` renames, `web.rs`,
  `crcbl-x11` `ffi.rs` and `connection.rs`/`error.rs`, `x11.rs` (moves + `open`
  and `create_window` cuts), `x11/e2e.rs`, `wayland.rs` (tests + 11 modules +
  all 7 cuts), `wayland/e2e.rs`, `linux/xkb.rs`, `headless.rs`, `win32/ffi.rs`,
  `win32/shell.rs` (moves + `translate` cut), `win32/shell/tests.rs`,
  `win32/proc.rs` (move + `window_proc` cut), `win32/input.rs` (move +
  `translate_input` and `apply_mode` cuts), `appkit/shell.rs`, and
  `appkit/view.rs`.

## What is left

- Complete `S18`–`S23` (`appkit/window.rs`, `appkit/app.rs` + `translate_input`
  cut, `wayland_e2e.rs`, `x11_e2e.rs`, `win32_e2e.rs`, `appkit_session.rs`),
  `S25` (idiom), and `S26` (one home). Skip `S24` until the owner decides on the
  public `crcbl-x11` renames.
- Update `docs/plan/file-splits-shell.md` and `docs/plan/README.md`, delete this
  backlog item, open one PR to `main`, run full CI (including dispatching
  `cron.yml` for `win32-ime` per the plan), and squash-merge once green.
