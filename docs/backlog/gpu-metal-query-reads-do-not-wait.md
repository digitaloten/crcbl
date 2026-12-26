# Metal timestamp reads do not wait for the GPU

2026-12-27

`Device::query_results` on `crcbl-mtl` reads a query set without waiting for the
submissions that name it. Neither `query_results_impl` nor
`resolve_counters_into` waits, and a sample that has not been written reads as
zero. `crcbl-vk` (`wait_for_query_set`) and `crcbl-dx12` wait, and the doc of
`query_results` in `crcbl-hal` promises the wait only for those two.

Nothing throttles an offscreen ring, so `PassTimers` can read a slot whose frame
the GPU has not finished. On Vulkan the same loop got the values of the slot's
previous frame, and the per-pass timings came out bimodal; the comment in
`wait_for_query_set` has the measurement.

**Not proven on Metal.** It is the likelier reason that
`grass::the_price_of_the_blade_passes` failed in 1 of 5 full `mesh_e2e` runs on
an M3 Pro, before and after `device.rs` was split. Until it is settled, treat
Metal pass timings from an offscreen loop as unreliable.

What it takes:

- Show it first, on a Mac that samples timestamps: read a set straight after
  submitting long GPU work, and compare with a read after `wait_idle`.
- Wait as the other two backends do, without the state lock, then resolve the
  handle again. A visibility (occlusion) set needs the same.
- Update the doc of `query_results` in `crcbl-hal`, and
  [the timestamp item](gpu-query-readback-gaps.md).
- Run the two `mesh_e2e` price tests several times in the full suite.
