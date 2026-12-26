//! The scene being drawn: its renderer and what it draws.

use super::*;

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
/// the caller's, and there is no shape `screenshot` could take that would not be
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
pub(super) enum SceneState {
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
pub(super) enum UiContent {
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

impl SceneState {
    /// What this scene's renderer recorded for the frame just drawn.
    ///
    /// One renderer per scene, so this is that renderer's own
    /// [`counters`](ForwardRenderer::counters) rather than a sum — a game adds
    /// up several, and `screenshot` draws exactly one thing.
    pub(super) fn counters(&self) -> FrameCounters {
        match self {
            Self::Forward { renderer, .. } => renderer.counters(),
            Self::Sprite { renderer, .. } => renderer.counters(),
            Self::Ui { renderer, .. } => renderer.counters(),
        }
    }

    /// Releases the scene's GPU resources. The device must be idle.
    pub(super) fn destroy(self, device: &dyn Device) {
        match self {
            Self::Forward { renderer, .. } => renderer.destroy(device),
            Self::Sprite { renderer, .. } => renderer.destroy(device),
            Self::Ui { renderer, .. } => renderer.destroy(device),
        }
    }
}
