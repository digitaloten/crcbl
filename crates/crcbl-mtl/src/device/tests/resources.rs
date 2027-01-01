//! Buffers, images, views and samplers: made, written, refused, destroyed.

use super::*;

/// Every [`MemoryLocation`] the seam has, so the buffer tests cover all
/// three rather than the one that was convenient.
const LOCATIONS: &[MemoryLocation] = &[
    MemoryLocation::DeviceLocal,
    MemoryLocation::HostUpload,
    MemoryLocation::HostReadback,
];

/// **The premise the barrier decision rests on**: every resource this
/// backend allocates is hazard-tracked by the driver, so Metal inserts the
/// dependency between encoders itself and
/// [`CommandEncoder::pipeline_barrier`] has only to create the boundary.
///
/// Read off the objects rather than asserted on paper. **What turns it
/// red:** adding `MTLResourceHazardTrackingModeUntracked` to
/// `conv::resource_options`, or moving allocation onto an `MTLHeap` — the
/// two changes that would make `pipeline_barrier` a silent no-op instead of
/// a working barrier.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn every_resource_is_hazard_tracked() {
    let (_instance, device) = open_device();
    assert!(!LOCATIONS.is_empty(), "nothing to check");
    for &location in LOCATIONS {
        let handle = device
            .create_buffer(&buffer(256, location))
            .unwrap_or_else(|error| panic!("{location:?}: {error:?}"));
        let state = device.state();
        let entry =
            lookup(&state.buffers, "buffer", handle, &*device.inner).expect("the buffer is live");
        assert_ne!(
            entry.raw.hazardTrackingMode(),
            MTLHazardTrackingMode::Untracked,
            "{location:?}: an untracked buffer gets no implicit dependency, so \
             pipeline_barrier would be a no-op that looks like a barrier"
        );
        assert!(
            !entry
                .raw
                .resourceOptions()
                .contains(objc2_metal::MTLResourceOptions::HazardTrackingModeUntracked),
            "{location:?}: resource_options asked for untracked"
        );
        drop(state);
        device.destroy_buffer(handle);
    }

    let (image, view) = color_target(&device);
    let state = device.state();
    let entry = lookup(&state.images, "image", image, &*device.inner).expect("the image is live");
    assert_ne!(
        entry.raw.hazardTrackingMode(),
        MTLHazardTrackingMode::Untracked,
        "an untracked texture has the same problem as an untracked buffer"
    );
    drop(state);
    device.destroy_image_view(view);
    device.destroy_image(image);
}

/// A buffer of every memory location creates and destroys, and a destroyed
/// handle fails **as a stale handle** rather than as anything else.
///
/// The variant matters and is the reason this asserts on it: a
/// `DeviceLocal` buffer that is still alive fails `write_buffer` with
/// `InvalidDescriptor`, so "it returned an error" would pass whether or not
/// the handle was ever invalidated.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn metal_buffers_of_every_memory_location_create_and_then_stop_resolving() {
    let (_instance, device) = open_device();
    assert!(!LOCATIONS.is_empty(), "nothing to check");
    for &location in LOCATIONS {
        let handle = device
            .create_buffer(&buffer(4096, location))
            .unwrap_or_else(|error| panic!("{location:?}: {error:?}"));

        device.destroy_buffer(handle);

        let error = device
            .write_buffer(handle, 0, &[0u8; 4])
            .expect_err("the handle was destroyed");
        assert!(
            matches!(error, HalError::InvalidHandle { kind, .. } if kind == "buffer"),
            "{location:?}: expected a stale-handle failure, got {error:?}"
        );
    }
}

