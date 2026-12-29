# Parked branch: shell file splits (`refactor/file-splits-shell`)

2026-12-29

Branch `refactor/file-splits-shell` (pushed at `22bde5a5`, branched from `main`
`f3c060b7`) holds the in-progress work for
[Splits: shell](../plan/file-splits-shell.md).

## What is done on the branch

- **S1–S16** (`ea73f7b4` through `166195a5`): six `mod.rs` renames (`S1`),
  `web.rs` (`S2`), `crcbl-x11` `ffi.rs` and `error.rs` (`S3`, `S4`), `x11.rs`
  moves + `open`/`create_window` cuts (`S5`), `x11/e2e.rs` (`S6`), `wayland.rs`
  tests, 11 modules, `apply_cursor`, and all 7 Wayland long-function cuts
  (`S7`), `wayland/e2e.rs` (`S8`), `linux/xkb.rs` (`S9`), `headless.rs` (`S10`),
  `win32/ffi.rs` (`S11`), `win32/shell.rs` + `translate` cut (`S12`),
  `win32/shell/tests.rs` (`S13`), `win32/proc.rs` + `window_proc` cut (`S14`),
  `win32/input.rs` + `translate_input`/`apply_mode` cuts (`S15`), and
  `appkit/shell.rs` (`S16`). All static move-proofs, cut-equivalence reviews,
  `rustfmt` (`fmtv`), Prettier, and repo guard checks passed; no local `cargo`
  gate was run (`low-compute` mode).
- **S17 (parked, unreviewed)** (`22bde5a5`):
  `crates/crcbl-shell/src/appkit/view.rs` split into `view/drag.rs` and
  `view/text.rs`. Needs independent review (including `super::` depth, `#[cfg]`
  imports, and Darwin rustdoc audit) before rewriting/replacing the parked
  commit.

## What is left

1. Review and finalize **S17** (`appkit/view.rs`), then complete **S18**
   (`appkit/window.rs`), **S19** (`appkit/app.rs` + `appkit/input.rs` cut),
   **S20** (`wayland_e2e.rs`), **S21** (`x11_e2e.rs`), **S22** (`win32_e2e.rs`),
   **S23** (`appkit_session.rs` + `run`/`injected_input` cuts), **S25** (idiom:
   `allow` reasons + pedantic `expect`s), and **S26** (one home).
2. **S24** (`crcbl-x11` and `headless` renames) still waits on the owner
   decision in [Splits: shell](../plan/file-splits-shell.md).
3. Update `docs/plan/file-splits-shell.md` and `docs/plan/README.md`, delete
   this backlog item, open one PR to `main`, watch CI (including `win32-ime` for
   S12/S14/S15/S22), and squash-merge when green.
