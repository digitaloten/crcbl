//! The raster and resolve pipelines a capture runs, each with the bind group
//! it binds.

use crcbl_frame::shader_entry;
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
    Format,
    GraphicsPipelineDesc,
    GraphicsPipelineHandle,
    HalError,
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
use crcbl_shaders::{
    PROBE_CAPTURE,
    PROBE_OCTAHEDRAL,
    Stage,
};

use super::Transients;
use super::uploads::{
    FACE_BLOCK_BYTES,
    Inputs,
    PARAMS_BYTES,
};

/// Threads per workgroup in `probe_octahedral.slang`.
pub(super) const WORKGROUP: u32 = 64;

/// One pipeline and the single group it binds.
#[derive(Clone, Copy, Debug)]
pub(super) struct Bound<Pipeline> {
    pub(super) pipeline: Pipeline,
    pub(super) layout: PipelineLayoutHandle,
    pub(super) group: BindGroupHandle,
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