/// `write_buffer` writes, at the offset it was given, and refuses every
/// location that is not [`MemoryLocation::HostUpload`].
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn write_buffer_writes_host_visible_memory_and_refuses_what_metal_cannot_map() {
    let (_instance, device) = open_device();

    // Two writes, so the result is fully determined whatever Metal left in
    // the fresh allocation: fill, then overwrite a window at an offset. The
    // proof reads back through the mapping, off the upload buffer, because
    // that is now the only buffer `write_buffer` is allowed to have touched.
    // An upload allocation is `Shared` here rather than write-combined, so
    // reading it is ordinary memory traffic and not a hazard.
    let upload = device
        .create_buffer(&buffer(16, MemoryLocation::HostUpload))
        .expect("an upload buffer");
    device
        .write_buffer(upload, 0, &[0xAA; 16])
        .expect("HostUpload is what write_buffer is for");
    device
        .write_buffer(upload, 4, &[0x01, 0x02, 0x03, 0x04])
        .expect("a window at an offset");
    let mut expected = [0xAA_u8; 16];
    expected[4..8].copy_from_slice(&[0x01, 0x02, 0x03, 0x04]);
    assert_eq!(
        read_back(&device, upload, 16),
        expected,
        "write_buffer either wrote nothing or ignored the offset"
    );

    // **Mappable is not the rule; `HostUpload` is.** A `HostReadback`
    // buffer is `Shared` on this backend exactly as an upload one is, and
    // is still refused: the seam documents `write_buffer` as the upload
    // path, and a readback buffer is the destination a device-side copy
    // fills. This gated on `is_mappable()` until 2026-09-03, so the same
    // call succeeded here and errored on the reference backend — which is
    // the disagreement this arm exists to keep from coming back.
    let readback = device
        .create_buffer(&buffer(16, MemoryLocation::HostReadback))
        .expect("a readback buffer");
    let error = device
        .write_buffer(readback, 0, &[0xAA; 16])
        .expect_err("a readback buffer is not an upload target");
    let HalError::InvalidDescriptor(text) = error else {
        panic!("expected InvalidDescriptor, got {error:?}");
    };
    assert!(text.contains("HostReadback"), "{text}");
    assert!(
        text.contains("copy_buffer_to_buffer"),
        "the refusal must say what would make it work: {text}"
    );

    let private = device
        .create_buffer(&buffer(16, MemoryLocation::DeviceLocal))
        .expect("a device-local buffer");
    let error = device
        .write_buffer(private, 0, &[0u8; 4])
        .expect_err("a Private buffer has no contents pointer");
    let HalError::InvalidDescriptor(text) = error else {
        panic!("expected InvalidDescriptor, got {error:?}");
    };
    assert!(text.contains("DeviceLocal"), "{text}");
    assert!(
        text.contains("blit"),
        "the refusal must say what would make it work: {text}"
    );

    // Out of range is the other refusal the seam names, and it is asked on
    // the **upload** buffer: the location check runs first, so on any other
    // location the range would never be reached and this would be a second
    // copy of the arm above wearing the wrong name.
    let error = device
        .write_buffer(upload, 13, &[0u8; 4])
        .expect_err("13..17 does not fit in 16 bytes");
    assert!(matches!(error, HalError::InvalidDescriptor(_)), "{error:?}");

    for handle in [readback, upload, private] {
        device.destroy_buffer(handle);
    }
}

/// Images, views and samplers all the way through, and the handles stop
/// resolving when they are destroyed.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn metal_images_views_and_samplers_create_and_destroy() {
    let (_instance, device) = open_device();
    let extent = Extent3d::d2(64, 64);
    let image = device
        .create_image(&ImageDesc {
            label: Some("crcbl-mtl test image"),
            image_type: ImageType::D2,
            extent,
            format: Format::Rgba8Unorm,
            mip_levels: extent.full_mip_levels(ImageType::D2),
            samples: 1,
            usage: ImageUsage::SAMPLED | ImageUsage::COLOR_ATTACHMENT,
        })
        .expect("a 2D colour image");

    let view = device
        .create_image_view(&ImageViewDesc {
            label: Some("crcbl-mtl test view"),
            image,
            view_type: ImageViewType::D2,
            format: Format::Rgba8Unorm,
            range: ImageSubresourceRange::all(Format::Rgba8Unorm),
        })
        .expect("a whole-image view");

    // One mip of the chain, which is the case the ALL sentinel resolution
    // has to get right.
    let one_mip = device
        .create_image_view(&ImageViewDesc {
            label: Some("crcbl-mtl one mip"),
            image,
            view_type: ImageViewType::D2,
            format: Format::Rgba8Unorm,
            range: ImageSubresourceRange {
                aspect: ImageAspect::COLOR,
                base_mip: 1,
                mip_count: 1,
                base_layer: 0,
                layer_count: 1,
            },
        })
        .expect("a single-mip view");
    assert_ne!(view, one_mip);

    let sampler = device
        .create_sampler(&SamplerDesc {
            label: Some("crcbl-mtl test sampler"),
            ..SamplerDesc::default()
        })
        .expect("the seam's default sampler");

    device.destroy_image_view(one_mip);
    device.destroy_image_view(view);
    device.destroy_sampler(sampler);
    device.destroy_image(image);

    let error = device
        .create_image_view(&ImageViewDesc {
            label: None,
            image,
            view_type: ImageViewType::D2,
            format: Format::Rgba8Unorm,
            range: ImageSubresourceRange::all(Format::Rgba8Unorm),
        })
        .expect_err("the image was destroyed");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "image"),
        "{error:?}"
    );
}

