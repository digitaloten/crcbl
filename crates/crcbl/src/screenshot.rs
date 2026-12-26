//! Offscreen render → readback → golden image — the `crcbl screenshot` path.
//!
//! Opens a GPU backend, creates an offscreen surface and swapchain, renders
//! one frame of the [`Scene`] the caller named, and reads the pixels back.
//!
//! # Why there is more than one scene
//!
//! Shader-portability rule 5 (`docs/backends.md`): a shader can
//! compile cleanly to SPIR-V, WGSL, MSL and DXIL and *mean something different*
//! on each, and no lint can see it — `SV_InstanceID` lowers to
//! `InstanceIndex - BaseInstance` on SPIR-V and to a bare
//! `@builtin(instance_index)` on WGSL, which is why every sprite batch after the
//! first drew the first batch's instances while every gate stayed green. The
//! only detector is rendering the same scene through two backends and comparing
//! pixels, which is what `web/run-cross-backend-e2e.sh` does — and it can only
//! catch what it draws. [`Scene::Cube`] exercises `mesh.slang` and
//! `tonemap.slang`; [`Scene::Sprite`] and [`Scene::Ui`] are here so
//! `sprite.slang` and `ui.slang` — the two with an actual history of divergence
//! — are covered too.
//!
//! `SV_VertexID` turned out to be the same story, and it is why [`Scene::Cube`]
//! draws the mesh pool's *second* resident beside the cube: a base vertex only
//! means something for a mesh that is not at base 0, and this is the only frame
//! in the tree that renders one through both backends.
//!
//! What comes back is the swapchain image's bytes *as they are in memory*, in
//! [`OffscreenSetup::format`]'s channel order — which on an ordinary desktop
//! surface is BGRA, not RGBA. Turning them into a `crcbl_golden::Image` is
//! the caller's job and needs `Image::from_readback` with the matching
//! `ChannelOrder`, not `Image::from_rgba8`; this module deliberately does not
//! guess, because the format is the thing it knows and the image type is not
//! its dependency to reach for.
//!
//! This module is the render half of the CLI subcommand; the CLI module
//! owns the argument parsing and I/O.
//!
//! # Poll-based core, native convenience
//!
//! The path used to block in three places — `crate::backend::open`, a blocking
//! device creation, and a `std::thread::sleep` poll loop waiting for the readback
//! copy to land — and a browser's main thread may not block. It is now a pair of
//! poll-driven state machines instead: [`OffscreenSetup::request`] →
//! [`PendingOffscreen::poll`] opens the instance, device and swapchain a frame at
//! a time on [`crate::backend::request_open`] and
//! [`Instance::request_device`], and [`OffscreenSetup::begin_readback`] →
//! [`PendingReadback::poll`] drives the copy on [`Device::poll_readback`]. Both
//! are free of `#[cfg]` and build on `wasm32`, so a future browser harness can
//! drive them across `requestAnimationFrame` frames.
//!
//! The blocking entry points — `OffscreenSetup::open`,
//! `OffscreenSetup::open_with`, `OffscreenSetup::open_forward`,
//! `OffscreenSetup::probe` and `OffscreenSetup::draw_and_readback` — remain as
//! a **native-only** convenience: each drives its poll core to completion with
//! [`std::thread::yield_now`] (never a sleep) and is
//! `#[cfg(not(target_arch = "wasm32"))]`, because a busy loop on the browser's
//! one thread would hang it. `crcbl screenshot` and every headless test use
//! them; browser code drives the poll core directly. They are spelled without a
//! doc link on purpose: they are absent from a `wasm32` build, where this module
//! and its docs still compile.
//!
//! # Which adapter drew it
//!
//! This module used to pick `adapters().first()` and never report which one
//! that was. On `windows-latest` that adapter is not a usable device, and the
//! frame died on its first buffer with `DXGI_ERROR_DEVICE_REMOVED` before
//! anything was drawn — see [`crate::adapter`], which is now what chooses.
//! [`crate::adapter::ADAPTER_ENV_VAR`] names a device class, a miss is a hard
//! failure rather than a fallback, and [`OffscreenSetup::adapter`] reports what
//! answered so a harness can check the pin landed.
//!
//! **The remaining half is the CLI's.** `crcbl screenshot` installs no logger,
//! so the backends' own adapter lines still go nowhere and the subcommand prints
//! nothing about the device; closing that means a `--json` field naming the
//! adapter, which is `crcbl-cli`'s call to make. `tests/run-render-e2e.sh` reads
//! [`OffscreenSetup::adapter`] out of its suite instead, the way `run-vk-e2e.sh`
//! reads the adapter line out of its own.

