//! Enlarges the `794x550` picture to the window.
//!
//! Output pixels per game pixel are rarely a whole number. Every output pixel shows the game pixel
//! below it, and only the ones on a border between two game pixels mix both.
//! `web/lf2_loader.js` does the same in GLSL.

use bytemuck::{Pod, Zeroable};

pub const SCALER_WGSL: &str = r#"
struct Uniform {
    // Left, top, width and height of the picture in the window.
    rect: vec4<f32>,
    size: vec2<f32>,
    // 1.0 mixes neighbours over a whole game pixel, 0.0 only where an output pixel covers both.
    soft: f32,
    _pad: f32,
};

@group(0) @binding(0) var<uniform> u: Uniform;
@group(0) @binding(1) var u_picture: texture_2d<f32>;
@group(0) @binding(2) var u_sampler: sampler;

@vertex
fn vs_main(@builtin(vertex_index) id: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32(id & 1u), f32(id >> 1u));
    return vec4<f32>(corner.x * 4.0 - 1.0, 1.0 - corner.y * 4.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let scale = u.rect.zw / u.size;
    let at = (pos.xy - u.rect.xy) / scale;
    let sharp = mix(max(scale, vec2<f32>(1.0)), vec2<f32>(1.0), u.soft);
    let inside = 0.5 - 0.5 / sharp;
    let off = fract(at) - 0.5;
    let texel = floor(at) + 0.5 + (off - clamp(off, -inside, inside)) * sharp;
    return vec4<f32>(textureSample(u_picture, u_sampler, texel / u.size).rgb, 1.0);
}
"#;

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct Uniform {
    rect: [f32; 4],
    size: [f32; 2],
    soft: f32,
    _pad: f32,
}

/// Where the picture goes, in pixels of the render target.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PictureRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl PictureRect {
    /// The part of it that is on a target of this size. Graphics cards refuse to draw beside one.
    pub fn within(self, (width, height): (u32, u32)) -> Self {
        let (x, y) = (self.x.min(width), self.y.min(height));
        Self {
            x,
            y,
            w: self.w.min(width - x),
            h: self.h.min(height - y),
        }
    }
}

pub struct Scaler {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    /// Without and with filtering between texels.
    bind_groups: [wgpu::BindGroup; 2],
    size: (u32, u32),
    soft: bool,
    /// Nothing to begin with.
    rect: PictureRect,
}

