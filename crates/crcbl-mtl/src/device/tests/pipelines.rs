//! Shader modules, pipeline layouts and pipelines: made, refused, destroyed.

use super::*;

/// **The engine's own `triangle.slang` artifact, compiled by a real Metal
/// compiler, built into a real pipeline, and recorded into a real draw.**
///
/// The pipelines alone could only do the first two, because the shader
/// pulls its geometry from a `StructuredBuffer` that Slang lowers to
/// `[[buffer(0)]]` on both stages and nothing could bind a buffer. Bind
/// groups close that, and this test now records the whole draw — pipeline,
/// bind group, `draw(0..3, 0..1)` — and lets `finish` report it, which is
/// the half a machine with no working GPU can still check. **It
/// deliberately does not submit**;
/// `the_engines_own_triangle_draws_through_a_bind_group` is the gated test
/// that runs the shader and asserts the pixels.
///
/// **What turns it red.** A truncated or non-MSL artifact — the module
/// creation fails. Slang mangling a name across targets, or the manifest
/// recording a name the MSL does not define — `newFunctionWithName:`
/// returns nil and pipeline creation reports which name was missing. Any
/// refusal or descriptor error anywhere in the bind-group chain — every
/// recording failure surfaces at `finish`, which is `expect`ed.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn the_engines_own_triangle_artifact_builds_a_real_pipeline() {
    use crcbl_shaders::{
        Stage as ShaderStage,
        TRIANGLE,
    };

    let (_instance, device) = open_device();
    let msl = TRIANGLE.msl().expect("the triangle ships an MSL artifact");
    let module = device
        .create_shader_module(&msl_module(msl, "triangle.slang"))
        .expect("the committed MSL compiles on a real Metal compiler");

    let vertex = TRIANGLE
        .entry_point(ShaderStage::Vertex)
        .expect("one vertex entry point");
    let fragment = TRIANGLE
        .entry_point(ShaderStage::Fragment)
        .expect("one fragment entry point");
    let layout = empty_layout(&device);
    // `Rgba16Float` because that is the target `triangle.slang`'s own
    // comments say its `color.a` is carried for.
    let targets = [ColorTargetState::opaque(Format::Rgba16Float)];
    let pipeline = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("triangle.slang"),
            layout,
            vertex: ShaderEntry {
                module,
                entry_point: vertex,
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: fragment,
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &targets,
        })
        .unwrap_or_else(|error| {
            panic!("the engine's own triangle does not build a Metal pipeline: {error}")
        });

    // A name the artifact does not define is reported as the missing
    // function it is, not as a nil reaching the descriptor.
    let error = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("triangle.slang, misnamed"),
            layout,
            vertex: ShaderEntry {
                module,
                entry_point: "crcbl_no_such_entry_point",
            },
            fragment: None,
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &[],
        })
        .expect_err("the library has no such function");
    let HalError::ShaderCompilation(text) = error else {
        panic!("a missing entry point is a shader-compilation failure, got {error:?}");
    };
    assert!(text.contains("crcbl_no_such_entry_point"), "{text}");

    // And the draw the shader actually needs: one set, one read-only
    // storage buffer, visible to both stages because Slang emitted the
    // argument on both. Recorded and finished rather than submitted —
    // this test is behind neither the feature nor the ignore, so it runs
    // on every machine that can open a device at all, including one whose
    // GPU executes nothing. `the_engines_own_triangle_draws_through_a_bind_group`
    // is the gated test that submits, and `finish` is where every
    // recording refusal lands anyway.
    let set = device
        .create_bind_group_layout(&BindGroupLayoutDesc {
            label: Some("triangle.slang set 0"),
            entries: &[crcbl_hal::BindGroupLayoutEntry {
                binding: 0,
                visibility: crcbl_hal::ShaderStages::VERTEX | crcbl_hal::ShaderStages::FRAGMENT,
                kind: crcbl_hal::BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: 4,
                },
                count: 1,
                flags: crcbl_hal::BindingFlags::empty(),
            }],
        })
        .expect("one read-only storage buffer, which is what the shader declares");
    let bound_layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("triangle.slang"),
            bind_group_layouts: &[set],
            push_constants: None,
        })
        .expect("one set");
    let geometry = device
        .create_buffer(&buffer(96, MemoryLocation::HostUpload))
        .expect("three 32-byte vertices");
    let group = device
        .create_bind_group(&BindGroupDesc {
            label: Some("triangle.slang vertices"),
            layout: set,
            entries: &[BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: crcbl_hal::BindingResource::whole_buffer(geometry),
            }],
            variable_count: None,
        })
        .expect("the geometry buffer in binding 0");
    // `Rgba8Unorm` here rather than the `Rgba16Float` above, because this
    // pipeline is recorded into a pass whose attachment is the one
    // `color_target` makes, and Metal requires the two to agree.
    let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
    let bound_pipeline = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("triangle.slang, bound"),
            layout: bound_layout,
            vertex: ShaderEntry {
                module,
                entry_point: vertex,
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: fragment,
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &targets,
        })
        .expect("the same shader over a layout that names its buffer");

    let (image, view) = color_target(&device);
    let queue = device
        .queue(QueueKind::Graphics)
        .expect("the graphics queue exists");
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("triangle.slang"),
        queue,
    });
    encoder.begin_render_pass(&RenderPassDesc {
        label: Some("triangle.slang"),
        color_attachments: &[ColorAttachment {
            view,
            resolve: None,
            load: LoadOp::Clear,
            store: StoreOp::Store,
            clear: ClearValue::color(CLEAR),
        }],
        depth_stencil_attachment: None,
        render_area: Rect2d::from_size(TARGET.width, TARGET.height),
        timestamp_writes: None,
        statistics_writes: None,
    });
    encoder.bind_graphics_pipeline(bound_pipeline);
    encoder.bind_group(0, group, &[], bound_layout);
    encoder.draw(0..3, 0..1);
    encoder.end_render_pass();
    let commands = encoder
        .finish()
        .expect("the engine's own triangle records a complete draw");
    device.destroy_command_buffer(commands);

    device.destroy_image_view(view);
    device.destroy_image(image);
    device.destroy_graphics_pipeline(bound_pipeline);
    device.destroy_bind_group(group);
    device.destroy_buffer(geometry);
    device.destroy_pipeline_layout(bound_layout);
    device.destroy_bind_group_layout(set);
    device.destroy_graphics_pipeline(pipeline);
    device.destroy_pipeline_layout(layout);
    device.destroy_shader_module(module);
}

