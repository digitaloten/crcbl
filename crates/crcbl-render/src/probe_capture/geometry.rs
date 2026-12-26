//! Where each probe stands, the six faces it looks through, and where a
//! face's tile sits in the atlas.

use crcbl_hal::Rect2d;
use crcbl_shaders::probe::ProbeVolume;
use glam::{
    Mat4,
    Vec3,
};

/// Faces of a cube, and therefore tiles a probe takes in the atlas.
///
/// [`crate::shadow::POINT_FACES`]' number, and the same six directions in the
/// same order. Written out here rather than imported because this atlas is not
/// that one and a change to the shadow budget must not silently reshape a
/// visibility capture.
pub(super) const FACES: u32 = 6;

/// Texels along one side of a cube-face tile.
///
/// **Four times the octahedral map's own resolution, and that ratio is the
/// point.** A layer's interior is
/// [`SIDE`](crcbl_shaders::probe_visibility::SIDE) texels across the whole
/// sphere, so one of its texels spans about `sqrt(4π / SIDE²)` steradians —
/// roughly thirteen degrees. The resolve takes one *point* sample of a face per
/// direction, so the distance it records is the distance in a direction up to
/// half a face texel away from the one the layer means: at ninety degrees
/// across `FACE` texels that is under a degree, a twentieth of the octahedral
/// texel the value stands for, and well inside
/// [`SURFACE_BIAS`](crcbl_shaders::probe_visibility::SURFACE_BIAS) for any
/// surface a metre-scale room puts near a probe. Doubling it again would halve
/// an error already an order under the quantity it perturbs, for four times the
/// pixels.
pub(super) const FACE: u32 = 64;

/// Tiles across the distance atlas, and therefore its width in tiles.
pub(super) const ATLAS_COLUMNS: u32 = 32;

/// The most tile rows one atlas holds. With [`ATLAS_COLUMNS`] and [`FACE`] this
/// is what caps the atlas at 2048 × 2048 — inside every device's
/// `max_image_2d`, and 16 MiB of `R32Float` beside as much `D32Float`, which is
/// a transient a load path can afford.
pub(super) const ATLAS_ROWS: u32 = 32;

/// The near plane of a face's frustum, in world units.
///
/// **Small on purpose**: geometry nearer than this is clipped away and the
/// texel it would have filled reads as open space, which is a probe that leaks
/// through the wall it is touching. A millimetre in a metre-scale world is
/// under any surface bias, and reversed-Z carries the resulting far/near ratio
/// without complaint because the depth here only decides *which* surface a
/// pixel keeps, never how far away it is — that number is the colour target's.
const NEAR: f32 = 1.0e-3;

/// The least a face's far plane may be, in world units, for a scene whose
/// geometry is all but on top of its probes.
pub(super) const MIN_FAR: f32 = 1.0;

/// The direction point-light face `face` looks along —
/// [`crate::shadow::face_axis`]' convention, which [`face_of`] indexes and
/// [`face_matrix`] looks down.
///
/// # Panics
///
/// If `face` is not one of [`FACES`] faces.
pub(super) fn face_axis(face: u32) -> Vec3 {
    match face {
        0 => Vec3::X,
        1 => Vec3::NEG_X,
        2 => Vec3::Y,
        3 => Vec3::NEG_Y,
        4 => Vec3::Z,
        5 => Vec3::NEG_Z,
        _ => panic!("a cube has {FACES} faces, not a face {face}"),
    }
}

/// Which face of the cube around a probe a direction falls in.
///
/// The six 90° frusta partition space by the major axis, so this is exact
/// rather than approximate; `probe_octahedral.slang`'s header says why. **The
/// shader does not transcribe this**: the answer travels with the direction in
/// the table [`record`](super::record) uploads, on the same terms the octahedral mapping does
/// — one place writes the rule, and the device reads data.
#[must_use]
pub(super) fn face_of(direction: [f32; 3]) -> u32 {
    let axis = direction.map(f32::abs);
    if axis[0] >= axis[1] && axis[0] >= axis[2] {
        return u32::from(direction[0] < 0.0);
    }
    if axis[1] >= axis[2] {
        return 2 + u32::from(direction[1] < 0.0);
    }
    4 + u32::from(direction[2] < 0.0)
}

