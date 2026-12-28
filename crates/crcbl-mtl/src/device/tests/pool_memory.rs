//! Measurement only: what creating shader modules and pipelines leaves alive on
//! a thread with no autorelease pool, and how much per pair.
//!
//! One process measures one cell, named by `CRCBL_POOL_MEMORY_*` variables.
//! `.github/workflows/exp-mtl-pool-memory.yml` runs the matrix.

use super::*;

use std::ffi::{
    CStr,
    c_char,
    c_int,
    c_void,
};
use std::sync::atomic::Ordering;

use crcbl_hal::{
    Capability,
    GraphicsPipelineHandle,
    MeshPipelineDesc,
    ShaderModuleHandle,
    Support,
};
use objc2::rc::autoreleasepool;

use crate::device::seam::{
    POOLED_CALLS,
    UNPOOLED_CALLS,
};

/// Pairs run before the first loop reading, so one-time caches are filled.
const WARMUP_PAIRS: u32 = 20;
/// Pairs after the warm-up at which a reading is taken.
const CHECKPOINTS: [u32; 4] = [0, 100, 200, 400];
/// Pairs whose autoreleased objects the census lists.
const CENSUS_PAIRS: u32 = 10;
/// Wait before a reading, for objects that Metal frees on threads of its own.
const SETTLE: Duration = Duration::from_millis(100);

// --- the process's memory ------------------------------------------------

const TASK_VM_INFO: u32 = 22;

/// `task_vm_info` up to its first revision, which ends at `phys_footprint`.
///
/// `mach/task_info.h` packs it to four bytes. Every 64-bit field here falls on
/// an eight-byte offset anyway, so plain `repr(C)` gives the same layout, which
/// the assertions below pin.
#[repr(C)]
#[derive(Default)]
struct TaskVmInfo {
    virtual_size: u64,
    region_count: i32,
    page_size: i32,
    resident_size: u64,
    /// `resident_size_peak` to `compressed_lifetime`, none of it read.
    unread: [u64; 15],
    phys_footprint: u64,
}

/// `TASK_VM_INFO_REV1_COUNT`, in the kernel's 32-bit units.
const TASK_VM_INFO_REV1_COUNT: u32 = 38;
const _: () = assert!(size_of::<TaskVmInfo>() == 4 * TASK_VM_INFO_REV1_COUNT as usize);
const _: () = assert!(core::mem::offset_of!(TaskVmInfo, phys_footprint) == 144);

/// `malloc_statistics_t` of `malloc/malloc.h`.
#[repr(C)]
#[derive(Default)]
struct MallocStatistics {
    blocks_in_use: u32,
    size_in_use: usize,
    max_size_in_use: usize,
    size_allocated: usize,
}

/// macOS's `RTLD_DEFAULT`.
const RTLD_DEFAULT: *mut c_void = core::ptr::without_provenance_mut(-2_isize as usize);