/// A shader module compiles, and a broken one comes back with **Metal's own
/// diagnostic**.
///
/// The broken source names an identifier that exists nowhere, so the
/// compiler's message must quote it — "use of undeclared identifier
/// `crcbl_not_a_symbol`". Asserting on that substring is what distinguishes
/// "the error text is Metal's" from "the error text is ours": no wording
/// this crate could invent contains a token that only appears inside the
/// caller's source.
///
/// **What turns it red.** Discarding the `NSError` and returning a fixed
/// message — the substring assertion. Returning `Ok` for a source that does
/// not compile — the `expect_err`. Reporting it as anything other than a
/// compilation failure — the `let else`.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_broken_shader_module_carries_metals_own_message() {
    let (_instance, device) = open_device();

    let good = device
        .create_shader_module(&msl_module(&ink_msl(), "good.metal"))
        .expect("valid MSL compiles");
    device.destroy_shader_module(good);

    let broken = "[[fragment]] float4 fragmentMain() { return crcbl_not_a_symbol; }";
    let error = device
        .create_shader_module(&msl_module(broken, "broken.metal"))
        .expect_err("that identifier is declared nowhere");
    let HalError::ShaderCompilation(text) = error else {
        panic!("a source Metal rejects is a shader-compilation failure, got {error:?}");
    };
    assert!(
        text.contains("broken.metal"),
        "the message must name the module: {text}"
    );
    assert!(
        text.contains("crcbl_not_a_symbol"),
        "the message must be Metal's own, which quotes the undeclared identifier: {text}"
    );

    // And a descriptor with no MSL at all names the gap rather than being
    // reported as a compiler error — nothing was compiled.
    let error = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some("spirv-only.slang"),
            spirv: crcbl_shaders::TRIANGLE.spirv(),
            wgsl: crcbl_shaders::TRIANGLE.wgsl(),
            msl: None,
            dxil: &[],
        })
        .expect_err("this backend compiles MSL and nothing else");
    let HalError::ShaderCompilation(text) = error else {
        panic!("an unusable descriptor is a shader-compilation failure, got {error:?}");
    };
    assert!(text.contains("only compile MSL"), "{text}");
    assert!(text.contains("SPIR-V and WGSL"), "{text}");
}

