//! The GPU half of the probe visibility capture: a depth cube per probe, drawn
//! from the scene's own static triangles, folded into the octahedral layers
//! `mesh.slang` reads.
//!
//! ```text
//!  world triangles ─┐
//!                   ├─▶ probe_capture.slang ─▶ distance atlas (R32Float tiles)
//!  six face matrices┘                                     │
//!                                                         ▼
//!  texel directions ──────────────▶ probe_octahedral.slang ──▶ moments buffer
//!                                                         │
//!                          copy_buffer_to_image ──────────▶ Rg32Float D2Array
//! ```
//!
//! The irradiance probes' raster sample producer — in the pipeline diagram
//! `docs/rendering.md` keeps, the half that says "depth cube per probe …
//! captured on load". [`crate::probe_visibility`]
//! owns the geometry a capture is *about* and
//! [`crcbl_shaders::probe_visibility`] owns the layout it produces; this module
//! is the pass between them.
//!
//! # Why not the shadow atlas's machinery
//!
//! [`crate::shadow`] already renders a point light as six 90° faces into a tile
//! atlas, in the same `+X, -X, +Y, -Y, +Z, -Z` order, and its **arithmetic** is
//! reused here — `face_matrix` is [`crate::shadow::point_matrix`]'s shape and
//! `face_of` is `mesh.slang`'s `point_face`. Its **pass** is not, and cannot
//! be: that atlas is a fixed budget of `SHADOW_TILES` slots handed out to a
//! frame's light list by a per-frame allocator, filled by the render graph from
//! the draw-generation path under a shadow cadence. A capture of sixty probes
//! wants three hundred and sixty tiles at once, off the graph, before the first
//! frame exists and with no light in the room. Sharing the tile budget would
//! mean either evicting the frame's shadows or capping the probe count at a
//! sixtieth of what a clipmap wants, so this draws its own atlas — and it draws
//! *distance* rather than depth, which a shadow map has no use for.
//!
//! # It is transient, and it is a one-off
//!
//! Every object here — the pipelines, the atlas, the buffers — is created, used
//! and destroyed inside [`capture`](crate::probe_capture::capture) and
//! [`recapture`](crate::probe_capture::recapture). The first runs once when a
//! scene's static geometry is placed; the second runs when a level scrolls, over
//! the slabs the step exposed.
//!
//! **They are still transient, and a scroll is what will decide otherwise.** A
//! step pays for the pipelines and the atlas over again, which is nothing beside
//! a load and is measurable beside a frame —
//! `docs/backlog/rendering-probe-scroll-and-capture.md` carries the measurement
//! and what hoisting them into the renderer would buy. Until a caller scrolls
//! often enough for that to show, holding a pipeline for the rest of the
//! process's life is storage for something that runs when a camera crosses a
//! probe.

mod commands;
mod geometry;
mod images;
mod pipelines;
mod uploads;

use crcbl_frame::texture::padded_row_pitch;
use crcbl_hal::{
    BindGroupHandle,
    BindGroupLayoutHandle,
    BufferDesc,
    BufferHandle,
    BufferUsage,
    ComputePipelineHandle,
    Device,
    GraphicsPipelineHandle,
    HalError,
    ImageHandle,
    ImageViewHandle,
    MemoryLocation,
    PipelineLayoutHandle,
    QueueHandle,
    ResourceState,
};
use crcbl_shaders::probe::ProbeVolume;
use crcbl_shaders::probe_visibility::{
    EXTENT,
    TEXEL_BYTES,
};
use glam::Vec3;

use self::commands::{
    Recording,
    encode,
};
use self::geometry::{
    ATLAS_COLUMNS,
    ATLAS_ROWS,
    FACE,
    FACES,
    probe_positions,
    scene_far,
};
use self::images::{
    build_atlas,
    build_target,
};
use self::pipelines::{
    build_raster,
    build_resolve,
};
use self::uploads::upload_inputs;
use crate::probe_visibility::{
    Occluder,
    Occluders,
    world_triangles,
};
use crate::texture::UploadedTexture;

