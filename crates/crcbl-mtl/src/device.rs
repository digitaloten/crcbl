//! [`MetalDevice`]: one `MTLDevice`, its queue, and its resource tables.
//!
//! # What is implemented, and what is still refused
//!
//! Buffers, images, image views and samplers are created, destroyed and looked
//! up here through generational handles; command encoding, pipelines, bind
//! groups and the swapchain have modules of their own. What the backend does
//! not do refuses with [`HalError::Unsupported`] whose `what` says what is
//! missing, in the same voice `MetalInstance` established. Nothing here is a
//! stub that reports success.
//!
//! # One lock over every table
//!
//! The seam takes `&self` everywhere so a device can be shared behind an `Arc`,
//! which means a backend owes its own interior synchronisation. This one uses a
//! single [`Mutex`] over all the pools, which is the same call the Vulkan
//! backend made and for the same reason: the traffic is a few dozen operations
//! per frame, and a lock-per-table scheme has a deadlock-ordering problem to
//! design before it has a contention problem to solve.
//!
//! # There is no deletion queue here, and that is not an oversight
//!
//! `crcbl-vk` parks every destroyed object on a timeline-keyed retire queue,
//! because `vkDestroyBuffer` while the GPU is reading is undefined behaviour.
//! Metal does not have that hazard: an `MTLCommandBuffer` retains every
//! resource it references, so releasing the last handle to a buffer the GPU is
//! still reading frees it *after* the command buffer completes, not during.
//! `destroy_*` therefore drops the `Retained` and is done. When the command
//! slice adds `commandBufferWithUnretainedReferences` — the opt-out — it
//! reintroduces the hazard and must reintroduce the queue with it.

use std::collections::VecDeque;
use std::sync::{
    Arc,
    Mutex,
    MutexGuard,
    Once,
};
use std::time::{
    Duration,
    Instant,
};

use crcbl_core::{
    Handle,
    Pool,
};
use crcbl_hal::{
    AcquiredFrame,
    BackendKind,
    BindGroupDesc,
    BindGroupEntry,
    BindGroupHandle,
    BindGroupLayoutDesc,
    BindGroupLayoutHandle,
    BufferDesc,
    BufferHandle,
    BufferUsage,
    Capability,
    CommandBufferHandle,
    CommandEncoder,
    CommandEncoderDesc,
    ComputePipelineDesc,
    ComputePipelineHandle,
    Device,
    DeviceCaps,
    DeviceDesc,
    DisplayTiming,
    Features,
    Format,
    GraphicsPipelineDesc,
    GraphicsPipelineHandle,
    HalError,
    ImageDesc,
    ImageHandle,
    ImageType,
    ImageViewDesc,
    ImageViewHandle,
    MemoryLocation,
    PipelineLayoutDesc,
    PipelineLayoutHandle,
    PresentInfo,
    QueryKind,
    QuerySetDesc,
    QuerySetHandle,
    QueueHandle,
    QueueKind,
    ReadbackDesc,
    ReadbackHandle,
    ReadbackState,
    SamplerDesc,
    SamplerHandle,
    SemaphoreDesc,
    SemaphoreHandle,
    SemaphoreKind,
    SemaphoreWait,
    ShaderModuleDesc,
    ShaderModuleHandle,
    SubmitInfo,
    Support,
    SurfaceError,
    SwapchainDesc,
    SwapchainHandle,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{
    NSError,
    NSRange,
    NSString,
    NSUInteger,
};
use objc2_metal::{
    MTLArgumentBuffersTier,
    MTLBuffer,
    MTLCommandBuffer,
    MTLCommandBufferStatus,
    MTLCommandQueue,
    // The four `pack_pipeline` needs, and nothing else: this device compiles
    // one internal kernel — `crcbl_mtl::indirect_count`'s — and every other
    // pipeline in this backend is built by `crcbl_mtl::pipeline`.
    MTLComputePipelineDescriptor,
    MTLComputePipelineState,
    // The counter-sampled query kinds: the descriptor `create_query_set` fills,
    // the buffer it gets back, the domain and code a refusal carries, and the
    // storage mode that makes `resolveCounterRange:` legal on the result.
    MTLCounterErrorDomain,
    MTLCounterSampleBuffer,
    MTLCounterSampleBufferDescriptor,
    MTLCounterSampleBufferError,
    MTLDepthStencilState,
    MTLDevice,
    MTLEvent,
    MTLLibrary,
    MTLPipelineOption,
    MTLResource,
    MTLSamplerDescriptor,
    MTLSamplerState,
    MTLSharedEvent,
    MTLStorageMode,
    MTLTexture,
    MTLTextureDescriptor,
};

use crate::command::MetalCommandEncoder;
use crate::conv;
use crate::instance::{
    AdapterRecord,
    InstanceInner,
    next_owner_id,
};

/// Largest anisotropy `MTLSamplerDescriptor::maxAnisotropy` accepts.
///
/// Fixed by the Metal API rather than by any device — the property is
/// documented as taking a value in `1...16` and Metal raises outside it — which
/// is why it is a constant here and why
/// [`Limits::max_sampler_anisotropy`](crcbl_hal::Limits::max_sampler_anisotropy)
/// reports it wherever `SAMPLER_ANISOTROPY` is granted.
pub(crate) const MAX_SAMPLER_ANISOTROPY: f32 = 16.0;

/// Why a [`QueryKind::Timestamp`] set is refused on a device that has one.
///
/// [`Device::supports`] and [`Device::create_query_set`] are gated on the same
/// flag, and only `supports` says what the flag takes.
///
/// **This is now a device answer rather than a blanket one.** The set is built
/// where the device can carry it — an `MTLCounterSampleBuffer` over
/// `MTLCommonCounterSetTimestamp`, sampled at the boundaries a pass descriptor's
/// `sampleBufferAttachments` name. What a device can withhold is either half,
/// and `crate::adapter`'s `features_of` asks for both before reporting
/// [`Features::TIMESTAMP_QUERY`](crcbl_hal::Features::TIMESTAMP_QUERY): the
/// counter set has to be in `MTLDevice::counterSets`, because
/// `MTLCounterSampleBufferDescriptor::setCounterSet:` takes one, *and*
/// `supportsCounterSampling:` has to answer yes at
/// [`TIMESTAMP_SAMPLING_POINT`](crate::adapter::TIMESTAMP_SAMPLING_POINT),
/// because that is where the seam's two timestamps go and Metal documents a
/// sample index set on a device without it as failing render-pass creation.
///
/// The Mac this backend's CI runs on withholds both — `counterSets=0` and
/// `AtStageBoundary=false`, measured by `crate::adapter`'s
/// `a_device_reports_its_counter_sampling_gpu_families_and_timestamp_correlation`
/// — so this is what it reports, and every path degrades rather than lying. A
/// device also lacks the flag where its caller did not ask for it, so the
/// refusal names the flag and gives no reason.
const WITHOUT_TIMESTAMP_QUERY: &str = "timestamp queries on a device without TIMESTAMP_QUERY";

/// Why a [`QueryKind::PipelineStatistics`] set is refused on a device that has
/// one.
///
/// The sibling of [`WITHOUT_TIMESTAMP_QUERY`], and **one term shorter on
/// purpose**: this kind is gated on the counter set alone. Nothing in
/// [`crcbl_hal::CommandEncoder`] can cause a statistics query to be *sampled* —
/// [`PassTimestampWrites`](crcbl_hal::PassTimestampWrites) names timestamps and
/// there is no other query verb — so no line of this crate asks
/// `supportsCounterSampling:` on this kind's behalf, and gating it on an answer
/// nothing reads would be a check that decides nothing. [`Device::supports`]
/// says what the capability does and does not claim.
const WITHOUT_PIPELINE_STATISTICS_QUERY: &str =
    "pipeline-statistics queries on a device without PIPELINE_STATISTICS_QUERY";

/// Why [`Device::query_results`] will not read a statistics set.
///
/// `out` is one `u64` per query and Metal resolves a whole
/// `MTLCounterResultStatistic` — [`STATISTIC_COUNTERS`](crate::query::STATISTIC_COUNTERS)
/// of them — so there is no `out.len()` that both names a legal query range and
/// matches what the resolve wrote. Returning the first counter would be
/// answering a different question in the shape of this one, so this refuses and
/// says so. `crcbl-dx12` meets the identical wall with
/// `D3D12_QUERY_DATA_PIPELINE_STATISTICS` and refuses in the same words. The
/// kind's own read is [`Device::pipeline_statistics`], which this backend does
/// not fill yet.
const STATISTICS_ARE_WIDER_THAN_A_U64: &str = "query_results reads one u64 per query and Metal \
     resolves a whole MTLCounterResultStatistic per pipeline-statistics query; use \
     resolve_query_set with a destination sized for that";

/// Anything the object tables hold, so one lookup helper serves them all.
pub(crate) trait Owned {
    /// Id of the device that created it, per `crcbl-hal`'s obligation 3.
    fn owner(&self) -> u64;
}

/// Anything that owns an object table: a device, or the instance, which owns
/// the surfaces.
///
/// Obligation 3 splits ownership two ways, checking surfaces against the
/// *instance* and everything else against the *device*, and both halves need
/// the same two facts and the same three-way answer (mine, somebody else's,
/// nobody's). This is that pair, so [`lookup`] and friends are written once
/// rather than once per owner.
pub(crate) trait Owner {
    /// The id every entry in this owner's tables is stamped with.
    fn owner_id(&self) -> u64;
    /// The tag this owner stamps into the handles it issues. Never zero; see
    /// the handle-tagging section below.
    fn tag(&self) -> u32;
}

impl Owner for DeviceInner {
    fn owner_id(&self) -> u64 {
        self.id
    }

    fn tag(&self) -> u32 {
        self.tag
    }
}

macro_rules! owned {
    ($($ty:ty),+ $(,)?) => {
        $(impl Owned for $ty {
            fn owner(&self) -> u64 {
                self.owner
            }
        })+
    };
}
pub(crate) use owned;

/// A buffer, its size and where its memory lives.
///
/// `location` is kept rather than re-derived from `raw.storageMode()` because
/// the seam's three locations do not round-trip through Metal's two storage
/// modes — `HostUpload` and `HostReadback` are both `Shared` — and
/// `request_readback` will need to tell them apart.
#[derive(Debug)]
struct BufferEntry {
    owner: u64,
    raw: Retained<ProtocolObject<dyn MTLBuffer>>,
    size: u64,
    location: MemoryLocation,
}

/// A texture, plus the seam-side facts Metal cannot answer from the object.
///
/// The format is kept because `create_image_view` needs to compare against it,
/// and comparing `MTLPixelFormat`s would answer a subtly different question:
/// two seam formats never share a Metal format (`conv`'s injectivity test), but
/// the reverse direction is what the view check is about. `image_type` is kept
/// because [`Extent3d::depth_or_layers`](crcbl_hal::Extent3d::depth_or_layers)
/// is a depth for a volume and a layer count for everything else, and a copy
/// region has to be built the right way round.
///
/// `swapchain_owned` is what stops [`Device::destroy_image`] freeing a row the
/// swapchain still hands out. The seam says an
/// [`AcquiredFrame::image`](crcbl_hal::AcquiredFrame::image) is the swapchain's,
/// and a caller that destroys one anyway must get a no-op rather than a ring
/// with a hole in it — `crcbl_mtl::swapchain` owns both the flag and every path
/// that removes such a row.
#[derive(Debug)]
struct ImageEntry {
    owner: u64,
    raw: Retained<ProtocolObject<dyn MTLTexture>>,
    format: Format,
    image_type: ImageType,
    swapchain_owned: bool,
}

/// A texture view, and the format it reinterprets its image as.
///
/// The format is what tells `begin_render_pass` whether a depth/stencil
/// attachment has a stencil plane to attach at all — a question the view's own
/// `MTLPixelFormat` could answer too, but only by a second mapping table
/// running backwards.
///
/// `swapchain_owned` is [`ImageEntry`]'s flag, for the same reason: the seam
/// says "do not destroy it" about [`AcquiredFrame::view`](crcbl_hal::AcquiredFrame::view)
/// too.
#[derive(Debug)]
struct ViewEntry {
    owner: u64,
    raw: Retained<ProtocolObject<dyn MTLTexture>>,
    format: Format,
    swapchain_owned: bool,
}

/// A sampler state.
#[derive(Debug)]
struct SamplerEntry {
    owner: u64,
    raw: Retained<ProtocolObject<dyn MTLSamplerState>>,
}

/// A finished command buffer, waiting to be submitted.
#[derive(Debug)]
pub(crate) struct CommandBufferEntry {
    pub(crate) owner: u64,
    pub(crate) raw: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    /// Set by [`Device::submit`]. **Metal raises on a second `commit`**, and a
    /// raise aborts the process, so a handle submitted twice has to be refused
    /// before it reaches the driver rather than after.
    pub(crate) committed: bool,
}

/// A semaphore: an `MTLSharedEvent` for a timeline, a plain `MTLEvent` for a
/// binary one.
///
/// Both are held as [`MTLEvent`], which is the protocol
/// `encodeWaitForEvent:value:` and `encodeSignalEvent:value:` take, with the
/// shared one kept beside it because `signaledValue` and
/// `waitUntilSignaledValue:timeoutMS:` — the two calls the CPU side of the seam
/// needs — exist only on [`MTLSharedEvent`].
struct SemaphoreEntry {
    owner: u64,
    raw: Retained<ProtocolObject<dyn MTLEvent>>,
    /// `None` for a binary semaphore, which has no CPU-visible value.
    shared: Option<Retained<ProtocolObject<dyn MTLSharedEvent>>>,
    /// The highest value **encoded** so far, which is not the same as the
    /// highest signalled: a signal sits in a committed command buffer until the
    /// GPU reaches it. The monotonicity check has to compare against this, or
    /// two submissions in flight can encode the same value and the second wait
    /// is satisfied by the first submission's work.
    encoded: u64,
    /// Each timeline value a committed submission signals, lowest first, with
    /// the command buffer that carries the signal, until that buffer is
    /// complete. See [`SemaphoreEntry::reached`].
    signalling: VecDeque<(u64, Retained<ProtocolObject<dyn MTLCommandBuffer>>)>,
}

impl SemaphoreEntry {
    /// The value a timeline has reached, as the CPU may act on it: the
    /// event's `signaledValue`, held below any value whose command buffer is
    /// not yet complete.
    ///
    /// `encodeSignalEvent:value:` fires when the GPU reaches it, which can be
    /// before the command buffer carrying it reports
    /// `MTLCommandBufferStatusCompleted`. The seam's timeline is "signalled on
    /// completion", and Apple's paravirtual device holds us to it: touching a
    /// texture that buffer used in the gap fails
    /// `commandBuffer.status == MTLCommandBufferStatusCompleted` in
    /// `-[AppleParavirtTexture uniqueIdentifier]`, which `crcbl::mesh_e2e`
    /// hit once a presenter retired its frames on a timeline. A failed buffer
    /// counts as finished: reporting the failure is `DeviceState::in_flight`'s
    /// job, not this one's.
    fn reached(&mut self, shared: &ProtocolObject<dyn MTLSharedEvent>) -> u64 {
        while self.signalling.front().is_some_and(|(_, command_buffer)| {
            matches!(
                command_buffer.status(),
                MTLCommandBufferStatus::Completed | MTLCommandBufferStatus::Error
            )
        }) {
            self.signalling.pop_front();
        }
        let signalled = shared.signaledValue();
        match self.signalling.front() {
            Some(&(pending, _)) => signalled.min(pending.saturating_sub(1)),
            None => signalled,
        }
    }
}

impl core::fmt::Debug for SemaphoreEntry {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SemaphoreEntry")
            .field("timeline", &self.shared.is_some())
            .field("encoded", &self.encoded)
            .finish_non_exhaustive()
    }
}

/// What a readback is waiting for.
#[derive(Debug)]
enum ReadbackWait {
    /// "Everything submitted to this device before the request" — the seam's
    /// meaning for [`ReadbackDesc::after`] of `None`, expressed as the last
    /// command buffer of the last submission. Metal runs a queue's command
    /// buffers in commit order, so that one completing means every earlier one
    /// has. `None` inside means nothing had been submitted at all, whose
    /// completion point is now.
    Submission(Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>),
    /// An explicit timeline point the caller named.
    Timeline {
        semaphore: SemaphoreHandle,
        value: u64,
    },
}

/// An in-flight readback request.
#[derive(Debug)]
struct ReadbackEntry {
    owner: u64,
    buffer: BufferHandle,
    offset: u64,
    size: u64,
    wait: ReadbackWait,
}

/// The Metal object behind a query set, which is a different one per kind.
///
/// `crate::query` argues the split: an occlusion pool is ordinary device memory
/// a render pass names through `visibilityResultBuffer`, while the two
/// counter-sampled kinds are opaque `MTLCounterSampleBuffer`s built over a set
/// from `MTLDevice::counterSets`. Nothing about the two objects is
/// interchangeable — one is filled by a `fillBuffer:` and copied with a blit,
/// the other is sampled by a pass descriptor and resolved with
/// `resolveCounters:` — so the seam's one handle carries an enum rather than a
/// pointer both could be cast to.
#[derive(Clone, Debug)]
pub(crate) enum QuerySetRaw {
    /// [`QueryKind::Occlusion`]: the visibility-result buffer itself.
    Visibility(Retained<ProtocolObject<dyn MTLBuffer>>),
    /// [`QueryKind::Timestamp`] and [`QueryKind::PipelineStatistics`].
    Counters(Retained<ProtocolObject<dyn MTLCounterSampleBuffer>>),
}

/// A query set: its Metal object, what it measures, and how many queries it
/// holds.
///
/// The kind is kept because it decides everything downstream — which object was
/// built, how wide a resolved query is (`crate::query`'s `result_bytes`), and
/// whether a pass may name the set for its timestamps at all. The count is kept
/// because neither object will answer it: a visibility buffer is
/// `count * result_bytes` bytes of ordinary memory, so dividing its `length()`
/// back down would be re-deriving the descriptor rather than reading it, and an
/// `MTLCounterSampleBuffer`'s `sampleCount` is the same number arriving the long
/// way round.
#[derive(Debug)]
struct QuerySetEntry {
    owner: u64,
    kind: QueryKind,
    raw: QuerySetRaw,
    count: u32,
}

/// A query set resolved to what an encoder needs: the object, the kind that
/// decides how to use it, and the bound every range is checked against.
pub(crate) struct ResolvedQuerySet {
    pub(crate) kind: QueryKind,
    pub(crate) raw: QuerySetRaw,
    pub(crate) count: u32,
}

