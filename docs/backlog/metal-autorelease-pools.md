# Metal's autorelease pools: what is unmeasured and untested

2026-12-27

The seam now opens an autorelease pool per call that sends a Metal message (pull
request #109). The footprint, heap, proof and frame-time numbers are in the
[Metal hardware baseline](../metal-local-baseline.md). Open:

1. **Windowed runs** are unmeasured before and after. Needs peak footprint in MB
   at 1000, 5000 and 10000 frames in a window.
2. **CI never exercises the fix:** its Mac has 0 timestamp counter sets, so the
   40-set test returns early. Needs one run where the test does not skip, or a
   leak count that needs no counters.
3. **`submit` and `acquire_next_frame` pools** have no test that needs them:
   removing both still passes the 40-set test without sandbox growth. Needs a
   test that fails without them, or remove them.
4. **The object that kept the sets alive is unknown:** removing `close_open` and
   `end_render_pass` pools too failed at round 33. Needs the object named, or a
   note that it cannot be.
5. **Sandbox rose from 483 to 493 MB between 5000 and 10000 frames**, one run
   per cell. Needs about three runs per count to separate noise from growth.
6. **Render-pass `bind_group` and `push_constants`** only record state, so by
   the rule need no pool; they share one wrapper with the encoder arm. Needs one
   Mac run removing only that arm, then remove or keep it.
7. **`fault.rs` `command_buffer`, `describe` and `ValidationReport::of`** sit
   inside a seam call's pool for every production caller; removing them deletes
   two `_inner` helpers and changes which calls drain. Needs one Mac run first.
