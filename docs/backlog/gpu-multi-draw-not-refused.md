# Multi-draw without its grant is not refused

2027-01-02

`DrawIndirect`'s docs and `Features::MULTI_DRAW_INDIRECT` say `draw_count > 1`
needs the grant, but no backend encoder refuses it without. This covers
`draw_indirect`, `draw_indexed_indirect` and `draw_mesh_tasks_indirect`. Read,
not run:

- `crcbl-vk` checks the layout and bounds (`plan_structures`) and passes the
  count to the driver. The device enables `multiDrawIndirect` only when granted,
  so the call is invalid Vulkan usage.
- `crcbl-dx12` records `ExecuteIndirect` with the count.
- `crcbl-mtl` records one indirect draw per structure.
- `crcbl-webgpu` checks the layout, and its replayer unrolls the count into one
  draw per structure (`web/engine/gpu-replay/passes.js`). It never reports the
  grant. The unroll was read for the two non-mesh verbs; the mesh one is
  refused.
- The null backend checks layout and bounds only.

The forward renderer asks for more than one draw only where the grant is present
(`EmitTail::range_limit`).

To do: a check per verb in each backend, as the count and mesh draws have, and a
seam-suite case that withholds the grant and expects the refusal. First decide
`crcbl-webgpu`: refusing there drops an unroll that works today, so the other
choice is to narrow the seam's wording to what is accepted.