/// Probes captured in one atlas full of tiles.
///
/// A capture of more than this is split into chunks that share one encoder and
/// one submission and take turns in the same atlas — which is what keeps the
/// memory constant as the probe count grows, and is the shape the clipmap's
/// thousands of probes need.
const PROBES_PER_CHUNK: u32 = ATLAS_COLUMNS * ATLAS_ROWS / FACES;

/// Everything [`capture`] created, so one path releases it whether the
/// capture succeeded or failed part-way.
#[derive(Default)]
struct Transients {
    buffers: Vec<BufferHandle>,
    images: Vec<ImageHandle>,
    views: Vec<ImageViewHandle>,
    bind_groups: Vec<BindGroupHandle>,
    bind_group_layouts: Vec<BindGroupLayoutHandle>,
    pipeline_layouts: Vec<PipelineLayoutHandle>,
    graphics: Vec<GraphicsPipelineHandle>,
    compute: Vec<ComputePipelineHandle>,
}

impl Transients {
    /// Releases everything, dependants before what they name. The device must
    /// be idle.
    fn run(self, device: &dyn Device) {
        for handle in self.bind_groups {
            device.destroy_bind_group(handle);
        }
        for handle in self.graphics {
            device.destroy_graphics_pipeline(handle);
        }
        for handle in self.compute {
            device.destroy_compute_pipeline(handle);
        }
        for handle in self.pipeline_layouts {
            device.destroy_pipeline_layout(handle);
        }
        for handle in self.bind_group_layouts {
            device.destroy_bind_group_layout(handle);
        }
        for handle in self.views {
            device.destroy_image_view(handle);
        }
        for handle in self.images {
            device.destroy_image(handle);
        }
        for handle in self.buffers {
            device.destroy_buffer(handle);
        }
    }
}

/// The shapes every step of one capture agrees on: how the probes are split
/// into chunks, how big the atlas that serves a chunk is, and where a probe's
/// moments sit in the buffer the copy reads.
///
/// One struct rather than a dozen locals threaded through five functions,
/// because every one of them is derived from the probe count and the device's
/// copy alignment and none of them may disagree between the pass that writes
/// and the copy that reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    /// Probes in the whole capture, which is layers in the image.
    probes: u32,
    /// Probes in one chunk — [`PROBES_PER_CHUNK`], or fewer if that is all
    /// there are.
    chunk_probes: u32,
    /// Chunks the capture is split into.
    chunks: u32,
    /// The distance atlas's extent, in texels.
    atlas_width: u32,
    atlas_height: u32,
    /// Bytes between two rows of one layer of the moments buffer.
    row_pitch: u64,
    /// Bytes between two layers of it.
    layer_pitch: u64,
}

impl Layout {
    /// The layout `probes` probes take on `device`.
    fn new(device: &dyn Device, probes: u32) -> Self {
        let chunk_probes = probes.clamp(1, PROBES_PER_CHUNK);
        let chunk_tiles = chunk_probes * FACES;
        let copy_alignment = device
            .caps()
            .limits
            .optimal_buffer_copy_offset_alignment
            .max(1);
        let row_bytes = u64::from(EXTENT) * TEXEL_BYTES as u64;
        let row_pitch = padded_row_pitch(row_bytes, TEXEL_BYTES as u32, copy_alignment);
        Self {
            probes,
            chunk_probes,
            chunks: probes.div_ceil(chunk_probes),
            atlas_width: ATLAS_COLUMNS * FACE,
            atlas_height: chunk_tiles.div_ceil(ATLAS_COLUMNS).max(1) * FACE,
            row_pitch,
            layer_pitch: row_pitch * u64::from(EXTENT),
        }
    }

