# CI runs that still owe a verdict

2026-12-27

- [Full run on `580a533a`](https://github.com/kryptic-sh/crcbl/actions/runs/51958255107),
  started by hand, so later pushes don't cancel it. It is the full gate for
  everything up to the import reformat: the null, D3D12 and Vulkan device
  splits, the Metal and D3D12 feature grants, the timestamp tests, pull request
  102 and the reformat. Everything that ran has passed. Still owed are
  `mtl hardware e2e` (the first run of the reworded Metal refusals and of
  `the_query_slice_refuses_for_the_device_or_builds_the_object`),
  `mtl e2e forward + mesh`, and the `aarch64-apple-darwin` build, which GitHub
  cancelled without giving it a runner.
- Pages on the newest commit of `main`.

The job names above are the ones that run used.

A Mac job that ends as cancelled with no steps was never given a runner: rerun
it once its run has finished. Also unchecked: that a complete Linux job saves
the full sample shelf cache (`viewer-shelf-…`) and a later one restores it.
Delete this item once all of it is in; fix what is red before other work.
