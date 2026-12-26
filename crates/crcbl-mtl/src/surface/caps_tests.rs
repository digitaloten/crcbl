//! Capability tests for Metal surfaces.

use super::*;
use crate::conv;
use crate::swapchain::resolve_present_mode;
use objc2_metal::MTLPixelFormat;

/// A detached `CAMetalLayer` and the target naming it.
///
/// Core Animation builds a layer with no `NSView`, no run loop and no window
/// at all. `nextDrawable` is the one call that needs more than the object —
/// a live window server to vend from — and it has one on the hosted macOS
/// runner as well as on a desktop Mac: `ci.yml`'s `mtl hardware e2e` job ran
/// the drawable test green on `30751f67` after this comment's earlier claim
/// that a runner's detached layer vends none was put to the test. Nothing
/// here is ever ordered on screen, so a run disturbs no one's desktop.
pub(crate) fn detached_layer() -> Retained<CAMetalLayer> {
    CAMetalLayer::new()
}

// --- what the two surfaces offer ---------------------------------------

/// **The sRGB decision, in the caps.** A `CAMetalLayer` is offered an sRGB
/// format first so [`SurfaceCaps::preferred_format`] picks it, and is never
/// offered the RGBA8 pair Core Animation rejects.
///
/// Red when [`LAYER_FORMATS`] loses its sRGB entry — `preferred_format`
/// then returns `Bgra8Unorm`, the linear format whose missing encode is the
/// bug `crcbl-wgpu` shipped — or when `Rgba8UnormSrgb` is added to it,
/// which would hand a caller a format `setPixelFormat:` raises on.
#[test]
fn the_layer_offers_srgb_first_and_never_the_rgba8_pair_core_animation_rejects() {
    let caps = SurfaceCaps {
        formats: LAYER_FORMATS.to_vec(),
        ..offscreen_surface_caps()
    };
    assert_eq!(caps.preferred_format(), Some(Format::Bgra8UnormSrgb));
    for format in LAYER_FORMATS {
        assert!(
            !matches!(format, Format::Rgba8Unorm | Format::Rgba8UnormSrgb),
            "CAMetalLayer::pixelFormat does not accept {format:?}"
        );
    }
    // And the format that list names really is Metal's sRGB one, from the
    // single table — not a second mapping written here that could drift.
    assert_eq!(
        conv::pixel_format(Format::Bgra8UnormSrgb),
        MTLPixelFormat::BGRA8Unorm_sRGB
    );
}

/// The failure `Instance::surface_caps` calls out by name: an empty
/// `formats` collides with `preferred_format`'s documented meaning, and an
/// empty `present_modes` breaks the promise that `Fifo` is always there.
///
/// Red when either list is emptied, when `Fifo` is dropped from one, or
/// when a min/max image count pair is written the wrong way round.
#[test]
fn neither_caps_list_is_ever_empty_and_both_always_offer_fifo() {
    let offscreen = offscreen_surface_caps();
    // The real thing rather than a hand-assembled stand-in: a stand-in
    // would go on passing after `layer_surface_caps` itself emptied a list.
    let layer = layer_surface_caps(&detached_layer(), false);
    let transparent = layer_surface_caps(&detached_layer(), true);
    for caps in [&offscreen, &layer, &transparent] {
        assert!(!caps.formats.is_empty(), "{caps:?}");
        assert!(!caps.present_modes.is_empty(), "{caps:?}");
        assert!(!caps.composite_alpha.is_empty(), "{caps:?}");
        assert!(caps.supports_present_mode(PresentMode::Fifo), "{caps:?}");
        assert!(caps.min_image_count >= 1, "{caps:?}");
        assert!(caps.min_image_count <= caps.max_image_count, "{caps:?}");
    }
    // The ring has no opinion about its size, exactly as Wayland has none.
    assert_eq!(offscreen.current_extent, None);
    // Neither has a layer nothing has laid out yet. **`Some((0, 0))` here
    // would be the sentinel-leak failure obligation 4 names**: a zero size
    // is the layer saying "not yet", and passing it through would have a
    // caller configure a swapchain at nothing.
    assert_eq!(
        layer.current_extent, None,
        "a freshly made layer has 0x0 bounds, which is an absence and not a size"
    );
}

/// The seam documents a fallback, not a failure.
///
/// Red when an unavailable mode is passed through (the first assertion) or
/// when an available one is downgraded anyway (the second).
#[test]
fn an_unavailable_present_mode_falls_back_to_fifo_rather_than_failing() {
    let caps = offscreen_surface_caps();
    assert!(
        !caps.supports_present_mode(PresentMode::Mailbox),
        "{caps:?}"
    );
    assert_eq!(
        resolve_present_mode(PresentMode::Mailbox, &caps),
        PresentMode::Fifo
    );
    assert_eq!(
        resolve_present_mode(PresentMode::Immediate, &caps),
        PresentMode::Immediate
    );
}
