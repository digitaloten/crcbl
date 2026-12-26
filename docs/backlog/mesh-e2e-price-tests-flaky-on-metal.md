# Two mesh_e2e price tests are flaky on Metal in the full suite

2026-12-26

Both tests assert an ordering between two sampled medians of one path, and in
the full suite they can compare different subsets of it (M3 Pro, 2026-12-26):

- `occlusion_price::the_price_of_occlusion_culling_behind_walls` failed once on
  `f7628a86`: "the culling renderer drew 132.1 instances a frame and the plain
  one 129.4 over the same path, hiding 297". Alone it passed 12 of 12 on
  `4d20549c` and on `f7628a86`, each time with 58.7 against 151.3 over 48
  reported frames. In the full suite only 4 to 8 frames are reported, and the
  averages range from 33 to 185 (culled) and 91 to 265 (plain) across
  `6f162f89`, `4d20549c` and `f7628a86`. It passed in all of 5 more full suites
  on each of the last two.
- `grass::the_price_of_the_blade_passes` failed 1 of 5 full suites on each of
  `4d20549c` and `f7628a86`; the message on `f7628a86`: "3.692417 ms with every
  blade near and 19.555125 ms with every blade far".

**Why it can differ:** both helpers submit the loop's frames back to back and
call `PassStats::record(timers.latest())` each iteration; `PassStats::record`
ignores an empty report and a report for a frame id already recorded, and
neither helper reads or records the timer ring again after `device.wait_idle()`.
`grass_prices` also ignores `record`'s return, so a slow GPU can leave most of
the 48 frames unrecorded while a fast one reports all of them. `occlusion_price`
additionally reads `renderer.cull_stats()` into `row.reported` and averages
drawn and hidden instances over distinct reported frames; the culling and plain
rows can report different frames of the 48-frame camera path, so the averages
compare different samples of `OCCLUDERS_PATH_FRAMES`.

**HYPOTHESIS, not proven:** the suite's parallel load is why few frames report.

**What a fix would take:** read both helpers end to end and make the measured
population identical: drain and record every remaining resolved timer report
after `wait_idle` (or wait for each frame's report before moving on), and tie
each cull-stats sample to the path index of the frame that produced it so both
rows average the same indices — or assert over matched per-frame pairs. Do not
fix it in N11.
