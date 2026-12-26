//! The host-visible buffers a capture reads, written before the encoder opens.

use crcbl_hal::{
    BufferHandle,
    BufferUsage,
    Device,
    HalError,
    MemoryLocation,
};
use crcbl_shaders::probe_visibility::{
    EXTENT,
    texel_direction,
};
use glam::Vec3;

use super::geometry::{
    ATLAS_COLUMNS,
    FACE,
    FACES,
    face_matrix,
    face_of,
};
use super::{
    Layout,
    Transients,
    make_buffer,
};

/// Bytes of `probe_capture.slang`'s `CaptureFace`: a `float4x4` and a `float4`.
pub(super) const FACE_BLOCK_BYTES: u64 = 64 + 16;

/// Bytes of `probe_octahedral.slang`'s `OctahedralParams`: eight `uint`s.
pub(super) const PARAMS_BYTES: u64 = 8 * 4;

/// Bytes one `float4x4` occupies in the face-matrix buffer.
const MATRIX_BYTES: u64 = 64;

/// The host-visible buffers a capture reads, written once before the encoder
/// opens.
#[derive(Clone, Copy, Debug)]
pub(super) struct Inputs {
    /// The world-space triangle soup the cube pass pulls its vertices from.
    pub(super) geometry: BufferHandle,
    /// Vertices in that soup — three per triangle.
    pub(super) vertices: u32,
    /// One `float4` per texel of a layer: the direction, and its cube face in
    /// `w`.
    pub(super) directions: BufferHandle,
    /// Every probe's six world → face-clip matrices.
    pub(super) matrices: BufferHandle,
    /// Every tile's `CaptureFace` block, one dynamic offset apart.
    pub(super) blocks: BufferHandle,
    /// Bytes between two of those blocks.
    pub(super) face_stride: u32,
    /// Every chunk's `OctahedralParams` block, one dynamic offset apart.
    pub(super) params: BufferHandle,
    /// Bytes between two of those.
    pub(super) params_stride: u32,
}

/// Writes the triangle soup, the direction table, the face matrices, the
/// per-tile blocks and the per-chunk parameters.
///
/// **Every buffer spans the whole capture rather than one chunk**, and that is
/// what lets the chunks share an encoder: a host-visible buffer rewritten
/// between two recorded passes would hold only its last contents by the time
/// either of them ran.
pub(super) fn upload_inputs(
    device: &dyn Device,
    transients: &mut Transients,
    layout: &Layout,
    positions: &[Vec3],
    triangles: &[[[f32; 3]; 3]],
    far: f32,
) -> Result<Inputs, HalError> {
    let (geometry, vertices) = upload_geometry(device, transients, triangles)?;
    let directions = upload_directions(device, transients)?;
    let (face_stride, params_stride) = dynamic_strides(device)?;
    let (matrices, blocks) = upload_face_blocks(device, transients, positions, far, face_stride)?;
    let params = upload_params(device, transients, layout, params_stride)?;
    Ok(Inputs {
        geometry,
        vertices,
        directions,
        matrices,
        blocks,
        face_stride,
        params,
        params_stride,
    })
}