/// Pipelines and their layouts create, destroy, and stop resolving — and a
/// compute pipeline is created from a real kernel rather than assumed.
///
/// **What turns it red.** Never inserting into the pool — the creations
/// fail. Not removing on destroy, or removing without the owner check — the
/// stale-handle assertions, which demand `InvalidHandle` specifically:
/// "it returned an error" would pass against a pipeline layout that was
/// never valid in the first place.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn pipelines_create_and_then_stop_resolving() {
    let (_instance, device) = open_device();
    let layout = empty_layout(&device);

    let compute_msl = "\
#include <metal_stdlib>\n\
using namespace metal;\n\
[[kernel]] void computeMain(uint3 id [[thread_position_in_grid]]) {}\n";
    let compute_module = device
        .create_shader_module(&msl_module(compute_msl, "crcbl-mtl kernel.metal"))
        .expect("a kernel compiles");
    assert!(
        device.caps().features.contains(Features::COMPUTE),
        "this backend reports COMPUTE because this call is the one that backs it"
    );
    let compute = device
        .create_compute_pipeline(&ComputePipelineDesc {
            label: Some("crcbl-mtl compute"),
            layout,
            compute: ShaderEntry {
                module: compute_module,
                entry_point: "computeMain",
            },
            // The kernel above declares nothing about thread counts —
            // MSL cannot — so this is what the dispatch would launch.
            workgroup_size: [1, 1, 1],
        })
        .expect("a kernel with no bindings builds a compute pipeline");

    let ink = ink_msl();
    let module = device
        .create_shader_module(&msl_module(&ink, "crcbl-mtl ink.metal"))
        .expect("valid MSL compiles");
    let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
    let graphics = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("crcbl-mtl graphics"),
            layout,
            vertex: ShaderEntry {
                module,
                entry_point: "vertexMain",
            },
            fragment: Some(ShaderEntry {
                module,
                entry_point: "fragmentMain",
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &targets,
        })
        .expect("a colour-only pipeline");

    device.destroy_compute_pipeline(compute);
    device.destroy_graphics_pipeline(graphics);
    device.destroy_shader_module(module);
    device.destroy_shader_module(compute_module);
    device.destroy_pipeline_layout(layout);

    // A destroyed module cannot be named by a pipeline, and a destroyed
    // layout cannot back one.
    let error = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: None,
            layout,
            vertex: ShaderEntry {
                module,
                entry_point: "vertexMain",
            },
            fragment: None,
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            color_targets: &[],
        })
        .expect_err("both the layout and the module were destroyed");
    assert!(
        matches!(error, HalError::InvalidHandle { kind, .. } if kind == "pipeline layout"),
        "{error:?}"
    );
}

/// **A pipeline that declares no depth/stencil state binds the device's
/// default object — never nil.**
///
/// `setDepthStencilState:nil` hangs Apple's paravirtual GPU, which is what
/// made every draw this backend recorded fault on GitHub's macOS runner
/// while a render-pass clear passed. `crcbl_mtl::pipeline`'s
/// [`default_depth_stencil_state`](crate::pipeline::default_depth_stencil_state)
/// carries the bisect that named the call and the argument that the
/// substitution cannot change an image.
///
/// **What turns it red.** Handing Metal nil again — the shape the seam used
/// to carry, an `Option` that was `None` for every pipeline whose pass has
/// no depth attachment. And, from the other side, substituting the default
/// for a pipeline that *did* declare depth state, which would silently
/// disable a depth test the caller asked for: the second half asserts that a
/// declared state resolves to its own object.
///
/// **This needs a Metal device and not a working one.** It creates state
/// objects and reads them back through the same resolve the encoder uses;
/// nothing is submitted and no shader runs, so it is `#[ignore]`d — which
/// is what every test needing a device carries — but stays outside
/// `mtl-e2e`, the gate for tests that make the GPU execute a shader. It
/// runs on the paravirtual device too, because it never submits a draw.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_pipeline_without_depth_state_binds_the_devices_default_rather_than_nil() {
    let (_instance, device) = open_device();
    let layout = empty_layout(&device);
    let module = device
        .create_shader_module(&msl_module(&ink_msl(), "crcbl-mtl ink.metal"))
        .expect("valid MSL compiles");
    let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
    let desc = GraphicsPipelineDesc {
        label: Some("crcbl-mtl no depth state"),
        layout,
        vertex: ShaderEntry {
            module,
            entry_point: "vertexMain",
        },
        fragment: Some(ShaderEntry {
            module,
            entry_point: "fragmentMain",
        }),
        primitive: PrimitiveState::default(),
        depth_stencil: None,
        multisample: MultisampleState::default(),
        color_targets: &targets,
    };
    let colour_only = device
        .create_graphics_pipeline(&desc)
        .expect("a colour-only pipeline");
    let with_depth = device
        .create_graphics_pipeline(&GraphicsPipelineDesc {
            label: Some("crcbl-mtl reversed-Z depth state"),
            depth_stencil: Some(DepthStencilState::default()),
            ..desc
        })
        .expect("a pipeline declaring the seam's default reversed-Z depth state");

    let default = &device.inner.default_depth_stencil;
    let bound = device
        .inner
        .graphics_pipeline_raw(colour_only)
        .expect("the pipeline is live and this device's");
    assert!(
        std::ptr::eq(
            Retained::as_ptr(&bound.depth_stencil),
            Retained::as_ptr(default)
        ),
        "a pipeline with no depth/stencil state must bind the device's shared always-pass \
         object, because nil is what hangs the paravirtual GPU"
    );

    let bound = device
        .inner
        .graphics_pipeline_raw(with_depth)
        .expect("the pipeline is live and this device's");
    assert!(
        !std::ptr::eq(
            Retained::as_ptr(&bound.depth_stencil),
            Retained::as_ptr(default)
        ),
        "a pipeline that declares depth state must bind that state, not the always-pass \
         default that would drop its depth test"
    );

    device.destroy_graphics_pipeline(with_depth);
    device.destroy_graphics_pipeline(colour_only);
    device.destroy_shader_module(module);
    device.destroy_pipeline_layout(layout);
}

