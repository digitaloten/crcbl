# Known issues

Faults in software we depend on and cannot fix here: compilers, linkers,
drivers, operating systems, CI runners. Each entry says what is affected, what
it looks like, what causes it, how to avoid it, where it stands upstream, and
what lets us delete the entry. Work of ours that follows from one is a
[backlog](backlog/README.md) item.

## `rust-lld` 22 corrupts its heap when its CPU affinity grows

- **Affects:** Rust 1.98.1 (lld 22.1.8) on Linux.
- **Looks like:** a link that fails at random, on any crate, with
  `realloc(): invalid pointer` or a segmentation fault in `rust-lld`.
- **Cause:** lld reads the CPUs it may use three times per link. It sizes
  per-thread vectors (`relocsVec`) from an earlier read and indexes them by the
  threads started after the last, so a process whose CPU mask is widened in
  between writes past their end. Seen on 2026-12-26 in three workspace test
  builds, while gatr 0.2.0 was moving running jobs between CPUs; that the two
  met is inferred.
- **Reproduced** the same day by faking the CPU count, two for the first two
  reads and the real one after: 10 crashes in 10 links with lld 22.1.8, none in
  10 with `--threads=8`, and none in 10 with lld 23.1.1.
- **Avoid it:** don't widen the CPU mask of a running build (gatr 0.3.0 no
  longer does), or pass `-Wl,--threads=8` to the linker.
- **Upstream:** fixed in lld 23, which gives each worker its own index below the
  count it sized the vectors with. Rust 1.99.0 ships it.
- **Delete when** the toolchain pin is 1.99.0 or later
  ([backlog](backlog/tooling-rust-1-99.md)).

## radv loses the device on the mesh path on RDNA2

- **Affects:** Mesa 26.2.6's radv on the integrated Raphael GPU (RDNA2).
  `crcbl-vk` also matches NAVI21–24, VANGOGH (Steam Deck) and REMBRANDT, none of
  them ever run.
- **Looks like:** `quarry --headless --backend vk --force-geometry mesh-shader`
  hangs the GPU and loses the device (`VK_ERROR_DEVICE_LOST`) after two frames.
- **Cause:** not found. Reported by EW and reproduced. Usage is inside every
  reported limit, and withholding only the task stage still hung (not re-run).
- **Avoid it:** `crcbl-vk`'s `quirks::radv_rdna2_family` withholds mesh shading
  there; `CRCBL_VK_MESH_ON_RDNA2=1` turns that off. Without the override,
  `vk_e2e`'s mesh tests fail by design on such a device. `vk_e2e` ignores
  `CRCBL_ADAPTER`; pick the GPU with `MESA_VK_DEVICE_SELECT`.
- **Upstream:** not reported.
- **Delete when:** unknown, retry at the next Mesa upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).

## NVIDIA's Wayland WSI crashes with a device per window

- **Affects:** NVIDIA 615.78 (MX550), Linux under Wayland.
- **Looks like:** a segfault in the second presenter's `vkDestroySwapchainKHR`,
  once the first device and instance are gone.
- **Cause:** the call goes through a null pointer. Why is unknown.
- **Avoid it:** share one device between windows with
  `crcbl_app::present::SharedGpu`. Windows on displays of different GPUs cannot
  share.
- **Upstream:** not reported to NVIDIA.
- **Delete when:** unknown, retry at the next upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).

## AMD Windows Vulkan does not show a query copy to a transfer barrier

- **Affects:** AMD's Windows Vulkan driver 25.10.36 (RX 7900 XTX). No later
  driver was tried.
- **Looks like:** what `vkCmdCopyQueryPoolResults` wrote is not visible after a
  `COPY`/`TRANSFER_WRITE` barrier; the buffer holds what it held before.
- **Cause:** unknown. That the driver copies with a compute dispatch is
  inferred, from a `COMPUTE_SHADER`/`SHADER_WRITE` source scope also working.