/// A mip chain longer than the extent can hold is refused; the full chain is
/// accepted.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_mip_chain_the_extent_cannot_hold_is_refused() {
    let (_instance, device) = open_device();
    let extent = Extent3d::d2(4, 4);
    let full_chain = extent.full_mip_levels(ImageType::D2);
    let too_many = device.create_image(&ImageDesc {
        label: None,
        image_type: ImageType::D2,
        extent,
        format: Format::Rgba8Unorm,
        mip_levels: full_chain + 1,
        samples: 1,
        usage: ImageUsage::SAMPLED,
    });
    assert!(
        matches!(too_many, Err(HalError::InvalidDescriptor(_))),
        "{too_many:?}"
    );

    let image = device
        .create_image(&ImageDesc {
            label: Some("full mip chain"),
            image_type: ImageType::D2,
            extent,
            format: Format::Rgba8Unorm,
            mip_levels: full_chain,
            samples: 1,
            usage: ImageUsage::SAMPLED,
        })
        .expect("the full mip chain fits the extent");
    device.destroy_image(image);
}

/// A multisampled image must be 2D with one mip, and a zero mip count is
/// refused; valid single-mip and four-sample 2D images are accepted.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_multisampled_or_miplevel_less_image_is_refused() {
    let (_instance, device) = open_device();
    let square = Extent3d::d2(4, 4);
    for (desc, what) in [
        (
            ImageDesc {
                label: None,
                image_type: ImageType::D3,
                extent: Extent3d {
                    width: 4,
                    height: 4,
                    depth_or_layers: 4,
                },
                format: Format::Rgba8Unorm,
                mip_levels: 1,
                samples: 4,
                usage: ImageUsage::COLOR_ATTACHMENT,
            },
            "a multisampled D3 image",
        ),
        (
            ImageDesc {
                label: None,
                image_type: ImageType::D1,
                extent: Extent3d {
                    width: 4,
                    height: 1,
                    depth_or_layers: 1,
                },
                format: Format::Rgba8Unorm,
                mip_levels: 1,
                samples: 4,
                usage: ImageUsage::COLOR_ATTACHMENT,
            },
            "a multisampled D1 image",
        ),
        (
            ImageDesc {
                label: None,
                image_type: ImageType::D2,
                extent: square,
                format: Format::Rgba8Unorm,
                mip_levels: 0,
                samples: 1,
                usage: ImageUsage::SAMPLED,
            },
            "a zero mip count",
        ),
    ] {
        let error = device.create_image(&desc).expect_err(what);
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what}: {error:?}"
        );
    }

    let single = device
        .create_image(&ImageDesc {
            label: Some("single mip"),
            image_type: ImageType::D2,
            extent: square,
            format: Format::Rgba8Unorm,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::SAMPLED,
        })
        .expect("a single-mip 2D image");
    let multisampled = device
        .create_image(&ImageDesc {
            label: Some("multisampled"),
            image_type: ImageType::D2,
            extent: square,
            format: Format::Rgba8Unorm,
            mip_levels: 1,
            samples: 4,
            usage: ImageUsage::COLOR_ATTACHMENT,
        })
        .expect("a four-sample 2D image");
    device.destroy_image(single);
    device.destroy_image(multisampled);
}

