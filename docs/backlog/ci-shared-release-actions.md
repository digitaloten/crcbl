# Shared release actions: what is left to switch

2026-12-14

`ci.yml` uses `kryptic-sh/actions` v0.9.0 for the GitHub release, dependency
checks and the package channels.

- **Switch `publish-crates` to `crates-publish`, and give the rehearsal a crates
  dry run.** v0.9.0 has what was missing: `index-wait` (the script waits 7200
  s), a server-error retry that checks whether the upload landed,
  `verify: false`, and a dry run that only warns for a crate added between cuts.
  `publish-crates` still runs `tools/publish-crates.sh`.
- The shared check actions download `cargo-deny`, `cargo-audit`, `cargo-machete`
  and `cargo-nextest` every run with no cache, losing what
  `.github/actions/cargo-tool` gave against a flaky download.
- `cargo-deny` and `cargo-machete` keep their own pins (`deny.toml` is
  calibrated against 0.20.2); move to the actions' defaults once a run on them
  has been read.
- The Miri steps of the `nightly` job stay as they are: the shared `miri` action
  cannot save its cache on `main` only, which the 10 GB cache limit needs (the
  [web and CI splits](../plan/file-splits-web-and-ci.md) plan, C8, leaves them).
- **Take `kryptic-sh/actions` v0.11.1**
  (`f47631c2e0f019f28d65c517100402fb1df71e82`) in the change that prepares the
  next release: its `crates-publish` waits out crates.io's rate limit (HTTP 429)
  for up to 90 minutes. That helps only once the first item is done.