owned!(
    BufferEntry,
    ImageEntry,
    ViewEntry,
    SamplerEntry,
    CommandBufferEntry,
    SemaphoreEntry,
    ReadbackEntry,
    QuerySetEntry,
);

/// A semaphore resolved to what a GPU-side wait needs: the event, and the value
/// to wait for.
pub(crate) type ResolvedWait = (Retained<ProtocolObject<dyn MTLEvent>>, u64);

/// Every table the device owns, behind one lock.
#[derive(Debug, Default)]
pub(crate) struct DeviceState {
    buffers: Pool<BufferEntry>,
    images: Pool<ImageEntry>,
    views: Pool<ViewEntry>,
    samplers: Pool<SamplerEntry>,
    pub(crate) command_buffers: Pool<CommandBufferEntry>,
    semaphores: Pool<SemaphoreEntry>,
    readbacks: Pool<ReadbackEntry>,
    query_sets: Pool<QuerySetEntry>,
    /// The pipeline tables; `crcbl_mtl::pipeline` owns their
    /// entries and every call that touches them.
    pub(crate) shader_modules: Pool<crate::pipeline::ShaderModuleEntry>,
    pub(crate) pipeline_layouts: Pool<crate::pipeline::PipelineLayoutEntry>,
    pub(crate) graphics_pipelines: Pool<crate::pipeline::GraphicsPipelineEntry>,
    pub(crate) compute_pipelines: Pool<crate::pipeline::ComputePipelineEntry>,
    /// The binding tables; `crcbl_mtl::binding` owns their entries
    /// and every call that touches them.
    pub(crate) bind_group_layouts: Pool<crate::binding::BindGroupLayoutRecord>,
    pub(crate) bind_groups: Pool<crate::binding::BindGroupRecord>,
    /// The swapchain table; `crcbl_mtl::swapchain` owns its entries
    /// and every call that touches them.
    pub(crate) swapchains: Pool<crate::swapchain::SwapchainEntry>,
    /// The last command buffer of the most recent submission, retained.
    ///
    /// This is the whole of this backend's completion tracking, and it is one
    /// object rather than a queue because Metal's own ordering does the rest: a
    /// command buffer completing implies every buffer committed before it has.
    /// A readback clones it, so a later submission replacing it here does not
    /// take the completion point out from under a request already in flight.
    last_submission: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
    /// Every command buffer this device has committed and not yet seen finish.
    ///
    /// Separate from [`last_submission`](Self::last_submission), which is one
    /// object and exists to give a readback something to wait on. This is the
    /// set, and it exists because **a failed `MTLCommandBuffer` reports through
    /// nothing but its own `status`**: no callback, no exception, no later call
    /// that fails because of it. A submission whose result nobody reads fails in
    /// total silence, and until this there was no path on which one was noticed.
    ///
    /// It does not grow without bound: [`crate::fault::sweep`] empties every
    /// entry that has finished, and runs before each submission, so what is
    /// retained is what is genuinely still running.
    pub(crate) in_flight: Vec<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
    /// The ones that failed. See [`crate::fault::FaultLog`].
    pub(crate) faults: crate::fault::FaultLog,
    /// `crcbl_mtl::indirect_count`'s packing kernel, compiled on first use.
    ///
    /// **Create-on-first-use rather than eager**, which is the opposite call to
    /// [`DeviceInner::default_depth_stencil`] above and for the reason that
    /// field states in reverse: this is a `newLibraryWithSource:` compile of a
    /// whole MSL program rather than one message send, and a caller that never
    /// records a count-limited draw — every offscreen probe and every test in
    /// this crate that opens a device to ask it something — should not pay for
    /// one at open. It is the same shape as `crcbl-dx12`'s
    /// `indirect_signature`.
    ///
    /// `None` means "not built yet", never "cannot be built": a compile that
    /// fails is reported to the caller that asked and nothing is cached, so the
    /// next call tries again and reports again rather than silently doing
    /// nothing.
    pack_pipeline: Option<Retained<ProtocolObject<dyn MTLComputePipelineState>>>,
    /// A timed empty compute pass needs a dispatch or Metal drops its samples.
    /// Compiled only when such a pass is actually closed.
    timestamp_noop: Option<Retained<ProtocolObject<dyn MTLComputePipelineState>>>,
}

impl DeviceState {
    /// Files every command buffer that has finished, and every failure among
    /// them. See [`crate::fault::sweep`].
    ///
    /// A method on the state rather than a call at each site, because
    /// `fault::sweep` borrows two of its fields at once and a `MutexGuard` will
    /// not split a borrow the way a `&mut DeviceState` does.
    pub(crate) fn sweep(&mut self) {
        crate::fault::sweep(&mut self.in_flight, &mut self.faults);
    }

    /// Adds one committed command buffer to the in-flight set, sweeping first.
    pub(crate) fn track(&mut self, command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>) {
        self.sweep();
        self.in_flight.push(command_buffer);
    }
}

/// An image handle resolved to everything a copy or a pass needs from it.
pub(crate) struct ResolvedImage {
    pub(crate) raw: Retained<ProtocolObject<dyn MTLTexture>>,
    pub(crate) format: Format,
    pub(crate) image_type: ImageType,
}

/// The device's shared state.
pub(crate) struct DeviceInner {
    /// Obligation 1: a `Device` may outlive its `Instance`, so the instance's
    /// state — on Metal, the enumerated `MTLDevice` objects and the surface
    /// table — is kept alive here rather than borrowed. See [`InstanceInner`].
    ///
    /// It stopped being write-only with surfaces: `create_swapchain` resolves a
    /// [`SurfaceHandle`](crcbl_hal::SurfaceHandle) through it, which is how
    /// obligation 3's instance half — a surface from another instance is
    /// [`HalError::ForeignObject`] — is checked at all.
    pub(crate) instance: Arc<InstanceInner>,
    pub(crate) raw: Retained<ProtocolObject<dyn MTLDevice>>,
    /// The one queue. Metal has a single `MTLCommandQueue` type and no queue
    /// families, which is exactly why the seam's enum is named
    /// [`QueueKind`] rather than `QueueFamily`.
    pub(crate) queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    /// The always-pass, never-write `MTLDepthStencilState` that stands in for
    /// nil, and the reason `setDepthStencilState:` has no nil path at all:
    /// passing nil hangs Apple's paravirtual GPU. `crcbl_mtl::pipeline`'s
    /// [`default_depth_stencil_state`](crate::pipeline::default_depth_stencil_state)
    /// builds it and argues both halves — the hang, and why the substitution
    /// cannot change an image.
    ///
    /// **One object per device, created at open.** It is immutable, it is
    /// `Send + Sync` on its own (`objc2-metal` declares `MTLDepthStencilState`
    /// so), and every pipeline that needs it holds a `Retained` clone — so it
    /// outlives every encoder that binds it without living under `state`'s
    /// `Mutex` the way the tables do. Eager rather than `crcbl-dx12`'s
    /// create-on-first-use `indirect_signature`, because that cache is keyed on
    /// `(kind, stride)` and this is a single object with no key: there is
    /// nothing for a lazy path to decide, and the one message send belongs
    /// where its failure can still be reported as device creation failing.
    pub(crate) default_depth_stencil: Retained<ProtocolObject<dyn MTLDepthStencilState>>,
    pub(crate) caps: DeviceCaps,
    /// Says, once, that a present wait actually reached a drawable.
    ///
    /// Not inferable from anything else this device logs. `PRESENT_FEEDBACK` is
    /// unconditional on Metal, so its being advertised says nothing about
    /// whether a handler ever fired — and a `CAMetalLayer` with
    /// `displaySyncEnabled` already paces the loop to the display on its own,
    /// so a closed loop and a wait that answers immediately forever have the
    /// same frame time. `crcbl_mtl::swapchain`'s `wait_until_presented_impl` is
    /// where it is said, and `crcbl-vk` keeps the identical fact.
    pub(crate) first_present_wait: Once,
    /// The CPU/GPU clock pair this device opened with.
    ///
    /// Metal states no tick period — `sampleTimestamps:gpuTimestamp:` correlates
    /// the two clocks at the moment of asking rather than promising a rate — so
    /// a rate is what two correlations *differ* by, and this is the fixed end of
    /// that pair. `crate::query`'s `timestamp_nanos` takes the other end at the
    /// read and argues the arithmetic; taking this one at open is what makes the
    /// window every nanosecond the device has been alive, which is what makes
    /// the ratio accurate, and what makes two timestamps read in different calls
    /// comparable.
    pub(crate) timestamp_baseline: crate::query::Correlation,
    pub(crate) id: u64,
    /// This device's stamp on every handle it issues; see the handle-tagging
    /// section below. Never zero.
    tag: u32,
    state: Mutex<DeviceState>,
}

// SAFETY: this is the marker impl the crate docs used to say a device slice
// would not need, and the reason it does is narrower than "Objective-C is not
// thread-safe".
//
// `MTLDevice`, `MTLCommandQueue`, `MTLDepthStencilState` and `MTLSamplerState`
// are all declared `NSObjectProtocol + Send + Sync` in `objc2-metal`, so those
// fields carry the markers themselves and are not why this impl exists.
// `MTLBuffer` and `MTLTexture` are not: they inherit from `MTLResource`, which
// objc2 leaves unmarked because `MTLBuffer::contents` hands out a raw pointer
// into the allocation and a binding cannot know what a user will do with it.
//
// This backend can answer that, which is what makes the assertion sound rather
// than optimistic:
//
// * Every `MTLBuffer` and `MTLTexture` lives inside `state`, so every access to
//   one is already under the `Mutex`.
// * The only use of `contents` outside the tests is `write_buffer`, which copies
//   into the pointer while holding that same lock and never lets it escape.
//   (`tests::harness::read_back` and `tests::fill_mapped` are the other callers and take
//   the same lock; the first exists because reading the bytes is the only way to
//   observe that `write_buffer` wrote anything, and the second because
//   `write_buffer` will not touch a `HostReadback` buffer at all, so the poison
//   a readback test needs has no other way in.) There is no persistent mapping
//   handed across the seam — the seam has no shape for one, which is the
//   argument `Device::write_buffer` makes for being a copy.
// * Retain and release are atomic in the Objective-C runtime, so moving a
//   `Retained` between threads and dropping it on another is sound on its own.
//
// Command encoding added two more unmarked kinds to `state`, and each is
// covered by the same lock argument:
//
// * **`MTLCommandBuffer`**, in the command-buffer table and in
//   `last_submission`. Every access — `commit`, `status`, `error`,
//   `encodeSignalEvent:value:` — happens with the `Mutex` held, so no two
//   threads touch one at once. A command buffer being *recorded* lives in
//   `MetalCommandEncoder` instead and never enters this table until `finish`,
//   and that type carries its own marker impl with its own argument.
// * **`MTLEvent`**, in the semaphore table. `MTLSharedEvent` inherits from
//   `MTLEvent`, which `objc2-metal` declares `NSObjectProtocol + Send + Sync`
//   upstream — so the events are not why this impl exists either; they are
//   named here only so the next reader does not have to re-derive that.
//
// The swapchain added two more, and they are the ones worth being careful about
// because they are **Core Animation** objects rather than Metal ones:
//
// * **`CAMetalLayer`**, cloned into every swapchain entry, and
// * **`CAMetalDrawable`**, held between an acquire and its present.
//
//   Both live in `state` and every access is under the `Mutex`, so the
//   exclusion half is the same argument as above. The half that is *not* about
//   exclusion is thread affinity, and it is discharged by what this crate does
//   not do: the only messages it ever sends a layer are the Metal-facing ones —
//   `setDevice:`, `setPixelFormat:`, `setFramebufferOnly:`, `setOpaque:`,
//   `setMaximumDrawableCount:`, `setDisplaySyncEnabled:`, `setDrawableSize:`,
//   `setName:`, `drawableSize` and `nextDrawable` — plus `texture` and
//   `presentDrawable:` on a drawable. **No `NSView`, `NSWindow` or `NSScreen`
//   is ever reached**, and nothing walks a layer's `superlayer` or `delegate`
//   to find one; those are the genuinely main-thread-only objects, and touching
//   one off the main thread is what `crcbl_core::surface`'s thread-safety note
//   is about. Rendering to a `CAMetalLayer` from a thread other than the main
//   one is the ordinary Metal arrangement, and `wgpu-hal`'s Metal backend makes
//   the same assertion about the same object for the same reason.
//
//   The claim is deliberately **not** widened past that: the seam still
//   requires `create_surface` to be called from the window's own thread
//   (`Instance::create_surface` obligation 3), because retaining the layer is a
//   message send to an object the shell may still be constructing, and nothing
//   here can know that it is not.
//
// Apple documents `MTLDevice` and the objects created from it as safe to use
// from multiple threads; the two impls below narrow that to the accesses this
// crate actually performs.
unsafe impl Send for DeviceInner {}
// SAFETY: as above.
unsafe impl Sync for DeviceInner {}

impl core::fmt::Debug for DeviceInner {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DeviceInner")
            .field("id", &self.id)
            .field("geometry", &self.caps.geometry_path())
            .field("binding", &self.caps.binding_model())
            .field("lighting", &self.caps.lighting_path())
            .finish_non_exhaustive()
    }
}

// --- handle tagging --------------------------------------------------------
//
// **Every object table here is per-device**, and every insert stamps
// `owner: self.id` — which on its own makes `HalError::ForeignObject`
// unproducible rather than satisfied. Two devices allocating in step reach the
// same slot index at the same generation immediately, so device A's first
// buffer handle resolves inside device B's pool to *B's* first buffer, whose
// owner is B: the check passes and B writes into the wrong object. That is
// obligation 3 met by accident and only while the two pools happen to differ.
//
// So the handle carries the issuing device. The top byte of the index half is
// the device's tag; the rest is the pool's own index, restored before any
// lookup. The generation half is untouched, so `Pool`'s generation-exhaustion
// rule is unaffected. `crcbl-vk` uses the same scheme, arrived at from the same
// bug.
//
// The residual hole is stated rather than hidden: tags repeat every
// `DEVICE_TAG_COUNT` devices, so the 256th device in a process shares a tag
// with the first and falls back to the owner check, which cannot separate them.
// A process that opens hundreds of Metal devices has a different problem.

/// Bits of a handle's index half given over to the owning device's tag.
const DEVICE_TAG_SHIFT: u32 = 24;
/// The part of a handle's index half that is the pool's own index.
const POOL_INDEX_MASK: u32 = (1 << DEVICE_TAG_SHIFT) - 1;
/// How many distinct device tags exist. Tag `0` is reserved for "nobody", so a
/// hand-made or un-stamped handle is foreign to every device.
const DEVICE_TAG_COUNT: u64 = (u32::MAX >> DEVICE_TAG_SHIFT) as u64;

/// The tag an owner with this id stamps into its handles. Never zero.
///
/// Instances take one from the same counter as devices, and the two ranges
/// deliberately overlap: a surface handle is only ever looked up in an
/// instance's surface pool and an image handle only ever in a device's image
/// pool, so a shared tag value cannot make one resolve in the other.
pub(crate) fn device_tag(id: u64) -> u32 {
    #[allow(clippy::cast_possible_truncation)]
    {
        1 + (id % DEVICE_TAG_COUNT) as u32
    }
}

/// The device tag a handle carries, or `0` if it carries none.
const fn handle_tag<M>(handle: Handle<M>) -> u32 {
    handle.index() >> DEVICE_TAG_SHIFT
}

/// Strips the device tag, recovering the pool's own handle.
fn untag<A, B>(handle: Handle<A>) -> Handle<B> {
    Handle::from_bits(
        (u64::from(handle.generation()) << 32) | u64::from(handle.index() & POOL_INDEX_MASK),
    )
    .unwrap_or_else(|| unreachable!("a handle's generation is never zero"))
}

/// Deterministic queue handles.
///
/// Queues are not pooled: there is exactly one for the device's lifetime and it
/// carries no state a caller can hold, so [`Device::queue`] stays a pure
/// function. The device's tag rides in the same place it does on a pooled
/// handle, because obligation 3 covers queues too — a `QueueHandle` synthesised
/// from the kind alone would carry no device identity at all, and every device
/// would accept every other device's.
fn queue_handle(tag: u32, kind: QueueKind) -> QueueHandle {
    Handle::from_bits((1u64 << 32) | u64::from((tag << DEVICE_TAG_SHIFT) | queue_index(kind)))
        .unwrap_or_else(|| unreachable!("generation 1 is non-zero"))
}

const fn queue_index(kind: QueueKind) -> u32 {
    match kind {
        QueueKind::Graphics => 0,
        QueueKind::Compute => 1,
        QueueKind::Transfer => 2,
    }
}

/// Stamps `owner`'s tag into a handle its pool just issued.
///
/// Every handle that crosses the seam goes through here; every handle that
/// comes back goes through [`local_handle`]. A pool index too large to carry
/// the tag gets tag `0`, which resolves nowhere — the object leaks until the
/// owner is dropped, which is far better than a handle that might resolve to
/// another owner's object. It takes more live objects of one kind than
/// [`POOL_INDEX_MASK`] admits to reach.
pub(crate) fn stamp<A, B>(owner: &impl Owner, handle: Handle<A>) -> Handle<B> {
    let index = handle.index();
    let tag = if index > POOL_INDEX_MASK {
        crcbl_core::log::error!(
            "crcbl-mtl: pool index {index} is too large to carry an owner tag; issuing a handle \
             that resolves nowhere rather than one that might resolve to another device's object"
        );
        0
    } else {
        owner.tag()
    };
    Handle::from_bits(
        (u64::from(handle.generation()) << 32) | u64::from((tag << DEVICE_TAG_SHIFT) | index),
    )
    .unwrap_or_else(|| unreachable!("a handle's generation is never zero"))
}

/// Decodes a handle for `owner`'s pools, or says why it is not one.
pub(crate) fn local_handle<E, M>(
    kind: &'static str,
    handle: Handle<M>,
    owner: &impl Owner,
) -> Result<Handle<E>, HalError> {
    let tag = handle_tag(handle);
    if tag == owner.tag() {
        return Ok(untag(handle));
    }
    // Tag zero was never issued by any device — a hand-made handle, or one
    // whose pool index overflowed the tagged range. Anything else is a real
    // handle belonging to a real, different device, which is the case
    // obligation 3 exists for.
    Err(if tag == 0 {
        HalError::invalid_handle(kind, handle)
    } else {
        HalError::ForeignObject {
            kind,
            bits: handle.to_bits(),
        }
    })
}