unsafe extern "C" {
    static mach_task_self_: u32;
    fn task_info(task: u32, flavor: u32, out: *mut i32, count: *mut u32) -> c_int;
    fn malloc_zone_statistics(zone: *mut c_void, stats: *mut MallocStatistics);
    fn getpagesize() -> c_int;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

#[derive(Clone, Copy)]
struct Memory {
    footprint_bytes: u64,
    inuse_bytes: u64,
    inuse_blocks: u64,
}

impl Memory {
    fn read() -> Self {
        let mut info = TaskVmInfo::default();
        let mut count = TASK_VM_INFO_REV1_COUNT;
        // SAFETY: `info` is `count` 32-bit units long, which is what the kernel
        // is told it may write, and `mach_task_self_` is this process's port.
        let status = unsafe {
            task_info(
                mach_task_self_,
                TASK_VM_INFO,
                (&raw mut info).cast(),
                &raw mut count,
            )
        };
        assert_eq!(status, 0, "task_info(TASK_VM_INFO) failed");
        assert_eq!(
            count, TASK_VM_INFO_REV1_COUNT,
            "task_info filled another revision of task_vm_info"
        );
        // SAFETY: takes nothing and only returns a number.
        let page_size = unsafe { getpagesize() };
        assert_eq!(info.page_size, page_size, "task_vm_info's layout is wrong");
        assert!(info.region_count > 0 && info.virtual_size >= info.resident_size);

        let mut heap = MallocStatistics::default();
        // SAFETY: a null zone asks for the sum over all zones, and `heap` is a
        // live `malloc_statistics_t`.
        unsafe { malloc_zone_statistics(core::ptr::null_mut(), &raw mut heap) };
        assert!(
            heap.size_in_use > 0 && heap.size_allocated >= heap.size_in_use,
            "malloc_zone_statistics reported nothing in use"
        );
        Self {
            footprint_bytes: info.phys_footprint,
            inuse_bytes: heap.size_in_use as u64,
            inuse_blocks: u64::from(heap.blocks_in_use),
        }
    }

    /// Fails unless both numbers see a block of known size come alive, which a
    /// wrong struct layout or a zone left out of the sum would not.
    fn check_the_readings_follow_an_allocation() {
        const BYTES: usize = 32 << 20;
        const EXPECTED: core::ops::Range<u64> =
            (BYTES as u64 - (8 << 20))..(BYTES as u64 + (8 << 20));
        std::thread::sleep(SETTLE);
        let before = Self::read();
        let block = core::hint::black_box(vec![0xA5_u8; BYTES]);
        let during = Self::read();
        drop(block);
        let footprint = during.footprint_bytes.wrapping_sub(before.footprint_bytes);
        let inuse = during.inuse_bytes.wrapping_sub(before.inuse_bytes);
        println!("CHECK allocated={BYTES} footprint_delta={footprint} inuse_delta={inuse}");
        assert!(EXPECTED.contains(&footprint), "phys_footprint missed it");
        assert!(EXPECTED.contains(&inuse), "malloc's in-use bytes missed it");
    }
}

// --- the cell --------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Module,
    Graphics,
    Compute,
    Mesh,
}

/// Where the pools are while the pairs run.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// One in each seam call.
    Call,
    /// None in the seam calls and none on the thread.
    Bare,
    /// None in the seam calls, one around the whole loop.
    Outer,
}

fn var(name: &str) -> String {
    let name = format!("CRCBL_POOL_MEMORY_{name}");
    std::env::var(&name).unwrap_or_else(|error| panic!("{name}: {error}"))
}

struct Cell {
    kind: Kind,
    mode: Mode,
    validation: bool,
    distinct: bool,
    /// The fields every line of this cell starts with.
    fields: String,
}

impl Cell {
    fn from_env() -> Self {
        let on_off = |name| match var(name).as_str() {
            "on" => true,
            "off" => false,
            other => panic!("CRCBL_POOL_MEMORY_{name} is `{other}`, not `on` or `off`"),
        };
        let (kind, mode) = (var("KIND"), var("MODE"));
        let (validation, distinct) = (on_off("VALIDATION"), on_off("DISTINCT"));
        let profile = if cfg!(debug_assertions) {
            "dev"
        } else {
            "release"
        };
        Self {
            fields: format!(
                "kind={kind} mode={mode} validation={} distinct={} repeat={} profile={profile}",
                u8::from(validation),
                u8::from(distinct),
                var("REPEAT"),
            ),
            kind: match kind.as_str() {
                "module" => Kind::Module,
                "graphics" => Kind::Graphics,
                "compute" => Kind::Compute,
                "mesh" => Kind::Mesh,
                other => panic!("unknown kind `{other}`"),
            },
            mode: match mode.as_str() {
                "call" => Mode::Call,
                "none" => Mode::Bare,
                "outer" => Mode::Outer,
                other => panic!("unknown mode `{other}`"),
            },
            validation,
            distinct,
        }
    }

    fn line(&self, n: u32, phase: &str, wall: Duration, calls: Duration) {
        std::thread::sleep(SETTLE);
        let memory = Memory::read();
        println!(
            "MEM {} n={n} footprint_bytes={} inuse_bytes={} inuse_blocks={} phase={phase} \
             wall_ms={:.3} calls_ms={:.3}",
            self.fields,
            memory.footprint_bytes,
            memory.inuse_bytes,
            memory.inuse_blocks,
            wall.as_secs_f64() * 1e3,
            calls.as_secs_f64() * 1e3,
        );
    }

