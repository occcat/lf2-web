//! Draws simple shapes over the enlarged picture: the keys of the touch screen and the menu that
//! belongs to them.
//!
//! They are sharp at every size of the window, unlike something drawn into the picture of the game.

use bytemuck::{Pod, Zeroable};

const OVERLAY_WGSL: &str = r#"
struct Uniform {
    size: vec2<f32>,
    // 1.0 if the window converts what is written to it into sRGB.
    srgb: f32,
    _pad: f32,
};

@group(0) @binding(0) var<uniform> u: Uniform;

struct Shape {
    // Left, top, width and height in pixels of the window.
    @location(0) rect: vec4<f32>,
    @location(1) fill: vec4<f32>,
    @location(2) line: vec4<f32>,
    // The radius of the corners, the width of the line, what it is, and the number of dashes.
    @location(3) look: vec4<f32>,
};

struct Corner {
    @builtin(position) pos: vec4<f32>,
    @location(0) at: vec2<f32>,
    @location(1) @interpolate(flat) rect: vec4<f32>,
    @location(2) @interpolate(flat) fill: vec4<f32>,
    @location(3) @interpolate(flat) line: vec4<f32>,
    @location(4) @interpolate(flat) look: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) id: u32, shape: Shape) -> Corner {
    let corner = vec2<f32>(f32(id & 1u), f32(id >> 1u));
    // Room for a soft edge.
    let at = shape.rect.xy - 1.0 + corner * (shape.rect.zw + 2.0);
    let clip = at / u.size * 2.0 - 1.0;
    return Corner(
        vec4<f32>(clip.x, -clip.y, 0.0, 1.0), at, shape.rect, shape.fill, shape.line, shape.look,
    );
}

fn to_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let along = clamp(dot(p - a, b - a) / dot(b - a, b - a), 0.0, 1.0);
    return length(p - a - along * (b - a));
}

// From `p` to the strokes of a drawing that is 1 high and starts at the upper left.
fn to_strokes(what: u32, p: vec2<f32>, w: f32) -> f32 {
    switch what {
        case 1u: { // A
            let legs = min(
                to_segment(p, vec2<f32>(0.5 * w, 0.0), vec2<f32>(0.0, 1.0)),
                to_segment(p, vec2<f32>(0.5 * w, 0.0), vec2<f32>(w, 1.0)),
            );
            return min(legs, to_segment(p, vec2<f32>(0.18 * w, 0.66), vec2<f32>(0.82 * w, 0.66)));
        }
        case 2u: { // J
            let r = 0.5 * w;
            var hook = 1e3;
            if p.y >= 1.0 - r {
                hook = abs(length(p - vec2<f32>(r, 1.0 - r)) - r);
            }
            let end = length(p - vec2<f32>(0.0, 1.0 - r));
            return min(min(hook, end), to_segment(p, vec2<f32>(w, 0.0), vec2<f32>(w, 1.0 - r)));
        }
        case 3u: { // D
            let r = 0.5;
            let straight = w - r;
            var bow = 1e3;
            if p.x >= straight {
                bow = abs(length(p - vec2<f32>(straight, 0.5)) - r);
            }
            let sides = min(
                to_segment(p, vec2<f32>(0.0, 0.0), vec2<f32>(straight, 0.0)),
                to_segment(p, vec2<f32>(0.0, 1.0), vec2<f32>(straight, 1.0)),
            );
            return min(min(bow, sides), to_segment(p, vec2<f32>(0.0, 0.0), vec2<f32>(0.0, 1.0)));
        }
        default: { // An arrow to the left
            let head = min(
                to_segment(p, vec2<f32>(0.0, 0.5), vec2<f32>(0.5, 0.0)),
                to_segment(p, vec2<f32>(0.0, 0.5), vec2<f32>(0.5, 1.0)),
            );
            return min(head, to_segment(p, vec2<f32>(0.0, 0.5), vec2<f32>(w, 0.5)));
        }
    }
}

// A colour with what is behind it. The result is multiplied by its alpha.
fn over(front: vec4<f32>, behind: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(front.rgb * front.a, front.a) + behind * (1.0 - front.a);
}

