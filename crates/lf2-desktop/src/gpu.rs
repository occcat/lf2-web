//! Pure-Rust `wgpu` 64-bit desktop renderer (Metal / DX12 / Vulkan) with two WGSL pipelines:
//! 1. `794x550` RGBA8888 software framebuffer presenter with aspect-preserving letterboxing.
//! 2. `2048x2048xN` `texture_2d_array<f32>` single-draw-call instanced quad renderer (`32 B` instances).

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use winit::window::Window;

use crate::host::{
    GpuAtlasFrame, GpuQuadInstance, ATLAS_LAYER_SIZE, FB_BYTE_LEN, FB_HEIGHT, FB_WIDTH,
};
use crate::input::letterbox_ndc_scale;

/// WGSL Shader #1: aspect-ratio-preserving `794x550` RGBA8888 framebuffer presenter.
pub const FB_SHADER_WGSL: &str = r#"
struct ViewportUniform {
    ndc_scale: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> u_view: ViewportUniform;
@group(0) @binding(1) var u_fb_tex: texture_2d<f32>;
@group(0) @binding(2) var u_fb_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    let corner = vec2<f32>(f32(vid & 1u), f32((vid >> 1u) & 1u));
    let ndc_x = (corner.x * 2.0 - 1.0) * u_view.ndc_scale.x;
    let ndc_y = (1.0 - corner.y * 2.0) * u_view.ndc_scale.y;
    var out: VsOut;
    out.pos = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.uv = corner;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(u_fb_tex, u_fb_sampler, in.uv);
}
"#;

/// WGSL Shader #2: `2048x2048xN` `texture_2d_array<f32>` 1-draw-call instanced sprite quad renderer.
pub const ATLAS_SHADER_WGSL: &str = r#"
struct AtlasUniform {
    viewport_px: vec2<f32>,
    ndc_scale: vec2<f32>,
    atlas_size: f32,
    _pad0: f32,
    _pad1: vec2<f32>,
};

@group(0) @binding(0) var<uniform> u_atlas: AtlasUniform;
@group(0) @binding(1) var u_atlas_tex: texture_2d_array<f32>;
@group(0) @binding(2) var u_atlas_sampler: sampler;

struct QuadIn {
    @location(0) dst: vec4<f32>,
    @location(1) uv: vec4<u32>,
    @location(2) layer_flags: vec2<u32>,
    @location(3) tint: vec4<f32>,
};

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
    @location(2) tint: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, inst: QuadIn) -> VsOut {
    let corner = vec2<f32>(f32(vid & 1u), f32((vid >> 1u) & 1u));
    let px = inst.dst.xy + corner * inst.dst.zw;
    let ndc_x = ((px.x / u_atlas.viewport_px.x) * 2.0 - 1.0) * u_atlas.ndc_scale.x;
    let ndc_y = (1.0 - (px.y / u_atlas.viewport_px.y) * 2.0) * u_atlas.ndc_scale.y;

    let flip_x = (inst.layer_flags.y & 1u) != 0u;
    let tc = vec2<f32>(select(corner.x, 1.0 - corner.x, flip_x), corner.y);
    let uv_px = vec2<f32>(f32(inst.uv.x), f32(inst.uv.y))
        + tc * vec2<f32>(f32(inst.uv.z), f32(inst.uv.w));

    var out: VsOut;
    out.pos = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.uv = uv_px / u_atlas.atlas_size;
    out.layer = inst.layer_flags.x;
    out.tint = inst.tint;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let sample_rgba = textureSample(u_atlas_tex, u_atlas_sampler, in.uv, in.layer);
    if (sample_rgba.a < 0.01) {
        discard;
    }
    return sample_rgba * in.tint;
}
"#;

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct ViewportUniform {
    ndc_scale: [f32; 2],
    _pad: [f32; 2],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct AtlasUniform {
    viewport_px: [f32; 2],
    ndc_scale: [f32; 2],
    atlas_size: f32,
    _pad0: f32,
    _pad1: [f32; 2],
}

/// What happened to one [`DesktopGpu::render`] call.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PresentOutcome {
    /// The picture is on its way to the screen.
    Presented,
    /// The surface had no image to draw into (hidden, outdated, timed out); try again later.
    Skipped,
}

