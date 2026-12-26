//! Host-side and null-backend tests of the probe visibility capture.

use super::geometry::{
    MIN_FAR,
    face_axis,
    face_matrix,
    face_of,
    tile_rect,
};
use super::pipelines::WORKGROUP;
use super::*;
use crcbl_shaders::probe_visibility::texel_direction;

/// **The pair the resolve rests on**: for every texel of a layer, the face
/// its direction's major axis picks is a face whose 90° frustum really does
/// contain that direction, and the tile coordinate it projects to is inside
/// the tile.
///
/// This is the host mirror of `probe_octahedral.slang`'s whole lookup —
/// `face_of`, then `mul(faces[…], float4(direction, 0))`, then the NDC to
/// tile-uv map — written here as the same expressions in the same order. A
/// face order that disagreed with [`face_matrix`], or a `y` flip the wrong
/// way round, reads a tile of somewhere else and draws a frame that still
/// has occlusion in it.
#[test]
fn the_six_faces_cover_every_texel_direction() {
    let origin = Vec3::new(1.5, -2.0, 0.75);
    let far = 40.0;
    for y in 0..EXTENT {
        for x in 0..EXTENT {
            let direction = texel_direction(x, y);
            let face = face_of(direction);
            let matrix = face_matrix(origin, face, far);
            let clip = matrix * glam::Vec4::new(direction[0], direction[1], direction[2], 0.0);
            assert!(
                clip.w > 0.0,
                "texel ({x}, {y}) projects behind face {face}'s eye"
            );
            let ndc = clip.truncate() / clip.w;
            assert!(
                ndc.x.abs() <= 1.0 + 1.0e-4 && ndc.y.abs() <= 1.0 + 1.0e-4,
                "texel ({x}, {y}) lands at {ndc:?} of face {face}, outside its tile"
            );
            // And the point one unit along the direction from the probe
            // projects to the same place, which is what lets the shader
            // pass `w = 0` and never name the probe's position.
            let point = Vec3::from_array(direction) + origin;
            let full = matrix * point.extend(1.0);
            let full_ndc = full.truncate() / full.w;
            assert!(
                (full_ndc.x - ndc.x).abs() <= 1.0e-4 && (full_ndc.y - ndc.y).abs() <= 1.0e-4,
                "texel ({x}, {y}) projects to {ndc:?} as a direction and {full_ndc:?} as a \
                 point"
            );
        }
    }
}

/// The face a direction straight down an axis picks is that axis's own
/// face, in the order `crate::shadow` uses — [`face_of`] and
/// [`face_axis`] agreeing is what makes the uploaded table's `w` name the
/// tile [`face_matrix`] drew.
#[test]
fn each_axis_picks_its_own_face() {
    for face in 0..FACES {
        let axis = face_axis(face);
        assert_eq!(face_of(axis.to_array()), face, "face {face}'s own axis");
    }
}

/// Every tile of a chunk lands inside the atlas, and no two tiles overlap.
#[test]
fn the_tiles_of_one_chunk_tile_the_atlas() {
    let mut seen = std::collections::HashSet::new();
    for tile in 0..PROBES_PER_CHUNK * FACES {
        let rect = tile_rect(tile);
        assert!(rect.x >= 0 && rect.y >= 0);
        assert!(
            rect.x as u32 + rect.width <= ATLAS_COLUMNS * FACE,
            "tile {tile} runs past the atlas's width"
        );
        assert!(
            rect.y as u32 + rect.height <= ATLAS_ROWS * FACE,
            "tile {tile} runs past the atlas's height"
        );
        assert!(seen.insert((rect.x, rect.y)), "tile {tile} shares a corner");
    }
}

/// The row pitch is at least a row, on the alignment, and a whole number of
/// texels — the three things the copy needs of it, on every alignment a
/// device reports.
#[test]
fn the_row_pitch_holds_a_row_on_every_alignment() {
    let row = u64::from(EXTENT) * TEXEL_BYTES as u64;
    for alignment in [1u64, 4, 8, 16, 64, 256, 512] {
        let pitch = padded_row_pitch(row, TEXEL_BYTES as u32, alignment);
        assert!(pitch >= row, "an alignment of {alignment} lost a texel");
        assert!(pitch.is_multiple_of(alignment), "off {alignment}");
        assert!(
            pitch.is_multiple_of(TEXEL_BYTES as u64),
            "a pitch of {pitch} is not a whole number of texels"
        );
    }
}