    /// The `buffer_row_length` a copy of one layer names, in texels.
    fn row_texels(&self) -> u32 {
        u32::try_from(self.row_pitch / TEXEL_BYTES as u64).unwrap_or(u32::MAX)
    }

    /// The chunk-local probe count and the capture-global index its probe 0 is.
    fn chunk(&self, chunk: u32) -> (u32, u32) {
        let base = chunk * self.chunk_probes;
        (base, (self.probes - base).min(self.chunk_probes))
    }
}

/// Captures a visibility map for every probe of `volume` on the device, and
/// returns the `Rg32Float` array image `mesh.slang` binds.
///
/// [`None`] when there is nothing to capture — a volume with no probes, or a
/// scene with nothing placed. There is no geometry for a map to be about, and
/// leaving the caller's placeholder bound is the value that occludes nothing.
///
/// **The device must be idle and stays idle**: this records its own barriers,
/// submits, and blocks on [`Device::wait_idle`], on [`crate::texture`]'s terms.
/// It is a load path, not a frame path.
///
/// # Errors
///
/// [`HalError`] from any seam call. Everything created is released on every
/// path out, including the failing ones.
pub(crate) fn capture(
    device: &dyn Device,
    queue: QueueHandle,
    volume: &ProbeVolume,
    geometry: &Occluders,
    occluders: &[Occluder],
) -> Result<Option<UploadedTexture>, HalError> {
    let probes = volume.total();
    if probes == 0 {
        return Ok(None);
    }
    let rows: Vec<u32> = (0..probes).collect();
    let Some(triangles) = capture_triangles(geometry, occluders) else {
        return Ok(None);
    };

    let mut transients = Transients::default();
    let result = record(
        device,
        queue,
        volume,
        &triangles,
        &rows,
        None,
        &mut transients,
    );
    transients.run(device);
    // `record` created an image because this call passed no destination to
    // write into.
    result
}

/// Captures the maps of **only** `rows` and writes them into the layers of
/// `image` those rows name.
///
/// The irradiance probes' slab recapture: a level that scrolled
/// `k` probes along an axis has `k` slabs holding a map about where their probe
/// used to stand, and
/// [`ProbeVolume::exposed`](crcbl_shaders::probe::ProbeVolume::exposed) is which
/// — so what this pays for is the probes the step exposed and not the level.
/// Every other row of `image` is left exactly as it was, which is what makes the
/// addressing toroidal rather than merely wrapped.
///
/// `image` must be the one a [`capture`] of this volume's row count returned:
/// the copy names its layers by row, and a row past its layers is a copy no
/// backend accepts. Nothing to capture — no rows, or no geometry for a map to be
/// about — leaves it untouched.
///
/// **The device must be idle and stays idle**, on [`capture`]'s terms exactly.
///
/// # Errors
///
/// [`HalError`] from any seam call. Everything created is released on every path
/// out, including the failing ones; `image` is the caller's and is never
/// destroyed here.
pub(crate) fn recapture(
    device: &dyn Device,
    queue: QueueHandle,
    volume: &ProbeVolume,
    geometry: &Occluders,
    occluders: &[Occluder],
    rows: &[u32],
    image: ImageHandle,
) -> Result<(), HalError> {
    if rows.is_empty() || volume.total() == 0 {
        return Ok(());
    }
    let Some(triangles) = capture_triangles(geometry, occluders) else {
        return Ok(());
    };

    let mut transients = Transients::default();
    let result = record(
        device,
        queue,
        volume,
        &triangles,
        rows,
        Some(image),
        &mut transients,
    );
    transients.run(device);
    result.map(|_| ())
}

/// The world-space triangle soup a capture draws, or [`None`] when there is
/// nothing for a map to be about.
///
/// One place rather than two, because "a scene with nothing placed leaves the
/// maps alone" has to mean the same thing on both entry points.
fn capture_triangles(geometry: &Occluders, occluders: &[Occluder]) -> Option<Vec<[[f32; 3]; 3]>> {
    if geometry.is_empty() {
        return None;
    }
    let triangles = world_triangles(geometry, occluders);
    if triangles.is_empty() {
        return None;
    }
    Some(triangles)
}

