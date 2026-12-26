//! Where the demo meshes stand, and the calls that put them there.

use super::*;

/// How far from the cube's own column each pyramid sits, in world units.
///
/// The camera is two units back with a 60° vertical field of view, so at
/// `z = 0` the frame is about 2.3 units tall and 3.1 wide at 4:3. The cube
/// spans `±0.5` and each pyramid `±0.4`, so a column at `±1.05` sits fully
/// inside the frame with a gap on both sides of it — and a gap is what makes
/// "the pyramid drew the cube's vertices" a visibly different picture rather
/// than an overlap.
pub(super) const PYRAMID_COLUMN: f32 = 1.05;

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
pub(super) const PYRAMID_ROW: f32 = 0.55;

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

/// Puts one of the demo scene's meshes in the frame at `model`.
///
/// **Insertion order is the caller's and it is load-bearing**, so every scene
/// places its objects in the order the frame has always held them — the
/// cube first, then whatever stands on it. The slot an object lands in is the
/// LOD hysteresis key, and it is what kept the goldens still when the five demo
/// setters that used to do this were retired.
///
/// The insert cannot fail here: the pool is
/// [`Capacities::instances`](crate::render::Capacities::instances) wide and no
/// screenshot scene places more than three objects.
pub(super) fn place(
    renderer: &mut ForwardRenderer,
    mesh: usize,
    material: usize,
    model: glam::Mat4,
) {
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
/// Every forward screenshot scene draws it but [`Scene::Probes`], whose room is the
/// open box alone — as the subject in [`Scene::Cube`], as the floor in
/// [`Scene::Spot`] and its two shadow siblings, and parked out of frame in
/// [`Scene::Ao`]. The renderer used to insert it at build and rewrite it from
/// every `begin_frame`; it is an ordinary instance now, so the caller places it,
/// and placing it first is what keeps it in the pool slot it has always had.
pub(super) fn place_cube(renderer: &mut ForwardRenderer, model: glam::Mat4) {
    place(renderer, DEMO_CUBE, DEMO_UNTINTED, model);
}

/// The three pyramids [`Scene::Cube`] and [`Scene::Lights`] both stand on the
/// cube, in the order and the rows they have always carried.
///
/// One helper because the two scenes are the same geometry on purpose — their
/// goldens differ in the light list and in nothing else — so a transform or a
/// row that moved in one and not the other would make that pair prove nothing.
pub(super) fn place_pyramids(renderer: &mut ForwardRenderer) {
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