/// The far plane reaches past every corner of the scene from every probe,
/// which is what stops a wall being clipped out of a capture.
#[test]
fn the_far_plane_reaches_the_whole_scene() {
    let triangles = [[[-5.0, 0.0, -5.0], [5.0, 0.0, -5.0], [0.0, 3.0, 6.0]]];
    let probes = [Vec3::new(-4.0, 1.0, -4.0), Vec3::new(4.0, 2.0, 5.0)];
    let far = scene_far(&triangles, &probes);
    for probe in probes {
        for triangle in &triangles {
            for corner in triangle {
                let reach = (Vec3::from_array(*corner) - probe).length();
                assert!(far > reach, "a corner {reach} away is past a far of {far}");
            }
        }
    }
}

/// An empty scene still yields a usable far plane rather than a zero one,
/// which would make every matrix degenerate.
#[test]
fn an_empty_scene_still_has_a_far_plane() {
    assert!(scene_far(&[], &[Vec3::ZERO]) >= MIN_FAR);
}

/// **One capture covers every level of the clipmap**, and layer `i` stands
/// where probe row `i` does.
///
/// The layer order is the whole of what makes a row and a visibility map one
/// probe, and nothing else in the tree can catch it drifting: `mesh.slang`'s
/// `probe_row` reads a layer index it computed itself, so a capture that
/// walked its levels in another order draws a room lit through the wrong
/// walls and no assertion anywhere says which. The positions are checked
/// against [`ProbeVolume::position`], which is where the clipmap's geometry
/// is decided.
#[test]
fn a_capture_walks_every_level_in_the_order_the_table_is_in() {
    let volume = ProbeVolume {
        origin: [-2.0, 1.0, -3.0],
        inv_spacing: [0.5, 1.0, 0.25],
        counts: [3, 2, 2],
        levels: 3,
        steps: crcbl_shaders::probe::ProbeSteps::default(),
    };
    let positions = probe_positions(&volume);
    assert_eq!(
        positions.len(),
        volume.total() as usize,
        "a capture must have one layer per row of the whole table"
    );
    for level in 0..volume.level_count() {
        for z in 0..volume.counts[2] {
            for y in 0..volume.counts[1] {
                for x in 0..volume.counts[0] {
                    let row =
                        volume.level_row(level) + (z * volume.counts[1] + y) * volume.counts[0] + x;
                    assert_eq!(
                        positions[row as usize],
                        Vec3::from_array(volume.position(level, [x, y, z])),
                        "row {row} is level {level}'s cell ({x}, {y}, {z})"
                    );
                }
            }
        }
    }
    // Anti-vacuity: a coarser level really does stand somewhere else, so
    // the equalities above are not comparing one grid against itself three
    // times over.
    assert_ne!(positions[0], positions[volume.per_level() as usize]);
}