- **Avoid it:** `crcbl-vk`'s `resolve_query_set` adds an all-commands barrier.
- **Upstream:** not reported.
- **Delete when:** unknown, retry at the next upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).

## AMD Windows Vulkan mistranslates a subscript into a static table

- **Affects:** AMD's Windows Vulkan driver 25.10.36 (RX 7900 XTX). No later
  driver was tried.
- **Looks like:** the shadow cascade view's blend band is drawn in nearly the
  near cascade's colour, after an unrelated edit to the code around
  `cascade_tint`.
- **Cause:** a runtime subscript into `cascade_tint`'s static table was
  mistranslated; inferred from constant subscripts fixing it. Lavapipe, D3D12 on
  the same GPU and the same driver under GPU-assisted validation drew the blend.
- **Avoid it:** `mesh.slang` reads the table by constant subscripts only
  (`2ac4b17e`).
- **Upstream:** not reported.
- **Delete when:** unknown, retry at the next upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).

## AMD Windows Vulkan loses counts when a statistics pool is reset beside its passes

- **Affects:** AMD's Windows Vulkan driver 25.10.36 on the RX 7900 XTX and
  25.10.42 on the Raphael iGPU. No later driver was tried.
- **Looks like:** passes' statistics queries read as never written when the pool
  was reset in the same command buffer as the passes.
- **Cause:** that the reset lands after some of the first passes' queries is
  inferred.
- **Avoid it:** `crcbl_frame::timing` resets a frame ahead.
- **Upstream:** not reported.
- **Delete when:** unknown, retry at the next upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).

## AMD D3D12 counts nothing after a draw through an amplification stage

- **Affects:** AMD's D3D12 driver 25.10.36 (RX 7900 XTX) and 25.10.42 (Raphael).
- **Looks like:** every statistics query begun after such a draw reads zeros for
  the rest of the command list. WARP counts them.
- **Cause:** unknown. `a_pass_counted_after_a_mesh_draw_in_the_same_list` shows
  it.
- **Avoid it:** `crcbl-dx12` marks those counts void.
- **Upstream:** not reported.
- **Delete when:** unknown, retry at the next upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).

## The Vulkan validation layer crashes on Windows

- **Affects:** the validation layer of Vulkan SDK 1.4.357 on Windows (RX 7900
  XTX). Another SDK's layer is untried (not checked since 2026-11-04).
- **Looks like:** `apps/viewer`'s lib tests fault in the layer's mimalloc
  (`mi_thread_init` from `threadsafety::RegisterCurrentThread`) on a
  `crcbl_jobs` worker, in 7 of 12 runs with validation on and none without.
- **Cause:** unknown. Guess, unchecked: threads older than the layer's DLL.
- **Avoid it:** locally, run that suite with `CRCBL_VK_VALIDATION=0`.
- **Upstream:** not reported to Khronos.
- **Delete when:** unknown, retry at the next SDK upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).

## lavapipe faults in JIT code on Zen 3 runners

- **Affects:** lavapipe on Windows (CI's pinned `lavapipe-x64-26.1.5`) on EPYC
  7763 (Zen 3) runners; seen 2026-10-23.
- **Looks like:** `every_declared_capability_behaves_the_way_it_was_declared`
  aborts with `0xc0000005`, an access violation, in
  `exercise_stencil_reference`.
- **Cause:** seen: an exception handler put the violation in llvmpipe's
  JIT-compiled code, reading `0xffffffffffffffff`; both EPYC 7763 hosts crashed
  and both EPYC 9V45 (Zen 5) hosts passed. Inferred: the earlier passes (under
  `cdb` and with checkpoints on CI, and on an RX 7900 XTX desktop) were on
  AVX-512 hosts, where LLVM takes another vector path. Unsettled: whether crcbl
  hands the draw something only that path dereferences, or llvmpipe miscompiles;
  the validation layer reports nothing.
- **Avoid it:** CI's `windows` job leaves that test out of its HAL seam suite.
- **Upstream:** not reported.
- **Delete when:** unknown, retry at the next Mesa upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).