    /// Proves which path the seam calls took, from the seam's own counters.
    fn check_pools(&self) {
        let (pooled, unpooled) = (
            POOLED_CALLS.load(Ordering::Relaxed),
            UNPOOLED_CALLS.load(Ordering::Relaxed),
        );
        println!(
            "PATH {} pooled_calls={pooled} unpooled_calls={unpooled}",
            self.fields
        );
        if self.mode == Mode::Call {
            assert!(pooled > 0 && unpooled == 0, "mode=call skipped a pool");
        } else {
            assert!(unpooled > 0 && pooled == 0, "a seam call opened a pool");
        }
    }
}

// --- the pairs ---------------------------------------------------------------

/// MSL whose constants differ by `index` and by process.
///
/// The constants are live in every stage, or the optimiser would drop them and
/// two sources would compile to the same function. The process's `salt` keeps a
/// shader cache on disk from serving one process what an earlier one compiled.
fn source(kind: Kind, salt: u32, index: u32) -> String {
    let depth = 0.25 + f64::from(index) / 131_072.0;
    let color = format!(
        "float4({:.8}, {:.8}, {:.8}, 1.0)",
        f64::from(index) / 65_536.0,
        f64::from(salt & 0xFFFF) / 65_536.0,
        f64::from(salt >> 16) / 65_536.0,
    );
    let body = match kind {
        Kind::Compute => format!(
            "kernel void computeMain(device uint4& out [[buffer(0)]]) {{\n\
                 out = uint4({index}u, {salt}u, 0u, 1u);\n\
             }}\n"
        ),
        Kind::Module | Kind::Graphics => format!(
            "struct Vertex {{ float4 position [[position]]; }};\n\
             [[vertex]] Vertex vertexMain(uint index [[vertex_id]]) {{\n\
                 const float2 corners[3] = {{ float2(0.0, 0.8), float2(-0.8, -0.8), \
                     float2(0.8, -0.8) }};\n\
                 Vertex out;\n\
                 out.position = float4(corners[index], {depth:.8}, 1.0);\n\
                 return out;\n\
             }}\n\
             [[fragment]] float4 fragmentMain() {{ return {color}; }}\n"
        ),
        Kind::Mesh => format!(
            "struct Vertex {{ float4 position [[position]]; }};\n\
             struct Primitive {{ float4 color; }};\n\
             using Triangle = metal::mesh<Vertex, Primitive, 3, 1, topology::triangle>;\n\
             [[mesh]] void meshMain(Triangle output) {{\n\
                 const float2 corners[3] = {{ float2(0.0, 0.8), float2(-0.8, -0.8), \
                     float2(0.8, -0.8) }};\n\
                 for (uint i = 0; i < 3; ++i) {{\n\
                     Vertex v; v.position = float4(corners[i], {depth:.8}, 1.0);\n\
                     output.set_vertex(i, v);\n\
                     output.set_index(i, i);\n\
                 }}\n\
                 Primitive p; p.color = {color};\n\
                 output.set_primitive(0, p);\n\
                 output.set_primitive_count(1);\n\
             }}\n\
             [[fragment]] float4 fragmentMain(Primitive primitive [[stage_in]]) {{\n\
                 return primitive.color;\n\
             }}\n"
        ),
    };
    format!("#include <metal_stdlib>\nusing namespace metal;\n{body}")
}

/// Creates and destroys one object of the cell's kind at a time.
struct Pairs<'a> {
    device: &'a MetalDevice,
    kind: Kind,
    distinct: bool,
    salt: u32,
    /// Declares nothing, although the kernel writes a buffer: no pipeline here
    /// is ever bound, and creation does not compare the two.
    layout: PipelineLayoutHandle,
    /// The module every pipeline of a cell without `distinct` is built from.
    shared: Option<ShaderModuleHandle>,
    next_index: u32,
}

impl<'a> Pairs<'a> {
    fn new(device: &'a MetalDevice, cell: &Cell) -> Self {
        let clock = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock is past 1970");
        let mut pairs = Self {
            device,
            kind: cell.kind,
            distinct: cell.distinct,
            salt: std::process::id().rotate_left(16)
                ^ clock.subsec_nanos()
                ^ clock.as_secs() as u32,
            layout: empty_layout(device),
            shared: None,
            next_index: 0,
        };
        if pairs.kind != Kind::Module && !pairs.distinct {
            pairs.shared = Some(autoreleasepool(|_| pairs.module(0)));
        }
        pairs
    }