/// Resolves a handle against a pool and its owner.
pub(crate) fn lookup<'p, E: Owned, M>(
    pool: &'p Pool<E>,
    kind: &'static str,
    handle: Handle<M>,
    owner: &impl Owner,
) -> Result<&'p E, HalError> {
    let local = local_handle(kind, handle, owner)?;
    match pool.get(local) {
        Some(entry) if entry.owner() == owner.owner_id() => Ok(entry),
        Some(_) => Err(HalError::ForeignObject {
            kind,
            bits: handle.to_bits(),
        }),
        None => Err(HalError::invalid_handle(kind, handle)),
    }
}

/// [`lookup`], for the tables an operation has to modify — which means
/// swapchains, whose acquire cursor and outstanding drawable both move.
pub(crate) fn lookup_mut<'p, E: Owned, M>(
    pool: &'p mut Pool<E>,
    kind: &'static str,
    handle: Handle<M>,
    owner: &impl Owner,
) -> Result<&'p mut E, HalError> {
    let local = local_handle(kind, handle, owner)?;
    let owner_id = owner.owner_id();
    match pool.get(local) {
        Some(entry) if entry.owner() == owner_id => {}
        Some(_) => {
            return Err(HalError::ForeignObject {
                kind,
                bits: handle.to_bits(),
            });
        }
        None => return Err(HalError::invalid_handle(kind, handle)),
    }
    pool.get_mut(local)
        .ok_or_else(|| HalError::invalid_handle(kind, handle))
}

/// Removes a handle from `pool` and hands the entry back, but **only** if
/// `owner` owns it.
///
/// The order is the point: removing first and checking the owner afterwards
/// would already have dropped the entry, so a foreign handle that happened to
/// resolve would destroy this owner's own unrelated object.
pub(crate) fn remove_owned<E: Owned, M>(
    pool: &mut Pool<E>,
    handle: Handle<M>,
    owner: &impl Owner,
) -> Option<E> {
    let local = local_handle::<E, M>("object", handle, owner).ok()?;
    if !pool
        .get(local)
        .is_some_and(|entry| entry.owner() == owner.owner_id())
    {
        return None;
    }
    pool.remove(local)
}

/// [`remove_owned`] for the callers that only need to know whether it happened.
pub(crate) fn take_owned<E: Owned, M>(
    pool: &mut Pool<E>,
    handle: Handle<M>,
    owner: &impl Owner,
) -> bool {
    remove_owned(pool, handle, owner).is_some()
}

/// The Metal implementation of [`Device`].
#[derive(Debug)]
pub struct MetalDevice {
    pub(crate) inner: Arc<DeviceInner>,
}

impl MetalDevice {
    /// Opens a device on `record`'s adapter.
    ///
    /// There is no `vkCreateDevice` equivalent: the `MTLDevice` already exists
    /// from enumeration, so opening a device means taking a reference to it and
    /// creating the queue every submission will go through. Both steps are
    /// synchronous, which is why
    /// [`Instance::request_device`](crcbl_hal::Instance::request_device)
    /// completes on its first poll.
    pub(crate) fn open(
        instance: Arc<InstanceInner>,
        record: &AdapterRecord,
        desc: &DeviceDesc<'_>,
    ) -> Result<Self, HalError> {
        let raw = record.raw.clone();
        let Some(queue) = raw.newCommandQueue() else {
            return Err(HalError::Backend(format!(
                "MTLDevice::newCommandQueue returned nil for adapter {:?}",
                record.info.name
            )));
        };
        // `MTLDevice` has no settable label — it names hardware, not an object
        // a program made — so the device's debug name goes on the queue, which
        // is where Xcode's GPU capture shows it.
        if let Some(label) = desc.label {
            queue.setLabel(Some(&NSString::from_str(label)));
        }
        // What validation this device is running under, stated once at open.
        // `crcbl_dx12::debug::enable_debug_layer` and `crcbl_vk::debug` both log
        // the equivalent, and for the same reason: Metal's switches are
        // environment variables set before the process started, so without a
        // line here a log gives a reader no way to tell a validated run from an
        // unvalidated one.
        crcbl_core::log::info!(
            "crcbl-mtl: {}",
            crate::fault::ValidationReport::of(&raw, &crate::fault::FaultLog::default()).line()
        );
        // Before any pipeline exists, because every pipeline without a
        // depth/stencil state binds it and nil is not an alternative here.
        let default_depth_stencil = crate::pipeline::default_depth_stencil_state(&raw)?;

        // **Metal has no `pEnabledFeatures`, and grants only what was asked all
        // the same.** An `MTLDevice` can do whatever the adapter answered,
        // always, but a caller that declines a feature has to find it off: a
        // renderer opened without the task stage takes it wherever the caps
        // report it. So this device reports what `crcbl-vk`'s and `crcbl-dx12`'s
        // do, the adapter's features intersected with the request
        // (`DeviceDesc::granted`), with the limits narrowed to match.
        // `required_features` was checked in `open_device` before this call.
        let caps = {
            let features = desc.granted(record.caps.features);
            DeviceCaps {
                features,
                limits: crate::adapter::limits_of(&raw, features),
            }
        };
        let id = next_owner_id();
        // Before anything can be sampled, so the window a timestamp is scaled
        // against is the whole life of the device.
        let timestamp_baseline = crate::adapter::sample_correlation(&raw);
        let inner = Arc::new(DeviceInner {
            instance,
            raw,
            queue,
            default_depth_stencil,
            caps,
            first_present_wait: Once::new(),
            timestamp_baseline,
            id,
            tag: device_tag(id),
            state: Mutex::new(DeviceState::default()),
        });
        let device = Self { inner };
        crcbl_core::log::info!(
            "crcbl-mtl: opened {:?} (geometry {:?}, ceiling {:?}, binding {:?}, lighting {:?})",
            record.info.name,
            device.preferred_geometry_path(),
            caps.geometry_path(),
            caps.binding_model(),
            caps.lighting_path()
        );
        Ok(device)
    }

    pub(crate) fn state(&self) -> MutexGuard<'_, DeviceState> {
        self.inner.state()
    }

    /// Stamps this device's tag into a handle its pools just issued.
    pub(crate) fn stamp<A, B>(&self, handle: Handle<A>) -> Handle<B> {
        stamp(&*self.inner, handle)
    }

    /// Registers the drawable a `nextDrawable` just handed back as an image and
    /// a whole-image view, and hands their two handles to the swapchain.
    ///
    /// **The view's texture is the drawable's own.** Metal has no separate view
    /// object — `newTextureViewWithPixelFormat:…` returns another `MTLTexture` —
    /// and the seam wants "a whole-image view of the image, in the swapchain's
    /// format", which the drawable's texture already is. Cutting a view would
    /// allocate an object per frame and additionally require
    /// `MTLTextureUsagePixelFormatView` on a texture Core Animation, not this
    /// backend, created.
    pub(crate) fn insert_drawable_rows(
        &self,
        state: &mut DeviceState,
        texture: &Retained<ProtocolObject<dyn MTLTexture>>,
        format: Format,
    ) -> (ImageHandle, ImageViewHandle) {
        let image = state.images.insert(ImageEntry {
            owner: self.inner.id,
            raw: texture.clone(),
            format,
            image_type: ImageType::D2,
            swapchain_owned: true,
        });
        let view = state.views.insert(ViewEntry {
            owner: self.inner.id,
            raw: texture.clone(),
            format,
            swapchain_owned: true,
        });
        (self.stamp(image), self.stamp(view))
    }

    /// Marks a ring image and its view as the swapchain's, so
    /// [`Device::destroy_image`] and [`Device::destroy_image_view`] leave them
    /// alone.
    pub(crate) fn mark_swapchain_owned(&self, image: ImageHandle, view: ImageViewHandle) {
        let mut state = self.state();
        if let Ok(local) = local_handle::<ImageEntry, _>("image", image, &*self.inner)
            && let Some(entry) = state.images.get_mut(local)
        {
            entry.swapchain_owned = true;
        }
        if let Ok(local) = local_handle::<ViewEntry, _>("image view", view, &*self.inner)
            && let Some(entry) = state.views.get_mut(local)
        {
            entry.swapchain_owned = true;
        }
    }

    /// Removes an image and its view, both of which the swapchain owns.
    ///
    /// This and the two below are the only paths that free a `swapchain_owned`
    /// row, which is what makes the flag a guard rather than a leak:
    /// `destroy_image` refuses, and none of these consults the flag at all.
    pub(crate) fn remove_swapchain_rows(
        &self,
        state: &mut DeviceState,
        rows: (ImageHandle, ImageViewHandle),
    ) {
        self.remove_swapchain_view(state, rows.1);
        self.remove_swapchain_image(state, rows.0);
    }

    /// [`remove_swapchain_rows`](Self::remove_swapchain_rows) for the image
    /// alone — the state a ring build is in when the *view* is what failed.
    pub(crate) fn remove_swapchain_image(&self, state: &mut DeviceState, image: ImageHandle) {
        remove_owned(&mut state.images, image, &*self.inner);
    }

    /// [`remove_swapchain_rows`](Self::remove_swapchain_rows) for the view
    /// alone.
    pub(crate) fn remove_swapchain_view(&self, state: &mut DeviceState, view: ImageViewHandle) {
        remove_owned(&mut state.views, view, &*self.inner);
    }

    /// An empty command buffer: for the waits and signals that have nowhere
    /// else to go (see [`Device::submit`]), and for the one
    /// [`Device::wait_idle`] commits to have something to wait on.
    ///
    /// It goes through `crcbl_mtl::fault` rather than calling
    /// `MTLCommandQueue::commandBuffer` itself, so that this one is as able to
    /// report which of its encoders faulted as any other — a command buffer
    /// created the short way is one whose fault arrives unattributed.
    fn new_command_buffer(
        &self,
        label: &str,
    ) -> Result<Retained<ProtocolObject<dyn MTLCommandBuffer>>, HalError> {
        crate::fault::command_buffer(&self.inner.queue, label).ok_or_else(|| {
            HalError::DeviceLost(
                "MTLCommandQueue::commandBufferWithDescriptor: returned nil".to_string(),
            )
        })
    }

    /// The `MTLBuffer` a [`QueryKind::Occlusion`] set counts into.
    ///
    /// `HostReadback` is what makes it CPU-readable, which is what
    /// [`Device::query_results`] reads it through — the pool *is* the
    /// destination, so that read needs no resolve at all.
    ///
    /// # Errors
    ///
    /// [`HalError::OutOfDeviceMemory`] if the allocation fails.
    fn new_visibility_buffer(
        &self,
        desc: &QuerySetDesc<'_>,
    ) -> Result<Retained<ProtocolObject<dyn MTLBuffer>>, HalError> {
        let bytes = crate::query::buffer_bytes(desc.count)?;
        let Some(raw) = self.inner.raw.newBufferWithLength_options(
            to_ns(bytes),
            conv::resource_options(MemoryLocation::HostReadback),
        ) else {
            // As `create_buffer`: nil is the allocation failing, and it is the
            // one failure the seam has a name for here.
            return Err(HalError::OutOfDeviceMemory);
        };
        if let Some(label) = desc.label {
            raw.setLabel(Some(&NSString::from_str(label)));
        }
        Ok(raw)
    }

    /// The `MTLCounterSampleBuffer` a counter-sampled query set is.
    ///
    /// `feature` and `missing` are the kind's, so one function serves both kinds
    /// and neither can be reported supported while its object cannot be built:
    /// the flag is checked here and `crate::adapter`'s `counter_set` — the same
    /// call `features_of` decided the flag with — is what names the set.
    ///
    /// # `Shared`, and it is the storage mode that makes a read possible
    ///
    /// `MTLCounterSampleBufferDescriptor` accepts `Shared` or `Private`, and
    /// `MTLCounterSampleBuffer::resolveCounterRange:` documents itself as usable
    /// "only with sample buffers that have MTLStorageModeShared". That call is
    /// the whole of [`Device::query_results`] for these kinds — the seam's "read
    /// results directly, without a resolve-to-buffer round trip" — so `Private`
    /// would trade a readable set for nothing this backend wants.
    /// [`resolve_query_set`](crcbl_hal::CommandEncoder::resolve_query_set) works
    /// either way, being a GPU-side resolve.
    ///
    /// # Errors
    ///
    /// [`HalError::Unsupported`] carrying `missing` when this device does not
    /// report `feature`, or saying the counter set is gone when the device
    /// reports it and no longer advertises the set, and
    /// [`HalError::OutOfDeviceMemory`] or [`HalError::Backend`] for a creation
    /// Metal refused — it answers `MTLCounterSampleBufferError::OutOfMemory`
    /// separately from the two that mean the descriptor or the driver was at
    /// fault.
    fn new_counter_sample_buffer(
        &self,
        desc: &QuerySetDesc<'_>,
        feature: Features,
        missing: &'static str,
    ) -> Result<Retained<ProtocolObject<dyn MTLCounterSampleBuffer>>, HalError> {
        if !self.inner.caps.features.contains(feature) {
            return Err(unsupported(missing));
        }
        // Belt and braces against the flag and the device disagreeing: they are
        // decided by the same function, so this can only fire if a device
        // answered `counterSets` differently between adapter enumeration and
        // now. It is a refusal rather than an `expect` because that would be a
        // panic on a device answer.
        let Some(set) = crate::adapter::counter_set(&self.inner.raw, desc.kind) else {
            return Err(unsupported(
                "MTLDevice::counterSets no longer lists the counter set this device's query \
                 feature was reported from",
            ));
        };

        let descriptor = MTLCounterSampleBufferDescriptor::new();
        descriptor.setCounterSet(Some(&set));
        descriptor.setStorageMode(MTLStorageMode::Shared);
        // SAFETY: `objc2` marks this unsafe because Metal does not bounds-check
        // the sample count. `create_query_set`'s `check_count` has refused zero,
        // and the value is a `u32` widened into `NSUInteger`, which is the
        // property's own type — so it is inside every range Metal could have.
        unsafe { descriptor.setSampleCount(to_ns(u64::from(desc.count))) };
        if let Some(label) = desc.label {
            descriptor.setLabel(&NSString::from_str(label));
        }
        self.inner
            .raw
            .newCounterSampleBufferWithDescriptor_error(&descriptor)
            .map_err(|error| {
                let label = desc.label.unwrap_or("<unlabelled>");
                if is_counter_out_of_memory(&error) {
                    return HalError::OutOfDeviceMemory;
                }
                HalError::Backend(format!(
                    "MTLDevice::newCounterSampleBufferWithDescriptor:error: refused a \
                     {:?} set `{label}` of {} samples: {error}",
                    desc.kind, desc.count
                ))
            })
    }

    /// Reads a counter sample buffer's resolved values into `out`, in the seam's
    /// units.
    ///
    /// **Infallible on purpose.** Every way this can come up short is a reading
    /// that does not exist yet rather than a caller's mistake — a resolve Metal
    /// declined, a sample no pass ever wrote, a device whose GPU clock does not
    /// move — and the seam's degrading rule says such a read returns zeros
    /// rather than failing. The one caller's mistakes (a bad handle, a range past
    /// the end, a set too wide to read at all) have already been refused by
    /// [`Device::query_results`], which is also what bounds the range below.
    fn resolve_counters_into(
        &self,
        resolved: &ResolvedQuerySet,
        raw: &ProtocolObject<dyn MTLCounterSampleBuffer>,
        first_query: u32,
        out: &mut [u64],
    ) {
        // Written first, so that every early return below is already the zeros
        // the degrading rule asks for.
        out.fill(0);
        let queries = out.len() as u64;
        let range = NSRange::new(to_ns(u64::from(first_query)), to_ns(queries));
        // SAFETY: `objc2` marks this unsafe because Metal does not bounds-check
        // the range. `query_results` has just bounded `first_query + out.len()`
        // by this set's own `count`, which is the `sampleCount` the buffer was
        // created with, so the range names samples that exist.
        let Some(data) = (unsafe { raw.resolveCounterRange(range) }) else {
            crcbl_core::log::debug!(
                "crcbl-mtl: resolveCounterRange: declined {first_query}..{} of a {}-sample \
                 buffer; reporting zeros",
                u64::from(first_query) + queries,
                resolved.count
            );
            return;
        };
        let bytes = data.to_vec();
        if bytes.len() < size_of_val(out) {
            crcbl_core::log::debug!(
                "crcbl-mtl: resolveCounterRange: returned {} bytes for {queries} queries \
                 needing {}; reporting zeros",
                bytes.len(),
                size_of_val(out)
            );
            return;
        }
        let now = crate::adapter::sample_correlation(&self.inner.raw);
        for (slot, chunk) in out
            .iter_mut()
            .zip(bytes.as_chunks::<{ size_of::<u64>() }>().0)
        {
            let sample = u64::from_ne_bytes(*chunk);
            // The kind is tested rather than assumed. Only the timestamp kind
            // can reach here today — `query_results` refuses every kind whose
            // result is wider than a `u64`, and the occlusion kind is the other
            // object entirely — and a value that is a *count* must not be put
            // through a clock conversion if that ever stops being true.
            *slot = if resolved.kind == QueryKind::Timestamp {
                crate::query::timestamp_nanos(sample, self.inner.timestamp_baseline, now)
            } else {
                sample
            };
        }
    }
}

impl DeviceInner {
    /// Makes an otherwise empty timed compute encoder execute its timestamps.
    pub(crate) fn timestamp_noop(
        &self,
    ) -> Result<Retained<ProtocolObject<dyn MTLComputePipelineState>>, HalError> {
        let mut state = self.state();
        if let Some(pipeline) = &state.timestamp_noop {
            return Ok(pipeline.clone());
        }
        // Backend-internal work with no resources or externally visible output.
        // Metal elides an encoder with no dispatch, even if it has timestamp
        // attachments or memory barriers. One thread preserves those writes.
        let source = NSString::from_str("kernel void crcbl_timestamp_noop() {}");
        let library = self
            .raw
            .newLibraryWithSource_options_error(&source, None)
            .map_err(|error| HalError::ShaderCompilation(error.to_string()))?;
        let function = library
            .newFunctionWithName(&NSString::from_str("crcbl_timestamp_noop"))
            .ok_or_else(|| HalError::ShaderCompilation("timestamp no-op entry missing".into()))?;
        let descriptor = MTLComputePipelineDescriptor::new();
        descriptor.setComputeFunction(Some(&function));
        descriptor.setLabel(Some(&NSString::from_str("crcbl timestamp no-op")));
        let pipeline = self
            .raw
            .newComputePipelineStateWithDescriptor_options_reflection_error(
                &descriptor,
                MTLPipelineOption::None,
                None,
            )
            .map_err(|error| HalError::PipelineCreation(error.to_string()))?;
        Ok(state.timestamp_noop.insert(pipeline).clone())
    }