use crate::hal::{
    BufferHandle,
    CommandBufferHandle,
    CommandEncoderDesc,
    Device,
    DeviceDesc,
    DeviceRequestState,
    Features,
    Format,
    Instance,
    PendingDevice,
    PresentInfo,
    PresentMode,
    QueueHandle,
    QueueKind,
    ReadbackDesc,
    ReadbackHandle,
    ReadbackState,
    SubmitInfo,
    SurfaceError,
    SurfaceHandle,
    SurfaceTarget,
    SwapchainDesc,
    SwapchainHandle,
};
use crate::render::scene::{
    DEMO_CUBE,
    DEMO_DUNES,
    DEMO_OPEN_BOX,
    DEMO_PYRAMID,
    DEMO_TEXTURED,
    DEMO_TINTED,
    DEMO_UNTINTED,
};
use crate::render::{
    Camera,
    DirectionalLight,
    EffectOverride,
    EffectRequest,
    FontAtlas,
    ForwardRenderer,
    FrameCounters,
    GraphError,
    InstanceDesc,
    ProbeUpdate,
    Projection,
    RenderEffects,
    RenderGraph,
    SampleMode,
    SheetDesc,
    SheetId,
    Sprite,
    SpriteRenderer,
    TransientPool,
    UiRenderer,
};
use crate::ui::draw_list::DrawList;

use lights::spot_floor;
use offscreen::SCENE_CLEAR;
#[cfg(test)]
use offscreen::{
    OpenPhase,
    RING_IMAGES,
    builtin_scene_build,
};
use probes::{
    BOUNCE_PANEL_GAIN,
    LEAK_ROOM_HEIGHT,
    LEAK_ROOM_WIDTH,
    PROBE_ROOM_DEPTH,
    PROBE_ROOM_HEIGHT,
    bounce_camera,
    bounce_sun,
    leak_room,
    probe_camera,
    probe_room,
    probe_sun,
};
#[cfg(test)]
use screen_space::bloom_stack;
use specular::SPECULAR_ALIGNMENT_SLACK;
#[cfg(test)]
use specular::{
    SPECULAR_ALIGNED_PIXELS_PER_UNIT,
    SPECULAR_STRIP_PITCH,
    SPECULAR_STRIPS,
    SPECULAR_STRIPS_PER_CLUSTER,
    specular_plate_mesh,
};
#[cfg(test)]
use sprite_scene::{
    SPRITE_HALF_HEIGHT,
    SPRITE_ORDER,
    SPRITE_RECTS,
};
use sprite_scene::{
    sprite_camera,
    sprite_scene,
    ui_draw_list,
};

mod aerial;
mod build;
mod lights;
mod materials;
mod meadow;
mod occluders;
mod offscreen;
mod probes;
mod scene;
mod screen_space;
mod sky;
mod specular;
mod sprite_scene;
mod still_pool;
mod ui_focus;
mod ui_inspector;
mod ui_layout;
mod ui_primitives;
mod ui_style;
#[cfg(feature = "parsed-font")]
mod ui_text;
mod ui_text_input;
mod ui_tree;
mod ui_widgets;

