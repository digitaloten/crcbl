# Metal pull requests: nits still to fix

2026-12-27

Small findings from reviewing the Metal split pull requests. None held a merge.
Remove each as it is fixed.

From #103 (N7); its author fixes these in the N11 pull request:

- **Owed by N7:**
  `native_mesh_pipelines_are_refused_where_the_stages_were_not_granted` should
  assert that its device is of the Metal 3 family. On any other,
  `check_mesh_support` refuses first and the test passes without reaching the
  grant.
- In the device tests, `LOCATIONS` belongs in `resources.rs` and
  `whole_image_copy` in `raster.rs`, both private, not in `harness.rs`.
- `raster.rs`: "Same derivation" in the doc of `OTHER` should name `CLEAR`.
- `indirect_commands.rs`: the `self::` link definition in the doc of
  `ENCODE_ICB_MSL` is not needed.
- `device.rs`: rewrap the `SAFETY` comment that names
  `tests::harness::read_back`.
- `file-splits-native-gpu.md`: `mesh_proof.rs` "is included into that test
  module" is in the past.
- The dated baseline record quotes one crate's doctest line, and "every suite"
  in `docs/README.md` should allow for the two that were not run.

From #104 (N8), both about its entry in [the flaky tests](ci-flaky-tests.md):

- The occlusion test records 48 frames over a path of `OCCLUDERS_PATH_FRAMES`,
  which wraps around, so there is no "48-frame camera path". The grass test's
  camera is fixed and has no path.
- "Few frames report" and the drain after `wait_idle` explain the occlusion test
  only. The grass timestamp read now waits (see
  [timestamp reads gaps](gpu-query-readback-gaps.md)); other GPU tests running
  at the same time caused the grass failures (see
  [the flaky tests](ci-flaky-tests.md)).