    pub(crate) fn state(&self) -> MutexGuard<'_, DeviceState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Resolves a queue handle against *this* device.
    ///
    /// Obligation 3 covers queues too, and the three outcomes are kept apart
    /// for the same reason they are everywhere else: a handle carrying another
    /// device's tag is [`HalError::ForeignObject`] — the caller crossed two
    /// objects that never met — while one carrying no tag at all was never
    /// issued by any device and is [`HalError::InvalidHandle`].
    pub(crate) fn check_queue(&self, queue: QueueHandle) -> Result<(), HalError> {
        if queue == queue_handle(self.tag, QueueKind::Graphics) {
            return Ok(());
        }
        Err(if handle_tag(queue) == 0 {
            HalError::invalid_handle("queue", queue)
        } else {
            HalError::ForeignObject {
                kind: "queue",
                bits: queue.to_bits(),
            }
        })
    }

    /// Stamps this device's tag into a handle its pools just issued. See
    /// [`stamp`].
    pub(crate) fn stamp<A, B>(&self, handle: Handle<A>) -> Handle<B> {
        stamp(self, handle)
    }

    /// The event a GPU-side wait on `handle` has to encode, and the value.
    ///
    /// **The value is the highest one *encoded* onto the semaphore**, whichever
    /// kind it is, and that is not a shortcut for a timeline: the only caller is
    /// [`Device::present`], and [`PresentInfo::waits`] carries handles with no
    /// values beside them, so "everything signalled onto this so far" is the
    /// only thing the seam can be asking for. [`Device::submit`] takes its
    /// values from the caller instead and does its own monotonicity check; this
    /// is deliberately not that path.
    pub(crate) fn semaphore_wait(
        &self,
        state: &DeviceState,
        handle: SemaphoreHandle,
    ) -> Result<ResolvedWait, HalError> {
        let entry = lookup(&state.semaphores, "semaphore", handle, self)?;
        Ok((entry.raw.clone(), entry.encoded))
    }

    /// The `MTLBuffer` a handle names, cloned so the lock can be released
    /// before the object is used.
    ///
    /// The clone is a retain, not a copy of the allocation, and it is what lets
    /// the command encoder resolve handles under the lock and then encode
    /// without holding it — which matters because encoding is the slow part and
    /// `&self` on this trait means the lock is shared with every other thread's
    /// resource creation.
    pub(crate) fn buffer_raw(
        &self,
        handle: BufferHandle,
    ) -> Result<Retained<ProtocolObject<dyn MTLBuffer>>, HalError> {
        Ok(self.buffer_raw_locked(&self.state(), handle)?.0)
    }

    /// The compute pipeline `crcbl_mtl::indirect_count`'s packing kernel runs
    /// as, compiled on first use and kept for the device's life.
    ///
    /// See [`DeviceState::pack_pipeline`] for why it is lazy, and why a failure
    /// caches nothing.
    ///
    /// # Errors
    ///
    /// [`HalError::ShaderCompilation`] if Metal will not compile the embedded
    /// MSL or the kernel is not in the library it produced, and
    /// [`HalError::PipelineCreation`] if the pipeline state will not build or
    /// the kernel's own `maxTotalThreadsPerThreadgroup` is below the workgroup
    /// size the shader declares.
    pub(crate) fn pack_pipeline(
        &self,
    ) -> Result<Retained<ProtocolObject<dyn MTLComputePipelineState>>, HalError> {
        let mut state = self.state();
        if let Some(pipeline) = state.pack_pipeline.as_ref() {
            return Ok(pipeline.clone());
        }
        let pipeline = build_pack_pipeline(&self.raw)?;
        Ok(state.pack_pipeline.insert(pipeline).clone())
    }

    /// [`buffer_raw`](Self::buffer_raw) for a caller that already holds the
    /// lock, with the allocation's size beside the object.
    ///
    /// The `_locked` pair exists because [`Mutex`] is not reentrant: binding
    /// resolves a whole bind group's worth of handles under one guard, and
    /// calling the self-locking form from inside that would deadlock rather
    /// than block. The size comes back too because every caller of this form is
    /// bounds-checking a range against it.
    pub(crate) fn buffer_raw_locked(
        &self,
        state: &DeviceState,
        handle: BufferHandle,
    ) -> Result<(Retained<ProtocolObject<dyn MTLBuffer>>, u64), HalError> {
        let entry = lookup(&state.buffers, "buffer", handle, self)?;
        Ok((entry.raw.clone(), entry.size))
    }

    /// The `MTLTexture` an image-view handle names. See
    /// [`buffer_raw_locked`](Self::buffer_raw_locked) for why the `_locked`
    /// pair exists.
    pub(crate) fn view_raw_locked(
        &self,
        state: &DeviceState,
        handle: ImageViewHandle,
    ) -> Result<Retained<ProtocolObject<dyn MTLTexture>>, HalError> {
        Ok(lookup(&state.views, "image view", handle, self)?
            .raw
            .clone())
    }

    /// The `MTLSamplerState` a handle names. See
    /// [`buffer_raw_locked`](Self::buffer_raw_locked).
    pub(crate) fn sampler_raw_locked(
        &self,
        state: &DeviceState,
        handle: SamplerHandle,
    ) -> Result<Retained<ProtocolObject<dyn MTLSamplerState>>, HalError> {
        Ok(lookup(&state.samplers, "sampler", handle, self)?
            .raw
            .clone())
    }

    /// The `MTLTexture` a handle names, with the two seam facts the object
    /// cannot answer. See [`ImageEntry`].
    pub(crate) fn image_raw(&self, handle: ImageHandle) -> Result<ResolvedImage, HalError> {
        let state = self.state();
        let entry = lookup(&state.images, "image", handle, self)?;
        Ok(ResolvedImage {
            raw: entry.raw.clone(),
            format: entry.format,
            image_type: entry.image_type,
        })
    }

    /// The Metal object a query-set handle names, with the kind that says how to
    /// use it and the number of queries in it.
    ///
    /// The count comes back because every caller is bounds-checking a range
    /// against it, and it is the set's own count rather than the object's own
    /// idea of its size: those agree today and only one of them is the
    /// descriptor the caller asked for. The kind comes back because a resolve
    /// records a different call and a different stride for each — and because a
    /// pass may only name a timestamp set for its timestamps.
    pub(crate) fn query_set_raw(
        &self,
        handle: QuerySetHandle,
    ) -> Result<ResolvedQuerySet, HalError> {
        let state = self.state();
        let entry = lookup(&state.query_sets, "query set", handle, self)?;
        Ok(ResolvedQuerySet {
            kind: entry.kind,
            raw: entry.raw.clone(),
            count: entry.count,
        })
    }

    /// The `MTLTexture` an image-view handle names, and the format it
    /// reinterprets its image as.
    pub(crate) fn view_raw(
        &self,
        handle: ImageViewHandle,
    ) -> Result<(Retained<ProtocolObject<dyn MTLTexture>>, Format), HalError> {
        let state = self.state();
        let entry = lookup(&state.views, "image view", handle, self)?;
        Ok((entry.raw.clone(), entry.format))
    }
}

impl Drop for DeviceInner {
    /// **Names what the caller never destroyed.**
    ///
    /// `crcbl-vk` has reported this since it was written and found four real
    /// leaks the afternoon it learned to name kinds rather than count;
    /// `crcbl-dx12` carries the same message, and this backend had none, so a
    /// handle nobody destroyed was invisible on Metal alone. Same wording and
    /// same shape as the other two, so a reader who knows one knows all three.
    ///
    /// **Nothing is leaked in the C sense and this is still worth saying.**
    /// Every pool entry holds a `Retained`, so dropping the pools releases the
    /// objects and ARC frees them; what the count describes is a caller that
    /// held a texture for the device's whole life, which on a long-lived device
    /// is the same growth by another name.
    ///
    /// **There is no wait here, and that is the one difference from
    /// `crcbl-dx12`.** That backend waits on its fence first because releasing
    /// a D3D12 resource the queue is still reading is a use-after-free. Metal
    /// does not have that hazard — an `MTLCommandBuffer` retains every resource
    /// it references, which is the same fact this module's header gives as the
    /// reason there is no deletion queue — so a resource released here outlives
    /// the work reading it. That stops holding the day
    /// `commandBufferWithUnretainedReferences` is used, and the header says so
    /// in the same place.
    fn drop(&mut self) {
        let state = self.state();
        let kinds = [
            ("buffer", state.buffers.len()),
            ("image", state.images.len()),
            ("image view", state.views.len()),
            ("sampler", state.samplers.len()),
            ("command buffer", state.command_buffers.len()),
            ("readback", state.readbacks.len()),
            ("semaphore", state.semaphores.len()),
            ("query set", state.query_sets.len()),
            ("shader module", state.shader_modules.len()),
            ("bind group layout", state.bind_group_layouts.len()),
            ("bind group", state.bind_groups.len()),
            ("pipeline layout", state.pipeline_layouts.len()),
            ("graphics pipeline", state.graphics_pipelines.len()),
            ("compute pipeline", state.compute_pipelines.len()),
            ("swapchain", state.swapchains.len()),
        ];
        let live: usize = kinds.iter().map(|(_, count)| count).sum();
        if live > 0 {
            let named = kinds
                .iter()
                .filter(|(_, count)| *count > 0)
                .map(|(kind, count)| format!("{count} {kind}"))
                .collect::<Vec<_>>()
                .join(", ");
            crcbl_core::log::warn!(
                "crcbl-mtl: {live} object(s) still alive at device teardown ({named})"
            );
        }
    }
}

/// The "not built yet" answer, in one place so the voice is
/// uniform across the whole trait.
fn not_yet(what: &'static str) -> HalError {
    crate::MetalInstance::not_yet(what)
}

/// The "Metal itself has not got this" answer — same variant as
/// [`not_yet`], different sentence. See
/// [`MetalInstance::unsupported`](crate::MetalInstance::unsupported).
fn unsupported(what: &'static str) -> HalError {
    crate::MetalInstance::unsupported(what)
}

/// Whether a failed `newCounterSampleBufferWithDescriptor:error:` ran out of
/// memory, as opposed to being refused.
///
/// Metal distinguishes three cases by code inside `MTLCounterErrorDomain` —
/// `OutOfMemory`, `Invalid` and `Internal` — and only the first has a seam
/// variant of its own; the other two are this backend or this driver being
/// wrong, which is [`HalError::Backend`] carrying the `NSError`'s own text. The
/// domain is checked as well as the code because the codes are small integers
/// every other `NSError` domain uses too.
fn is_counter_out_of_memory(error: &NSError) -> bool {
    // SAFETY: an `NSString` constant exported by Metal.framework, which
    // `objc2-metal` links unconditionally and which is loaded — the device that
    // produced this error came out of it. Reading it is `unsafe` only because it
    // is an `extern` static, and it is never written.
    let domain = unsafe { MTLCounterErrorDomain };
    error.domain().to_string() == domain.to_string()
        && error.code() == MTLCounterSampleBufferError::OutOfMemory.0
}

/// Saturating `u64` → `NSUInteger`, for a length already bounds-checked against
/// a device limit.
pub(crate) fn to_ns(value: u64) -> NSUInteger {
    NSUInteger::try_from(value).unwrap_or(NSUInteger::MAX)
}

/// The label `crcbl_mtl::indirect_count`'s library and pipeline carry.
///
/// One string for both, because a GPU capture shows them together and "which
/// object is this" is answered by the class beside the name.
const PACK_LABEL: &str = "crcbl indirect-count args";

/// Compiles [`crate::indirect_count::PACK_MSL`] into the pipeline
/// [`DeviceInner::pack_pipeline`] caches.
///
/// **The descriptor form rather than `newComputePipelineStateWithFunction:`**,
/// for `crcbl_mtl::pipeline`'s reason: only the descriptor carries a label, and
/// this backend labels every object it can because a fault report names the
/// culprit by its label.
///
/// The last check is the one the seam's own compute pipelines get and this one
/// would otherwise skip: Metal derives a kernel's
/// `maxTotalThreadsPerThreadgroup` from its register use, and a dispatch that
/// exceeds it **raises** — which aborts the process rather than returning
/// something a caller could handle. The shader's workgroup size is 64, so no
/// device is expected to fail this; it is checked because "expected" is not
/// "enforced" and the failure mode is a dead process.
fn build_pack_pipeline(
    device: &ProtocolObject<dyn MTLDevice>,
) -> Result<Retained<ProtocolObject<dyn MTLComputePipelineState>>, HalError> {
    let source = NSString::from_str(crate::indirect_count::PACK_MSL);
    let library = device
        .newLibraryWithSource_options_error(&source, None)
        .map_err(|error| {
            HalError::ShaderCompilation(format!(
                "MTLDevice::newLibraryWithSource:options:error: rejected the indirect-count \
                 packing kernel: {error}"
            ))
        })?;
    library.setLabel(Some(&NSString::from_str(PACK_LABEL)));
    let entry = crate::indirect_count::PACK_ENTRY;
    let function = library
        .newFunctionWithName(&NSString::from_str(entry))
        .ok_or_else(|| {
            HalError::ShaderCompilation(format!(
                "the indirect-count packing library has no function named `{entry}`; Metal \
                 resolves an entry point by name, and crcbl_mtl::indirect_count's own \
                 the_embedded_kernel_is_the_committed_artifact is what pins that name to the \
                 committed MSL"
            ))
        })?;
    let descriptor = MTLComputePipelineDescriptor::new();
    descriptor.setComputeFunction(Some(&function));
    descriptor.setLabel(Some(&NSString::from_str(PACK_LABEL)));
    let raw = device
        .newComputePipelineStateWithDescriptor_options_reflection_error(
            &descriptor,
            MTLPipelineOption::None,
            None,
        )
        .map_err(|error| {
            HalError::PipelineCreation(format!(
                "MTLDevice::newComputePipelineStateWithDescriptor:options:reflection:error: \
                 rejected the indirect-count packing kernel: {error}"
            ))
        })?;
    let declared = u64::from(crate::indirect_count::WORKGROUP_SIZE);
    let allowed = raw.maxTotalThreadsPerThreadgroup() as u64;
    if declared > allowed {
        return Err(HalError::PipelineCreation(format!(
            "the indirect-count packing kernel declares {declared} threads per threadgroup and \
             this device's maxTotalThreadsPerThreadgroup for it is {allowed} — Metal raises at \
             the dispatch rather than reporting it, and a raise aborts the process"
        )));
    }
    Ok(raw)
}

impl Device for MetalDevice {
    fn backend(&self) -> BackendKind {
        BackendKind::Metal
    }

    fn caps(&self) -> DeviceCaps {
        self.inner.caps
    }

    fn preferred_geometry_path(&self) -> crcbl_hal::GeometryPath {
        match self.inner.caps.geometry_path() {
            // Count draws are supported, but emulated by a packing dispatch.
            // The per-bucket renderer already writes zero instances for empty
            // buckets, so ordinary indirect draws avoid that extra GPU work.
            crcbl_hal::GeometryPath::IndirectCount => crcbl_hal::GeometryPath::IndirectPerBatch,
            // The mesh tail is reported and provable, but measured no faster
            // than per-batch at 720p and 1080p on an M3 Pro, so the preference
            // stays on the cheaper tail. The capability is not withheld — a
            // caller can still select it exactly (the samples' `--force-geometry
            // mesh-shader`), and `docs/metal-geometry-preference.md`
            // carries the paired figures.
            crcbl_hal::GeometryPath::MeshShader => crcbl_hal::GeometryPath::IndirectPerBatch,
            path => path,
        }
    }

    /// What this backend does with each seam behaviour.
    ///
    /// Kinds of refusal live here and the reasons keep them apart, because the
    /// answer to "should this be fixed?" differs —
    /// [`crcbl_hal::DivergenceKind`] is the same split as data:
    ///
    /// * **Metal has not got it.** The byte-wide buffer fill is the API, not
    ///   this crate, and no slice will change it.
    /// * **This crate has not built it.** Mesh pipelines and the indirect
    ///   command buffer behind a GPU-side draw count both exist in Metal and are
    ///   owed here; the reason says which.
    /// * **No device here can do it, and another might.** The counter-sampled
    ///   queries are built, and whether a given device can run them is its own
    ///   answer to `counterSets` and `supportsCounterSampling:` and whether the
    ///   caller asked for the feature — so those two go through `gated` and the
    ///   only Mac this backend runs on takes [`Support::NotOnThisDevice`], which
    ///   names the device rather than claiming Metal or this crate cannot.
    ///
    /// Exhaustive with no wildcard arm, and `deny`-ed as such: a capability
    /// added to the enum must be answered here.
    #[deny(clippy::wildcard_enum_match_arm)]
    fn supports(&self, capability: Capability) -> Support {
        let has = self.inner.caps.features;
        let gated = |feature: Features, why: &'static str| -> Support {
            Support::granted(has, feature, why)
        };