impl Scaler {
    /// `picture` has `size` pixels. `soft` blurs like a plain linear filter.
    pub fn new(
        device: &wgpu::Device,
        target: wgpu::TextureFormat,
        picture: &wgpu::TextureView,
        size: (u32, u32),
        soft: bool,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lf2-scaler"),
            source: wgpu::ShaderSource::Wgsl(SCALER_WGSL.into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lf2-scaler"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    2,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lf2-scaler"),
            size: std::mem::size_of::<Uniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_groups = [wgpu::FilterMode::Nearest, wgpu::FilterMode::Linear].map(|filter| {
            let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("lf2-scaler"),
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            });
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lf2-scaler"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(picture),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                ],
            })
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lf2-scaler"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lf2-scaler"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(target.into())],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            uniform,
            bind_groups,
            size,
            soft,
            rect: PictureRect::default(),
        }
    }

    /// Where [`Self::draw`] draws the picture from now on.
    pub fn set_rect(&mut self, queue: &wgpu::Queue, rect: PictureRect) {
        if self.rect == rect {
            return;
        }
        self.rect = rect;
        let uniform = Uniform {
            rect: [rect.x, rect.y, rect.w, rect.h].map(|v| v as f32),
            size: [self.size.0 as f32, self.size.1 as f32],
            soft: f32::from(u8::from(self.soft)),
            _pad: 0.0,
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
    }

    /// Draws the picture into its rectangle and leaves the rest of the target alone.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let PictureRect { x, y, w, h } = self.rect;
        if w == 0 || h == 0 {
            return;
        }
        // At a whole-number scale nothing is mixed, so leave no rounding to the texture filter.
        let whole = w % self.size.0 == 0 && h % self.size.1 == 0;
        let mixes = self.soft || !whole;
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_groups[usize::from(mixes)], &[]);
        pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
        pass.set_scissor_rect(x, y, w, h);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::offscreen::{read_rgba, test_device};

    const SIZE: (u32, u32) = (13, 7);

    fn pattern() -> Vec<u8> {
        (0..SIZE.0 * SIZE.1 * 4)
            .map(|i| {
                if i % 4 == 3 {
                    255
                } else {
                    (i * 73 + (i >> 3) * 31) as u8
                }
            })
            .collect()
    }

    /// Draws the pattern into `rect` of a blue target and returns the target's pixels.
    fn enlarge(rect: PictureRect, target: (u32, u32), soft: bool) -> Option<Vec<[u8; 4]>> {
        let (device, queue) = test_device()?;
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = |(width, height), usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let source = texture(
            SIZE,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        queue.write_texture(
            source.as_image_copy(),
            &pattern(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIZE.0 * 4),
                rows_per_image: None,
            },
            source.size(),
        );
        let output = texture(
            target,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let mut scaler = Scaler::new(
            &device,
            format,
            &source.create_view(&Default::default()),
            SIZE,
            soft,
        );
        scaler.set_rect(&queue, rect);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &output.create_view(&Default::default()),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLUE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            scaler.draw(&mut pass);
        }
        queue.submit([encoder.finish()]);
        Some(read_rgba(&device, &queue, &output))
    }

    #[test]
    fn nothing_is_drawn_beside_the_target() {
        let rect = |x, y, w, h| PictureRect { x, y, w, h };
        let inside = rect(3, 4, 10, 20);
        assert_eq!(inside.within((13, 24)), inside);
        assert_eq!(inside.within((12, 10)), rect(3, 4, 9, 6));
        assert_eq!(inside.within((2, 2)), rect(2, 2, 0, 0));
    }

    #[test]
    fn whole_number_scales_repeat_every_pixel_exactly() {
        let rect = PictureRect {
            x: 5,
            y: 2,
            w: SIZE.0 * 3,
            h: SIZE.1 * 3,
        };
        let target = (rect.w + 9, rect.h + 4);
        let Some(got) = enlarge(rect, target, false) else {
            return;
        };
        let source = pattern();
        for (i, pixel) in (0..).zip(&got) {
            let (x, y) = (i % target.0, i / target.0);
            let inside = x >= rect.x && y >= rect.y && x < rect.x + rect.w && y < rect.y + rect.h;
            let expected = if inside {
                let texel = ((y - rect.y) / 3 * SIZE.0 + (x - rect.x) / 3) as usize * 4;
                source[texel..texel + 4].try_into().expect("four channels")
            } else {
                [0, 0, 255, 255]
            };
            assert_eq!(*pixel, expected, "at {x},{y}");
        }
    }

    #[test]
    fn other_scales_only_mix_pixels_on_a_border() {
        let (w, h) = (SIZE.0 * 5 / 2, SIZE.1 * 5 / 2);
        let rect = PictureRect { x: 0, y: 0, w, h };
        let Some(got) = enlarge(rect, (w, h), false) else {
            return;
        };
        let source = pattern();
        let scale = [w as f32 / SIZE.0 as f32, h as f32 / SIZE.1 as f32];
        let mut unmixed = 0;
        for (i, pixel) in (0..).zip(&got) {
            // The game pixels below the two opposite corners of this output pixel.
            let below = |edge: u32, scale: f32, limit: u32| {
                let first = ((edge as f32 + 0.01) / scale) as u32;
                (
                    first,
                    (((edge as f32 + 0.99) / scale) as u32).min(limit - 1),
                )
            };
            let (x0, x1) = below(i % w, scale[0], SIZE.0);
            let (y0, y1) = below(i / w, scale[1], SIZE.1);
            if x0 == x1 && y0 == y1 {
                let texel = (y0 * SIZE.0 + x0) as usize * 4;
                for (a, b) in pixel.iter().zip(&source[texel..texel + 4]) {
                    assert!(a.abs_diff(*b) <= 1, "at {},{}", i % w, i / w);
                }
                unmixed += 1;
            }
        }
        assert!(
            unmixed > got.len() / 4,
            "{unmixed} of {} stay pure",
            got.len()
        );
    }
}