/// Active `wgpu` rendering context managing surface presentation and both WGSL pipelines.
pub struct DesktopGpu {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    fb_pipeline: wgpu::RenderPipeline,
    fb_texture: wgpu::Texture,
    fb_uniform: wgpu::Buffer,
    fb_bind_group: wgpu::BindGroup,
    /// Host picture (see `DesktopEngineHost::frame_serial`) already copied to GPU memory.
    uploaded_serial: Option<u32>,
    atlas_pipeline: wgpu::RenderPipeline,
    atlas_bind_group_layout: wgpu::BindGroupLayout,
    atlas_sampler: wgpu::Sampler,
    atlas_uniform: wgpu::Buffer,
    atlas_texture: Option<wgpu::Texture>,
    atlas_bind_group: Option<wgpu::BindGroup>,
    atlas_layer_count: u32,
    atlas_layer_dim: u32,
    atlas_revision: u64,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    adapter_name: String,
    backend_name: String,
}

impl DesktopGpu {
    pub fn new(window: Arc<Window>, linear_filter: bool) -> Result<Self, String> {
        let size = window.inner_size();
        let win_w = size.width.max(1);
        let win_h = size.height.max(1);

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance
            .create_surface(window)
            .map_err(|e| format!("wgpu create_surface failed: {e}"))?;

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("wgpu request_adapter failed: {e}"))?;