/// A pipeline layout is the empty one, one carrying a push-constant range, or
/// a refusal that names the caller's own mistake.
///
/// The push-constant half used to be the refusal: no range of any size was
/// accepted, because nothing here knew which argument-table index the
/// committed MSL put a block at. `crcbl_mtl::argument` derives that index,
/// so the range is a *placement* now — which is what makes the
/// budget assertions below reachable at all.
///
/// **What turns it red.** Refusing a range this device's own
/// `max_push_constant_size` says fits — the flag and the budget are reported
/// together, so a layout asking for exactly the budget must be one this
/// backend builds or the number is wrong. Accepting one four bytes past it.
/// Accepting a non-empty bind-group list of a handle nobody issued — nothing
/// could satisfy it. Collapsing the last two onto one error: "you asked for
/// more than I said I had" and "you handed me a dead handle" send a caller to
/// different places.
#[test]
#[ignore = "needs a real Metal device; run tests/run-mtl-e2e.sh"]
fn a_pipeline_layout_is_empty_or_refused_by_cause() {
    let (_instance, device) = open_device();
    let budget = device.caps().limits.max_push_constant_size;
    assert!(
        device.caps().features.contains(Features::PUSH_CONSTANTS) && budget > 0,
        "setBytes:length:atIndex: is on every Metal encoder, so every device reports the flag \
         and a budget with it"
    );

    let layout = empty_layout(&device);
    device.destroy_pipeline_layout(layout);

    let range = |size| crcbl_hal::PushConstantRange {
        stages: crcbl_hal::ShaderStages::COMPUTE,
        offset: 0,
        size,
    };
    // The whole reported budget, which must be a block this backend places
    // or the figure the adapter reports is not one a caller can spend.
    let layout = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("the whole inlined-buffer budget"),
            bind_group_layouts: &[],
            push_constants: Some(range(budget)),
        })
        .expect("max_push_constant_size must be a range this backend accepts");
    device.destroy_pipeline_layout(layout);

    let error = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("past the budget"),
            bind_group_layouts: &[],
            push_constants: Some(range(budget + 4)),
        })
        .expect_err("four bytes more than setBytes: takes");
    let HalError::InvalidDescriptor(text) = &error else {
        panic!("a range past the reported budget is not {error:?}");
    };
    assert!(text.contains("max_push_constant_size"), "{text}");

    // Until bind groups existed this was `Unsupported`, because no bind
    // group layout could exist at all. Now that they are real, a hand-made
    // handle is a *stale* handle and must be told apart from a backend that
    // cannot do the thing — which is the stronger claim, and the one the
    // seam asks for. Reporting `Unsupported` here now would hide a caller's
    // bug behind a "not yet".
    let error = device
        .create_pipeline_layout(&PipelineLayoutDesc {
            label: Some("with groups"),
            bind_group_layouts: &[Handle::from_bits(1 << 32).expect("generation 1")],
            push_constants: None,
        })
        .expect_err("that handle was never issued by this device");
    assert!(
        matches!(&error, HalError::InvalidHandle { kind, .. } if *kind == "bind group layout"),
        "{error:?}"
    );
}