    fn module(&self, index: u32) -> ShaderModuleHandle {
        let msl = source(self.kind, self.salt, index);
        self.device
            .create_shader_module(&msl_module(&msl, "pool memory"))
            .expect("valid MSL compiles")
    }

    /// Runs one pair and returns the time its own two calls took.
    ///
    /// A pipeline's own module is created and destroyed in pools of this
    /// function's in every mode, so that only the pipeline calls differ.
    fn run(&mut self) -> Duration {
        let index = if self.distinct { self.next_index } else { 0 };
        self.next_index += 1;
        if self.kind == Kind::Module {
            let msl = source(self.kind, self.salt, index);
            let desc = msl_module(&msl, "pool memory");
            let start = Instant::now();
            let module = self
                .device
                .create_shader_module(&desc)
                .expect("valid MSL compiles");
            self.device.destroy_shader_module(module);
            return start.elapsed();
        }
        let module = self
            .shared
            .unwrap_or_else(|| autoreleasepool(|_| self.module(index)));
        let start = Instant::now();
        self.pipeline(module);
        let calls = start.elapsed();
        if self.shared.is_none() {
            autoreleasepool(|_| self.device.destroy_shader_module(module));
        }
        calls
    }

    fn pipeline(&self, module: ShaderModuleHandle) {
        let entry = |entry_point| ShaderEntry {
            module,
            entry_point,
        };
        let raster = |created: Result<GraphicsPipelineHandle, HalError>| {
            self.device
                .destroy_graphics_pipeline(created.expect("the pipeline builds"));
        };
        match self.kind {
            Kind::Module => unreachable!("a module cell builds no pipeline"),
            Kind::Compute => {
                let pipeline = self
                    .device
                    .create_compute_pipeline(&ComputePipelineDesc {
                        label: Some("pool memory"),
                        layout: self.layout,
                        compute: entry("computeMain"),
                        workgroup_size: [1, 1, 1],
                    })
                    .expect("the pipeline builds");
                self.device.destroy_compute_pipeline(pipeline);
            }
            Kind::Graphics => raster(self.device.create_graphics_pipeline(&GraphicsPipelineDesc {
                label: Some("pool memory"),
                layout: self.layout,
                vertex: entry("vertexMain"),
                fragment: Some(entry("fragmentMain")),
                primitive: PrimitiveState::default(),
                depth_stencil: None,
                multisample: MultisampleState::default(),
                color_targets: &[ColorTargetState::opaque(Format::Rgba8Unorm)],
            })),
            Kind::Mesh => raster(self.device.create_mesh_pipeline(&MeshPipelineDesc {
                label: Some("pool memory"),
                layout: self.layout,
                task: None,
                task_workgroup_size: [1, 1, 1],
                mesh: entry("meshMain"),
                mesh_workgroup_size: [1, 1, 1],
                fragment: Some(entry("fragmentMain")),
                primitive: PrimitiveState::default(),
                depth_stencil: None,
                multisample: MultisampleState::default(),
                color_targets: &[ColorTargetState::opaque(Format::Rgba8Unorm)],
            })),
        }
    }

    fn finish(self) {
        if let Some(module) = self.shared {
            self.device.destroy_shader_module(module);
        }
        self.device.destroy_pipeline_layout(self.layout);
    }
}

/// Opens the device, or says why this cell cannot run on it.
fn open_for(cell: &Cell) -> Option<(crate::fault::Validated, MetalDevice)> {
    // libtest leaves its `test … ` line open when the output is not captured.
    println!();
    let (validated, device) = open_device();
    assert_eq!(
        validated.report().layer_installed,
        cell.validation,
        "Metal's validation layer is not in the state this cell names"
    );
    let support = device.supports(Capability::MeshShading);
    if cell.kind == Kind::Mesh && support != Support::Yes {
        println!("SKIP {} reason={support:?}", cell.fields);
        return None;
    }
    Some((validated, device))
}