        let info = adapter.get_info();
        let adapter_name = info.name.clone();
        let backend_name = format!("{:?}", info.backend);

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("lf2-desktop-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|e| format!("wgpu request_device failed: {e}"))?;

        let caps = surface.get_capabilities(&adapter);
        let surface_format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| "surface reported zero supported texture formats".to_string())?;

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: win_w,
            height: win_h,
            // Vsync, supported everywhere. With at most one queued frame it adds little latency.
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 1,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
        };
        surface.configure(&device, &config);

        let filter = if linear_filter {
            wgpu::FilterMode::Linear
        } else {
            wgpu::FilterMode::Nearest
        };

        // --- Pipeline 1: 794x550 RGBA8888 Framebuffer Presenter ---
        let fb_tex_format = if surface_format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let fb_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lf2-fb-794x550"),
            size: wgpu::Extent3d {
                width: FB_WIDTH,
                height: FB_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fb_tex_format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let fb_view = fb_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let fb_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lf2-fb-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: filter,
            min_filter: filter,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let fb_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lf2-fb-uniform"),
            size: std::mem::size_of::<ViewportUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let fb_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lf2-fb-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let fb_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lf2-fb-bg"),
            layout: &fb_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: fb_uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&fb_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&fb_sampler),
                },
            ],
        });
        let fb_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lf2-fb-shader"),
            source: wgpu::ShaderSource::Wgsl(FB_SHADER_WGSL.into()),
        });
        let fb_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lf2-fb-pl"),
            bind_group_layouts: &[Some(&fb_bgl)],
            immediate_size: 0,
        });
        let fb_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lf2-fb-pipeline"),
            layout: Some(&fb_pl),
            vertex: wgpu::VertexState {
                module: &fb_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &fb_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        // --- Pipeline 2: 2048x2048xN Texture2DArray 1-Draw-Call Instanced Quad Renderer ---
        let atlas_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lf2-atlas-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let atlas_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lf2-atlas-uniform"),
            size: std::mem::size_of::<AtlasUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let atlas_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("lf2-atlas-bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2Array,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        let atlas_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lf2-atlas-shader"),
            source: wgpu::ShaderSource::Wgsl(ATLAS_SHADER_WGSL.into()),
        });
        let atlas_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lf2-atlas-pl"),
            bind_group_layouts: &[Some(&atlas_bind_group_layout)],
            immediate_size: 0,
        });
        const QUAD_ATTRS: [wgpu::VertexAttribute; 4] = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint16x4,
                offset: 16,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint16x2,
                offset: 24,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Unorm8x4,
                offset: 28,
                shader_location: 3,
            },
        ];
        let atlas_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lf2-atlas-pipeline"),
            layout: Some(&atlas_pl),
            vertex: wgpu::VertexState {
                module: &atlas_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GpuQuadInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &QUAD_ATTRS,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &atlas_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let initial_cap = 1024usize;
        let instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lf2-quad-instances"),
            size: (initial_cap * std::mem::size_of::<GpuQuadInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let gpu = Self {
            surface,
            device,
            queue,
            config,
            fb_pipeline,
            fb_texture,
            fb_uniform,
            fb_bind_group,
            uploaded_serial: None,
            atlas_pipeline,
            atlas_bind_group_layout,
            atlas_sampler,
            atlas_uniform,
            atlas_texture: None,
            atlas_bind_group: None,
            atlas_layer_count: 0,
            atlas_layer_dim: ATLAS_LAYER_SIZE,
            atlas_revision: 0,
            instance_buffer,
            instance_capacity: initial_cap,
            adapter_name,
            backend_name,
        };
        gpu.write_viewport_uniforms();
        Ok(gpu)
    }

    pub fn adapter_summary(&self) -> (&str, &str) {
        (&self.adapter_name, &self.backend_name)
    }

    pub fn surface_size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.write_viewport_uniforms();
    }

    fn write_viewport_uniforms(&self) {
        let ndc_scale = letterbox_ndc_scale(self.config.width, self.config.height);
        let fb_u = ViewportUniform {
            ndc_scale,
            _pad: [0.0, 0.0],
        };
        self.queue
            .write_buffer(&self.fb_uniform, 0, bytemuck::bytes_of(&fb_u));

        let atlas_u = AtlasUniform {
            viewport_px: [FB_WIDTH as f32, FB_HEIGHT as f32],
            ndc_scale,
            atlas_size: self.atlas_layer_dim as f32,
            _pad0: 0.0,
            _pad1: [0.0, 0.0],
        };
        self.queue
            .write_buffer(&self.atlas_uniform, 0, bytemuck::bytes_of(&atlas_u));
    }

    fn sync_atlas(&mut self, frame: &GpuAtlasFrame<'_>) {
        let layer_count = (frame.layers.len() as u32).max(1);
        let dim = frame.layer_size.max(1);
        let need_recreate = self.atlas_texture.is_none()
            || self.atlas_layer_count != layer_count
            || self.atlas_layer_dim != dim;

        if need_recreate {
            let tex_format = if self.config.format.is_srgb() {
                wgpu::TextureFormat::Rgba8UnormSrgb
            } else {
                wgpu::TextureFormat::Rgba8Unorm
            };
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("lf2-atlas-2d-array"),
                size: wgpu::Extent3d {
                    width: dim,
                    height: dim,
                    depth_or_array_layers: layer_count.max(2),
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: tex_format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            });
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lf2-atlas-bg"),
                layout: &self.atlas_bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.atlas_uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.atlas_sampler),
                    },
                ],
            });
            self.atlas_texture = Some(tex);
            self.atlas_bind_group = Some(bg);
            self.atlas_layer_count = layer_count;
            self.atlas_layer_dim = dim;
            self.atlas_revision = 0;
            self.write_viewport_uniforms();
        }

        if frame.atlas_revision != self.atlas_revision {
            if let Some(tex) = self.atlas_texture.as_ref() {
                let expected = (dim as usize) * (dim as usize) * 4;
                for (layer_idx, pixels) in frame.layers.iter().enumerate() {
                    if pixels.len() < expected {
                        continue;
                    }
                    self.queue.write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: tex,
                            mip_level: 0,
                            origin: wgpu::Origin3d {
                                x: 0,
                                y: 0,
                                z: layer_idx as u32,
                            },
                            aspect: wgpu::TextureAspect::All,
                        },
                        &pixels[..expected],
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(dim * 4),
                            rows_per_image: Some(dim),
                        },
                        wgpu::Extent3d {
                            width: dim,
                            height: dim,
                            depth_or_array_layers: 1,
                        },
                    );
                }
            }
            self.atlas_revision = frame.atlas_revision;
        }

        if frame.quads.len() > self.instance_capacity {
            let new_cap = frame.quads.len().next_power_of_two();
            self.instance_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lf2-quad-instances"),
                size: (new_cap * std::mem::size_of::<GpuQuadInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.instance_capacity = new_cap;
        }
        if !frame.quads.is_empty() {
            self.queue
                .write_buffer(&self.instance_buffer, 0, bytemuck::cast_slice(frame.quads));
        }
    }

    /// Render either the 1-draw-call GPU atlas quad stream or the `794x550` software framebuffer.
    /// `serial` identifies the picture; it is uploaded only if it differs from the last one.
    pub fn render(
        &mut self,
        rgba_fb: &[u8],
        atlas: Option<GpuAtlasFrame<'_>>,
        serial: u32,
    ) -> Result<PresentOutcome, String> {
        let (frame_tex, reconfigure_after) = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex) => (tex, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(tex) => (tex, true),
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(PresentOutcome::Skipped);
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return Ok(PresentOutcome::Skipped);
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("wgpu surface validation error".to_string());
            }
        };

        let view = frame_tex
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let is_new = self.uploaded_serial != Some(serial);
        self.uploaded_serial = Some(serial);
        let use_atlas = if let Some(ref af) = atlas {
            if is_new {
                self.sync_atlas(af);
            }
            self.atlas_bind_group.is_some()
        } else {
            if is_new && rgba_fb.len() >= FB_BYTE_LEN {
                self.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.fb_texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &rgba_fb[..FB_BYTE_LEN],
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(FB_WIDTH * 4),
                        rows_per_image: Some(FB_HEIGHT),
                    },
                    wgpu::Extent3d {
                        width: FB_WIDTH,
                        height: FB_HEIGHT,
                        depth_or_array_layers: 1,
                    },
                );
            }
            false
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("lf2-render-encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lf2-main-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if use_atlas {
                if let (Some(bg), Some(af)) = (self.atlas_bind_group.as_ref(), atlas.as_ref()) {
                    if !af.quads.is_empty() {
                        pass.set_pipeline(&self.atlas_pipeline);
                        pass.set_bind_group(0, bg, &[]);
                        pass.set_vertex_buffer(0, self.instance_buffer.slice(..));
                        pass.draw(0..4, 0..af.quads.len() as u32);
                    }
                }
            } else {
                pass.set_pipeline(&self.fb_pipeline);
                pass.set_bind_group(0, &self.fb_bind_group, &[]);
                pass.draw(0..4, 0..1);
            }
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        self.queue.present(frame_tex);
        if reconfigure_after {
            self.surface.configure(&self.device, &self.config);
        }
        Ok(PresentOutcome::Presented)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wgsl_shaders_compile_on_available_wgpu_device() {
        assert!(FB_SHADER_WGSL.contains("texture_2d<f32>"));
        assert!(ATLAS_SHADER_WGSL.contains("texture_2d_array<f32>"));

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            }))
        else {
            // Headless CI without GPU adapter: skip hardware shader compilation cleanly.
            return;
        };
        let Ok((device, _queue)) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("lf2-shader-test"),
                required_features: wgpu::Features::empty(),
                required_limits:
                    wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                trace: wgpu::Trace::Off,
            }))
        else {
            return;
        };
        let _fb = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fb-shader-validation"),
            source: wgpu::ShaderSource::Wgsl(FB_SHADER_WGSL.into()),
        });
        let _atlas = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("atlas-shader-validation"),
            source: wgpu::ShaderSource::Wgsl(ATLAS_SHADER_WGSL.into()),
        });
    }
}
