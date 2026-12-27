# Speed up CI: Pages sets the push cycle

2026-10-20

Asked by the owner. CI took 21–28 minutes over the runs of 2026-10-31, the Metal
suites last in each; Pages took 51–72. A heavy demo's time is SwiftShader frame
cost, and the same share varies up to 2.5× between runs; the slow host drawn
most often was an EPYC 7763.

Jobs have since been grouped ([CI notes](../ci.md)), Pages demos into rows of
several. The rows were balanced by adding each share's times over the Pages runs
of 2026-12-27; no grouped run has been timed. Left:

- **Read the grouped runs:** each CI job's and demo row's time against its
  `timeout-minutes`, and rebalance the rows from them.
- **puppet's `E` share is the floor** (27–39 minutes, most of it three
  queued-input cases of about 7 minutes each). Split those into a share of their
  own, or cut beats per case.
- **shard's `C,D` share** is next; going lower means making shard's C blocks
  separately selectable, or cheaper.
- **Measure one demo with a smaller `--window-size`** in
  `web/tools/browser-e2e.mjs`, to learn whether SwiftShader is fragment-bound.
  Shrinking it for good moves every pixel-count threshold, so that is the
  owner's call once there is a figure.
- **No share runs H or I without F**, so whether I's teardown checks hold on a
  page F did not reload is unverified.
- **The Metal suites are slow**, mostly under Metal's validation (the render
  suites took 22 minutes and forward and mesh 28 in run 51259064782), and they
  now run one after another. Most of a test's cost there is opening devices and
  building pipelines; what is left to cut are the per-path equivalence and grass
  tests, whose scenes are the goldens'. A matched before/after run would say
  what the probe cut saved.
- **Measure the Metal steps under strict validation:** record each `mtl-e2e`
  step's time against its cap, the `macos` hardware step's time and
  `pages.yml`'s "Hold the browser's pixels against Metal's" step, now that every
  step asserts API errors and shader faults are fatal. The 2026-12-27 trial
  before that took 50 of `mtl-e2e`'s 110 minutes.
- **The driver enforces no bound of its own,** so a hung demo and a slow one are
  the same red, the share's cap in `pages.yml`.
- A `--groups` run that checks nothing past C's opening prints the shell's
  generic "at least one failed" after the driver's own reason.
- The apt mirror fallback in `.github/actions/apt-packages` (cold cache,
  stalling mirror) has not been seen to run on CI.
- A dispatch is faster only if it names its jobs (`-f jobs=…`).
- **A manual Pages run can put an older site over a newer one:** a push no
  longer cancels it, so on an older commit it can finish last, and the site
  stays old until the next deploy. `deploy` should refuse a commit older than
  the live one; comparing with `main`'s tip would be wrong, since docs-only
  pushes move `main` without deploying.
- **The repeated `[profile.ci]` overrides and `slow-timeout` may be unneeded.**
  nextest's
  [per-test-overrides page](https://nexte.st/docs/configuration/per-test-overrides/#override-precedence),
  "Override precedence", says each setting is checked in the selected profile's
  overrides, then those of the profiles it inherits from, and last in
  `profile.default.overrides`, and every custom profile inherits from `default`.
  `.config/nextest.toml` repeats the ci overrides and `slow-timeout` because its
  comments say profiles do not inherit them; check each setting under
  `--profile ci` before removing a copy.

[Two calls](ci-speed-calls.md) wait on the owner. Ideas not taken:
[CI notes](../ci.md).
