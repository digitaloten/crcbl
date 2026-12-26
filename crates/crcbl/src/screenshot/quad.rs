//! The flat quad fixtures: the plate mesh, its corner UVs and cluster bounds.

/// One authored quad `side` world units on a side, centred on the origin in the
/// plane `y = 0` and facing `+Y`, with a white vertex tint.
///
/// [`atmosphere_mirror_mesh`](super::sky::atmosphere_mirror_mesh)'s plate at
/// any size, for the fixtures that lay neutral floors and walls out of it —
/// [`Scene::StillPool`](super::Scene::StillPool) places it scaled and turned.
/// What the paragraphs on that function say about the tint and the cluster hold
/// for every caller.
pub(super) fn plate_mesh(
    label: &'static str,
    side: f32,
) -> crate::render::scene::MeshDesc<'static> {
    use crate::shaders::mesh::MeshVertex;
    use crate::shaders::meshlet::{
        MeshClusters,
        Meshlet,
    };

    let range = crate::shaders::mesh::demo_uv_range();
    let tint = [1.0, 1.0, 1.0, 1.0];
    let normal = [0.0, 1.0, 0.0];
    let half = 0.5 * side;
    // `crcbl_shaders::mesh`'s `+Y` face corner order, which `0 1 2, 0 2 3`
    // winds counter-clockwise seen from above.
    let corners = [
        [-half, 0.0, half],
        [half, 0.0, half],
        [half, 0.0, -half],
        [-half, 0.0, -half],
    ];
    let vertices: Vec<MeshVertex> = corners
        .iter()
        .zip(&SPECULAR_QUAD_UV)
        .map(|(corner, uv)| MeshVertex::from_normal(*corner, normal, tint, *uv, &range))
        .collect();

    let mut clusters = MeshClusters::default();
    // `specular_cluster_bounds` already writes the `+Y` axis and the cutoff of
    // one that a single flat quad in this plane has exactly.
    let bounds = specular_cluster_bounds(&corners);
    clusters.clusters.push(
        Meshlet::new(0, 4, 0, 2, bounds)
            .unwrap_or_else(|error| unreachable!("four vertices of fixture geometry: {error}")),
    );
    clusters.vertices.extend_from_slice(&[0, 1, 2, 3]);
    clusters.corners.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    clusters
        .check(vertices.len())
        .unwrap_or_else(|fault| unreachable!("the fixture's own cluster is in range: {fault}"));

    crate::render::scene::MeshDesc {
        label: std::borrow::Cow::Borrowed(label),
        geometry: crate::render::scene::Geometry::Flat {
            vertices: std::borrow::Cow::Owned(crate::shaders::mesh::vertex_bytes(&vertices)),
            uv_range: range,
            indices: std::borrow::Cow::Owned(vec![0u32, 1, 2, 0, 2, 3]),
            clusters,
            // No authored tangents, on `specular_plate_mesh`'s terms.
            flags: 0,
        },
    }
}

/// The four texture coordinates every quad of
/// [`specular_plate_mesh`](super::specular::specular_plate_mesh) carries,
/// in the corner order the `+Y` face of `crcbl_shaders::mesh::FACES` uses.
///
/// The plate names no page, so nothing samples through these — they are here
/// because a vertex has a UV lane and [`demo_uv_range`] is what it is quantised
/// against, and the unit square is the range that module declares.
///
/// [`demo_uv_range`]: crcbl_shaders::mesh::demo_uv_range
pub(super) const SPECULAR_QUAD_UV: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

/// The bounding sphere and normal cone of a run of this plate's vertices.
///
/// Every triangle of the plate is in the plane `y = 0` and wound the same way,
/// so the cone is exact rather than conservative: one axis, and a cutoff of one
/// meaning "every triangle faces exactly here". The **geometric** normal, which
/// is what a cluster cone is about — the authored normals swing either side of
/// it and no cull reads them.
pub(super) fn specular_cluster_bounds(
    positions: &[[f32; 3]],
) -> crate::shaders::meshlet::ClusterBounds {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for position in positions {
        for axis in 0..3 {
            min[axis] = min[axis].min(position[axis]);
            max[axis] = max[axis].max(position[axis]);
        }
    }
    let center = [
        0.5 * (min[0] + max[0]),
        0.5 * (min[1] + max[1]),
        0.5 * (min[2] + max[2]),
    ];
    let mut radius: f32 = 0.0;
    for position in positions {
        let offset = [
            position[0] - center[0],
            position[1] - center[1],
            position[2] - center[2],
        ];
        radius = radius
            .max((offset[0] * offset[0] + offset[1] * offset[1] + offset[2] * offset[2]).sqrt());
    }
    crate::shaders::meshlet::ClusterBounds {
        center,
        radius,
        cone_axis: [0.0, 1.0, 0.0],
        cone_cutoff: 1.0,
    }
}