@fragment
fn fs_main(in: Corner) -> @location(0) vec4<f32> {
    let half = 0.5 * in.rect.zw;
    let p = in.at - in.rect.xy - half;
    let what = u32(in.look.z);
    var color = vec4<f32>(0.0);
    if what == 0u {
        // Inside is negative.
        let q = abs(p) - half + in.look.x;
        let d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - in.look.x;
        let inside = clamp(0.5 - d, 0.0, 1.0);
        var ring = inside - clamp(0.5 - d - in.look.y, 0.0, 1.0);
        if in.look.w > 0.0 {
            let turn = atan2(p.y, p.x) / 6.2831853 * in.look.w;
            let edge = abs(fract(turn) - 0.5) - 0.25;
            let dash = 6.2831853 * length(p) / in.look.w;
            ring *= clamp(0.5 - edge * dash, 0.0, 1.0);
        }
        let fill = vec4<f32>(in.fill.rgb, in.fill.a * inside);
        color = over(vec4<f32>(in.line.rgb, in.line.a * ring), over(fill, vec4<f32>(0.0)));
    } else {
        // The strokes stay inside of the rectangle.
        let thick = in.look.y;
        let height = in.rect.w - thick;
        let at = (in.at - in.rect.xy - 0.5 * thick) / height;
        let d = to_strokes(what, at, (in.rect.z - thick) / height) * height - 0.5 * thick;
        color = over(vec4<f32>(in.line.rgb, in.line.a * clamp(0.5 - d, 0.0, 1.0)), color);
    }
    if u.srgb > 0.5 && color.a > 0.0 {
        let plain = color.rgb / color.a;
        color = vec4<f32>(pow(plain, vec3<f32>(2.2)) * color.a, color.a);
    }
    return color;
}
"#;

/// Red, green, blue and how much hides what is behind it.
pub type Rgba = [u8; 4];

/// What a [`Shape`] is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Drawing {
    A = 1,
    J = 2,
    D = 3,
    Arrow = 4,
}

/// Something with one place and one look, in pixels of the window.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Shape {
    rect: [f32; 4],
    fill: Rgba,
    line: Rgba,
    look: [f32; 4],
}

impl Shape {
    /// A filled box.
    pub fn block(rect: [f32; 4], fill: Rgba) -> Self {
        Self {
            rect,
            fill,
            line: [0; 4],
            look: [0.0; 4],
        }
    }

    /// A circle around `(x, y)`.
    pub fn disc((x, y): (f32, f32), r: f32, fill: Rgba) -> Self {
        Self::block([x - r, y - r, 2.0 * r, 2.0 * r], fill).round(r)
    }

    /// The strokes of a letter or a sign, which fill `rect`.
    pub fn drawing(what: Drawing, rect: [f32; 4], thick: f32, line: Rgba) -> Self {
        Self {
            rect,
            fill: [0; 4],
            line,
            look: [0.0, thick, what as u8 as f32, 0.0],
        }
    }

    pub fn round(mut self, radius: f32) -> Self {
        self.look[0] = radius.min(0.5 * self.rect[2].min(self.rect[3]));
        self
    }

    /// A line along the edge, inside of it.
    pub fn line(mut self, width: f32, color: Rgba) -> Self {
        self.look[1] = width;
        self.line = color;
        self
    }

    /// Breaks the line of a circle into pieces.
    pub fn dashed(mut self, dashes: u32) -> Self {
        self.look[3] = dashes as f32;
        self
    }

    /// Left, top, width and height.
    pub fn rect(&self) -> [f32; 4] {
        self.rect
    }