/// [`capture`]'s and [`recapture`]'s shared body, recording what it creates into
/// `transients` as it goes.
///
/// `rows` are the table rows to fill, in the order the atlas draws them; `into`
/// is the image whose layers they name, or [`None`] to create one of
/// `volume.total()` layers and hand it back — which is what makes the answer an
/// [`Option`]: a call that was given a destination has nothing to give back.
///
/// The image it returns is deliberately **not** in `transients`: it is the one
/// object that outlives the call.
fn record(
    device: &dyn Device,
    queue: QueueHandle,
    volume: &ProbeVolume,
    triangles: &[[[f32; 3]; 3]],
    rows: &[u32],
    into: Option<ImageHandle>,
    transients: &mut Transients,
) -> Result<Option<UploadedTexture>, HalError> {
    let captured = u32::try_from(rows.len()).map_err(|_| {
        HalError::InvalidDescriptor(format!(
            "a probe visibility capture of {} rows is past what one image can hold",
            rows.len()
        ))
    })?;
    let layout = Layout::new(device, captured);
    // Where the probe in each row stands, then the rows this call is about.
    let table = probe_positions(volume);
    let positions: Vec<Vec3> = rows
        .iter()
        .map(|&row| table.get(row as usize).copied().unwrap_or(Vec3::ZERO))
        .collect();
    let far = scene_far(triangles, &positions);
    let inputs = upload_inputs(device, transients, &layout, &positions, triangles, far)?;
    let atlas = build_atlas(device, transients, &layout)?;

    let moments = make_buffer(
        device,
        transients,
        "probe visibility moments",
        layout.layer_pitch * u64::from(layout.probes),
        // Written by a shader, so **device local** — see
        // `crcbl_hal::MemoryLocation`, which refuses the alternative by name.
        BufferUsage::STORAGE | BufferUsage::TRANSFER_SRC,
        MemoryLocation::DeviceLocal,
    )?;

    let raster = build_raster(device, transients, &inputs)?;
    let resolve = build_resolve(device, transients, &inputs, atlas.colour_view, moments)?;
    let fresh = match into {
        Some(_) => None,
        None => Some(build_target(device, volume.total())?),
    };
    let image = match (into, &fresh) {
        (Some(image), _) => image,
        (None, Some(texture)) => texture.image,
        (None, None) => unreachable!("a call with no destination built one"),
    };

    let plan = Recording {
        layout,
        inputs,
        atlas,
        raster,
        resolve,
        moments,
        image,
        image_layers: volume.total(),
        // **`Undefined` only for an image created a moment ago**, which is the
        // one place it is right: there is no earlier access to order against and
        // nothing in it worth preserving. A recapture's destination is a
        // fragment stage's, and a barrier naming `Undefined` there would carry
        // no source scope and discard every layer the step did not expose.
        from: if into.is_some() {
            ResourceState::ShaderRead
        } else {
            ResourceState::Undefined
        },
        rows,
    };
    match encode(device, queue, &plan) {
        Ok(()) => Ok(fresh),
        Err(error) => {
            if let Some(texture) = fresh {
                texture.destroy(device);
            }
            Err(error)
        }
    }
}

/// Creates a buffer and records it for release.
fn make_buffer(
    device: &dyn Device,
    transients: &mut Transients,
    label: &str,
    size: u64,
    usage: BufferUsage,
    memory: MemoryLocation,
) -> Result<BufferHandle, HalError> {
    let handle = device.create_buffer(&BufferDesc {
        label: Some(label),
        size,
        usage,
        memory,
    })?;
    transients.buffers.push(handle);
    Ok(handle)
}

// `Instance::create_device` is native-only: see the `crcbl_hal::device` module docs.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
