# Metal's autorelease pools: what is unmeasured and untested

2026-12-28

The seam opens an autorelease pool for most calls that send a Metal message; the
four create calls for shader modules and pipelines have none (pull request
#109). The footprint, heap, proof, CI timing and frame-time numbers are in the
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
6. **Record-only wrappers that open a pool:** `bind_group` and `push_constants`
   only record state in a render pass and open one because they share a wrapper
   with the encoder arm; `bind_index_buffer`, `draw_indirect`,
   `draw_indexed_indirect` and `draw_mesh_tasks_indirect` open one too although
   their `_impl` only record state and has no encoder arm. By the rule they need
   none. Needs one Mac run removing these arms, then remove or keep them.
7. **`fault.rs` `command_buffer`, `describe` and `ValidationReport::of`** sit
   inside a seam call's pool for every production caller; removing them deletes
   two `_inner` helpers and changes which calls drain. Needs one Mac run first.
8. **The four create calls' kept memory is only partly measured:** about 0.5 KiB
   (up to 1.5 KiB for a new source) stays per module or pipeline with validation
   off, and 1 to 38 KiB with CI's validation, until the thread ends or an outer
   pool drains. Mesh pipelines are unmeasured because GitHub's Mac has no
   MESH_SHADER and need an M3 Pro. Start-up pipeline jobs run without a pool
   too: `pipeline_batch.rs` builds its `crcbl_jobs::Pool` per batch, so its
   worker threads end with the batch, while the calling thread, which also runs
   jobs, keeps its temporaries until the thread ends or an outer pool drains.
9. **The cause of the slowdown is only narrowed:** Experiment 3 on 2026-12-30
   ([baseline](../metal-local-baseline.md)) settled that it needs validation (no
   pools 22.5 s against all pools 22.0 s with validation off), that the graphics
   and compute create pools cost most (138.5 s and 176.0 s against all pools
   234.5 s), that the shader module pool costs little (226.0 s, 8.5 s saved),
   and that removing all four matches the pool-less base (108.0 s against 112.0
   s). Open: the validation-layer object or mechanism the drain releases, and
   `create_mesh_pipeline`'s share, which macos-15 does not exercise and needs a
   Metal 3 Mac.
10. **The M3 Pro timing with validation on is open:** the slowdown and the fix
    were timed only on macos-15 GitHub runners; the M3 Pro frame times in the
    baseline are with validation off.