/// **A volume of more probes than one chunk holds records every chunk**,
/// which is the only thing in the tree that takes [`encode`](super::commands::encode)'s loop round
/// more than once.
///
/// [`PROBES_PER_CHUNK`] tiles is one atlas full, and every scene the engine
/// ships captures inside one — so the second turn is dead code that no
/// golden, no e2e run and no other test here can reach. A capture that
/// stopped after the first chunk would leave every probe past it holding
/// whatever the moments buffer was created with, and the frames it lit would
/// be plausible: the layers exist, the image binds, and only the far corner
/// of a big enough volume is wrong.
///
/// The counts are read off the recorded stream rather than off the layout,
/// because the layout is what the loop is *supposed* to walk and the stream
/// is what it walked. One cube pass and one resolve dispatch per chunk, a
/// draw per tile across the **whole** volume, and a last dispatch smaller
/// than the first — the partial chunk, which is the case an off-by-one in
/// the count hands the shader as a full one.
#[test]
fn a_capture_of_more_probes_than_one_chunk_records_every_chunk() {
    use crcbl_hal::null::{
        Command,
        NullInstance,
        Recorder,
    };
    use crcbl_hal::{
        DeviceDesc,
        Features,
        Instance,
        QueueKind,
    };

    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    let device = instance
        .create_device(&DeviceDesc {
            label: Some("probe capture chunks"),
            adapter: adapter.id,
            required_features: Features::GPU_DRIVEN,
            optional_features: Features::empty(),
            compatible_surface: None,
        })
        .expect("the null backend always opens");
    let queue = device.queue(QueueKind::Graphics).expect("always present");

    // The demo scene's own geometry under one instance: a capture needs a
    // triangle soup to draw, and this is the cheapest real one rather than
    // a second hand-written cube.
    let mut scene = crate::scene::demo();
    scene.capacities.probes = 1;
    let ids: Vec<u32> = (0..scene.meshes.len() as u32).collect();
    let geometry = Occluders::from_scene(&scene, &ids);
    let placed = [Occluder {
        mesh: ids[0],
        transform: glam::Mat4::IDENTITY,
    }];
    assert!(
        !world_triangles(&geometry, &placed).is_empty(),
        "the fixture must place triangles, or `capture` returns None and every count \
         below is zero"
    );

    // Ten probes past one atlas full, so the last chunk is a partial one.
    let volume = ProbeVolume {
        origin: [-2.0, -1.0, -2.0],
        inv_spacing: [1.0; 3],
        counts: [6, 6, 5],
        levels: 1,
        steps: crcbl_shaders::probe::ProbeSteps::default(),
    };
    let probes = volume.total();
    let layout = Layout::new(device.as_ref(), probes);
    assert!(
        layout.chunks > 1,
        "a fixture of {probes} probes fits in {} chunk(s), so it takes the loop round \
         once and this test would hold with the loop deleted",
        layout.chunks
    );

    let captured = capture(device.as_ref(), queue, &volume, &geometry, &placed)
        .expect("the null backend accepts every descriptor")
        .expect("a volume with probes and a scene with triangles has a map to capture");
    captured.destroy(device.as_ref());

    let commands = recorder.commands();
    let passes = commands
        .iter()
        .filter(|command| {
            matches!(command, Command::BeginRenderPass { label: Some(label), .. }
                if label == "probe capture cube")
        })
        .count();
    assert_eq!(
        passes as u32, layout.chunks,
        "the capture recorded {passes} cube passes for {} chunks",
        layout.chunks
    );

    let draws = commands
        .iter()
        .filter(|command| matches!(command, Command::Draw { .. }))
        .count();
    assert_eq!(
        draws as u32,
        probes * FACES,
        "a draw per face of every probe, not of the first chunk's"
    );

    let dispatches: Vec<u32> = commands
        .iter()
        .filter_map(|command| match command {
            Command::Dispatch { x, .. } => Some(*x),
            _ => None,
        })
        .collect();
    let expected: Vec<u32> = (0..layout.chunks)
        .map(|chunk| {
            let (_, count) = layout.chunk(chunk);
            (count * EXTENT * EXTENT).div_ceil(WORKGROUP)
        })
        .collect();
    assert_eq!(
        dispatches, expected,
        "one resolve per chunk, each over its own chunk's probes"
    );
    assert!(
        expected.last() < expected.first(),
        "the fixture's last chunk must be a partial one, or nothing here reads the \
         count the loop passes"
    );
}

/// **A scrolled level's layers follow its rows rather than its cells**, so
/// the map in layer `i` is about the probe row `i` addresses.
///
/// The capture and `mesh.slang` agree on a row through
/// [`ProbeVolume::row`], and a walk that pushed positions in cell order
/// would put every one of a scrolled level's maps a slab away from the probe
/// that reads it — a room lit through the wrong wall, and no assertion
/// anywhere else says which.
#[test]
fn a_scrolled_capture_puts_each_row_where_the_volume_addresses_it() {
    let mut volume = ProbeVolume {
        origin: [-2.0, 1.0, -3.0],
        inv_spacing: [0.5, 1.0, 0.25],
        counts: [3, 2, 4],
        levels: 2,
        steps: crcbl_shaders::probe::ProbeSteps::default(),
    };
    volume.steps[0] = [1, -1, 5];
    volume.steps[1] = [-2, 0, 1];
    let positions = probe_positions(&volume);
    assert_eq!(positions.len(), volume.total() as usize);
    for level in 0..volume.level_count() {
        for z in 0..volume.counts[2] {
            for y in 0..volume.counts[1] {
                for x in 0..volume.counts[0] {
                    let row = volume.row(level, [x, y, z]);
                    assert_eq!(
                        positions[row as usize],
                        Vec3::from_array(volume.position(level, [x, y, z])),
                        "row {row} is not level {level}'s cell ({x}, {y}, {z})"
                    );
                }
            }
        }
    }
    // Anti-vacuity: the scroll really did permute the rows, so the walk
    // above is not the unscrolled one under another name.
    let still = ProbeVolume {
        steps: crcbl_shaders::probe::ProbeSteps::default(),
        ..volume
    };
    assert_ne!(
        positions,
        probe_positions(&still),
        "the fixture's scroll moved no row, so this holds with the wrap deleted"
    );
}