        match capability {
            // `MTLBlitCommandEncoder fillBuffer:range:value:` takes a `uint8_t`,
            // so a word whose bytes agree has an encoding and one whose bytes
            // differ has none. This is the backend that makes the three fill
            // capabilities three rather than one.
            Capability::BufferFillZero => Support::Yes,
            Capability::ImageToImageCopy => Support::Yes,
            // A Metal depth texture is a single-plane typed texture, so the blit
            // encoder's texture↔buffer calls take it with the bytes-per-row
            // `conv::copy_footprint` computes from the depth aspect's own texel
            // size — the same call and the same footprint a colour copy uses.
            Capability::DepthImageCopy => Support::Yes,
            // `MTLRenderPassColorAttachmentDescriptor` carries `resolveTexture`
            // and a `MTLStoreAction` that resolves.
            Capability::MsaaResolveAttachment => Support::Yes,
            Capability::StencilReference => Support::Yes,
            // **No longer this backend's refusal, which is why it goes through
            // `gated`.** `crcbl_mtl::indirect_count` packs the argument
            // structures with a compute kernel that runs before the render
            // encoder opens and leaves every structure past the count with no
            // instances, and `crcbl_mtl::command`'s `indirect_count` issues the
            // draws. The flag is `crate::adapter`'s to decide and is on for
            // every adapter, so only a device that did not ask for it lacks it;
            // the shared sentence is what
            // `command`'s refusal reports too, so the two cannot drift.
            Capability::DrawIndirectCount => gated(
                Features::DRAW_INDIRECT_COUNT,
                crcbl_hal::METAL_NO_DRAW_INDIRECT_COUNT,
            ),
            // A multi-draw is a loop over the argument structures, so a stride
            // larger than one of them is exactly what the loop steps by.
            Capability::IndirectArgumentPaddedStride => Support::Yes,
            // Adapter reporting and pipeline creation share the Metal3/macOS13
            // gate. Paravirtual devices remain NotOnThisDevice, not a backend gap.
            Capability::MeshShading => gated(
                Features::MESH_SHADER,
                "this device reports no MESH_SHADER, which takes asking for it on a Metal 3 \
                 device on macOS 13 or later",
            ),
            Capability::TaskShaderStage => gated(
                Features::TASK_SHADER,
                "this device reports no TASK_SHADER, which takes asking for it on a Metal 3 \
                 device on macOS 13 or later",
            ),
            Capability::UpdateBindGroup => Support::Yes,
            // `create_pipeline_layout` places the block at the buffer index the
            // committed MSL puts it at — one past every binding, which
            // `crcbl_mtl::argument` derives — and `push_constants` sends it with
            // `setBytes:length:atIndex:` or its vertex/fragment twins.
            // `setBytes:` is on every Metal encoder, so every adapter has the
            // flag and the gate below fires only on a device that did not ask
            // for it.
            Capability::PushConstants => gated(
                Features::PUSH_CONSTANTS,
                "this device reports no PUSH_CONSTANTS",
            ),
            // `create_bind_group_layout` turns a VARIABLE_COUNT slot into one
            // argument buffer of `MTLBuffer::gpuAddress` values, the bind group
            // fills it and keeps its contents resident with `useResource:`, and
            // `crcbl_mtl::binding` carries the construction. The gate is the
            // device's: the addresses are a Metal 3 property and a dynamically
            // indexed argument buffer is Tier 2, which is what `crate::adapter`
            // reads the flag off.
            Capability::BindlessDescriptorArray => gated(
                Features::DESCRIPTOR_INDEXING,
                "this device reports no DESCRIPTOR_INDEXING, which takes asking for it on \
                 macOS 13 or later, where MTLBuffer::gpuAddress, the value the argument-buffer \
                 table is filled with, arrives",
            ),
            Capability::StorageImageBinding => Support::Yes,
            Capability::PolygonModeLine => gated(
                Features::POLYGON_MODE_LINE,
                "this device reports no POLYGON_MODE_LINE",
            ),
            // The one flag `crate::adapter` withholds from a measurement rather
            // than a query: a paravirtual GPU accepts `setDepthClipMode:` and
            // clips the primitive regardless, so `crate::quirk` takes the flag
            // off that device and `create_graphics_pipeline` refuses the state.
            Capability::DepthClamp => gated(
                Features::DEPTH_CLAMP,
                "this device reports no DEPTH_CLAMP, which takes asking for it on a device that \
                 honours it: crcbl_mtl::quirk withholds it from a paravirtual GPU, which was \
                 measured to accept MTLDepthClipMode::Clamp and clip the primitive anyway",
            ),
            Capability::SamplerAnisotropy => gated(
                Features::SAMPLER_ANISOTROPY,
                "this device reports no SAMPLER_ANISOTROPY",
            ),
            // **Not a device question, unlike the two query arms below.**
            // `visibilityResultBuffer` is a property of every
            // `MTLRenderPassDescriptor` and `crate::adapter` reports
            // `Features::OCCLUSION_QUERY` unconditionally, so a gate here would
            // never fire; what is missing is a verb on
            // `crcbl_hal::CommandEncoder` that would put a
            // `setVisibilityResultMode:offset:` around a draw, and no device
            // supplies one. `create_query_set` refuses the same set with the
            // same sentence, and every other backend answers this identically.
            Capability::OcclusionQuery => Support::No(crcbl_hal::NO_OCCLUSION_QUERY_VERB),
            // **The one query capability with a whole path behind it.**
            // `Capability::TimestampQuery` is "a QueryKind::Timestamp query set,
            // the PassTimestampWrites that fill it and the query_results that
            // read it", and all three are here: `create_query_set` builds an
            // `MTLCounterSampleBuffer` over `MTLCommonCounterSetTimestamp`,
            // `crcbl_mtl::command` puts it in a pass descriptor's
            // `sampleBufferAttachments` with the seam's two indices, and
            // `query_results` resolves it and converts to nanoseconds. The gate
            // is the device's, and it is two questions rather than one — see
            // `crate::adapter`'s `features_of`.
            //
            // **No device has executed any of it.** That is what
            // `crcbl_hal::DIVERGENCES` still carries a row for, and it is not
            // what this arm answers: `Support` is the *device's* verdict, and a
            // device reporting the flag has answered both questions the code
            // depends on. The Mac in CI reports neither flag and takes
            // `NotOnThisDevice` through `gated`, which is the honest answer
            // there.
            Capability::TimestampQuery => gated(
                Features::TIMESTAMP_QUERY,
                "this device reports no TIMESTAMP_QUERY, which takes asking for it on a \
                 device that advertises MTLCommonCounterSetTimestamp in MTLDevice::counterSets \
                 and answers supportsCounterSampling: at a stage boundary, which is where a pass \
                 descriptor's sampleBufferAttachments take their samples",
            ),
            // **This claims what the capability defines and no more**, exactly
            // as `OcclusionQuery` above does and for the same reason.
            // `Capability::PipelineStatisticsQuery` is "a
            // QueryKind::PipelineStatistics query set" and nothing else —
            // `crcbl_hal::CommandEncoder` has no verb that could sample one, so
            // nothing a caller records through this seam will ever write into
            // it, and the same is true of `crcbl-vk`'s and `crcbl-dx12`'s `Yes`.
            // What is claimed is that `create_query_set` builds an
            // `MTLCounterSampleBuffer` over `MTLCommonCounterSetStatistic` of
            // the size asked for, that `resolve_query_set` reaches it at the
            // `MTLCounterResultStatistic` width `crate::query` derives, and that
            // `destroy_query_set` releases it. `query_results` is the one verb
            // that refuses, and it refuses on the width rather than on the kind
            // — `STATISTICS_ARE_WIDER_THAN_A_U64` says so, and `crcbl-dx12`
            // refuses the identical read in the identical words.
            Capability::PipelineStatisticsQuery => gated(
                Features::PIPELINE_STATISTICS_QUERY,
                "this device reports no PIPELINE_STATISTICS_QUERY, which takes asking for it on \
                 a device that advertises MTLCommonCounterSetStatistic in \
                 MTLDevice::counterSets",
            ),
            // The trait's refusing `Device::gpu_clock` is this backend's: see
            // the `DIVERGENCES` row.
            Capability::GpuClock => Support::No(crcbl_hal::NO_GPU_CLOCK),
            // `MTLSharedEvent` is the seam's timeline almost verbatim: a
            // monotonic `u64` the GPU signals and waits on, the host reads
            // through `signaledValue` and writes through `setSignaledValue:`.
            Capability::TimelineSemaphore
            | Capability::CpuTimelineWait
            | Capability::CpuTimelineSignal => gated(
                Features::TIMELINE_SEMAPHORE,
                "this device reports no TIMELINE_SEMAPHORE",
            ),
            Capability::BinarySemaphore => Support::Yes,
            // `encodeWaitForEvent:value:` blocks the command buffer until the
            // event reaches the value, and `setSignaledValue:` can deliver that
            // value from outside the queue — so a wait may be submitted before
            // anything has signalled it. One queue is not the obstacle it was
            // while the seam had no host signal to pair with the wait.
            Capability::TimelineWaitBeforeSignal => gated(
                Features::TIMELINE_SEMAPHORE,
                "this device reports no TIMELINE_SEMAPHORE, so there is no timeline to wait on",
            ),
        }
    }

    /// The graphics queue, and only ever the graphics queue.
    ///
    /// Metal has one `MTLCommandQueue` type that accepts render, compute and
    /// blit work, and no queue families at all — so there is nothing an
    /// [`QueueKind::Compute`] or [`QueueKind::Transfer`] handle could name that
    /// the graphics one does not. `crcbl-mtl`'s adapter module reports neither
    /// [`Features::ASYNC_COMPUTE_QUEUE`] nor [`Features::TRANSFER_QUEUE`] for
    /// the same reason, and the seam's contract — "check the feature first, or
    /// just fall back to `Graphics`, which always exists" — is then answered
    /// consistently from both ends.
    fn queue(&self, kind: QueueKind) -> Option<QueueHandle> {
        match kind {
            QueueKind::Graphics => Some(queue_handle(self.inner.tag, kind)),
            QueueKind::Compute | QueueKind::Transfer => None,
        }
    }

    // --- resources ---

    fn create_buffer(&self, desc: &BufferDesc<'_>) -> Result<BufferHandle, HalError> {
        if desc.size == 0 {
            return Err(HalError::InvalidDescriptor(
                "BufferDesc::size must be non-zero".to_string(),
            ));
        }
        let ceiling = self.inner.caps.limits.max_storage_buffer_range;
        if desc.size > ceiling {
            return Err(HalError::InvalidDescriptor(format!(
                "BufferDesc::size {} exceeds this device's maxBufferLength of {ceiling}",
                desc.size
            )));
        }
        // Metal has no buffer usage flags — every `MTLBuffer` can be bound
        // anywhere — with one exception the seam already models: taking a
        // buffer's GPU address is `MTLBuffer::gpuAddress`, a Metal 3 call, and
        // `BufferUsage::DEVICE_ADDRESS` is documented as requiring the feature
        // that reports it. Refusing here is what stops a Tier B caller getting
        // a buffer whose address it cannot take.
        if desc.usage.contains(BufferUsage::DEVICE_ADDRESS)
            && !self
                .inner
                .caps
                .features
                .contains(Features::BUFFER_DEVICE_ADDRESS)
        {
            return Err(HalError::InvalidDescriptor(
                "BufferUsage::DEVICE_ADDRESS needs Features::BUFFER_DEVICE_ADDRESS, which this \
                 device does not report"
                    .to_string(),
            ));
        }

        let Some(raw) = self
            .inner
            .raw
            .newBufferWithLength_options(to_ns(desc.size), conv::resource_options(desc.memory))
        else {
            // `newBufferWithLength:options:` returns nil when the allocation
            // fails, which is the one failure the seam has a name for here.
            return Err(HalError::OutOfDeviceMemory);
        };
        if let Some(label) = desc.label {
            raw.setLabel(Some(&NSString::from_str(label)));
        }
        let handle = self.state().buffers.insert(BufferEntry {
            owner: self.inner.id,
            raw,
            size: desc.size,
            location: desc.memory,
        });
        Ok(self.stamp(handle))
    }

    fn destroy_buffer(&self, buffer: BufferHandle) {
        let mut state = self.state();
        take_owned(&mut state.buffers, buffer, &*self.inner);
    }

    /// Copies `data` into a host-visible buffer.
    ///
    /// # `DeviceLocal` is refused, never silently dropped
    ///
    /// A [`MemoryLocation::DeviceLocal`] buffer is `MTLStorageMode::Private`
    /// and has no `contents` pointer at all — Metal's only route into one is a
    /// blit from a staging buffer, which is
    /// [`CommandEncoder::copy_buffer_to_buffer`] and not this call. So this
    /// refuses with [`HalError::InvalidDescriptor`] naming the location, which
    /// is both what the seam documents ("`InvalidDescriptor` … if the buffer is
    /// not host-visible") and what `crcbl-vk` answers for the same call, so the
    /// two backends disagree about nothing.
    ///
    /// The alternative — accepting the call and writing nothing — is the shape
    /// this workspace treats as a defect: a caller would upload a mesh, draw
    /// it, and see an empty screen with no error anywhere.
    ///
    /// # No `didModifyRange:`
    ///
    /// That call exists for `MTLStorageMode::Managed` and, per Metal's own
    /// header, "is not valid to invoke … on buffers of other storage modes".
    /// Both host-visible locations here are `Shared` — see
    /// `conv::storage_mode` for that decision — where the write is coherent
    /// at the next command-buffer boundary with no call at all.
    fn write_buffer(&self, buffer: BufferHandle, offset: u64, data: &[u8]) -> Result<(), HalError> {
        let state = self.state();
        let entry = lookup(&state.buffers, "buffer", buffer, &*self.inner)?;
        if entry.location != MemoryLocation::HostUpload {
            return Err(HalError::InvalidDescriptor(format!(
                "write_buffer needs HostUpload memory; this one is {:?}, which Metal reaches \
                 through a blit from a staging buffer — record a copy_buffer_to_buffer instead",
                entry.location
            )));
        }
        let end = offset.checked_add(data.len() as u64).ok_or_else(|| {
            HalError::InvalidDescriptor("write_buffer range overflows".to_string())
        })?;
        if end > entry.size {
            return Err(HalError::InvalidDescriptor(format!(
                "write_buffer range {offset}..{end} exceeds the buffer's {} bytes",
                entry.size
            )));
        }
        if data.is_empty() {
            return Ok(());
        }
        let contents = entry.raw.contents();
        // SAFETY: `contents` points at `entry.size` bytes of a `Shared`
        // allocation this device made, the range was bounds-checked against
        // that size immediately above, and the two regions cannot overlap
        // because `data` is a caller-owned slice and the destination is the
        // buffer's own storage. The pointer does not escape this block, and the
        // device lock is held for the whole copy.
        unsafe {
            core::ptr::copy_nonoverlapping(
                data.as_ptr(),
                contents.as_ptr().cast::<u8>().add(offset as usize),
                data.len(),
            );
        }
        Ok(())
    }

    /// Records what a readback is waiting for. It does not wait.
    ///
    /// # The completion point, and why it is a command buffer
    ///
    /// The seam says a readback covers "everything submitted to this device
    /// before this call" unless [`ReadbackDesc::after`] names a timeline point.
    /// On Metal the first of those is **the last command buffer of the last
    /// submission**, retained here: a queue runs its command buffers in commit
    /// order, so that one reaching
    /// [`MTLCommandBufferStatus::Completed`] means every buffer committed
    /// before it has completed too.
    ///
    /// Nothing submitted yet is not an error — the set of work being waited for
    /// is empty, and an empty set is already finished — so the request is
    /// created ready. That is the same answer WebGPU's `mapAsync` gives for a
    /// buffer nothing has written.
    ///
    /// An explicit [`ReadbackDesc::after`] naming a value **nothing has
    /// signalled yet is perfectly legal here**, unlike the same value in a
    /// [`Device::submit`] wait. The difference is who is waiting: a submission's
    /// wait occupies the queue and so cannot be satisfied by anything the queue
    /// has not yet reached, while this one is a CPU-side poll that simply keeps
    /// answering [`ReadbackState::Pending`] until a later submission signals it.
    ///
    /// # Why a `Shared` buffer still needs the wait
    ///
    /// It is tempting to read a `HostReadback` buffer's `contents` immediately,
    /// since the pointer is valid the moment the buffer exists. Metal
    /// guarantees coherency for a `Shared` resource **at command buffer
    /// boundaries**, so a blit that has not completed has not necessarily
    /// landed. Reading early is how a screenshot comes back as the frame before
    /// it, intermittently, on one machine.
    fn request_readback(&self, desc: &ReadbackDesc<'_>) -> Result<ReadbackHandle, HalError> {
        let mut state = self.state();
        let entry = lookup(&state.buffers, "buffer", desc.buffer, &*self.inner)?;
        if entry.location != MemoryLocation::HostReadback {
            return Err(HalError::InvalidDescriptor(format!(
                "request_readback needs a HostReadback buffer; this one is {:?}",
                entry.location
            )));
        }
        let end = desc
            .offset
            .checked_add(desc.size)
            .ok_or_else(|| HalError::InvalidDescriptor("readback range overflows".to_string()))?;
        if end > entry.size {
            return Err(HalError::InvalidDescriptor(format!(
                "readback range {}..{end} exceeds the buffer's {} bytes",
                desc.offset, entry.size
            )));
        }

        let wait = match desc.after {
            Some(after) => {
                let semaphore = lookup(
                    &state.semaphores,
                    "semaphore",
                    after.semaphore,
                    &*self.inner,
                )?;
                if semaphore.shared.is_none() {
                    return Err(HalError::Unsupported {
                        backend: BackendKind::Metal,
                        what: "ReadbackDesc::after must name a timeline semaphore",
                    });
                }
                ReadbackWait::Timeline {
                    semaphore: after.semaphore,
                    value: after.value,
                }
            }
            None => ReadbackWait::Submission(state.last_submission.clone()),
        };
        let handle = state.readbacks.insert(ReadbackEntry {
            owner: self.inner.id,
            buffer: desc.buffer,
            offset: desc.offset,
            size: desc.size,
            wait,
        });
        Ok(self.stamp(handle))
    }

    /// Observes the completion point, and copies the bytes once it is reached.
    ///
    /// A poll, never a wait: the two branches below are
    /// `MTLCommandBuffer::status` and `MTLSharedEvent::signaledValue`, both of
    /// which answer immediately. Neither `waitUntilCompleted` nor
    /// `waitUntilSignaledValue:timeoutMS:` appears here, which is the whole
    /// point of the shape [`crcbl_hal::readback`] argues for.
    fn poll_readback(
        &self,
        readback: ReadbackHandle,
        out: &mut [u8],
    ) -> Result<ReadbackState, HalError> {
        let mut state = self.state();
        let entry = lookup(&state.readbacks, "readback", readback, &*self.inner)?;
        if out.len() as u64 != entry.size {
            return Err(HalError::InvalidDescriptor(format!(
                "poll_readback needs exactly {} bytes, got {}",
                entry.size,
                out.len()
            )));
        }
        let timeline = match &entry.wait {
            ReadbackWait::Submission(None) => None,
            ReadbackWait::Submission(Some(command_buffer)) => match command_buffer.status() {
                MTLCommandBufferStatus::Completed => None,
                MTLCommandBufferStatus::Error => {
                    return Err(HalError::DeviceLost(format!(
                        "the submission a readback was waiting for failed: {}",
                        crate::fault::describe(command_buffer)
                    )));
                }
                _ => return Ok(ReadbackState::Pending),
            },
            &ReadbackWait::Timeline { semaphore, value } => Some((semaphore, value)),
        };
        if let Some((semaphore, value)) = timeline {
            // Resolved from the handle stored at request time, so a
            // semaphore destroyed in between fails lookup here rather than
            // being dereferenced after its last reference went.
            let entry = lookup_mut(&mut state.semaphores, "semaphore", semaphore, &*self.inner)?;
            let Some(shared) = entry.shared.clone() else {
                return Err(HalError::Unsupported {
                    backend: BackendKind::Metal,
                    what: "ReadbackDesc::after must name a timeline semaphore",
                });
            };
            if entry.reached(&shared) < value {
                return Ok(ReadbackState::Pending);
            }
        }
        let entry = lookup(&state.readbacks, "readback", readback, &*self.inner)?;
        if entry.size == 0 {
            return Ok(ReadbackState::Ready);
        }
        // Resolved from the handle stored at request time for the same reason:
        // a buffer destroyed between request and poll fails lookup rather than
        // having its freed `contents` read.
        let buffer = lookup(&state.buffers, "buffer", entry.buffer, &*self.inner)?;
        let contents = buffer.raw.contents();
        // SAFETY: `contents` covers the whole `Shared` allocation, the range was
        // bounds-checked against `entry.size` at request time and `out.len()`
        // was just checked to equal it, the completion point above has been
        // reached so the GPU's writes are visible, and the read happens under
        // the device lock with the pointer never escaping this block.
        unsafe {
            core::ptr::copy_nonoverlapping(
                contents.as_ptr().cast::<u8>().add(entry.offset as usize),
                out.as_mut_ptr(),
                out.len(),
            );
        }
        Ok(ReadbackState::Ready)
    }

    fn destroy_readback(&self, readback: ReadbackHandle) {
        // No driver object of its own: the mapping belongs to the buffer, which
        // the caller still owns, and the retained command buffer is released
        // with the entry. Dropping the tracking entry is the whole of it.
        let mut state = self.state();
        take_owned(&mut state.readbacks, readback, &*self.inner);
    }

    fn create_image(&self, desc: &ImageDesc<'_>) -> Result<ImageHandle, HalError> {
        let limits = self.inner.caps.limits;
        let extent = desc.extent;
        if extent.width == 0 || extent.height == 0 || extent.depth_or_layers == 0 {
            return Err(HalError::InvalidDescriptor(format!(
                "ImageDesc::extent has a zero dimension: {extent:?}"
            )));
        }
        if desc.usage.is_empty() {
            return Err(HalError::InvalidDescriptor(
                "ImageDesc::usage is empty, so the image could never be used".to_string(),
            ));
        }
        if !desc.samples.is_power_of_two() || desc.samples > limits.max_sample_count {
            return Err(HalError::InvalidDescriptor(format!(
                "ImageDesc::samples is {} but this device supports powers of two up to {}",
                desc.samples, limits.max_sample_count
            )));
        }
        // Two rules `MTLTextureDescriptor` states in its own headers, checked
        // here because Metal enforces them by *raising* rather than by
        // returning nil — and an Objective-C exception crossing back into Rust
        // aborts the process, which is a far worse answer than an `Err` for
        // what is a caller's descriptor bug either way.
        if desc.samples > 1 && desc.mip_levels > 1 {
            return Err(HalError::InvalidDescriptor(format!(
                "a multisampled image has one mip level, not {}",
                desc.mip_levels
            )));
        }
        if matches!(desc.image_type, ImageType::D1) && extent.height != 1 {
            return Err(HalError::InvalidDescriptor(format!(
                "ImageType::D1 requires a height of 1, not {}",
                extent.height
            )));
        }
        let is_3d = matches!(desc.image_type, ImageType::D3);
        let ceiling = if is_3d {
            limits.max_image_3d
        } else {
            limits.max_image_2d
        };
        if extent.width > ceiling || extent.height > ceiling {
            return Err(HalError::InvalidDescriptor(format!(
                "ImageDesc::extent {extent:?} exceeds this device's {ceiling}-texel limit"
            )));
        }
        if is_3d && extent.depth_or_layers > limits.max_image_3d {
            return Err(HalError::InvalidDescriptor(format!(
                "a volume's depth {} exceeds this device's {} limit",
                extent.depth_or_layers, limits.max_image_3d
            )));
        }
        if !is_3d && extent.depth_or_layers > limits.max_image_array_layers {
            return Err(HalError::InvalidDescriptor(format!(
                "{} array layers exceed this device's {} limit",
                extent.depth_or_layers, limits.max_image_array_layers
            )));
        }
        // Two format questions Metal answers per device rather than per API,
        // and both would otherwise raise rather than return nil.
        if desc.format == Format::D24UnormS8Uint
            && !self.inner.raw.isDepth24Stencil8PixelFormatSupported()
        {
            return Err(HalError::InvalidDescriptor(
                "Format::D24UnormS8Uint is not supported by this device — Apple silicon reports \
                 no; use Format::D32Float, which the seam already prefers"
                    .to_string(),
            ));
        }
        if desc.format.is_compressed()
            && !self
                .inner
                .caps
                .features
                .contains(Features::TEXTURE_COMPRESSION_BC)
        {
            return Err(HalError::InvalidDescriptor(format!(
                "{:?} needs Features::TEXTURE_COMPRESSION_BC, which this device does not report",
                desc.format
            )));
        }

        let mip_levels = desc.mip_levels.max(1);
        let layers = if is_3d { 1 } else { extent.depth_or_layers };
        let descriptor = MTLTextureDescriptor::new();
        descriptor.setTextureType(conv::texture_type(desc.image_type, layers, desc.samples));
        descriptor.setPixelFormat(conv::pixel_format(desc.format));
        descriptor.setUsage(conv::texture_usage(desc.usage));
        // An image is device-local — `MTLStorageMode::Private` — and
        // `ImageDesc` has no field that could say otherwise; see
        // `MemoryLocation`. Metal ignores a `Private` texture's cache mode, so
        // the mapping's neutral value is the one to hand it.
        descriptor.setStorageMode(conv::storage_mode(MemoryLocation::DeviceLocal));
        descriptor.setCpuCacheMode(conv::cpu_cache_mode(MemoryLocation::DeviceLocal));
        // SAFETY: `objc2` marks these setters unsafe because Metal does not
        // bounds-check them and raises on an out-of-range value. Every argument
        // below was checked against this device's `Limits` above — the extent
        // against the dimension ceilings, the layer count against
        // `max_image_array_layers`, the sample count against
        // `max_sample_count` — and `mip_levels` is clamped to at least one, so
        // none of them can be the value Metal objects to.
        unsafe {
            descriptor.setWidth(extent.width as NSUInteger);
            descriptor.setHeight(extent.height as NSUInteger);
            descriptor.setDepth(if is_3d {
                extent.depth_or_layers as NSUInteger
            } else {
                1
            });
            descriptor.setArrayLength(layers as NSUInteger);
            descriptor.setMipmapLevelCount(mip_levels as NSUInteger);
            descriptor.setSampleCount(desc.samples.max(1) as NSUInteger);
        }

        let Some(raw) = self.inner.raw.newTextureWithDescriptor(&descriptor) else {
            return Err(HalError::OutOfDeviceMemory);
        };
        if let Some(label) = desc.label {
            raw.setLabel(Some(&NSString::from_str(label)));
        }
        let handle = self.state().images.insert(ImageEntry {
            owner: self.inner.id,
            raw,
            format: desc.format,
            image_type: desc.image_type,
            // The offscreen ring is built through this call and flips the flag
            // afterwards, so the default here is what a caller's own image is.
            swapchain_owned: false,
        });
        Ok(self.stamp(handle))
    }

    /// Destroys an image — unless the swapchain owns it.
    ///
    /// The seam says an [`AcquiredFrame`] image is the swapchain's and must not
    /// be destroyed, and this is what makes that a no-op rather than a ring with
    /// a hole in it. `destroy_*` has no way to report anything, which is why it
    /// logs.
    fn destroy_image(&self, image: ImageHandle) {
        let mut state = self.state();
        if let Ok(local) = local_handle::<ImageEntry, _>("image", image, &*self.inner)
            && state
                .images
                .get(local)
                .is_some_and(|entry| entry.owner == self.inner.id && entry.swapchain_owned)
        {
            crcbl_core::log::warn!(
                "crcbl-mtl: destroy_image on a swapchain-owned image {image:?}; the swapchain owns \
                 its images and destroys them with itself, so this is ignored"
            );
            return;
        }
        take_owned(&mut state.images, image, &*self.inner);
    }

    /// Creates a view onto a subrange of an image.
    ///
    /// Metal's `newTextureViewWithPixelFormat:textureType:levels:slices:` takes
    /// absolute ranges, so the seam's
    /// [`ImageSubresourceRange::ALL`](crcbl_hal::ImageSubresourceRange::ALL)
    /// sentinel is resolved here against the texture's own level and slice
    /// counts, read back off the object rather than remembered. The texture's
    /// `textureType` is read the same way, because it is what decides whether
    /// the seam's `D2` view is a multisampled one — see `conv::view_texture_type`.
    ///
    /// A view that reinterprets nothing is the image's own texture rather than a
    /// second object; the block below the range checks argues why.
    fn create_image_view(&self, desc: &ImageViewDesc<'_>) -> Result<ImageViewHandle, HalError> {
        let mut state = self.state();
        let entry = lookup(&state.images, "image", desc.image, &*self.inner)?;
        // **No reinterpretation at all, not merely none involving depth.** This
        // guard used to fire only when a depth or stencil format was on one
        // side, because a colour texture was created with
        // `MTLTextureUsagePixelFormatView` and Metal really would cut the view
        // — the seam named the capability, so this backend paid for it. It does
        // not any more: `ImageViewDesc::format` must equal the image's, so
        // `conv::texture_usage` stopped asking for the flag and its cost in
        // lossless compression, and a colour reinterpretation would now do what
        // a depth one always did — raise, which is not an error a caller can
        // catch. `ImageViewDesc::format` is where the seam's rule and the cost
        // of offering the capability for real are written.
        if desc.format != entry.format {
            return Err(HalError::InvalidDescriptor(format!(
                "a view of a {:?} image cannot reinterpret it as {:?}: this backend creates \
                 textures without MTLTextureUsagePixelFormatView, so Metal would raise rather \
                 than fail",
                entry.format, desc.format
            )));
        }

        let texture = entry.raw.clone();
        // The texture's own type, not one derived from the descriptor a second
        // time: it is what Metal checks the requested view type against, and
        // `conv::view_texture_type` needs it to tell a multisampled 2D texture
        // from a single-sampled one, which `ImageViewType` cannot say.
        let source_type = texture.textureType();
        let Some(view_type) = conv::view_texture_type(desc.view_type, source_type) else {
            return Err(HalError::InvalidDescriptor(format!(
                "a {:?} view of a multisampled image is not a view Metal can make: the only \
                 texture types compatible with a multisampled texture are 2D multisample and 2D \
                 multisample array",
                desc.view_type
            )));
        };
        let levels = texture.mipmapLevelCount();
        let slices = texture.arrayLength();
        let range = desc.range;
        let base_mip = range.base_mip as NSUInteger;
        let base_layer = range.base_layer as NSUInteger;
        if base_mip >= levels || base_layer >= slices {
            return Err(HalError::InvalidDescriptor(format!(
                "view starts at mip {base_mip} layer {base_layer}, and the image has {levels} \
                 mips and {slices} layers"
            )));
        }
        let mip_count = resolve_count(range.mip_count, base_mip, levels);
        let layer_count = resolve_count(range.layer_count, base_layer, slices);
        if mip_count == 0 || layer_count == 0 {
            return Err(HalError::InvalidDescriptor(
                "an image view covering no mip levels or no layers is not a view".to_string(),
            ));
        }

        // **A view that reinterprets nothing is the texture itself**, the same
        // answer `Device::insert_drawable_rows` gives for a drawable and for
        // the same reason: Metal has no separate view object, so a view whose
        // format, type and ranges all match its texture would be a second
        // `MTLTexture` object describing exactly what the first one already
        // does. `wgpu-hal`'s Metal backend short-circuits the identical case
        // (`create_texture_view` in `wgpu-hal-30.0.0/src/metal/device.rs`),
        // noting that framebuffer-only textures cannot be aliased at all and
        // that it also works around Metal bugs with aliased array textures.
        let view = if desc.format == entry.format
            && view_type == source_type
            && base_mip == 0
            && mip_count == levels
            && base_layer == 0
            && layer_count == slices
        {
            texture
        } else {
            // SAFETY: `objc2` marks this unsafe because Metal does not
            // bounds-check the two ranges. Both were just clamped to the
            // texture's own `mipmapLevelCount` and `arrayLength`, read off the
            // texture above, and both bases were checked to be inside them.
            let view = unsafe {
                texture.newTextureViewWithPixelFormat_textureType_levels_slices(
                    conv::pixel_format(desc.format),
                    view_type,
                    NSRange::new(base_mip, mip_count),
                    NSRange::new(base_layer, layer_count),
                )
            };
            let Some(view) = view else {
                return Err(HalError::Backend(
                    "MTLTexture::newTextureViewWithPixelFormat:textureType:levels:slices: \
                     returned nil"
                        .to_string(),
                ));
            };
            // Only this branch labels. The other one holds the image's own
            // texture, and `setLabel:` on it would rename the *image* in every
            // capture and every Metal diagnostic — a view's debug name is not
            // worth overwriting its image's. Such a view shows up under the
            // image's label, which names the same object anyway.
            if let Some(label) = desc.label {
                view.setLabel(Some(&NSString::from_str(label)));
            }
            view
        };
        let handle = state.views.insert(ViewEntry {
            owner: self.inner.id,
            raw: view,
            format: desc.format,
            swapchain_owned: false,
        });
        Ok(self.stamp(handle))
    }

    /// Destroys a view — unless the swapchain owns it. See
    /// [`destroy_image`](Self::destroy_image).
    fn destroy_image_view(&self, view: ImageViewHandle) {
        let mut state = self.state();
        if let Ok(local) = local_handle::<ViewEntry, _>("image view", view, &*self.inner)
            && state
                .views
                .get(local)
                .is_some_and(|entry| entry.owner == self.inner.id && entry.swapchain_owned)
        {
            crcbl_core::log::warn!(
                "crcbl-mtl: destroy_image_view on a swapchain-owned view {view:?}; the swapchain \
                 owns its views and reissues them on every reconfigure, so this is ignored"
            );
            return;
        }
        take_owned(&mut state.views, view, &*self.inner);
    }

    fn create_sampler(&self, desc: &SamplerDesc<'_>) -> Result<SamplerHandle, HalError> {
        let cap = self.inner.caps.limits.max_sampler_anisotropy;
        if desc.anisotropy < 1.0 {
            return Err(HalError::InvalidDescriptor(format!(
                "anisotropy {} is below 1.0, which is the value that disables it",
                desc.anisotropy
            )));
        }
        // Before the ceiling, which is 1.0 without the feature: a capability
        // refusal is the variant a caller matches on to take the fallback.
        if desc.anisotropy > 1.0
            && !self
                .inner
                .caps
                .features
                .contains(Features::SAMPLER_ANISOTROPY)
        {
            return Err(unsupported(
                "anisotropic sampling on a device without SAMPLER_ANISOTROPY",
            ));
        }
        if desc.anisotropy > cap {
            return Err(HalError::InvalidDescriptor(format!(
                "anisotropy {} exceeds max_sampler_anisotropy {cap}",
                desc.anisotropy
            )));
        }

        let descriptor = MTLSamplerDescriptor::new();
        descriptor.setMinFilter(conv::min_mag_filter(desc.min_filter));
        descriptor.setMagFilter(conv::min_mag_filter(desc.mag_filter));
        descriptor.setMipFilter(conv::mip_filter(desc.mip_filter));
        descriptor.setSAddressMode(conv::address_mode(desc.address_mode[0]));
        descriptor.setTAddressMode(conv::address_mode(desc.address_mode[1]));
        descriptor.setRAddressMode(conv::address_mode(desc.address_mode[2]));
        // Transparent black, which is what the seam's `ClampToBorder`
        // documents and what a shadow atlas needs; opaque black would put a
        // black frame around every clamped sample.
        descriptor.setBorderColor(objc2_metal::MTLSamplerBorderColor::TransparentBlack);
        descriptor.setLodMinClamp(desc.lod_min);
        descriptor.setLodMaxClamp(desc.lod_max);
        // Metal takes an integer here and rejects anything outside 1...16; the
        // seam's `f32` is a Vulkan-shaped spelling of the same knob. Truncating
        // rather than rounding keeps the promise a limit makes: never sample
        // with more taps than the caller asked for.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let anisotropy = desc.anisotropy.min(MAX_SAMPLER_ANISOTROPY) as NSUInteger;
        descriptor.setMaxAnisotropy(anisotropy.max(1));
        if let Some(compare) = desc.compare {
            descriptor.setCompareFunction(conv::compare_function(compare));
        }
        // A sampler's argument-buffer support is fixed at creation and cannot
        // be retrofitted, so a sampler made now that could not be written into
        // an argument buffer is one that a change putting it in one would have
        // to re-create. `crcbl_mtl::binding` puts no sampler in an argument
        // buffer — a descriptor array of anything but buffers is refused there,
        // because a sampler is reached through an `MTLResourceID` rather than
        // an `MTLBuffer::gpuAddress` — so nothing needs this yet. It is asked
        // for anyway, keyed off the device's own tier query rather than off a
        // reported feature, so that whatever does put one there finds every
        // existing sampler already able to go.
        if self.inner.raw.argumentBuffersSupport() == MTLArgumentBuffersTier::Tier2 {
            descriptor.setSupportArgumentBuffers(true);
        }
        if let Some(label) = desc.label {
            descriptor.setLabel(Some(&NSString::from_str(label)));
        }

        let Some(raw) = self.inner.raw.newSamplerStateWithDescriptor(&descriptor) else {
            return Err(HalError::Backend(
                "MTLDevice::newSamplerStateWithDescriptor: returned nil".to_string(),
            ));
        };
        let handle = self.state().samplers.insert(SamplerEntry {
            owner: self.inner.id,
            raw,
        });
        Ok(self.stamp(handle))
    }

    fn destroy_sampler(&self, sampler: SamplerHandle) {
        let mut state = self.state();
        take_owned(&mut state.samplers, sampler, &*self.inner);
    }

    // --- shaders and pipelines ---

    /// Compiles [`ShaderModuleDesc::msl`] through
    /// `MTLDevice::newLibraryWithSource:options:error:`; see
    /// `crcbl_mtl::pipeline`.
    fn create_shader_module(
        &self,
        desc: &ShaderModuleDesc<'_>,
    ) -> Result<ShaderModuleHandle, HalError> {
        self.create_shader_module_impl(desc)
    }

    fn destroy_shader_module(&self, module: ShaderModuleHandle) {
        self.destroy_shader_module_impl(module);
    }

    /// Places a set's bindings in Metal's flat argument tables, and a
    /// `VARIABLE_COUNT` slot in an argument buffer of its own. See
    /// `crcbl_mtl::binding` for both models and the evidence behind them.
    fn create_bind_group_layout(
        &self,
        desc: &BindGroupLayoutDesc<'_>,
    ) -> Result<BindGroupLayoutHandle, HalError> {
        self.create_bind_group_layout_impl(desc)
    }

    fn destroy_bind_group_layout(&self, layout: BindGroupLayoutHandle) {
        self.destroy_bind_group_layout_impl(layout);
    }

    fn create_bind_group(&self, desc: &BindGroupDesc<'_>) -> Result<BindGroupHandle, HalError> {
        self.create_bind_group_impl(desc)
    }

    fn update_bind_group(
        &self,
        group: BindGroupHandle,
        entries: &[BindGroupEntry],
    ) -> Result<(), HalError> {
        self.update_bind_group_impl(group, entries)
    }

    fn destroy_bind_group(&self, group: BindGroupHandle) {
        self.destroy_bind_group_impl(group);
    }

    /// Lays out every set in the argument tables. See `crcbl_mtl::pipeline`.
    fn create_pipeline_layout(
        &self,
        desc: &PipelineLayoutDesc<'_>,
    ) -> Result<PipelineLayoutHandle, HalError> {
        self.create_pipeline_layout_impl(desc)
    }

    fn destroy_pipeline_layout(&self, layout: PipelineLayoutHandle) {
        self.destroy_pipeline_layout_impl(layout);
    }

    fn create_graphics_pipeline(
        &self,
        desc: &GraphicsPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.create_graphics_pipeline_impl(desc)
    }

    /// Builds an `MTLMeshRenderPipelineDescriptor`; see `crcbl_mtl::pipeline`.
    ///
    /// Reporting and creation use the same hardware/OS check in
    /// `crcbl_mtl::quirk`: Metal3 plus macOS13. Creation retains the detailed
    /// refusal naming the missing device or OS requirement.
    fn create_mesh_pipeline(
        &self,
        desc: &crcbl_hal::MeshPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.create_mesh_pipeline_impl(desc)
    }

    fn destroy_graphics_pipeline(&self, pipeline: GraphicsPipelineHandle) {
        self.destroy_graphics_pipeline_impl(pipeline);
    }

    fn create_compute_pipeline(
        &self,
        desc: &ComputePipelineDesc<'_>,
    ) -> Result<ComputePipelineHandle, HalError> {
        self.create_compute_pipeline_impl(desc)
    }

    fn destroy_compute_pipeline(&self, pipeline: ComputePipelineHandle) {
        self.destroy_compute_pipeline_impl(pipeline);
    }

    // --- queries ---

    /// Creates a counter-sampled query set on a device that has one, and
    /// refuses the occlusion kind.
    ///
    /// **Two Metal objects behind one seam handle**, which is what `crate::query`
    /// spends its module docs on. An occlusion pool is a plain `MTLBuffer` — the
    /// one a render pass names through
    /// `MTLRenderPassDescriptor::visibilityResultBuffer` — allocated here at
    /// that module's stride, with `HostReadback` making it CPU-readable, which is
    /// what [`Device::query_results`] reads it through. The other two are
    /// `MTLCounterSampleBuffer`s; this type's `new_counter_sample_buffer` builds
    /// them and carries the descriptor.
    ///
    /// # What each kind can and cannot then do
    ///
    /// **Occlusion: refused, and not by Metal.**
    /// [`crcbl_hal::CommandEncoder`] has no begin/end query verb, so
    /// `setVisibilityResultMode:offset:` has no seam call to be reached from and
    /// no work a caller records could ever count into the buffer.
    /// [`QueryKind::check_supported`](crcbl_hal::QueryKind::check_supported)
    /// therefore refuses the kind here and on every other backend — see
    /// [`crcbl_hal::NO_OCCLUSION_QUERY_VERB`]. The visibility arm below is left
    /// standing: `new_visibility_buffer` builds the pool that verb would count
    /// into, and this is where it would be reached from.
    ///
    /// **Timestamp: the pool exists and a pass writes it.**
    /// [`PassTimestampWrites`](crcbl_hal::PassTimestampWrites) on a render or
    /// compute pass descriptor becomes an entry in Metal's own
    /// `sampleBufferAttachments`, which is the one placement Metal offers and
    /// exactly the one the seam asks for — `crcbl_mtl::command` carries that, and
    /// `crate::adapter`'s `TIMESTAMP_SAMPLING_POINT` is the device question it
    /// rests on.
    ///
    /// **Pipeline statistics: the pool exists and nothing can write it**, for
    /// precisely the reason the occlusion kind cannot. `PassTimestampWrites`
    /// names timestamps and the seam has no other query verb, so there is no
    /// call a caller could record that would sample
    /// `MTLCommonCounterSetStatistic`. What this kind can do is be created,
    /// resolved into a buffer and destroyed; [`Device::supports`] claims that and
    /// no more, and [`Device::query_results`] refuses it on the width — see this
    /// module's `STATISTICS_ARE_WIDER_THAN_A_U64`.
    ///
    /// # No device has run any of this
    ///
    /// The counter path is written and type-checked and **has never executed**:
    /// the Mac this backend's CI runs on advertises `counterSets=0` and
    /// `AtStageBoundary=false`, so `crate::adapter` reports neither feature there
    /// and every call below takes the refusal instead. `crcbl_hal::DIVERGENCES`
    /// keeps both rows for that reason, and says so in those words.
    ///
    /// # Errors
    ///
    /// [`HalError::Unsupported`] for [`QueryKind::Occlusion`] and for a
    /// counter-sampled kind this device does not report the feature for,
    /// [`HalError::InvalidDescriptor`] for a set of no queries, and
    /// [`HalError::OutOfDeviceMemory`] if the allocation fails.
    fn create_query_set(&self, desc: &QuerySetDesc<'_>) -> Result<QuerySetHandle, HalError> {
        desc.kind.check_supported(BackendKind::Metal)?;
        crate::query::check_count(desc.count)?;
        let raw = match desc.kind {
            QueryKind::Occlusion => QuerySetRaw::Visibility(self.new_visibility_buffer(desc)?),
            QueryKind::Timestamp => QuerySetRaw::Counters(self.new_counter_sample_buffer(
                desc,
                Features::TIMESTAMP_QUERY,
                WITHOUT_TIMESTAMP_QUERY,
            )?),
            QueryKind::PipelineStatistics => {
                QuerySetRaw::Counters(self.new_counter_sample_buffer(
                    desc,
                    Features::PIPELINE_STATISTICS_QUERY,
                    WITHOUT_PIPELINE_STATISTICS_QUERY,
                )?)
            }
        };
        let handle = self.state().query_sets.insert(QuerySetEntry {
            owner: self.inner.id,
            kind: desc.kind,
            raw,
            count: desc.count,
        });
        Ok(self.stamp(handle))
    }

    /// Releases the set's Metal object, whichever of the two it is.
    ///
    /// No deletion queue, for the reason this module's docs give for every other
    /// `destroy_*`: an `MTLCommandBuffer` retains the resources its encoders
    /// name, so releasing the last reference to a buffer a submitted
    /// [`reset_query_set`](crcbl_hal::CommandEncoder::reset_query_set) is still
    /// filling frees it after that command buffer completes rather than during.
    /// The same holds of an `MTLCounterSampleBuffer` a pass descriptor named:
    /// `MTLRenderPassDescriptor` retains the sample buffer its attachment
    /// carries, and the command buffer retains the descriptor's contents.
    fn destroy_query_set(&self, set: QuerySetHandle) {
        let mut state = self.state();
        take_owned(&mut state.query_sets, set, &*self.inner);
    }

    /// Reads a set's results, which is a different call for each of the two
    /// objects behind one.
    ///
    /// An occlusion pool is read with a memcpy: the seam's "directly, without a
    /// resolve-to-buffer round trip" is free there because the pool *is* the
    /// destination, it is `Shared` storage with a `contents` pointer, and there
    /// is nothing to resolve. A counter sample buffer is read with
    /// `resolveCounterRange:`, which is Metal's own device-side call for exactly
    /// this and needs no encoder either. `crcbl-dx12` has to submit a command
    /// list inside this call for the same read, because an `ID3D12QueryHeap` can
    /// be neither mapped nor resolved without one.
    ///
    /// **A caller still has to have waited.** Metal makes a `Shared` allocation
    /// coherent at command-buffer boundaries, so a read taken while the command
    /// buffer that filled the pool is still running sees whatever was there
    /// before — the same rule `Device::request_readback` is built around, and the
    /// reason it exists rather than this call blocking.
    ///
    /// # A timestamp comes back in nanoseconds, and Metal states no period
    ///
    /// The seam reports nanoseconds and leaves each backend to convert from what
    /// its API counts in. Vulkan and D3D12 each state a fixed rate; Metal states
    /// none at all, because `sampleTimestamps:gpuTimestamp:` correlates the two
    /// clocks at the moment of asking. So the conversion is two correlations —
    /// one taken when this device opened, one taken here — and
    /// `crate::query`'s `timestamp_nanos` is the arithmetic, which is the one
    /// part of this path a machine without Metal can check.
    ///
    /// A sample nothing wrote resolves to `MTLCounterErrorValue`, and a device
    /// whose GPU clock does not move has no rate at all; both read back as `0`,
    /// which is the seam's degrading rule rather than an error.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`] for a set this
    /// device did not create, [`HalError::InvalidDescriptor`] for a range that
    /// exceeds the set, and [`HalError::Unsupported`] for a
    /// [`QueryKind::PipelineStatistics`] set — see this module's
    /// `STATISTICS_ARE_WIDER_THAN_A_U64`, which is the wall `crcbl-dx12` meets
    /// from the same side.
    fn query_results(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [u64],
    ) -> Result<(), HalError> {
        let resolved = self.inner.query_set_raw(set)?;
        crate::query::check_range(resolved.count, first_query, out.len() as u64)?;
        // The refusal is written as "this kind does not resolve one `u64` per
        // query" rather than as "this kind is statistics", so it is the shape of
        // `out` that decides it — and a fourth query kind wider than a `u64`
        // would be refused here rather than reading whichever of its counters
        // happened to come first. `crcbl-dx12` frames it the same way.
        if crate::query::result_bytes(resolved.kind) != size_of::<u64>() as u64 {
            return Err(unsupported(STATISTICS_ARE_WIDER_THAN_A_U64));
        }
        if out.is_empty() {
            return Ok(());
        }
        match &resolved.raw {
            QuerySetRaw::Visibility(raw) => {
                let state = self.state();
                let offset = crate::query::span_bytes(resolved.kind, u64::from(first_query));
                let contents = raw.contents();
                // SAFETY: `contents` points at the `buffer_bytes(count)` bytes of
                // a `Shared` allocation this device made for this set, and
                // `check_range` has just bounded `first_query + out.len()` by
                // that count — so the source span is inside the allocation. The
                // two regions cannot overlap: `out` is a caller-owned slice and
                // the source is the buffer's own storage. The pointer does not
                // escape this block, and the device lock is held for the whole
                // copy. The copy is byte-wise, so neither end needs an alignment
                // `contents` does not promise.
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        contents.as_ptr().cast::<u8>().add(offset as usize),
                        out.as_mut_ptr().cast::<u8>(),
                        size_of_val(out),
                    );
                }
                drop(state);
            }
            QuerySetRaw::Counters(raw) => {
                self.resolve_counters_into(&resolved, raw, first_query, out)
            }
        }
        Ok(())
    }

    // --- synchronisation ---

    /// Creates a semaphore: `MTLSharedEvent` for a timeline, `MTLEvent` for a
    /// binary one.
    ///
    /// # Timeline
    ///
    /// `MTLSharedEvent` is a one-for-one fit: a monotonic `u64` that the GPU
    /// signals through `encodeSignalEvent:value:`, that the GPU waits on
    /// through `encodeWaitForEvent:value:`, and that the CPU can both read
    /// (`signaledValue`) and block on (`waitUntilSignaledValue:timeoutMS:`).
    /// The seam's [`SemaphoreKind::Timeline::initial_value`] becomes a CPU-side
    /// `setSignaledValue:` before the object is ever handed out.
    ///
    /// # Binary, and the one rule it comes with
    ///
    /// Metal has no one-shot GPU-only signal, so a binary semaphore is a plain
    /// `MTLEvent` — device-private, and deliberately *not* a shared one, because
    /// a binary semaphore has no CPU-visible value and lending it one would
    /// invite exactly the reads [`Device::semaphore_value`] refuses. The value
    /// is kept in this crate's own `SemaphoreEntry`: a submission that signals it
    /// encodes the next integer, and a submission that waits on it waits for
    /// the one most recently encoded. **So a binary semaphore must be signalled
    /// by an earlier submission than the one that waits on it**, which is how
    /// the seam says they are used ("the swapchain owns them").
    ///
    /// That rule was left open against WSI acquire, where in Vulkan the
    /// *presentation engine* signals and no submission does. **The swapchain
    /// closed it by not needing it:** `nextDrawable` blocks the CPU and hands
    /// back a ready texture, so `crcbl_mtl::swapchain` creates no semaphore at
    /// all and hands back `None` for both of [`AcquiredFrame`]'s — the
    /// implicit-acquire shape the seam documents for `crcbl-webgpu`. Nothing
    /// here signals a binary semaphore from outside a submission, so the rule
    /// stands unweakened.
    fn create_semaphore(&self, desc: &SemaphoreDesc<'_>) -> Result<SemaphoreHandle, HalError> {
        // **The declaration has to be true.** `supports` answers the timeline
        // rows through `Features::TIMELINE_SEMAPHORE`, and `MTLSharedEvent` is
        // core Metal — so without this check a device opened without the feature
        // declares timelines unsupported and then builds one anyway. The same
        // inconsistency was found and fixed on `crcbl-vk` by running the seam
        // suite with `CRCBL_SEAM_WITHHOLD=all`; this backend is held to it by
        // the same step on its own CI job.
        if matches!(desc.kind, SemaphoreKind::Timeline { .. })
            && !self
                .inner
                .caps
                .features
                .contains(Features::TIMELINE_SEMAPHORE)
        {
            return Err(not_yet(
                "a timeline semaphore on a device opened without Features::TIMELINE_SEMAPHORE",
            ));
        }
        let label = desc.label.map(NSString::from_str);
        let (raw, shared) = match desc.kind {
            SemaphoreKind::Timeline { initial_value } => {
                let Some(shared) = self.inner.raw.newSharedEvent() else {
                    return Err(HalError::Backend(
                        "MTLDevice::newSharedEvent returned nil".to_string(),
                    ));
                };
                shared.setSignaledValue(initial_value);
                if let Some(label) = label.as_deref() {
                    shared.setLabel(Some(label));
                }
                let raw: Retained<ProtocolObject<dyn MTLEvent>> =
                    ProtocolObject::from_retained(shared.clone());
                (raw, Some(shared))
            }
            SemaphoreKind::Binary => {
                let Some(raw) = self.inner.raw.newEvent() else {
                    return Err(HalError::Backend(
                        "MTLDevice::newEvent returned nil".to_string(),
                    ));
                };
                if let Some(label) = label.as_deref() {
                    raw.setLabel(Some(label));
                }
                (raw, None)
            }
        };
        let encoded = match desc.kind {
            SemaphoreKind::Timeline { initial_value } => initial_value,
            SemaphoreKind::Binary => 0,
        };
        let handle = self.state().semaphores.insert(SemaphoreEntry {
            owner: self.inner.id,
            raw,
            shared,
            encoded,
            signalling: VecDeque::new(),
        });
        Ok(self.stamp(handle))
    }

    fn destroy_semaphore(&self, semaphore: SemaphoreHandle) {
        // No deletion queue, for the reason the module docs give: an
        // `MTLCommandBuffer` retains every object it references, so an event a
        // committed submission still has to signal outlives this call by
        // itself.
        let mut state = self.state();
        take_owned(&mut state.semaphores, semaphore, &*self.inner);
    }

    /// The value the timeline has reached: see `SemaphoreEntry::reached`
    /// for why that can trail `signaledValue`.
    fn semaphore_value(&self, semaphore: SemaphoreHandle) -> Result<u64, HalError> {
        let mut state = self.state();
        let entry = lookup_mut(&mut state.semaphores, "semaphore", semaphore, &*self.inner)?;
        let Some(shared) = entry.shared.clone() else {
            return Err(HalError::Unsupported {
                backend: BackendKind::Metal,
                what: "a binary semaphore has no value to read",
            });
        };
        Ok(entry.reached(&shared))
    }

    /// Advances a timeline from the host with `MTLSharedEvent`'s
    /// `setSignaledValue:`.
    ///
    /// This is what makes a submit-time wait on a value nothing has encoded
    /// satisfiable on a one-queue backend
    /// ([`Capability::TimelineWaitBeforeSignal`]): the value arrives from
    /// outside the queue, so the queue does not have to reach a later
    /// submission to produce it. [`Device::submit`] refused such a wait until
    /// this call existed, and no longer does.
    ///
    /// # The floor is what has been *encoded*, not what has been signalled
    ///
    /// `setSignaledValue:` is a plain assignment: Metal will set the event
    /// backwards without a diagnostic, and every waiter past the higher value
    /// then stops waking on a queue that is otherwise healthy. So the seam's
    /// forwards-only rule is checked here, against the same `encoded` floor
    /// [`Device::submit`] uses — a signal sitting in a committed command buffer
    /// has not fired yet, and comparing against `signaledValue` would let the
    /// host take a number that submission is already going to use.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidHandle`] or [`HalError::ForeignObject`];
    /// [`HalError::Unsupported`] for a binary semaphore, which is a plain
    /// `MTLEvent` with no host-visible value; and
    /// [`HalError::InvalidDescriptor`] for a value that does not exceed the
    /// floor.
    fn signal_semaphore(&self, semaphore: SemaphoreHandle, value: u64) -> Result<(), HalError> {
        let mut state = self.state();
        let entry = lookup(&state.semaphores, "semaphore", semaphore, &*self.inner)?;
        let Some(shared) = entry.shared.as_ref() else {
            return Err(HalError::Unsupported {
                backend: BackendKind::Metal,
                what: "a binary semaphore has no value to signal; it is an MTLEvent driven one \
                       integer at a time by the submissions that use it",
            });
        };
        let floor = entry.encoded;
        if value <= floor {
            return Err(HalError::InvalidDescriptor(format!(
                "a timeline semaphore signalled with {value} has already been signalled with \
                 {floor}; MTLSharedEvent values are monotonic and a waiter on the higher value \
                 would never wake"
            )));
        }
        let shared = shared.clone();
        shared.setSignaledValue(value);
        let local = local_handle::<SemaphoreEntry, _>("semaphore", semaphore, &*self.inner)?;
        if let Some(entry) = state.semaphores.get_mut(local) {
            entry.encoded = value;
        }
        Ok(())
    }

    /// Blocks until every wait is satisfied, or until the timeout runs out.
    ///
    /// Metal offers one wait per event (`waitUntilSignaledValue:timeoutMS:`)
    /// rather than Vulkan's wait-on-many, so several waits are performed in
    /// sequence against a shared deadline — which is the same answer either way,
    /// because the seam's contract is that *all* of them must be reached. The
    /// deadline rather than a per-wait timeout is what stops N waits taking N
    /// times as long to time out.
    ///
    /// Metal counts in **milliseconds** and the seam counts in nanoseconds, so
    /// the remaining budget is rounded *up*: rounding down would turn a
    /// sub-millisecond timeout into a busy poll that never waits at all.
    fn wait_semaphores(&self, waits: &[SemaphoreWait], timeout_ns: u64) -> Result<bool, HalError> {
        if waits.is_empty() {
            return Ok(true);
        }
        let mut events = Vec::with_capacity(waits.len());
        {
            let state = self.state();
            for wait in waits {
                let entry = lookup(&state.semaphores, "semaphore", wait.semaphore, &*self.inner)?;
                let Some(shared) = entry.shared.as_ref() else {
                    return Err(HalError::Unsupported {
                        backend: BackendKind::Metal,
                        what: "a binary semaphore cannot be waited on from the CPU",
                    });
                };
                events.push((shared.clone(), wait.value));
            }
        }
        // The lock is released before blocking: holding it across a wait would
        // deadlock against the very submission that is going to signal.
        let start = Instant::now();
        for (event, value) in events {
            let remaining = if timeout_ns == u64::MAX {
                u64::MAX
            } else {
                let elapsed = u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX);
                timeout_ns.saturating_sub(elapsed)
            };
            // Round up, and never to zero for a non-zero budget.
            let milliseconds = if remaining == u64::MAX {
                u64::MAX
            } else {
                remaining.div_ceil(1_000_000)
            };
            if !event.waitUntilSignaledValue_timeoutMS(value, milliseconds) {
                // Not an error: a frame-pacing poll times out routinely.
                return Ok(false);
            }
        }
        // Every event has fired; the command buffers that fired them may not
        // have completed yet (see `SemaphoreEntry::reached`). They are past
        // their last command, so this wait is the moment between the two and
        // is not held to the timeout. The lock is released first, as above.
        let carrying: Vec<_> = {
            let state = self.state();
            waits
                .iter()
                .filter_map(|wait| {
                    lookup(&state.semaphores, "semaphore", wait.semaphore, &*self.inner)
                        .ok()
                        .map(|entry| {
                            entry
                                .signalling
                                .iter()
                                .take_while(|(pending, _)| *pending <= wait.value)
                                .map(|(_, command_buffer)| command_buffer.clone())
                                .collect::<Vec<_>>()
                        })
                })
                .flatten()
                .collect()
        };
        for command_buffer in carrying {
            command_buffer.waitUntilCompleted();
        }
        Ok(true)
    }

    /// Blocks until the device has finished everything submitted so far.
    ///
    /// Metal has no `vkDeviceWaitIdle`. What it has is ordering: an
    /// `MTLCommandQueue` runs its command buffers in commit order, so an empty
    /// command buffer committed now completes only after everything committed
    /// before it, and waiting on that one waits for all of them. That is the
    /// standard Metal idiom for a device idle and it is what this does.
    ///
    /// It is a real wait today even though [`Device::submit`] still refuses:
    /// the queue is real, the command buffer is real, and this is the call that
    /// proves both work. When submission lands, nothing here changes.
    fn wait_idle(&self) -> Result<(), HalError> {
        let command_buffer = self.new_command_buffer("crcbl wait_idle")?;
        command_buffer.commit();
        command_buffer.waitUntilCompleted();
        if command_buffer.status() == MTLCommandBufferStatus::Error {
            return Err(HalError::DeviceLost(format!(
                "the wait_idle command buffer failed: {}",
                crate::fault::describe(&command_buffer)
            )));
        }
        Ok(())
    }

    // --- commands ---

    fn create_command_encoder(&self, desc: &CommandEncoderDesc<'_>) -> Box<dyn CommandEncoder> {
        Box::new(MetalCommandEncoder::new(Arc::clone(&self.inner), desc))
    }

    fn destroy_command_buffer(&self, buffer: CommandBufferHandle) {
        // Releasing the last reference is the whole of it, and it is safe even
        // mid-flight: an `MTLCommandBuffer` is retained by its queue until it
        // completes, and it retains every resource it references. The seam
        // requires the caller to have waited anyway.
        let mut state = self.state();
        take_owned(&mut state.command_buffers, buffer, &*self.inner);
    }

    /// Commits command buffers to the queue, with the waits before and the
    /// signals after.
    ///
    /// # Metal has no `vkQueueSubmit`, so this is three things at once
    ///
    /// An `MTLCommandBuffer` is created already recording and `commit` *is* the
    /// submission, so there is no submit-info structure to fill and nowhere to
    /// hang a wait or a signal except on a command buffer. The three parts of
    /// [`SubmitInfo`] therefore land in three different places:
    ///
    /// * **Signals go on the last command buffer**, through
    ///   `encodeSignalEvent:value:`. That call is legal only when no encoder is
    ///   open on the buffer, which is exactly the state
    ///   [`CommandEncoder::finish`] leaves it in, and it fires when the GPU has
    ///   finished everything encoded before it — which is the seam's "signalled
    ///   on completion".
    /// * **Waits go on a command buffer of their own, committed first.**
    ///   `encodeWaitForEvent:value:` has to precede the work it gates, and the
    ///   work's command buffer already has its encoders recorded, so there is no
    ///   way to insert one at the front. A leading empty buffer holding only the
    ///   waits does the job because a queue schedules its command buffers in
    ///   commit order — the same property `wait_idle` relies on.
    /// * **The command buffers themselves** are committed in order.
    ///
    /// # Wait-before-signal, and where the value comes from
    ///
    /// That same commit ordering is what makes a wait for a value **no earlier
    /// submission has encoded** unsatisfiable *from the queue*: the queue would
    /// have to reach a later submission to signal it, and it cannot while an
    /// earlier one is still waiting. With one queue and no host-side signal
    /// there was nowhere else the value could come from, so such a wait was
    /// refused here rather than left to stop the queue in silence.
    ///
    /// [`Device::signal_semaphore`] is where it comes from now, and the refusal
    /// is gone with it — which is what [`Capability::TimelineWaitBeforeSignal`]
    /// claims on this backend. A caller that submits such a wait and never
    /// signals the value still stops this queue, exactly as the same mistake
    /// stops a Vulkan queue; the seam's own use avoids it by construction,
    /// since a frames-in-flight timeline waits on the value the *previous*
    /// frame signalled.
    ///
    /// # Timeline values may not go backwards
    ///
    /// `MTLSharedEvent` is monotonic and so is the seam
    /// ([`SemaphoreSignal::value`](crcbl_hal::SemaphoreSignal::value) "must
    /// exceed the semaphore's current value"). Signalling a value at or below
    /// one already encoded does not fail loudly on Metal: the event simply
    /// never reaches the value a later waiter is blocked on, and the process
    /// hangs. The check below is against the highest value *encoded*, not the
    /// highest *signalled*, because a signal sitting in a committed buffer has
    /// not fired yet and comparing against `signaledValue` would let two
    /// in-flight submissions encode the same value.
    fn submit(&self, queue: QueueHandle, submit: &SubmitInfo<'_>) -> Result<(), HalError> {
        // First, because it is the one thing here with its own contract: a
        // handle from another device is a caller bug that must be reported as
        // the crossing it is.
        self.inner.check_queue(queue)?;
        let mut state = self.state();

        // Everything is resolved and checked before anything is committed. A
        // submission that fails halfway would leave some of its command buffers
        // running and some not, with no way to tell a caller which.
        let mut commands = Vec::with_capacity(submit.command_buffers.len());
        for handle in submit.command_buffers {
            let entry = lookup(
                &state.command_buffers,
                "command buffer",
                *handle,
                &*self.inner,
            )?;
            if entry.committed {
                return Err(HalError::InvalidDescriptor(
                    "this command buffer was already submitted; Metal raises on a second commit"
                        .to_string(),
                ));
            }
            // The same handle twice in one `SubmitInfo` would pass the flag
            // check above — nothing has been committed yet — and then reach
            // `commit` twice inside this call.
            if submit
                .command_buffers
                .iter()
                .filter(|other| *other == handle)
                .count()
                > 1
            {
                return Err(HalError::InvalidDescriptor(
                    "the same command buffer appears twice in one submission; Metal raises on a \
                     second commit"
                        .to_string(),
                ));
            }
            commands.push(entry.raw.clone());
        }
        let mut waits = Vec::with_capacity(submit.waits.len());
        for wait in submit.waits {
            let entry = lookup(&state.semaphores, "semaphore", wait.semaphore, &*self.inner)?;
            // A binary semaphore's value is the one most recently encoded onto
            // it; the seam says its `value` field is ignored.
            let value = if entry.shared.is_some() {
                // Taken as given, **including a value nothing has encoded a
                // signal past**. This used to be refused, because with one queue
                // and no host-side signal the only thing that could move a
                // timeline was a submission on this queue, and a queue cannot
                // reach a later submission's signal while an earlier one waits
                // for it. [`Device::signal_semaphore`] is the way out of that:
                // the value can now arrive from outside the queue, which is what
                // `encodeWaitForEvent:value:` is for and what
                // `Capability::TimelineWaitBeforeSignal` claims.
                //
                // A caller that submits such a wait and then never signals it
                // stops this queue, silently — Metal reports nothing for that.
                // So does Vulkan, for the same reason, and the seam does not
                // pretend otherwise on either: ordering is the caller's, and
                // that is what `SemaphoreWait` has always meant.
                wait.value
            } else {
                entry.encoded
            };
            waits.push((entry.raw.clone(), value));
        }
        let mut signals = Vec::with_capacity(submit.signals.len());
        for signal in submit.signals {
            let entry = lookup(
                &state.semaphores,
                "semaphore",
                signal.semaphore,
                &*self.inner,
            )?;
            // The floor is the highest value encoded onto this semaphore so
            // far, *including* by an earlier signal in this same submission —
            // otherwise two signals on one semaphore in one `SubmitInfo` would
            // both be checked against the stale value and could encode the same
            // number twice, which is the silent version of the hang below.
            let floor = signals
                .iter()
                .filter(|(handle, _, _)| *handle == signal.semaphore)
                .map(|(_, _, value)| *value)
                .max()
                .unwrap_or(entry.encoded);
            let value = if entry.shared.is_some() {
                if signal.value <= floor {
                    return Err(HalError::InvalidDescriptor(format!(
                        "a timeline semaphore signalled with {} has already been signalled with \
                         {floor}; MTLSharedEvent values are monotonic and a waiter on the higher \
                         value would never wake",
                        signal.value
                    )));
                }
                signal.value
            } else {
                floor + 1
            };
            signals.push((signal.semaphore, entry.raw.clone(), value));
        }
        if signals.is_empty() && commands.is_empty() && waits.is_empty() {
            // Nothing to do, and nothing to record as the completion point.
            return Ok(());
        }

        // A submission with signals but no work still needs somewhere to encode
        // them, and one with waits needs a buffer in front. Both are empty
        // command buffers, which is the cheapest object Metal has.
        let mut committed: Vec<Retained<ProtocolObject<dyn MTLCommandBuffer>>> = Vec::new();
        if !waits.is_empty() {
            let leading = self.new_command_buffer("crcbl submit waits")?;
            for (event, value) in &waits {
                leading.encodeWaitForEvent_value(event, *value);
            }
            committed.push(leading);
        }
        committed.extend(commands);
        if !signals.is_empty() {
            // Onto the last command buffer of the submission when there is one,
            // so the signal fires when *its* work is done rather than one
            // command buffer later.
            let last = match committed.last() {
                Some(last) => last.clone(),
                None => {
                    let trailing = self.new_command_buffer("crcbl submit signals")?;
                    committed.push(trailing.clone());
                    trailing
                }
            };
            for (_, event, value) in &signals {
                last.encodeSignalEvent_value(event, *value);
            }
        }
        let carrier = committed.last().cloned();

        for raw in &committed {
            raw.commit();
        }
        // Retained so that a failure is noticed even when nothing ever waits on
        // this submission — see `DeviceState::in_flight`. The sweep inside
        // `track` is what keeps that set bounded.
        for raw in &committed {
            state.track(raw.clone());
        }
        // Committed only now, for the same reason `crcbl-vk` bumps its
        // submission counter after `vkQueueSubmit2` rather than before: a value
        // recorded for a submission that never reached the driver would leave
        // every waiter on it stuck for the life of the process.
        for handle in submit.command_buffers {
            if let Ok(local) =
                local_handle::<CommandBufferEntry, _>("command buffer", *handle, &*self.inner)
                && let Some(entry) = state.command_buffers.get_mut(local)
            {
                entry.committed = true;
            }
        }
        for (handle, _, value) in signals {
            if let Ok(local) = local_handle::<SemaphoreEntry, _>("semaphore", handle, &*self.inner)
                && let Some(entry) = state.semaphores.get_mut(local)
            {
                entry.encoded = value;
                if let (Some(shared), Some(carrier)) = (entry.shared.clone(), carrier.as_ref()) {
                    // Pruned here as well as on every read, so a timeline
                    // nobody reads holds only the buffers still running.
                    entry.reached(&shared);
                    entry.signalling.push_back((value, carrier.clone()));
                }
            }
        }
        state.last_submission = committed.pop();
        Ok(())
    }

    // --- presentation ---

    /// Configures a `CAMetalLayer`, or builds the offscreen ring. See
    /// `crcbl_mtl::swapchain`.
    fn create_swapchain(&self, desc: &SwapchainDesc<'_>) -> Result<SwapchainHandle, SurfaceError> {
        self.create_swapchain_impl(desc)
    }

    fn reconfigure_swapchain(
        &self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(), SurfaceError> {
        self.reconfigure_swapchain_impl(swapchain, desc)
    }

    fn destroy_swapchain(&self, swapchain: SwapchainHandle) {
        self.destroy_swapchain_impl(swapchain);
    }

    /// `nextDrawable` on a layer, a ring step offscreen. See
    /// `crcbl_mtl::swapchain` for why neither returns a semaphore.
    fn acquire_next_frame(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<AcquiredFrame, SurfaceError> {
        self.acquire_next_frame_impl(swapchain)
    }

    fn present(&self, queue: QueueHandle, present: &PresentInfo<'_>) -> Result<(), SurfaceError> {
        self.present_impl(queue, present)
    }

    /// Blocks until `present_id`'s drawable has been shown, which on Metal
    /// means until the `addPresentedHandler:` block that present attached has
    /// run.
    ///
    /// Metal has neither a number for a present nor a handle to wait on, so the
    /// count is kept on this side of the seam and the caller's own id is what
    /// it is kept under; `crcbl_mtl::present` holds that ledger and
    /// `crcbl_mtl::swapchain` attaches the handler. The seam's immediate
    /// answers that do apply are an offscreen ring, which has no drawable, and
    /// an id this swapchain was never given — one whose present was refused, or
    /// one from before a reconfigure. The third, a device without
    /// [`Features::PRESENT_FEEDBACK`](crcbl_hal::Features::PRESENT_FEEDBACK),
    /// cannot arise here: every Metal device has the capability and
    /// `crcbl_mtl::adapter` reports it unconditionally.
    fn wait_until_presented(
        &self,
        swapchain: SwapchainHandle,
        present_id: u64,
        timeout: Duration,
    ) -> Result<(), SurfaceError> {
        self.wait_until_presented_impl(swapchain, present_id, timeout)
    }

    /// Always [`DisplayTiming::Unknown`]: this backend does not advertise
    /// [`Features::PRESENT_TIMING`](crcbl_hal::Features::PRESENT_TIMING).
    ///
    /// # What Metal and Core Animation offer, and why none of it is reachable
    ///
    /// `CAMetalLayer` has no refresh-cadence property at all. Its
    /// `maximumDrawableCount` is the size of the drawable ring — how many
    /// frames may be in flight — which is a swapchain image count and says
    /// nothing about the panel. What this backend *does* already have is
    /// `MTLDrawable`'s `addPresentedHandler:` and the `presentedTime` it
    /// carries, which is what [`Features::PRESENT_FEEDBACK`] is built on; two
    /// of those differenced give the interval between frames that were shown,
    /// which is a measurement of the loop rather than a statement about the
    /// display, and looks the same on a fixed panel and on a ProMotion one
    /// holding steady.
    ///
    /// The real answers are `CADisplayLink` — whose `targetTimestamp`,
    /// `duration` and `preferredFrameRateRange` between them do express the
    /// dynamics — and `NSScreen`'s `maximumFramesPerSecond` /
    /// `minimumRefreshInterval`. **Both are out of reach by this crate's own
    /// design, not by omission**: the module docs state that no `NSView`,
    /// `NSWindow` or `NSScreen` is ever reached from anywhere here, and that
    /// restriction is what discharges the crate's thread-affinity argument.
    /// Answering this properly on Metal is therefore a shell-side change that
    /// hands the timing down, not a query to add in this file.
    ///
    /// The handle is resolved first regardless, per the seam's obligation 3.
    fn display_timing(&self, swapchain: SwapchainHandle) -> Result<DisplayTiming, SurfaceError> {
        self.display_timing_impl(swapchain)
    }
}

/// Resolves a seam subresource count against the object's real extent.
///
/// [`ImageSubresourceRange::ALL`](crcbl_hal::ImageSubresourceRange::ALL) means
/// "every remaining one", and a count that runs past the end is clamped rather
/// than refused — the request is satisfiable, just wider than the object, and
/// Metal would raise on the raw number.
fn resolve_count(requested: u32, base: NSUInteger, total: NSUInteger) -> NSUInteger {
    let remaining = total.saturating_sub(base);
    if requested == crcbl_hal::ImageSubresourceRange::ALL {
        return remaining;
    }
    (requested as NSUInteger).min(remaining)
}

#[cfg(test)]
pub(crate) mod tests;