pub use aerial::{
    AERIAL_EYE_UP,
    AERIAL_KM_PER_UNIT,
    aerial_camera,
    aerial_fog,
    aerial_forward,
    aerial_sky,
    aerial_sun,
};
pub use materials::double_bounce_forward;
pub use meadow::{
    MEADOW_BLADE_LOD,
    MEADOW_BLADE_TILE_SIZE,
    MEADOW_BLADE_TILES,
    MEADOW_COVER_METRES_PER_TEXEL,
    MEADOW_DENSE,
    MEADOW_DIRECTION_METRES_PER_TEXEL,
    MEADOW_DIRECTION_TEXELS,
    MEADOW_GROUND_METRES_PER_TEXEL,
    MEADOW_HALF,
    MEADOW_INTENSITY_METRES_PER_TEXEL,
    MEADOW_INTENSITY_TEXELS,
    MEADOW_PATH_HALF_WIDTH,
    MEADOW_REACH,
    MEADOW_SECOND_ROW,
    MEADOW_SLOPE,
    MEADOW_SPARSE,
    MEADOW_TILE_SIZE,
    MEADOW_TILES,
    MEADOW_WEATHER,
    MeadowWind,
    meadow_blades,
    meadow_blades_field,
    meadow_camera,
    meadow_cover,
    meadow_cover_texel,
    meadow_field,
    meadow_forward,
    meadow_forward_with,
    meadow_ground,
    meadow_ground_normal,
    meadow_height,
    meadow_mesh_blades,
    meadow_shell_blades,
    meadow_shells_field,
    meadow_sky,
    meadow_sun,
    meadow_wind_field,
    meadow_wind_layers,
};
pub use occluders::{
    OCCLUDERS_CRATES,
    OCCLUDERS_CULLING,
    OCCLUDERS_FRONT_HALF_WIDTH,
    OCCLUDERS_GOLDEN_FRAME,
    OCCLUDERS_INSTANCES,
    OCCLUDERS_PATH_FRAMES,
    OCCLUDERS_PYRAMIDS,
    Occluders,
    occluders_camera,
    occluders_forward_on_path,
    occluders_walker,
    occluders_walker_desc,
};
#[cfg(not(target_arch = "wasm32"))]
pub use offscreen::channel_order;
pub use offscreen::{
    DeviceProbe,
    OffscreenError,
    OffscreenSetup,
    PendingOffscreen,
    PendingReadback,
};
pub use probes::{
    LEAK_BAND_AT,
    LEAK_CAMERA_UP,
    PROBE_CAMERA_UP,
    SCROLL_COUNT,
    SCROLL_SPACING,
    SEALED_BAND_X,
    SEALED_BAND_Z,
    SLAB_ARRIVED_AT,
    SLAB_CAMERA_UP,
    SLAB_ORIGIN,
    SLAB_SPACING,
    probe_bounce_forward,
    probe_bounce_grid,
    probe_clipmap_forward,
    probe_clipmap_grid,
    probe_grid,
    probe_leak_forward,
    probe_leak_grid,
    probe_leak_reflection_forward,
    probe_scroll_forward,
    probe_scroll_grid,
    probe_sealed_forward,
    probe_sealed_grid,
    probe_slab_forward,
    probe_slab_grid,
    slab_follow_point,
};
pub use scene::Scene;
pub use screen_space::{
    aa_forward,
    ssr_ceiling_forward,
    ssr_forward,
    ssr_rough_floor_forward,
};
pub use sky::{
    ATMOSPHERE_MIRROR_ROUGHNESS,
    ATMOSPHERE_SUNS,
    GRADIENT_MIRROR_SKY,
    SKY_AMBIENT_WALL_FACE,
    atmosphere_camera,
    atmosphere_forward,
    atmosphere_mirror_camera,
    atmosphere_mirror_sky,
    atmosphere_mirror_view,
    atmosphere_sky,
    atmosphere_view,
    sky_ambient_forward,
    sky_ambient_wall_forward,
    sun_disc_camera,
    sun_disc_forward,
    sun_disc_sky,
    sun_disc_view,
};
pub use still_pool::{
    STILL_POOL_DEEP_FLOOR,
    STILL_POOL_FAR_EDGE,
    STILL_POOL_HALF_WIDTH,
    STILL_POOL_LEVEL,
    STILL_POOL_MEDIUM,
    STILL_POOL_NEAR_EDGE,
    STILL_POOL_POST,
    STILL_POOL_SHALLOW_FLOOR,
    STILL_POOL_SHORE_FLOOR,
    STILL_POOL_SHORE_START,
    still_pool_body,
    still_pool_camera,
    still_pool_forward,
    still_pool_sky,
    still_pool_sun,
};
pub use ui_focus::{
    UI_FOCUS_BUTTON,
    UI_FOCUS_DIALOG,
    UI_FOCUS_LIST,
    UI_FOCUS_LIST_HEIGHT,
    UI_FOCUS_LIST_PADDING,
    UI_FOCUS_PAGE,
    UI_FOCUS_RING,
    UI_FOCUS_RING_OFFSET,
    UI_FOCUS_RING_WIDTH,
    UI_FOCUS_ROW,
    UI_FOCUS_ROW_HEIGHT,
    UI_FOCUS_ROWS,
    UI_FOCUS_TARGET,
    UI_FOCUS_TARGET_ROW,
    UiFocusLayout,
    ui_focus_css,
    ui_focus_draw_list,
    ui_focus_layout,
};
pub use ui_inspector::{
    UI_INSPECTOR_ENGAGED,
    UI_INSPECTOR_GAP,
    UI_INSPECTOR_GAUGE_FILL,
    UI_INSPECTOR_GAUGE_HEIGHT,
    UI_INSPECTOR_GAUGE_SPAN,
    UI_INSPECTOR_GAUGE_TRACK,
    UI_INSPECTOR_GAUGE_WIDTH,
    UI_INSPECTOR_HEIGHT_MAX,
    UI_INSPECTOR_HEIGHT_START,
    UI_INSPECTOR_HEIGHT_STEP,
    UI_INSPECTOR_NESTED,
    UI_INSPECTOR_NESTED_ROWS,
    UI_INSPECTOR_OPEN_GROUP,
    UI_INSPECTOR_PADDING,
    UI_INSPECTOR_PAGE,
    UI_INSPECTOR_ROW,
    UI_INSPECTOR_SHUT_GROUP,
    UI_INSPECTOR_SHUT_ROWS,
    UI_INSPECTOR_STEPS,
    UI_INSPECTOR_TOP_ROWS,
    UiInspectorLayout,
    UiInspectorMotion,
    UiInspectorShape,
    UiInspectorSurface,
    ui_inspector_css,
    ui_inspector_draw_list,
    ui_inspector_edited,
    ui_inspector_edits,
    ui_inspector_gauge,
    ui_inspector_layout,
    ui_inspector_surface,
};
pub use ui_layout::{
    UI_LAYOUT_ACCENT,
    UI_LAYOUT_CLICKED_ROW,
    UI_LAYOUT_DIVIDER_DRAG,
    UI_LAYOUT_LEAVES,
    UI_LAYOUT_LOG_FILL,
    UI_LAYOUT_NESTED,
    UI_LAYOUT_NESTED_BASE,
    UI_LAYOUT_NESTED_KIDS,
    UI_LAYOUT_PADDING,
    UI_LAYOUT_PAGE,
    UI_LAYOUT_PANE_MIN,
    UI_LAYOUT_ROW_HEIGHT,
    UI_LAYOUT_SELECTED,
    UI_LAYOUT_SELECTED_ROW,
    UI_LAYOUT_SHOWN_TAB,
    UI_LAYOUT_STRIPE_CYCLE,
    UI_LAYOUT_STRIPE_EVEN,
    UI_LAYOUT_STRIPE_ODD,
    UI_LAYOUT_STRIPE_STEP,
    UI_LAYOUT_TAB_FILLS,
    UI_LAYOUT_TABS,
    UiLayoutLayout,
    ui_layout_css,
    ui_layout_draw_list,
    ui_layout_indent,
    ui_layout_layout,
    ui_layout_rows,
    ui_layout_stripe_steps,
};
pub use ui_primitives::{
    UI_PRIMITIVES_BASE,
    UI_PRIMITIVES_BORDER_COLOR,
    UI_PRIMITIVES_BORDERED_FILL,
    UI_PRIMITIVES_CHECKER,
    UI_PRIMITIVES_CHECKER_TEXELS,
    UI_PRIMITIVES_FILL,
    UI_PRIMITIVES_NINE_CENTRE,
    UI_PRIMITIVES_NINE_CORNERS,
    UI_PRIMITIVES_NINE_EDGE,
    UI_PRIMITIVES_NINE_INSET,
    UI_PRIMITIVES_NINE_TEXELS,
    UiPrimitivesImages,
    UiPrimitivesLayout,
    register_ui_primitives_images,
    ui_primitives_draw_list,
    ui_primitives_layout,
};
pub use ui_style::{
    UI_STYLE_ACCENT,
    UI_STYLE_ACCEPT_BORDER,
    UI_STYLE_BUTTON,
    UI_STYLE_BUTTON_BORDER,
    UI_STYLE_BUTTON_BORDER_WIDTH,
    UI_STYLE_BUTTON_HEIGHT,
    UI_STYLE_GAP,
    UI_STYLE_HOVER,
    UI_STYLE_MUTED,
    UI_STYLE_PANEL,
    UI_STYLE_PANEL_BORDER_WIDTH,
    UI_STYLE_TEXT,
    UiStyleLayout,
    ui_style_css,
    ui_style_draw_list,
    ui_style_layout,
};
#[cfg(feature = "parsed-font")]
pub use ui_text::{
    UI_TEXT_CENTRED,
    UI_TEXT_CENTRED_FILL,
    UI_TEXT_CENTRED_SIZE,
    UI_TEXT_CENTRED_WIDTH,
    UI_TEXT_INK,
    UI_TEXT_LINE_HEIGHT,
    UI_TEXT_PAGE,
    UI_TEXT_PAIR,
    UI_TEXT_PAIR_LINE_HEIGHT,
    UI_TEXT_PAIR_SIZE,
    UI_TEXT_PARAGRAPH,
    UI_TEXT_PARAGRAPH_FILL,
    UI_TEXT_PARAGRAPH_SIZE,
    UI_TEXT_PARAGRAPH_WIDTH,
    UI_TEXT_SIZES_WORD,
    UI_TEXT_SMALL,
    UiTextLayout,
    ui_text_css,
    ui_text_draw_list,
    ui_text_layout,
    ui_text_pair_kerning,
};
pub use ui_text_input::{
    UI_TEXT_INPUT_CARET,
    UI_TEXT_INPUT_CARET_WIDTH,
    UI_TEXT_INPUT_INSET_X,
    UI_TEXT_INPUT_INSET_Y,
    UI_TEXT_INPUT_LONG,
    UI_TEXT_INPUT_PAGE,
    UI_TEXT_INPUT_PICK,
    UI_TEXT_INPUT_PICKED,
    UI_TEXT_INPUT_PLACEHOLDER,
    UI_TEXT_INPUT_PLACEHOLDER_TEXT,
    UI_TEXT_INPUT_SECRET,
    UI_TEXT_INPUT_SELECTION,
    UI_TEXT_INPUT_TEXT,
    UiTextInputLayout,
    ui_text_input_css,
    ui_text_input_draw_list,
    ui_text_input_layout,
};
pub use ui_tree::{
    UI_TREE_BASE,
    UI_TREE_CELL,
    UI_TREE_CELLS,
    UI_TREE_CLIP_BORDER,
    UI_TREE_CLIP_BORDER_COLOR,
    UI_TREE_GAP,
    UI_TREE_OVERFLOW,
    UI_TREE_OVERLAY,
    UI_TREE_OVERLAY_OFFSET,
    UI_TREE_PANEL,
    UI_TREE_ROWS,
    UiTreeLayout,
    ui_tree_draw_list,
    ui_tree_layout,
};
pub use ui_widgets::{
    UI_WIDGETS_ACCENT,
    UI_WIDGETS_AFTER,
    UI_WIDGETS_BODY,
    UI_WIDGETS_BODY_HEIGHT,
    UI_WIDGETS_COLUMN_GAP,
    UI_WIDGETS_DIVIDER_DRAG,
    UI_WIDGETS_HEADER,
    UI_WIDGETS_LIST_TARGET,
    UI_WIDGETS_PAGE,
    UI_WIDGETS_RING,
    UI_WIDGETS_ROW_HEIGHT,
    UI_WIDGETS_ROWS,
    UI_WIDGETS_SLIDER_START,
    UI_WIDGETS_STRIPE_EVEN,
    UI_WIDGETS_STRIPE_ODD,
    UI_WIDGETS_STRIPE_STEP,
    UI_WIDGETS_VOLUME,
    UiWidgetsLayout,
    ui_widgets_css,
    ui_widgets_draw_list,
    ui_widgets_layout,
};