/// A view past the image's shape, with a zero count or a base past the end,
/// is refused; a valid subrange and the whole-image `ALL` view are accepted.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn an_image_view_past_the_image_shape_is_refused() {
    let (_instance, device) = open_device();
    let image = device
        .create_image(&ImageDesc {
            label: Some("2-mip 2-layer array"),
            image_type: ImageType::D2,
            extent: Extent3d {
                width: 4,
                height: 4,
                depth_or_layers: 2,
            },
            format: Format::Rgba8Unorm,
            mip_levels: 2,
            samples: 1,
            usage: ImageUsage::SAMPLED,
        })
        .expect("a 4x4 two-mip two-layer array");
    let view = |base_mip, mip_count, base_layer, layer_count| ImageViewDesc {
        label: None,
        image,
        view_type: ImageViewType::D2Array,
        format: Format::Rgba8Unorm,
        range: ImageSubresourceRange {
            aspect: ImageAspect::COLOR,
            base_mip,
            mip_count,
            base_layer,
            layer_count,
        },
    };
    for (desc, what) in [
        (view(1, 2, 0, 1), "over-long mip count"),
        (view(0, 1, 1, 2), "over-long layer count"),
        (view(0, 0, 0, 1), "zero mip count"),
        (view(0, 1, 0, 0), "zero layer count"),
        (view(2, 1, 0, 1), "base mip past the image"),
        (view(0, 1, 2, 1), "base layer past the image"),
    ] {
        let error = device.create_image_view(&desc).expect_err(what);
        assert!(
            matches!(error, HalError::InvalidDescriptor(_)),
            "{what}: {error:?}"
        );
    }

    let one = device
        .create_image_view(&view(1, 1, 1, 1))
        .expect("a valid subrange view");
    let whole = device
        .create_image_view(&ImageViewDesc {
            label: None,
            image,
            view_type: ImageViewType::D2Array,
            format: Format::Rgba8Unorm,
            range: ImageSubresourceRange::all(Format::Rgba8Unorm),
        })
        .expect("the whole-image ALL view");
    device.destroy_image_view(one);
    device.destroy_image_view(whole);
    device.destroy_image(image);
}

/// **A linear image refuses a view of its sRGB partner**, and the refusal
/// names both formats.
///
/// This test asserted the opposite until 2026-09-03. What changed is the
/// seam, not this backend's ability:
/// [`ImageViewDesc::format`](crcbl_hal::ImageViewDesc::format) is now
/// documented as a format that **must equal the image's own**, because
/// reinterpretation is a capability no backend here delivers as it creates
/// images today and one of them structurally cannot — D3D12 permits a
/// differing view format only on a *typeless* resource. A promise only
/// Vulkan kept is worse than no promise: a caller taking it up got a working
/// view on one backend and a failure on the others. The seam doc carries
/// what offering it for real would cost.
///
/// **The refusal comes from `ImageViewDesc::check`**, before Metal sees the
/// descriptor. Metal answers a pixel-format view it will not make by raising an
/// Objective-C exception, not by returning an error, and nothing a caller
/// writes in Rust can catch that; this backend creates textures without
/// `MTLTextureUsagePixelFormatView`, so the seam check keeps that raise
/// unreachable.
///
/// Red when that check is skipped: the `expect_err` becomes an `Ok`, or the
/// raise happens. Red too if the message stops naming what was asked for or
/// what the image actually is, which is the difference between an error a
/// caller can act on and one that only says "no".
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_linear_image_refuses_a_view_of_its_srgb_partner() {
    let (_instance, device) = open_device();
    let image = device
        .create_image(&ImageDesc {
            label: Some("linear albedo"),
            image_type: ImageType::D2,
            extent: Extent3d::d2(32, 32),
            format: Format::Rgba8Unorm,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::SAMPLED,
        })
        .expect("a linear image");
    let error = device
        .create_image_view(&ImageViewDesc {
            label: Some("sRGB view"),
            image,
            view_type: ImageViewType::D2,
            format: Format::Rgba8UnormSrgb,
            range: ImageSubresourceRange::all(Format::Rgba8Unorm),
        })
        .expect_err("a view's format must equal its image's");
    let HalError::InvalidDescriptor(text) = error else {
        panic!("expected InvalidDescriptor, got {error:?}");
    };

    let source = format!("{:?}", Format::Rgba8Unorm);
    let requested = format!("{:?}", Format::Rgba8UnormSrgb);
    assert!(
        text.contains(&requested),
        "the refusal must name the format that was asked for: {text}"
    );
    // The image's own name is a *prefix* of the sRGB one, so a `contains`
    // would pass on a message that only ever said `Rgba8UnormSrgb`. This
    // asks for an occurrence that is not the start of that longer name.
    assert!(
        text.match_indices(&source)
            .any(|(at, _)| !text[at..].starts_with(&requested)),
        "the refusal must name the image's own format too: {text}"
    );

    // A view in the image's own format is still made, so the refusal is
    // about the reinterpretation and not about this image.
    let view = device
        .create_image_view(&ImageViewDesc {
            label: Some("linear view"),
            image,
            view_type: ImageViewType::D2,
            format: Format::Rgba8Unorm,
            range: ImageSubresourceRange::all(Format::Rgba8Unorm),
        })
        .expect("a whole-image view in the image's own format");
    device.destroy_image_view(view);
    device.destroy_image(image);
}

