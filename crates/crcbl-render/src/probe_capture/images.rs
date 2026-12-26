//! The images a capture draws into and leaves behind: the distance atlas with
//! its depth buffer, and the visibility array the frame binds.

use crcbl_frame::texture::color_range;
use crcbl_hal::{
    Device,
    Extent3d,
    Format,
    HalError,
    ImageAspect,
    ImageDesc,
    ImageHandle,
    ImageSubresourceRange,
    ImageType,
    ImageUsage,
    ImageViewDesc,
    ImageViewHandle,
    ImageViewType,
};
use crcbl_shaders::probe_visibility::EXTENT;

use super::{
    Layout,
    Transients,
};
use crate::texture::UploadedTexture;

/// The distance atlas and the depth buffer that resolves it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Atlas {
    pub(super) colour: ImageHandle,
    pub(super) colour_view: ImageViewHandle,
    pub(super) depth: ImageHandle,
    pub(super) depth_view: ImageViewHandle,
}

/// The `R32Float` distance atlas one chunk's tiles are drawn into, and the
/// `D32Float` buffer that decides which surface keeps each pixel.
pub(super) fn build_atlas(
    device: &dyn Device,
    transients: &mut Transients,
    layout: &Layout,
) -> Result<Atlas, HalError> {
    let extent = Extent3d::d2(layout.atlas_width, layout.atlas_height);
    let colour = device.create_image(&ImageDesc {
        label: Some("probe capture distance"),
        image_type: ImageType::D2,
        format: Format::R32Float,
        extent,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::COLOR_ATTACHMENT | ImageUsage::SAMPLED,
    })?;
    transients.images.push(colour);
    let colour_view = device.create_image_view(&ImageViewDesc {
        label: Some("probe capture distance"),
        image: colour,
        view_type: ImageViewType::D2,
        format: Format::R32Float,
        range: color_range(1, 1),
    })?;
    transients.views.push(colour_view);

    let depth = device.create_image(&ImageDesc {
        label: Some("probe capture depth"),
        image_type: ImageType::D2,
        format: Format::D32Float,
        extent,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT,
    })?;
    transients.images.push(depth);
    let depth_view = device.create_image_view(&ImageViewDesc {
        label: Some("probe capture depth"),
        image: depth,
        view_type: ImageViewType::D2,
        format: Format::D32Float,
        range: depth_range(),
    })?;
    transients.views.push(depth_view);

    Ok(Atlas {
        colour,
        colour_view,
        depth,
        depth_view,
    })
}

/// The `Rg32Float` array image the frame binds — the one object a capture
/// leaves behind.
///
/// `layers` is the **volume's** row count rather than the rows this call draws:
/// a recapture writes into an image of every row and a first capture creates
/// one, and the two have to be the same image.
pub(super) fn build_target(device: &dyn Device, layers: u32) -> Result<UploadedTexture, HalError> {
    let image = device.create_image(&ImageDesc {
        label: Some("probe visibility"),
        image_type: ImageType::D2,
        format: Format::Rg32Float,
        extent: Extent3d {
            width: EXTENT,
            height: EXTENT,
            // A `D2` image's `depth_or_layers` is its array length.
            depth_or_layers: layers,
        },
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::TRANSFER_SRC | ImageUsage::TRANSFER_DST | ImageUsage::SAMPLED,
    })?;
    match device.create_image_view(&ImageViewDesc {
        label: Some("probe visibility"),
        image,
        view_type: ImageViewType::D2Array,
        format: Format::Rg32Float,
        range: color_range(1, layers),
    }) {
        Ok(view) => Ok(UploadedTexture { image, view }),
        Err(error) => {
            device.destroy_image(image);
            Err(error)
        }
    }
}

/// The depth aspect of the one level of the one layer.
pub(super) const fn depth_range() -> ImageSubresourceRange {
    ImageSubresourceRange {
        aspect: ImageAspect::DEPTH,
        base_mip: 0,
        mip_count: 1,
        base_layer: 0,
        layer_count: 1,
    }
}
