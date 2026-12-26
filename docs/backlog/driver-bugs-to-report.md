# Driver bugs to report upstream

2026-10-22

The faults are in [known issues](../known-issues.md); this is the work we still
owe on them.

- **The
  [radv RDNA2 hang](../known-issues.md#radv-loses-the-device-on-the-mesh-path-on-rdna2):**
  find the trigger (`RADV_DEBUG=hang`, a minimal repro), report it to Mesa, and
  recheck after each Mesa upgrade. NAVI21–24, VANGOGH and REMBRANDT are matched
  but never run.
- **The
  [lavapipe Zen 3 fault](../known-issues.md#lavapipe-faults-in-jit-code-on-zen-3-runners):**
  a minimal stencil-reference draw on a `D32FloatS8Uint` target on Zen 3 decides
  whether it is ours or llvmpipe's. Reporting to Mesa needs the owner's say-so.
- **The
  [validation layer crash](../known-issues.md#the-vulkan-validation-layer-crashes-on-windows):**
  another SDK's layer is untried (not checked since 2026-11-04). Reporting it to
  Khronos needs the owner's say-so.
- **Retry these on a newer version:**
  - drivers: the
    [query copy](../known-issues.md#amd-windows-vulkan-does-not-show-a-query-copy-to-a-transfer-barrier),
    the
    [static table subscript](../known-issues.md#amd-windows-vulkan-mistranslates-a-subscript-into-a-static-table),
    the
    [statistics reset](../known-issues.md#amd-windows-vulkan-loses-counts-when-a-statistics-pool-is-reset-beside-its-passes),
    [twenty devices](../known-issues.md#amd-windows-vulkan-keeps-only-twenty-devices-alive),
    the
    [lost device's timeline](../known-issues.md#amd-windows-vulkan-reads-a-lost-devices-timeline-as-u64max),
    AMD D3D12's
    [statistics after an amplification stage](../known-issues.md#amd-d3d12-counts-nothing-after-a-draw-through-an-amplification-stage),
    [D3D12 creation under concurrency](../known-issues.md#d3d12-device-creation-fails-now-and-then-under-concurrency),
    and NVIDIA's
    [Wayland WSI crash](../known-issues.md#nvidias-wayland-wsi-crashes-with-a-device-per-window)
    and
    [43rd device](../known-issues.md#nvidia-segfaults-creating-the-43rd-vulkan-device);
  - the loader: the
    [race](../known-issues.md#the-vulkan-loader-races-device-naming-against-driver-unloading);
  - runner images:
    [macOS 26 shader validation](../known-issues.md#macos-26-paravirtual-gpu-breaks-sampling-under-shader-validation),
    [macOS 15 indirect command buffers](../known-issues.md#macos-15-hosted-driver-aborts-on-indirect-command-buffers)
    and the
    [Pages GPU process](../known-issues.md#a-pages-runners-gpu-process-fails-to-start);
  - WARP: the
    [mesh pipeline with no pixel shader](../known-issues.md#warp-removes-the-device-on-a-mesh-pipeline-with-no-pixel-shader).
- **The next shader rebuild:** make the comment of `cascade_tint` in
  `mesh.slang` name the
  [static table subscript](../known-issues.md#amd-windows-vulkan-mistranslates-a-subscript-into-a-static-table)
  entry.
- **The owner's decision** on which faults to report upstream. None is known to
  be reported.
