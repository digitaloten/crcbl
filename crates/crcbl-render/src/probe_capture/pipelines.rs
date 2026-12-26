//! The pipelines, bind groups and images the cube and resolve passes use.

use crcbl_frame::shader_entry;
use crcbl_frame::texture::color_range;
use crcbl_hal::{
    BindGroupDesc,
    BindGroupEntry,
    BindGroupHandle,
    BindGroupLayoutDesc,
    BindGroupLayoutEntry,
    BindingFlags,
    BindingKind,
    BindingResource,
    BufferHandle,
    ColorTargetState,
    ColorWrites,
    CompareOp,
    ComputePipelineHandle,
    CullMode,
    DepthBias,
    DepthStencilState,
    Device,
    Extent3d,
    Format,
    GraphicsPipelineDesc,
    GraphicsPipelineHandle,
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
    MultisampleState,
    PipelineLayoutDesc,
    PipelineLayoutHandle,
    PrimitiveState,
    SampleType,
    ShaderEntry,
    ShaderModuleDesc,
    ShaderStages,
    check_portable_storage_buffers,
};
use crcbl_shaders::probe_visibility::EXTENT;
use crcbl_shaders::{
    PROBE_CAPTURE,
    PROBE_OCTAHEDRAL,
    Stage,
};

use super::uploads::{
    FACE_BLOCK_BYTES,
    Inputs,
    PARAMS_BYTES,
};
use super::{
    Layout,
    Transients,
};
use crate::texture::UploadedTexture;

/// Threads per workgroup in `probe_octahedral.slang`.
pub(super) const WORKGROUP: u32 = 64;

/// The distance atlas and the depth buffer that resolves it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Atlas {
    pub(super) colour: ImageHandle,
    pub(super) colour_view: ImageViewHandle,
    pub(super) depth: ImageHandle,
    pub(super) depth_view: ImageViewHandle,
}

/// One pipeline and the single group it binds.
#[derive(Clone, Copy, Debug)]
pub(super) struct Bound<Pipeline> {
    pub(super) pipeline: Pipeline,
    pub(super) layout: PipelineLayoutHandle,
    pub(super) group: BindGroupHandle,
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

/// `probe_capture.slang`'s pipeline: the tile's block at 0 and the triangle
/// soup at 1, in that source's declaration order.
pub(super) fn build_raster(
    device: &dyn Device,
    transients: &mut Transients,
    inputs: &Inputs,
) -> Result<Bound<GraphicsPipelineHandle>, HalError> {
    let entries = [
        BindGroupLayoutEntry {
            binding: 0,
            // The fragment stage reads the probe's origin out of the same
            // block, so both stages see it.
            visibility: ShaderStages::VERTEX | ShaderStages::FRAGMENT,
            // Dynamic, which is how a tile says which face it is on a device
            // with no push constants.
            kind: BindingKind::UniformBuffer { dynamic: true },
            count: 1,
            flags: BindingFlags::empty(),
        },
        BindGroupLayoutEntry {
            binding: 1,
            visibility: ShaderStages::VERTEX,
            kind: BindingKind::StorageBuffer {
                read_only: true,
                dynamic: false,
                stride: size_of::<u32>() as u32,
            },
            count: 1,
            flags: BindingFlags::empty(),
        },
    ];
    let desc = BindGroupLayoutDesc {
        label: Some("probe capture"),
        entries: &entries,
    };
    check_portable_storage_buffers(Some("probe capture"), &[&desc])?;
    let group_layout = device.create_bind_group_layout(&desc)?;
    transients.bind_group_layouts.push(group_layout);
    let layout = device.create_pipeline_layout(&PipelineLayoutDesc {
        label: Some("probe capture"),
        bind_group_layouts: &[group_layout],
        push_constants: None,
    })?;
    transients.pipeline_layouts.push(layout);
    let group = device.create_bind_group(&BindGroupDesc {
        label: Some("probe capture"),
        layout: group_layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                array_index: 0,
                // **One block, not the whole buffer.** The binding is dynamic,
                // so the offset the bind adds is on top of this one, and both
                // Vulkan and WebGPU require the sum to stay inside the buffer.
                resource: BindingResource::Buffer {
                    buffer: inputs.blocks,
                    offset: 0,
                    size: FACE_BLOCK_BYTES,
                },
            },
            BindGroupEntry {
                binding: 1,
                array_index: 0,
                resource: BindingResource::whole_buffer(inputs.geometry),
            },
        ],
        variable_count: None,
    })?;
    transients.bind_groups.push(group);

    // Entry points resolved before the module exists, for `crate::grid`'s
    // reason: a manifest that disagreed with the artifact would otherwise fail
    // inside the descriptor literal, with the module already created and
    // nothing holding it.
    let vertex = shader_entry(&PROBE_CAPTURE, Stage::Vertex, Some("artifact"))?;
    let fragment = shader_entry(&PROBE_CAPTURE, Stage::Fragment, Some("artifact"))?;
    let module = device.create_shader_module(&ShaderModuleDesc {
        label: Some(PROBE_CAPTURE.source()),
        spirv: PROBE_CAPTURE.spirv(),
        wgsl: PROBE_CAPTURE.wgsl(),
        msl: PROBE_CAPTURE.msl(),
        dxil: &PROBE_CAPTURE.dxil_containers(),
    })?;
    let targets = [ColorTargetState {
        format: Format::R32Float,
        // No blend: the nearest surface replaces what a further one wrote, and
        // `R32Float` is not a blendable format on a WebGPU core device anyway.
        blend: None,
        write_mask: ColorWrites::ALL,
    }];
    let pipeline = device.create_graphics_pipeline(&GraphicsPipelineDesc {
        label: Some("probe capture"),
        layout,
        vertex: ShaderEntry {
            module,
            entry_point: vertex,
        },
        fragment: Some(ShaderEntry {
            module,
            entry_point: fragment,
        }),
        primitive: PrimitiveState {
            // **Two-sided**, matching what this capture replaced: a probe
            // standing inside geometry sees that geometry's back faces, and the
            // distance to them is exactly what says it is inside.
            cull_mode: CullMode::None,
            ..PrimitiveState::default()
        },
        depth_stencil: Some(DepthStencilState {
            format: Format::D32Float,
            depth_write: true,
            // `Greater` under reversed-Z: the nearest surface wins the pixel,
            // and along one pixel's own ray nearest in `z` is nearest in
            // distance, which is what lets the colour target carry the second
            // while the test is on the first.
            depth_compare: CompareOp::Greater,
            stencil: None,
            bias: DepthBias::default(),
        }),
        multisample: MultisampleState::default(),
        color_targets: &targets,
    });
    device.destroy_shader_module(module);
    let pipeline = pipeline?;
    transients.graphics.push(pipeline);
    Ok(Bound {
        pipeline,
        layout,
        group,
    })
}