    /// Lets more of what is behind it through. 1 changes nothing.
    pub fn faded(mut self, by: f32) -> Self {
        for color in [&mut self.fill, &mut self.line] {
            color[3] = (f32::from(color[3]) * by.clamp(0.0, 1.0)).round() as u8;
        }
        self
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct Uniform {
    size: [f32; 2],
    srgb: f32,
    _pad: f32,
}

/// The shapes that are drawn over a window, and the device's means to do it.
pub struct Overlay {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    buffer: wgpu::Buffer,
    /// What `buffer` holds.
    shapes: Vec<Shape>,
    size: (u32, u32),
    is_srgb: bool,
}

impl Overlay {
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lf2-overlay"),
            source: wgpu::ShaderSource::Wgsl(OVERLAY_WGSL.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lf2-overlay"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lf2-overlay"),
            size: std::mem::size_of::<Uniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lf2-overlay"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lf2-overlay"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Unorm8x4, 2 => Unorm8x4, 3 => Float32x4
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lf2-overlay"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Shape>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attributes,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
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
        Self {
            pipeline,
            bind_group,
            uniform,
            buffer: Self::buffer(device, 64),
            shapes: Vec::new(),
            size: (0, 0),
            is_srgb: target.is_srgb(),
        }
    }

    fn buffer(device: &wgpu::Device, shapes: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lf2-overlay"),
            size: (shapes * std::mem::size_of::<Shape>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// What [`Self::draw`] draws from now on, the last one in front, over a target of `size` pixels.
    pub fn set(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        shapes: &[Shape],
    ) {
        if self.size != size {
            self.size = size;
            let uniform = Uniform {
                size: [size.0 as f32, size.1 as f32],
                srgb: f32::from(u8::from(self.is_srgb)),
                _pad: 0.0,
            };
            queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        }
        if self.shapes == shapes {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(shapes);
        if self.buffer.size() < bytes.len() as u64 {
            self.buffer = Self::buffer(device, shapes.len().next_power_of_two());
        }
        queue.write_buffer(&self.buffer, 0, bytes);
        self.shapes.clear();
        self.shapes.extend_from_slice(shapes);
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let (w, h) = self.size;
        if self.shapes.is_empty() || w == 0 || h == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        pass.set_viewport(0.0, 0.0, w as f32, h as f32, 0.0, 1.0);
        pass.set_scissor_rect(0, 0, w, h);
        pass.draw(0..4, 0..self.shapes.len() as u32);
    }
}

/// Draws shapes over the pixels `under` them, or returns `None` on machines without a GPU.
#[cfg(test)]
pub(crate) fn draw_over(
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
    under: &[[u8; 4]],
    shapes: &[Shape],
) -> Option<Vec<[u8; 4]>> {
    let (device, queue) = crate::offscreen::test_device()?;
    let output = device.create_texture(&wgpu::TextureDescriptor {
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
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        output.as_image_copy(),
        bytemuck::cast_slice(under),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: None,
        },
        output.size(),
    );
    let mut overlay = Overlay::new(&device, format);
    overlay.set(&device, &queue, (width, height), shapes);
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &output.create_view(&Default::default()),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        overlay.draw(&mut pass);
    }
    queue.submit([encoder.finish()]);
    Some(crate::offscreen::read_rgba(&device, &queue, &output))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREY: [u8; 4] = [100, 100, 100, 255];
    const RED: Rgba = [255, 0, 0, 255];
    const WHITE: Rgba = [255; 4];
    const SIZE: (u32, u32) = (64, 48);

    fn draw(shapes: &[Shape], format: wgpu::TextureFormat) -> Option<impl Fn(u32, u32) -> [u8; 4]> {
        let under = vec![GREY; (SIZE.0 * SIZE.1) as usize];
        let got = draw_over(SIZE, format, &under, shapes)?;
        Some(move |x: u32, y: u32| got[(y * SIZE.0 + x) as usize])
    }

    fn is_near(got: [u8; 4], expected: [u8; 4]) -> bool {
        got.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 2)
    }

    #[test]
    fn blocks_cover_their_pixels_and_no_others() {
        for format in [
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Rgba8UnormSrgb,
        ] {
            let block = Shape::block([8.0, 4.0, 20.0, 10.0], RED).line(2.0, WHITE);
            let Some(at) = draw(&[block], format) else {
                return;
            };
            for (x, y) in [(7, 8), (28, 8), (15, 3), (15, 14)] {
                assert_eq!(at(x, y), GREY, "beside it, at {x},{y} of {format:?}");
            }
            for (x, y) in [(8, 4), (9, 8), (27, 13), (15, 5)] {
                assert!(is_near(at(x, y), WHITE), "its line, {:?}", at(x, y));
            }
            for (x, y) in [(10, 6), (25, 11)] {
                assert!(is_near(at(x, y), RED), "{:?}", at(x, y));
            }
        }
    }

    #[test]
    fn later_shapes_are_in_front_and_half_of_one_is_see_through() {
        let all = [0.0, 0.0, 64.0, 48.0];
        let half = Shape::block(all, WHITE).faded(0.5);
        let disc = Shape::disc((32.0, 24.0), 10.0, RED);
        let Some(at) = draw(&[half, disc], wgpu::TextureFormat::Rgba8Unorm) else {
            return;
        };
        assert!(is_near(at(2, 2), [178, 178, 178, 255]), "{:?}", at(2, 2));
        assert!(is_near(at(32, 24), RED) && is_near(at(32, 16), RED));
        // The corners of a round one are not there.
        assert_eq!(at(24, 16), at(2, 2));
    }

    #[test]
    fn letters_have_strokes_where_they_should() {
        let ring = Shape::disc((32.0, 24.0), 20.0, [0; 4]).line(3.0, WHITE);
        let letter = |what| Shape::drawing(what, [24.0, 14.0, 16.0, 20.0], 3.0, WHITE);
        let inks = |shapes: &[Shape], spots: &[(u32, u32)]| -> Option<Vec<bool>> {
            let at = draw(shapes, wgpu::TextureFormat::Rgba8Unorm)?;
            Some(spots.iter().map(|&(x, y)| at(x, y)[0] > 180).collect())
        };
        // The top, the upper left corner, the lower left one, and the upper right one.
        let spots = [(32, 16), (25, 15), (25, 32), (38, 15)];
        let Some(a) = inks(&[letter(Drawing::A)], &spots) else {
            return;
        };
        assert_eq!(a, [true, false, true, false]);
        let j = inks(&[letter(Drawing::J)], &spots).unwrap();
        assert!(j[3] && !j[1]);
        let d = inks(&[letter(Drawing::D)], &spots).unwrap();
        assert_eq!((d[1], d[2], d[3]), (true, true, false));
        let middle = [(32, 24), (32, 5), (13, 24), (32, 42)];
        assert_eq!(inks(&[ring], &middle).unwrap(), [false, true, true, true]);
    }
}