/// How far from the cube's own column each pyramid sits, in world units.
///
/// The camera is two units back with a 60° vertical field of view, so at
/// `z = 0` the frame is about 2.3 units tall and 3.1 wide at 4:3. The cube
/// spans `±0.5` and each pyramid `±0.4`, so a column at `±1.05` sits fully
/// inside the frame with a gap on both sides of it — and a gap is what makes
/// "the pyramid drew the cube's vertices" a visibly different picture rather
/// than an overlap.
const PYRAMID_COLUMN: f32 = 1.05;

/// How far above or below the cube's own row each pyramid sits.
///
/// The pyramids used to share the cube's row, and a **third** of them is what
/// moved them off it: two rows are what a scene needs to hold two pairs, and
/// there is no room for a third column — the cube is 0.5 wide and each pyramid
/// 0.4, so a fourth object beside them would leave the frame.
///
/// `0.55` is what fits. A pyramid spans `-0.4 ..= 0.5` about its own origin and
/// the frame is `±1.15` tall, so a row at `+0.55` reaches `1.05` and one at
/// `-0.55` reaches `-0.95`: both inside, with `0.2` of clear sky between the
/// rows so no two pyramids touch.
const PYRAMID_ROW: f32 = 0.55;

/// Where [`Scene::Cube`] puts the plain pyramid: top left.
///
/// It is the one both other pyramids are compared against, and its material is
/// the untinted, untextured row — so each of the two below differs from *this*
/// object in exactly one material column.
const PYRAMID_AT: glam::Vec3 = glam::Vec3::new(-PYRAMID_COLUMN, PYRAMID_ROW, 0.0);