/// Writes the world-space triangle soup the cube pass pulls its vertices from,
/// returning the buffer and the vertex count.
fn upload_geometry(
    device: &dyn Device,
    transients: &mut Transients,
    triangles: &[[[f32; 3]; 3]],
) -> Result<(BufferHandle, u32), HalError> {
    let vertices = u32::try_from(triangles.len() * 3).map_err(|_| {
        HalError::InvalidDescriptor(format!(
            "a probe visibility capture of {} triangles is past what one draw can name",
            triangles.len()
        ))
    })?;
    let mut soup = Vec::with_capacity(vertices as usize * 3 * size_of::<f32>());
    for triangle in triangles {
        for corner in triangle {
            for value in corner {
                soup.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    let geometry = make_buffer(
        device,
        transients,
        "probe capture geometry",
        soup.len() as u64,
        BufferUsage::STORAGE,
        MemoryLocation::HostUpload,
    )?;
    device.write_buffer(geometry, 0, &soup)?;
    Ok((geometry, vertices))
}

/// Writes the direction table the resolve pass reads: one texel direction and
/// its cube face per texel, the same for every probe.
fn upload_directions(
    device: &dyn Device,
    transients: &mut Transients,
) -> Result<BufferHandle, HalError> {
    // `texel_direction` for every texel of a layer, once, with the cube face it
    // falls in beside it: the table is the same for every probe because the
    // layout is, and evaluating it on the host is what keeps
    // `crcbl_shaders::probe_visibility` the only place the octahedral mapping
    // and the border rule are written, and `geometry` the only place the face
    // order is.
    let mut table = Vec::with_capacity((EXTENT * EXTENT) as usize * 4 * size_of::<f32>());
    for y in 0..EXTENT {
        for x in 0..EXTENT {
            let direction = texel_direction(x, y);
            let face = face_of(direction) as f32;
            for value in direction.iter().chain(std::iter::once(&face)) {
                table.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    let directions = make_buffer(
        device,
        transients,
        "probe capture directions",
        table.len() as u64,
        BufferUsage::STORAGE,
        MemoryLocation::HostUpload,
    )?;
    device.write_buffer(directions, 0, &table)?;
    Ok(directions)
}

/// The dynamic-offset strides of the face-block and parameter buffers.
fn dynamic_strides(device: &dyn Device) -> Result<(u32, u32), HalError> {
    let alignment = device
        .caps()
        .limits
        .min_uniform_buffer_offset_alignment
        .max(1);
    let face_stride = u32::try_from(FACE_BLOCK_BYTES.next_multiple_of(alignment))
        .map_err(|_| dynamic_offset_refusal(alignment))?;
    let params_stride = u32::try_from(PARAMS_BYTES.next_multiple_of(alignment))
        .map_err(|_| dynamic_offset_refusal(alignment))?;
    Ok((face_stride, params_stride))
}

/// Writes every probe's six world → face-clip matrices and the `CaptureFace`
/// block per tile.
fn upload_face_blocks(
    device: &dyn Device,
    transients: &mut Transients,
    positions: &[Vec3],
    far: f32,
    face_stride: u32,
) -> Result<(BufferHandle, BufferHandle), HalError> {
    let tiles = positions.len() * FACES as usize;
    let mut matrix_bytes = Vec::with_capacity(tiles * MATRIX_BYTES as usize);
    let mut block_bytes = vec![0u8; tiles * face_stride as usize];
    for (probe, origin) in positions.iter().enumerate() {
        for face in 0..FACES {
            let columns = face_matrix(*origin, face, far).to_cols_array();
            for value in columns {
                matrix_bytes.extend_from_slice(&value.to_le_bytes());
            }
            let at = (probe * FACES as usize + face as usize) * face_stride as usize;
            write_floats(&mut block_bytes, at, &columns);
            write_floats(
                &mut block_bytes,
                at + MATRIX_BYTES as usize,
                &origin.to_array(),
            );
        }
    }
    let matrices = make_buffer(
        device,
        transients,
        "probe capture matrices",
        matrix_bytes.len() as u64,
        BufferUsage::STORAGE,
        MemoryLocation::HostUpload,
    )?;
    device.write_buffer(matrices, 0, &matrix_bytes)?;
    let blocks = make_buffer(
        device,
        transients,
        "probe capture faces",
        block_bytes.len() as u64,
        BufferUsage::UNIFORM,
        MemoryLocation::HostUpload,
    )?;
    device.write_buffer(blocks, 0, &block_bytes)?;
    Ok((matrices, blocks))
}

/// Writes the `OctahedralParams` block of every chunk.
fn upload_params(
    device: &dyn Device,
    transients: &mut Transients,
    layout: &Layout,
    params_stride: u32,
) -> Result<BufferHandle, HalError> {
    let mut param_bytes = vec![0u8; layout.chunks as usize * params_stride as usize];
    for chunk in 0..layout.chunks {
        let (base, count) = layout.chunk(chunk);
        let at = chunk as usize * params_stride as usize;
        // `probe_octahedral.slang`'s `OctahedralParams`, in declaration order.
        write_words(
            &mut param_bytes,
            at,
            &[
                count,
                base,
                EXTENT,
                FACE,
                ATLAS_COLUMNS,
                u32::try_from(layout.row_pitch / size_of::<f32>() as u64).unwrap_or(u32::MAX),
                u32::try_from(layout.layer_pitch / size_of::<f32>() as u64).unwrap_or(u32::MAX),
                0,
            ],
        );
    }
    let params = make_buffer(
        device,
        transients,
        "probe capture params",
        param_bytes.len() as u64,
        BufferUsage::UNIFORM,
        MemoryLocation::HostUpload,
    )?;
    device.write_buffer(params, 0, &param_bytes)?;
    Ok(params)
}

/// Writes `values` into `bytes` at `at`, little-endian, one word each.
fn write_floats(bytes: &mut [u8], at: usize, values: &[f32]) {
    for (lane, value) in values.iter().enumerate() {
        let slot = at + lane * size_of::<f32>();
        bytes[slot..slot + size_of::<f32>()].copy_from_slice(&value.to_le_bytes());
    }
}

/// [`write_floats`] for a block of `uint`s.
fn write_words(bytes: &mut [u8], at: usize, values: &[u32]) {
    for (lane, value) in values.iter().enumerate() {
        let slot = at + lane * size_of::<u32>();
        bytes[slot..slot + size_of::<u32>()].copy_from_slice(&value.to_le_bytes());
    }
}

/// The refusal a device whose dynamic-offset alignment does not fit a `u32`
/// earns — `crate::sprite_pass`' wording, for its reason.
fn dynamic_offset_refusal(alignment: u64) -> HalError {
    HalError::InvalidDescriptor(format!(
        "min_uniform_buffer_offset_alignment is {alignment}, which no dynamic offset can express"
    ))
}