/// Runs the loop on the calling thread, printing a reading at each checkpoint,
/// and returns the pairs run after the warm-up.
fn run_checkpoints(cell: &Cell, pairs: &mut Pairs<'_>, limit: Duration) -> u32 {
    let started = Instant::now();
    let mut done = 0;
    for checkpoint in CHECKPOINTS {
        // The reading at zero follows the warm-up, and carries its times.
        let target = if checkpoint == 0 {
            WARMUP_PAIRS
        } else {
            checkpoint - done
        };
        let segment = Instant::now();
        let mut calls = Duration::ZERO;
        let mut ran = 0;
        while ran < target && (checkpoint == 0 || started.elapsed() < limit) {
            calls += pairs.run();
            ran += 1;
        }
        let wall = segment.elapsed();
        if checkpoint != 0 {
            done += ran;
        }
        if ran > 0 {
            cell.line(done, "loop", wall, calls);
        }
        if ran < target {
            println!(
                "CUT {} n={done} limit_secs={}",
                cell.fields,
                limit.as_secs()
            );
            break;
        }
    }
    done
}

/// **Measures one cell of the matrix; it asserts nothing about the sizes.**
#[test]
#[ignore = "a measurement; .github/workflows/exp-mtl-pool-memory.yml runs it"]
fn pool_memory_of_repeated_creation_is_measured() {
    let cell = Cell::from_env();
    let limit = Duration::from_secs(var("MAX_SECS").parse().expect("whole seconds"));
    let Some((_validated, device)) = open_for(&cell) else {
        return;
    };
    Memory::check_the_readings_follow_an_allocation();
    let mut pairs = Pairs::new(&device, &cell);

    // Every mode runs on a fresh thread, so that the pools are the only
    // difference. Readings up to `after_drain` are taken on that thread, which
    // is therefore still alive.
    let done = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                cell.line(0, "before_warmup", Duration::ZERO, Duration::ZERO);
                if cell.mode != Mode::Outer {
                    return run_checkpoints(&cell, &mut pairs, limit);
                }
                let (done, drain) = autoreleasepool(|_| {
                    let done = run_checkpoints(&cell, &mut pairs, limit);
                    (done, Instant::now())
                });
                cell.line(done, "after_drain", drain.elapsed(), Duration::ZERO);
                done
            })
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    });
    // `join` returns once the thread is gone, its thread-local destructors
    // included, and those drain what it autoreleased outside any pool.
    cell.line(done, "after_exit", Duration::ZERO, Duration::ZERO);
    cell.check_pools();
    pairs.finish();
}

/// **Lists the objects a few pairs leave in the thread's autorelease pool**, by
/// the Objective-C runtime's own `_objc_autoreleasePoolPrint`, which writes to
/// stderr one line per object.
#[test]
#[ignore = "a measurement; .github/workflows/exp-mtl-pool-memory.yml runs it"]
fn pool_memory_census_of_autoreleased_objects_is_printed() {
    let cell = Cell::from_env();
    assert!(cell.mode != Mode::Outer, "the census needs a bare thread");
    let Some((_validated, device)) = open_for(&cell) else {
        return;
    };
    const PRINT: &CStr = c"_objc_autoreleasePoolPrint";
    // SAFETY: `PRINT` is a C string, and a miss is reported as null.
    let print = unsafe { dlsym(RTLD_DEFAULT, PRINT.as_ptr()) };
    assert!(!print.is_null(), "this runtime has no {PRINT:?}");
    // SAFETY: the runtime declares it `void _objc_autoreleasePoolPrint(void)`.
    let print: unsafe extern "C" fn() = unsafe { core::mem::transmute(print) };
    let mut pairs = Pairs::new(&device, &cell);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            autoreleasepool(|_| {
                for _ in 0..WARMUP_PAIRS {
                    pairs.run();
                }
            });
            for _ in 0..CENSUS_PAIRS {
                pairs.run();
            }
            println!("CENSUS {} pairs={CENSUS_PAIRS}", cell.fields);
            // SAFETY: it reads the calling thread's own pool and changes nothing.
            unsafe { print() };
        });
    });
    cell.check_pools();
    pairs.finish();
}