/// `probe_octahedral.slang`'s pipeline, in that source's declaration order:
/// the chunk's parameters, the direction table, the face matrices, the atlas
/// and the moments.
pub(super) fn build_resolve(
    device: &dyn Device,
    transients: &mut Transients,
    inputs: &Inputs,
    atlas: ImageViewHandle,
    moments: BufferHandle,
) -> Result<Bound<ComputePipelineHandle>, HalError> {
    // `stride` is the element each read declares: the probe directions are
    // `float4`s and the cube faces `float4x4`s.
    let readable = |binding: u32, stride: u32| BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::COMPUTE,
        kind: BindingKind::StorageBuffer {
            read_only: true,
            dynamic: false,
            stride,
        },
        count: 1,
        flags: BindingFlags::empty(),
    };
    let entries = [
        BindGroupLayoutEntry {
            binding: 0,
            visibility: ShaderStages::COMPUTE,
            kind: BindingKind::UniformBuffer { dynamic: true },
            count: 1,
            flags: BindingFlags::empty(),
        },
        readable(1, size_of::<[f32; 4]>() as u32),
        readable(2, size_of::<[[f32; 4]; 4]>() as u32),
        BindGroupLayoutEntry {
            binding: 3,
            visibility: ShaderStages::COMPUTE,
            kind: BindingKind::SampledImage {
                view_type: ImageViewType::D2,
                // `R32Float` is unfilterable without a device feature, and
                // WebGPU checks the layout against the view's format at bind
                // time however the shader goes on to read it — this one only
                // ever `Load`s.
                sample_type: SampleType::UnfilterableFloat,
            },
            count: 1,
            flags: BindingFlags::empty(),
        },
        BindGroupLayoutEntry {
            binding: 4,
            visibility: ShaderStages::COMPUTE,
            kind: BindingKind::StorageBuffer {
                read_only: false,
                dynamic: false,
                stride: size_of::<f32>() as u32,
            },
            count: 1,
            flags: BindingFlags::empty(),
        },
    ];
    let desc = BindGroupLayoutDesc {
        label: Some("probe octahedral"),
        entries: &entries,
    };
    check_portable_storage_buffers(Some("probe octahedral"), &[&desc])?;
    let group_layout = device.create_bind_group_layout(&desc)?;
    transients.bind_group_layouts.push(group_layout);
    let layout = device.create_pipeline_layout(&PipelineLayoutDesc {
        label: Some("probe octahedral"),
        bind_group_layouts: &[group_layout],
        push_constants: None,
    })?;
    transients.pipeline_layouts.push(layout);
    let group = device.create_bind_group(&BindGroupDesc {
        label: Some("probe octahedral"),
        layout: group_layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: BindingResource::Buffer {
                    buffer: inputs.params,
                    offset: 0,
                    size: PARAMS_BYTES,
                },
            },
            BindGroupEntry {
                binding: 1,
                array_index: 0,
                resource: BindingResource::whole_buffer(inputs.directions),
            },
            BindGroupEntry {
                binding: 2,
                array_index: 0,
                resource: BindingResource::whole_buffer(inputs.matrices),
            },
            BindGroupEntry {
                binding: 3,
                array_index: 0,
                resource: BindingResource::ImageView(atlas),
            },
            BindGroupEntry {
                binding: 4,
                array_index: 0,
                resource: BindingResource::whole_buffer(moments),
            },
        ],
        variable_count: None,
    })?;
    transients.bind_groups.push(group);
    let pipeline = crate::draw_gen::compute_pipeline(
        device,
        "probe octahedral",
        &PROBE_OCTAHEDRAL,
        layout,
        WORKGROUP,
    )?;
    transients.compute.push(pipeline);
    Ok(Bound {
        pipeline,
        layout,
        group,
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