## AMD Windows Vulkan keeps only twenty devices alive

- **Affects:** AMD's Windows Vulkan driver 25.10.36 (RX 7900 XTX), measured
  2026-10-02. D3D12 on the same adapter kept 64 alive.
- **Looks like:** with more than twenty devices at once, frames of one colour
  with no error, or `ERROR_DEVICE_LOST` from `vkQueueSubmit2`.
- **Cause:** every device past twenty is lost. Why is unknown; queues and memory
  were ruled out.
  [The runs](ci.md#more-than-twenty-vulkan-devices-at-once-lose-the-rest-2026-10-02).
- **Avoid it:** the `gpu` test group in `.config/nextest.toml`.
- **Upstream:** not known to be reported.
- **Delete when:** unknown, retry at the next upgrade
  ([backlog](backlog/driver-bugs-to-report.md),
  [lost devices](backlog/gpu-lost-device-gaps.md)).

## AMD Windows Vulkan reads a lost device's timeline as `u64::MAX`

- **Affects:** AMD's Windows Vulkan driver 25.10.36 (RX 7900 XTX).
- **Looks like:** after a device is lost, `vkGetSemaphoreCounterValue` answers
  `VK_SUCCESS` with `u64::MAX`, so a readback copies memory the GPU never wrote.
  `vkDeviceWaitIdle` answers `VK_SUCCESS` too, which the specification's "Lost
  Device" section allows.
- **Cause:** unknown. Whether the value is allowed is unclear: the
  specification's text for `vkGetSemaphoreCounterValue` doesn't mention a lost
  device.
  [How it was found](ci.md#more-than-twenty-vulkan-devices-at-once-lose-the-rest-2026-10-02).
- **Avoid it:** `crcbl-vk`'s `retire_reading` takes a retire timeline past the
  last submission as `DeviceLost`.
- **Upstream:** not known to be reported.
- **Delete when:** unknown, retry at the next upgrade
  ([backlog](backlog/driver-bugs-to-report.md),
  [lost devices](backlog/gpu-lost-device-gaps.md)).

## D3D12 device creation fails now and then under concurrency

- **Affects:** Windows on an RX 9060 XT, driver 32.0.32031.5009, debug layer off
  (2026-12-26).
- **Looks like:** `D3D12CreateDevice` fails with `DXGI_ERROR_DEVICE_REMOVED` or
  `E_OUTOFMEMORY` with 12 `crcbl-dx12` device tests at a time, never in 40
  rounds with 4 or 1.
- **Cause:** the failure is in `D3D12CreateDevice` itself; whether the driver,
  the runtime or a resource limit is behind it is unknown, and nothing between 4
  and 12 was measured.
  [CI notes](ci.md#more-than-twenty-vulkan-devices-at-once-lose-the-rest-2026-10-02).
- **Avoid it:** the `d3d12-device` test group in `.config/nextest.toml`.
- **Upstream:** not known to be reported.
- **Delete when:** unknown, retry at the next upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).

## NVIDIA segfaults creating the 43rd Vulkan device

- **Affects:** NVIDIA 615.78 (MX550) on Linux (2026-10-22, one process,
  validation off). ANV and lavapipe each held 64, the probe's cap.
- **Looks like:** a segfault inside `vkCreateDevice` on the 43rd device.
- **Cause:** unknown.
  [CI notes](ci.md#more-than-twenty-vulkan-devices-at-once-lose-the-rest-2026-10-02).
- **Avoid it:** nothing in the code does; don't hold that many devices.
- **Upstream:** not known to be reported.
- **Delete when:** unknown, retry at the next upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).

## The Vulkan loader races device naming against driver unloading

- **Affects:** Vulkan loader 1.4.341 with Mesa 26.0.8 llvmpipe and the Khronos
  validation layer, two instances in one process (2026-11-04).
- **Looks like:** a `SIGSEGV` in `apps/viewer`'s lib tests, inside
  `vkSetDebugUtilsObjectNameEXT` while another thread is in
  `vkEnumeratePhysicalDevices`.
- **Cause:** seen under gdb: the two calls, and the crash in the loader's
  terminator. Inferred: the re-scan rewrites the instance list the terminator
  walks
  ([CI notes](ci.md#vk-e2e-lavapipe-segfaulted-once-in-viewers-lib-tests-2026-08-29)).
- **Avoid it:** `crcbl-vk`'s `loader` module serialises the calls.
- **Upstream:** not known to be reported.
- **Delete when:** unknown, retry at the next upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).

## macOS 26 paravirtual GPU breaks sampling under shader validation

- **Affects:** GitHub's hosted macOS 26 runner (Apple Paravirtual GPU), seen
  2026-09-10. Not the hosted macOS 15, nor an M3 Pro on macOS 26.5.2.
- **Looks like:** with Metal shader validation on, a valid sampled texture
  reports a usage-flag mismatch and reads zero.
- **Cause:** unknown. It is not crcbl's: a standalone Swift control without
  crcbl fails the same way
  ([control](metal-local-baseline.md#hosted-shader-validation-control)).
- **Avoid it:** CI runs the Metal renderer suites on macOS 15, in `mtl-e2e`.
- **Upstream:** not known to be reported.
- **Delete when:** unknown, retry at the next runner image upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).

## macOS 15 hosted driver aborts on indirect command buffers

- **Affects:** GitHub's hosted macOS 15 runner, seen 2026-09-10.
- **Looks like:** three `crcbl-mtl` hardware probes abort inside
  `IOGPUMetalResource` initialization.
- **Cause:** not diagnosed. That it is the hosted driver is inferred: the same
  probes passed in a separate job on macOS 26
  ([baseline](metal-local-baseline.md#hosted-shader-validation-control)).
- **Avoid it:** CI runs the Metal hardware probes on macOS 26, in `macos`.
- **Upstream:** not known to be reported.
- **Delete when:** unknown, retry at the next runner image upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).

## WARP removes the device on a mesh pipeline with no pixel shader

- **Affects:** WARP: the OS's `10.0.26100.9278`, and the redistributable 1.0.20,
  where the removal was seen before the trigger was known.
- **Looks like:** the device is removed by a mesh pipeline with a null pixel
  shader, with or without an amplification stage.
- **Cause:** seen: the null pixel shader is the trigger, isolated on the OS WARP
  `10.0.26100.9278` (2026-09-22), and the same pipeline draws with a real pixel
  shader. Inferred: the same cause on 1.0.20, and that the defect is WARP's,
  which the
  [diagnosis](backends.md#deferred--dx12-mesh-shading-warp-needs-a-pixel-shader-one-amd-driver-culls-everything)
  leaves open.
- **Avoid it:** `crcbl-dx12` gives such a pipeline a stand-in pixel shader on a
  software adapter.
- **Upstream:** not known to be reported.
- **Delete when:** unknown, retry at the next WARP upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).

## A Pages runner's GPU process fails to start

- **Affects:** the Pages browser gate on GitHub's Ubuntu runner, recorded once,
  at `ce253ad` (2026-08-14).
- **Looks like:**
  `VerifyExtensionsPresent: Extension not supported: VK_KHR_surface`,
  `eglInitialize Vulkan failed with error EGL_NOT_INITIALIZED`,
  `Exiting GPU process due to errors during initialization`.
- **Cause:** inferred to be the runner image's ANGLE/Vulkan stack: the next
  commit's run passed with nothing the gate touches changed
  ([CI notes](ci.md#the-pages-browser-gate-fails-on-the-runners-gpu-stack-not-on-the-code)).
- **Avoid it:** none known; nobody tried a rerun.
- **Upstream:** not known to be reported.
- **Delete when:** unknown, retry at the next runner image upgrade
  ([backlog](backlog/driver-bugs-to-report.md)).