/// **A recapture draws the rows it was given and copies into their layers,
/// and nothing else** — the whole of what makes a scroll cost a slab rather
/// than a level.
///
/// Read off the recorded stream rather than off the arguments: the count of
/// draws is what says only those probes were rasterised, and the set of
/// destination layers is what says each of their maps landed where the table
/// addresses it. A recapture that copied layer `i` to layer `i` would pass
/// every other check here and light the wrong probes.
///
/// **And its barrier names [`ResourceState::ShaderRead`]**, not
/// `Undefined`: the layers the step did not expose are the ones a scroll
/// exists to keep, and a barrier discarding the image would throw them away
/// on every backend allowed to.
#[test]
fn a_recapture_writes_only_the_layers_the_step_exposed() {
    use crcbl_hal::null::{
        Command,
        NullInstance,
        Recorder,
    };
    use crcbl_hal::{
        DeviceDesc,
        Features,
        Instance,
        QueueKind,
    };

    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    let device = instance
        .create_device(&DeviceDesc {
            label: Some("probe recapture"),
            adapter: adapter.id,
            required_features: Features::GPU_DRIVEN,
            optional_features: Features::empty(),
            compatible_surface: None,
        })
        .expect("the null backend always opens");
    let queue = device.queue(QueueKind::Graphics).expect("always present");

    let mut scene = crate::scene::demo();
    scene.capacities.probes = 1;
    let ids: Vec<u32> = (0..scene.meshes.len() as u32).collect();
    let geometry = Occluders::from_scene(&scene, &ids);
    let placed = [Occluder {
        mesh: ids[0],
        transform: glam::Mat4::IDENTITY,
    }];

    let mut volume = ProbeVolume {
        origin: [-2.0, -1.0, -2.0],
        inv_spacing: [1.0; 3],
        counts: [4, 3, 2],
        levels: 1,
        steps: crcbl_shaders::probe::ProbeSteps::default(),
    };
    let captured = capture(device.as_ref(), queue, &volume, &geometry, &placed)
        .expect("the null backend accepts every descriptor")
        .expect("a volume with probes and a scene with triangles has a map to capture");

    let mut steps = volume.steps;
    steps[0][0] = 1;
    let rows = volume.exposed(&steps);
    assert_eq!(
        rows.len() as u32,
        volume.counts[1] * volume.counts[2],
        "a step of one along x exposes one slab"
    );
    assert!(
        (rows.len() as u32) < volume.total(),
        "the fixture must keep some rows, or this holds for a recapture of the level"
    );
    volume.steps = steps;

    recorder.clear();
    recapture(
        device.as_ref(),
        queue,
        &volume,
        &geometry,
        &placed,
        &rows,
        captured.image,
    )
    .expect("the null backend accepts every descriptor");

    let commands = recorder.commands();
    let draws = commands
        .iter()
        .filter(|command| matches!(command, Command::Draw { .. }))
        .count();
    assert_eq!(
        draws as u32,
        rows.len() as u32 * FACES,
        "a recapture drew {draws} faces for {} exposed rows",
        rows.len()
    );

    let layers: Vec<u32> = commands
        .iter()
        .filter_map(|command| match command {
            Command::CopyBufferToImage(copy) if copy.image == captured.image => {
                Some(copy.image_subresource.base_layer)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        layers, rows,
        "the recapture copied into layers that are not the rows the step exposed"
    );

    let discarded = commands.iter().any(|command| match command {
        Command::Barrier { images, .. } => images.iter().any(|barrier| {
            barrier.image == captured.image && barrier.from == ResourceState::Undefined
        }),
        _ => false,
    });
    assert!(
        !discarded,
        "the recapture discarded the image it was supposed to be writing a slab of"
    );

    captured.destroy(device.as_ref());
    recorder.assert_valid();
}