/// Where [`Scene::Cube`] puts the **factor** pyramid: top right, beside
/// [`PYRAMID_AT`].
///
/// The two are the same mesh at the same orientation and the same size, and the
/// only field their instances differ in is the material id — which is the whole
/// of what makes this frame evidence about the material table. A frame in which
/// the two pyramids are the same colour is a frame where that id indexed
/// nothing, and it is a *visibly* different frame rather than a subtly wrong
/// one.
///
/// Beside it rather than anywhere else so the difference is read across a row:
/// the two are at the same height, lit by the same directional light, and the
/// only thing that can make them different colours is the factor in the row
/// their id names.
const TINTED_PYRAMID_AT: glam::Vec3 = glam::Vec3::new(PYRAMID_COLUMN, PYRAMID_ROW, 0.0);

/// Where [`Scene::Cube`] puts the **texture** pyramid: below [`PYRAMID_AT`].
///
/// [`TINTED_PYRAMID_AT`]'s argument moved one column of the material row along.
/// This instance's material has [`PYRAMID_AT`]'s factor exactly and a different
/// base-colour page layer, so the pair above and below each other is the
/// observable for the table's *texture indices* where the pair across the top
/// row is the observable for its *factors*.
///
/// The layer it names is four unequal texels rather than a flat colour, so this
/// pyramid's faces are quartered where the plain one's are flat — which means
/// the frame also fails if the texture coordinate never reached the fragment
/// stage, not only if the index did.
///
/// Below rather than beside, because there is no third column: see
/// [`PYRAMID_ROW`]. The bottom-right corner is left empty for the same reason a
/// fourth pyramid would prove nothing new — a row differing in *both* columns
/// is a picture neither pair could be told from.
const TEXTURED_PYRAMID_AT: glam::Vec3 = glam::Vec3::new(-PYRAMID_COLUMN, -PYRAMID_ROW, 0.0);

