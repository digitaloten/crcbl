# Metal baseline run — 2026-12-26

B1 of the [Metal plan](plan/metal.md), run on `6f162f89` on 2026-12-26 from
20:40:12 to 20:48:20 PHT, overall exit 0.

## Environment

- Apple M3 Pro, macOS 26.7.1 (25G241)
- Xcode 27.2 (27B52)
- Apple metal version 32023.922 (metalfe-32023.922.4)
- rustc 1.98.1 (48a229cea 2026-09-01); cargo-nextest 0.9.154 (9849ad241
  2026-12-14)
- Counter sets: only `timestamp` (`GPUTimestamp`); `statistic` and
  `stageutilization` are absent.

## Steps

Every step exited 0.

| Step            | Summary                                                                                                                                          |
| --------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| fmt             |                                                                                                                                                  |
| msl             | `msl test run: 52 files compiled, failed=0`                                                                                                      |
| clippy          |                                                                                                                                                  |
| clippy-ui       |                                                                                                                                                  |
| build-nodefault |                                                                                                                                                  |
| doc             |                                                                                                                                                  |
| doctest         | `test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s` (one line per crate; the last recorded; 0 tests) |
| host            | `Summary [ 116.493s] 11558 tests run: 11558 passed (1 slow), 584 skipped`                                                                        |
| mtl-hw          | `Summary [   1.206s] 76 tests run: 76 passed, 124 skipped`                                                                                       |
| mtl-mesh        | `Summary [   0.342s] 7 tests run: 7 passed, 200 skipped`                                                                                         |
| render          | `Summary [   7.634s] 105 tests run: 105 passed, 0 skipped`                                                                                       |
| seam-withhold   | `Summary [   0.078s] 1 test run: 1 passed, 31 skipped`                                                                                           |
| hal-seam        | `Summary [   0.852s] 32 tests run: 32 passed, 0 skipped`                                                                                         |
| draw-gen        | `Summary [   0.816s] 20 tests run: 20 passed, 0 skipped`                                                                                         |
| sprite          | `Summary [   0.309s] 19 tests run: 19 passed, 0 skipped`                                                                                         |
| tiling          | `Summary [   2.342s] 2 tests run: 2 passed, 0 skipped`                                                                                           |
| gltf            | `Summary [   0.119s] 3 tests run: 3 passed, 0 skipped`                                                                                           |
| forward         | `Summary [   3.385s] 55 tests run: 55 passed, 0 skipped`                                                                                         |
| mesh            | `Summary [  16.223s] 123 tests run: 123 passed, 0 skipped`                                                                                       |
| lantern         | `Summary [   3.861s] 8 tests run: 8 passed, 0 skipped`                                                                                           |
| quarry          | `Summary [  11.518s] 25 tests run: 25 passed, 0 skipped`                                                                                         |
| alcove          | passed, no count printed                                                                                                                         |

## Not run

`appkit_session`, `run-metal-stage-link.sh`, and B1's checks by eye (the grid
floor and the sparks effects).