/// A probe's world → face-clip matrix: a **90° perspective** down that face's
/// axis, reversed-Z.
///
/// [`crate::shadow::point_matrix`]'s arithmetic, including its choice of up
/// vector, and for its reasons: at 90° with a square aspect the frustum's edge
/// planes are the diagonals where the major axis changes, so six of these tile
/// the sphere exactly. `far` is shared by every face of every probe, because it
/// only has to reach past the scene.
///
/// # Panics
///
/// If `face` is not one of [`FACES`] faces.
pub(super) fn face_matrix(origin: Vec3, face: u32, far: f32) -> Mat4 {
    let axis = face_axis(face);
    // Not parallel to the axis. Which of the two it is only has to be
    // consistent, because the matrix that draws the tile and the matrix that
    // reads it are this one.
    let up = if axis.y == 0.0 { Vec3::Y } else { Vec3::Z };
    let view = glam::camera::rh::view::look_at_mat4(origin, origin + axis, up);
    glam::camera::rh::proj::directx::perspective(std::f32::consts::FRAC_PI_2, 1.0, far, NEAR) * view
}

/// Where tile `tile` of a chunk sits in the atlas.
pub(super) fn tile_rect(tile: u32) -> Rect2d {
    let column = tile % ATLAS_COLUMNS;
    let row = tile / ATLAS_COLUMNS;
    Rect2d {
        x: (column * FACE) as i32,
        y: (row * FACE) as i32,
        width: FACE,
        height: FACE,
    }
}

/// The far plane every face uses: far enough that no triangle in the scene is
/// clipped away from any probe.
///
/// The scene's own bounding box against the volume's, so it is a fact about
/// this capture rather than a constant that a large room would silently
/// outgrow. [`MIN_FAR`] is the floor for a degenerate scene, where the box is a
/// point.
pub(super) fn scene_far(triangles: &[[[f32; 3]; 3]], probes: &[Vec3]) -> f32 {
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for triangle in triangles {
        for corner in triangle {
            for axis in 0..3 {
                low[axis] = low[axis].min(corner[axis]);
                high[axis] = high[axis].max(corner[axis]);
            }
        }
    }
    let mut far = MIN_FAR;
    for probe in probes {
        // The farthest corner of the box from this probe, which is the farthest
        // point of it: for each axis, whichever end is further away.
        let mut reach = 0.0f32;
        for axis in 0..3 {
            let span = (probe[axis] - low[axis])
                .abs()
                .max((probe[axis] - high[axis]).abs());
            reach += span * span;
        }
        far = far.max(reach.sqrt());
    }
    // A hair past the box, so a triangle exactly on the far plane is kept.
    far * 1.01
}

/// Where the probe in each row of `volume`'s table stands — entry `i` is row
/// `i`, which is also layer `i` of the image.
///
/// **The clipmap's levels one after another, finest first**, each of them
/// `x`-fastest within itself and **wrapped by that level's scroll offset**.
/// That is
/// [`ProbeVolume::row`](crcbl_shaders::probe::ProbeVolume::row)'s order and
/// `mesh.slang`'s `probe_row` reads it, which is what makes a row and a layer
/// one probe across the whole volume rather than only within a level — and what
/// makes a scrolled level's rows still name the probes they held.
///
/// Indexed by row rather than pushed in cell order, because a scrolled level's
/// cell order is not its row order: cell `(0, 0, 0)` of a level that has stepped
/// once along `x` stands in the row cell `(1, 0, 0)` had.
pub(super) fn probe_positions(volume: &ProbeVolume) -> Vec<Vec3> {
    let mut positions = vec![Vec3::ZERO; volume.total() as usize];
    for level in 0..volume.level_count() {
        for z in 0..volume.counts[2].max(1) {
            for y in 0..volume.counts[1].max(1) {
                for x in 0..volume.counts[0].max(1) {
                    let cell = [x, y, z];
                    let row = volume.row(level, cell) as usize;
                    if let Some(slot) = positions.get_mut(row) {
                        *slot = Vec3::from_array(volume.position(level, cell));
                    }
                }
            }
        }
    }
    positions
}