/// [`DirectionalLight::default`] at `key` of its brightness and `ambient` of its
/// ambient, for a scene whose subject is the lights beside the sun.
///
/// **Turned down rather than removed**, and that is a claim each of those scenes
/// makes: the sun is a row of the same list the punctual lights are rows of, so
/// a frame in which it stopped contributing would be as wrong as one in which
/// they did.
///
/// Two factors rather than one because the ambient does a different job — it is
/// what keeps a face turned away from every light dark rather than black — and a
/// scene wants to dim the key light much further than the floor under it.
fn dimmed_sun(key: f32, ambient: f32) -> crcbl_render::DirectionalLight {
    let bright = crcbl_render::DirectionalLight::default();
    crcbl_render::DirectionalLight {
        direction: bright.direction,
        color: bright.color * key,
        ambient: bright.ambient * ambient,
    }
}

/// One authored quad `side` world units on a side, centred on the origin in the
/// plane `y = 0` and facing `+Y`, with a white vertex tint.
///
/// [`atmosphere_mirror_mesh`](sky::atmosphere_mirror_mesh)'s plate at any size, for the fixtures that lay
/// neutral floors and walls out of it — [`Scene::StillPool`] places it scaled
/// and turned. What the paragraphs on that function say about the tint and the
/// cluster hold for every caller.
fn plate_mesh(label: &'static str, side: f32) -> crate::render::scene::MeshDesc<'static> {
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
/// [`specular_plate_mesh`](specular::specular_plate_mesh) carries,
/// in the corner order the `+Y` face of `crcbl_shaders::mesh::FACES` uses.
///
/// The plate names no page, so nothing samples through these — they are here
/// because a vertex has a UV lane and [`demo_uv_range`] is what it is quantised
/// against, and the unit square is the range that module declares.
///
/// [`demo_uv_range`]: crcbl_shaders::mesh::demo_uv_range
const SPECULAR_QUAD_UV: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

/// The bounding sphere and normal cone of a run of this plate's vertices.
///
/// Every triangle of the plate is in the plane `y = 0` and wound the same way,
/// so the cone is exact rather than conservative: one axis, and a cutoff of one
/// meaning "every triangle faces exactly here". The **geometric** normal, which
/// is what a cluster cone is about — the authored normals swing either side of
/// it and no cull reads them.
fn specular_cluster_bounds(positions: &[[f32; 3]]) -> crate::shaders::meshlet::ClusterBounds {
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

/// How far past the patch's near edge [`Scene::Dunes`]'s camera stands, and how
/// far up.
///
/// The same arrangement `crcbl-vk`'s `dunes_camera` uses and
/// `crcbl_shaders::cluster_dag`'s receding-patch test reads its histograms from:
/// the patch is centred on the origin in `x` and `z` with its height on `y`, so
/// an eye at negative `z` and a small `y` is a viewer standing at one end of a
/// ground plane whose far edge is tens of times further away than its near one.
const DUNES_CAMERA_BACK: f32 = 2.0;
const DUNES_CAMERA_UP: f32 = 4.0;

/// The camera [`Scene::Dunes`] is drawn with.
///
/// **Perspective**, and that is not decoration: the metric divides a projected
/// error by the distance to a group's sphere, an orthographic projection has no
/// such falloff, and `ForwardRenderer` answers that honestly by selecting the
/// base level whole. A scene meant to show a level being *chosen* has to have a
/// distance term to choose by.
fn dunes_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(
            0.0,
            DUNES_CAMERA_UP,
            -crcbl_shaders::dunes::DUNES_EXTENT - DUNES_CAMERA_BACK,
        ),
        target: glam::Vec3::ZERO,
        up: glam::Vec3::Y,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// A forward scene an **application** built for itself: what to draw, where it
/// is seen from, and the sun it stands under.
///
/// The way in for a caller whose room is not one of the [`Scene`] variants —
/// `apps/lantern` is the first, and the reason this exists. Everything below the
/// renderer is the same offscreen path either way: the surface, the adapter
/// pin, the ring, the barriers around the readback and the row unpadding are
/// [`OffscreenSetup`]'s, and a sample rebuilding them for itself is
/// `docs/samples.md` rule 1's "reaching around the facade".
///
/// The renderer is the application's because
/// [`ForwardRenderer::with_scene`](crate::render::ForwardRenderer::with_scene)
/// is: the description, the material rows, the page and the instances are all
/// the caller's, and there is no shape this module could take that would not be
/// a second scene vocabulary beside `crcbl_render::scene`.
///
/// # The punctual lights are not here
///
/// They are already the renderer's, through
/// [`ForwardRenderer::set_lights`](crate::render::ForwardRenderer::set_lights),
/// and a field here would be a second place for them to be set — the sun is
/// separate only because
/// [`begin_frame`](crate::render::ForwardRenderer::begin_frame) takes it as an
/// argument.
#[expect(
    missing_debug_implementations,
    reason = "a rendering fixture moved between calls, never formatted"
)]
pub struct ForwardScene {
    /// Where the frame is seen from.
    pub camera: Camera,
    /// The sun it is lit by — the light that owns the ambient term and the
    /// shadow cascades.
    pub sun: DirectionalLight,
    /// The renderer, built and filled by the caller.
    ///
    /// Boxed because it is much the largest thing here: it carries the geometry
    /// pools and the instance ring, and moving one by value is a memcpy of all
    /// of it.
    pub renderer: Box<ForwardRenderer>,
}

impl From<ForwardScene> for SceneState {
    fn from(scene: ForwardScene) -> Self {
        Self::Forward {
            camera: scene.camera,
            light: scene.sun,
            renderer: scene.renderer,
        }
    }
}

/// The renderer, and the content, for the scene being drawn.
///
/// One variant per [`Scene`], plus the [`ForwardScene`] an application supplies;
/// the frame's per-scene work is the three arms of
/// `OffscreenSetup::draw_and_readback` and nothing else keys off it.
enum SceneState {
    /// Every scene drawn through [`ForwardRenderer`]: one camera, one sun and
    /// one set of residents, differing in what is put in the scene and where the
    /// camera stands.
    Forward {
        camera: Camera,
        light: DirectionalLight,
        /// Boxed because it is much the largest of the three: it carries the
        /// geometry pools and the instance ring, and an unboxed variant would
        /// make every `SceneState` — including the two small ones — that size.
        renderer: Box<ForwardRenderer>,
    },
    Sprite {
        /// Boxed for [`Forward`](Self::Forward)'s reason too: unboxed it sits
        /// close enough to clippy's `large_enum_variant` limit that one more
        /// field on the renderer trips it.
        renderer: Box<SpriteRenderer>,
        sheets: [SheetId; 2],
    },
    Ui {
        /// Boxed for [`Forward`](Self::Forward)'s reason, on a smaller scale:
        /// the menu skin and the image atlas it owns make it the next largest.
        renderer: Box<UiRenderer>,
        atlas: FontAtlas,
        content: UiContent,
    },
}

/// Which of the UI scenes a [`SceneState::Ui`] draws.
enum UiContent {
    /// [`Scene::Ui`]'s widgets.
    Widgets,
    /// [`Scene::UiPrimitives`], with its registered pictures.
    Primitives(UiPrimitivesImages),
    /// [`Scene::UiTree`]'s laid-out panel.
    Tree,
    /// [`Scene::UiStyle`]'s styled panel.
    Style,
    /// [`Scene::UiText`]'s text.
    #[cfg(feature = "parsed-font")]
    Text,
    /// [`Scene::UiFocus`]'s focused page.
    Focus,
    /// [`Scene::UiWidgets`]'s widget set.
    WidgetSet,
    /// [`Scene::UiTextInput`]'s text inputs.
    TextInput,
    /// [`Scene::UiLayout`]'s outliner, tabs and dock.
    Layout,
    /// [`Scene::UiInspector`]'s property panel.
    Inspector,
}

/// Puts one of the demo scene's meshes in the frame at `model`.
///
/// **Insertion order is the caller's and it is load-bearing**, so every scene
/// below places its objects in the order the frame has always held them — the
/// cube first, then whatever stands on it. The slot an object lands in is the
/// LOD hysteresis key, and it is what kept the goldens still when the five demo
/// setters that used to do this were retired.
///
/// The insert cannot fail here: the pool is
/// [`Capacities::instances`](crate::render::Capacities::instances) wide and no
/// scene here places more than three objects.
fn place(renderer: &mut ForwardRenderer, mesh: usize, material: usize, model: glam::Mat4) {
    renderer
        .add_instance(&InstanceDesc {
            mesh,
            material,
            transform: model,
        })
        .expect("an instance pool of thousands has room for a screenshot scene");
}

/// The demo scene's cube, placed **before anything else**.
///
/// Every forward scene here draws it but [`Scene::Probes`], whose room is the
/// open box alone — as the subject in [`Scene::Cube`], as the floor in
/// [`Scene::Spot`] and its two shadow siblings, and parked out of frame in
/// [`Scene::Ao`]. The renderer used to insert it at build and rewrite it from
/// every `begin_frame`; it is an ordinary instance now, so the caller places it,
/// and placing it first is what keeps it in the pool slot it has always had.
fn place_cube(renderer: &mut ForwardRenderer, model: glam::Mat4) {
    place(renderer, DEMO_CUBE, DEMO_UNTINTED, model);
}

/// The three pyramids [`Scene::Cube`] and [`Scene::Lights`] both stand on the
/// cube, in the order and the rows they have always carried.
///
/// One helper because the two scenes are the same geometry on purpose — their
/// goldens differ in the light list and in nothing else — so a transform or a
/// row that moved in one and not the other would make that pair prove nothing.
fn place_pyramids(renderer: &mut ForwardRenderer) {
    place(
        renderer,
        DEMO_PYRAMID,
        DEMO_UNTINTED,
        glam::Mat4::from_translation(PYRAMID_AT),
    );
    place(
        renderer,
        DEMO_PYRAMID,
        DEMO_TINTED,
        glam::Mat4::from_translation(TINTED_PYRAMID_AT),
    );
    place(
        renderer,
        DEMO_PYRAMID,
        DEMO_TEXTURED,
        glam::Mat4::from_translation(TEXTURED_PYRAMID_AT),
    );
}

impl SceneState {
    /// What this scene's renderer recorded for the frame just drawn.
    ///
    /// One renderer per scene, so this is that renderer's own
    /// [`counters`](ForwardRenderer::counters) rather than a sum — a game adds
    /// up several, and this module draws exactly one thing.
    fn counters(&self) -> FrameCounters {
        match self {
            Self::Forward { renderer, .. } => renderer.counters(),
            Self::Sprite { renderer, .. } => renderer.counters(),
            Self::Ui { renderer, .. } => renderer.counters(),
        }
    }

    /// Releases the scene's GPU resources. The device must be idle.
    fn destroy(self, device: &dyn Device) {
        match self {
            Self::Forward { renderer, .. } => renderer.destroy(device),
            Self::Sprite { renderer, .. } => renderer.destroy(device),
            Self::Ui { renderer, .. } => renderer.destroy(device),
        }
    }
}

// ---------------------------------------------------------------------------
// OffscreenSetup
// ---------------------------------------------------------------------------

/// The largest edge, in pixels, an offscreen frame may have.
///
/// 16384 is `maxImageDimension2D` on every implementation the engine targets,
/// so anything past it would be refused by swapchain creation anyway — but
/// only *after* this module had already tried to allocate a host-visible
/// staging buffer for it. `16384x16384` RGBA8 is one gibibyte, which is the
/// most this path will ever ask an allocator for.
///
/// The CLI checks `--size` against this at parse time so an absurd request is
/// a bad *invocation* (exit 2) rather than a failed command;
/// `OffscreenSetup::request` (and `open` over it) checks it again because a
/// library may not have gone through the CLI.
pub const MAX_DIMENSION: u32 = 16_384;

pub use crcbl_app::readback::{
    READBACK_DEADLINE,
    READBACK_ROW_ALIGNMENT,
};
pub(crate) use crcbl_app::readback::{
    ReadbackLayout,
    compact_rows,
    record_image_readback,
};

#[cfg(test)]
mod tests;