/// The seam's `ImageViewDesc::check` refuses a depth image's differing view
/// format, saying so instead of letting Metal raise.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_depth_image_refuses_a_differing_view_format() {
    let (_instance, device) = open_device();
    let image = device
        .create_image(&ImageDesc {
            label: Some("depth"),
            image_type: ImageType::D2,
            extent: Extent3d::d2(32, 32),
            format: Format::D32Float,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT,
        })
        .expect("a depth image");
    let error = device
        .create_image_view(&ImageViewDesc {
            label: None,
            image,
            view_type: ImageViewType::D2,
            format: Format::R32Float,
            range: ImageSubresourceRange::all(Format::D32Float),
        })
        .expect_err("depth formats have no compatible reinterpretation");
    let HalError::InvalidDescriptor(text) = error else {
        panic!("expected InvalidDescriptor, got {error:?}");
    };
    let source = format!("{:?}", Format::D32Float);
    let requested = format!("{:?}", Format::R32Float);
    assert!(
        text.contains(&source) && text.contains(&requested),
        "the refusal must name both formats: {text}"
    );

    // The same-format view is still fine, so the refusal is about the
    // reinterpretation and not about depth images.
    let view = device
        .create_image_view(&ImageViewDesc {
            label: None,
            image,
            view_type: ImageViewType::D2,
            format: Format::D32Float,
            range: ImageSubresourceRange::all(Format::D32Float),
        })
        .expect("a depth view of a depth image");
    device.destroy_image_view(view);
    device.destroy_image(image);
}

/// Anisotropy is bounded on both sides, and the bound is the one the
/// adapter reports.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn metal_samplers_reject_anisotropy_outside_the_reported_cap() {
    let (_instance, device) = open_device();
    let cap = device.caps().limits.max_sampler_anisotropy;
    assert!(
        cap > 1.0,
        "this backend reports SAMPLER_ANISOTROPY, so the cap must exceed the value that \
         disables it — at 1.0 every assertion below still passes and the feature has \
         silently gone away"
    );

    let too_much = device.create_sampler(&SamplerDesc {
        anisotropy: cap + 1.0,
        ..SamplerDesc::default()
    });
    assert!(
        matches!(too_much, Err(HalError::InvalidDescriptor(_))),
        "{too_much:?}"
    );

    let too_little = device.create_sampler(&SamplerDesc {
        anisotropy: 0.5,
        ..SamplerDesc::default()
    });
    assert!(
        matches!(too_little, Err(HalError::InvalidDescriptor(_))),
        "{too_little:?}"
    );

    let nan = device.create_sampler(&SamplerDesc {
        anisotropy: f32::NAN,
        ..SamplerDesc::default()
    });
    assert!(
        matches!(nan, Err(HalError::InvalidDescriptor(_))),
        "{nan:?}"
    );

    // And a comparison sampler at the cap is accepted — the shadow-map
    // shape, with the reversed-Z comparison the seam documents.
    let sampler = device
        .create_sampler(&SamplerDesc {
            label: Some("shadow"),
            anisotropy: cap,
            compare: Some(crcbl_hal::CompareOp::Greater),
            ..SamplerDesc::default()
        })
        .expect("a comparison sampler at the reported cap");
    device.destroy_sampler(sampler);
}
