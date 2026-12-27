# Metal command buffers: waitUntilCompleted beside the device lock

2026-12-27

`crcbl-mtl` calls `MTLCommandBuffer::waitUntilCompleted` without the device
`Mutex` in `wait_semaphores_impl` and `wait_for_query_set`, on command buffers
whose `status` and `error` are read under that lock and which other threads may
call `status`, `error` or `encodeSignalEvent:value:` on. The lock is released
because holding it across the wait would block the threads that submit and
signal. (`wait_idle_impl` and test-only `fault::Validated::drain` also call
`waitUntilCompleted` without the lock, on command buffers no other thread can
reach. The swapchain present path commits a fresh local buffer without the lock
before `state.track` takes it, under the same local-buffer rule.)

**Apple's guide, and the assumption:** Apple's archived Metal Programming Guide
says "Only one CPU thread can access a command buffer at time"
([Cmd-Submiss, archived](https://developer.apple.com/library/archive/documentation/Miscellaneous/Conceptual/MetalProgrammingGuide/Cmd-Submiss/Cmd-Submiss.html)),
which speaks against the assumption rather than settling it. `objc2-metal` 0.3.2
declares `MTLCommandQueue`, `MTLDevice`, `MTLSamplerState`,
`MTLDepthStencilState` and `MTLEvent` as `NSObjectProtocol + Send + Sync`;
`MTLCommandBuffer` is declared only `NSObjectProtocol`. The `unsafe impl Send`
and `unsafe impl Sync` on `DeviceInner` rest on this assumption, and its
`SAFETY` comment records it. `wait_semaphores_impl` made the assumption before
the query wait; `wait_for_query_set` now shares it.

What a fix needs: remove the concurrent call rather than widen the assumption.
Attach a completed handler (`addCompletedHandler:`) to each command buffer when
it is committed, waking a `Condvar` or channel from the handler, and have each
waiter block on that Rust-side signal instead of calling `waitUntilCompleted`.
The handler can run on a Metal thread, so it must take no device lock and do no
work beyond the wake. The commit and tracking order must keep a waiter from
missing a completion that arrives before it subscribes.
