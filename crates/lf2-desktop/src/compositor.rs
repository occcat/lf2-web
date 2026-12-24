//! Draws whole pictures on the GPU from the data prepared by [`lf2_render::compose`].

use lf2_render::compose::{
    ATLAS_LAYERS, COMPOSE_WGSL, LAYER_SIZE, MAX_QUAD_ROWS, MAX_WORD_ROWS, QUADS_PER_ROW,
    WORDS_PER_ROW,
};
use lf2_render::{FrameComposer, PageUpload};

pub struct Compositor {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    atlas: wgpu::Texture,
    quads: wgpu::Texture,
    words: wgpu::Texture,
}

impl Compositor {
    /// Draws into textures of the format `target` with the size of the game's picture.
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lf2-compositor"),
            source: wgpu::ShaderSource::Wgsl(COMPOSE_WGSL.into()),
        });
        let texture = |format, width, height, layers| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("lf2-compositor"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: layers,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let atlas = texture(
            wgpu::TextureFormat::Rgba8Uint,
            LAYER_SIZE,
            LAYER_SIZE,
            ATLAS_LAYERS,
        );
        let quads = texture(
            wgpu::TextureFormat::Rgba32Uint,
            QUADS_PER_ROW as u32,
            MAX_QUAD_ROWS,
            1,
        );
        let words = texture(
            wgpu::TextureFormat::R32Uint,
            WORDS_PER_ROW as u32,
            MAX_WORD_ROWS,
            1,
        );

        let entry = |binding, view_dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Uint,
                view_dimension,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lf2-compositor"),
            entries: &[
                entry(0, wgpu::TextureViewDimension::D2Array),
                entry(1, wgpu::TextureViewDimension::D2),
                entry(2, wgpu::TextureViewDimension::D2),
            ],
        });
        let view = |texture: &wgpu::Texture, dimension| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(dimension),
                ..Default::default()
            })
        };
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lf2-compositor"),
            layout: &layout,
            entries: &[
                (&atlas, wgpu::TextureViewDimension::D2Array),
                (&quads, wgpu::TextureViewDimension::D2),
                (&words, wgpu::TextureViewDimension::D2),
            ]
            .map(|(texture, dimension)| view(texture, dimension))
            .iter()
            .zip(0..)
            .map(|(view, binding)| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            })
            .collect::<Vec<_>>(),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lf2-compositor"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lf2-compositor"),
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
            bind_group,
            atlas,
            quads,
            words,
        }
    }

    /// Copies texels that a later [`Self::draw`] needs into the atlas.
    pub fn upload(&self, queue: &wgpu::Queue, page: &PageUpload<'_>) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.atlas,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: page.x,
                    y: page.y,
                    z: page.layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(page.texels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(page.w * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: page.w,
                height: page.h,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Draws `picture` over the whole target.
    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        picture: &FrameComposer,
        target: &wgpu::TextureView,
    ) {
        write_rows(queue, &self.quads, bytemuck::cast_slice(picture.quads()));
        write_rows(queue, &self.words, bytemuck::cast_slice(picture.words()));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lf2-compositor"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// Replaces the first rows of a texture.
fn write_rows(queue: &wgpu::Queue, texture: &wgpu::Texture, bytes: &[u8]) {
    let width = texture.width();
    let row = width * texture.format().block_copy_size(None).unwrap_or(4);
    queue.write_texture(
        texture.as_image_copy(),
        bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row),
            rows_per_image: None,
        },
        wgpu::Extent3d {
            width,
            height: bytes.len() as u32 / row,
            depth_or_array_layers: 1,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::offscreen::{read_rgba, test_device};
    use lf2_app::Lf2App;
    use lf2_core::Edition;
    use lf2_golden::frames::{Studio, StudioAssets, SCENES};
    use lf2_render::compose::self_test_scene;
    use lf2_render::{RenderCommand, Software794x550Renderer, TextureCache};
    use lf2_testkit::dist::DistDir;

    struct Bench {
        device: wgpu::Device,
        queue: wgpu::Queue,
        compositor: Compositor,
        target: wgpu::Texture,
    }

    impl Bench {
        fn new() -> Option<Self> {
            let (device, queue) = test_device()?;
            let format = wgpu::TextureFormat::Rgba8Unorm;
            let target = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 794,
                    height: 550,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let compositor = Compositor::new(&device, format);
            Some(Self {
                device,
                queue,
                compositor,
                target,
            })
        }

        fn draw(&self, picture: &FrameComposer) -> Vec<[u8; 4]> {
            let mut encoder = self.device.create_command_encoder(&Default::default());
            let target = self.target.create_view(&Default::default());
            self.compositor
                .draw(&self.queue, &mut encoder, picture, &target);
            self.queue.submit([encoder.finish()]);
            read_rgba(&self.device, &self.queue, &self.target)
        }

        /// Fails unless the graphics card draws the pixels of the software rasterizer.
        fn check(
            &self,
            composer: &mut FrameComposer,
            commands: &[RenderCommand],
            cache: &TextureCache,
            what: &str,
        ) {
            let mut software = Software794x550Renderer::new();
            software.execute_commands(commands, cache);
            composer.compose(commands, cache).expect(what);
            while let Some(page) = composer.next_page(cache) {
                self.compositor.upload(&self.queue, &page);
            }
            assert_same(&self.draw(composer), &software, what);
        }
    }

    fn assert_same(got: &[[u8; 4]], software: &Software794x550Renderer, what: &str) {
        let expected = software.as_rgba_bytes().as_chunks::<4>().0;
        assert_eq!(got.len(), expected.len());
        let wrong: Vec<usize> = (0..got.len()).filter(|&i| got[i] != expected[i]).collect();
        if let Some(&i) = wrong.first() {
            let (x, y, wrong) = (i % 794, i / 794, wrong.len());
            panic!(
                "{what}: {wrong} wrong pixels, ({x}, {y}) is {:?}, not {:?}",
                got[i], expected[i]
            );
        }
    }

    #[test]
    fn the_graphics_card_draws_the_self_test_exactly() {
        let Some(bench) = Bench::new() else {
            return;
        };
        let (cache, commands) = self_test_scene();
        bench.check(
            &mut FrameComposer::default(),
            &commands,
            &cache,
            "self test",
        );
    }

    #[test]
    fn the_graphics_card_draws_every_golden_scene_exactly() {
        let Some(bench) = Bench::new() else {
            return;
        };
        let assets = StudioAssets::default();
        for scene in SCENES {
            let mut studio = Studio::new(&assets);
            let mut composer = FrameComposer::default();
            for frame in 0..scene.frames {
                studio.draw(scene, frame);
                let what = format!("{} {frame}", scene.name);
                bench.check(&mut composer, &studio.commands(), studio.cache(), &what);
            }
        }
    }

    /// Fighters with the most effects on every stage background, moving at random.
    #[test]
    #[ignore = "requires local dist/ real game assets and a graphics card"]
    fn the_graphics_card_draws_real_battles_exactly() {
        let bench = Bench::new().expect("a graphics card");
        let mut pictures = 0;
        for edition in Edition::ALL {
            let mut app = Lf2App::new(edition, true);
            let kinds = ["bmp", "dat", "txt", "wav"];
            DistDir::locate().load_into(edition, &kinds, &mut app.vfs);
            assert!(app.load_edition_internal(edition, false) > 0);
            app.set_gpu_drawing(true);
            let db = app.db.as_ref().expect("loaded");
            let maps: Vec<i32> = db.backgrounds.iter().map(|bg| bg.id).collect();
            let fighters: Vec<i32> = db
                .files
                .iter()
                .filter(|file| file.obj_type == 0)
                .map(|file| file.id as i32)
                .collect();
            let (mut most, mut refused) = (Default::default(), 0);
            let mut random = 0x9E37_79B9u32;
            for round in 0..maps.len().max(fighters.len()) {
                let pick = |list: &[i32], n: usize| list[n % list.len()];
                let map = pick(&maps, round);
                app.quick_vs(pick(&fighters, round), pick(&fighters, round * 7 + 3), map);
                app.set_sprite_smoothing(round % 3 != 0);
                app.set_ground_blend(round % 4 != 0);
                app.set_subtick_interpolation(round % 2 != 0);
                for step in 0..90 {
                    random = random.wrapping_mul(0x0019_660D).wrapping_add(0x3C6E_F35F);
                    let key = b"WASDJKL"[(random >> 16) as usize % 7];
                    if random >> 28 < 9 {
                        app.send_vk_down(key);
                    } else {
                        app.send_vk_up(key);
                    }
                    app.tick_with_dt_ms(if round % 2 == 0 { 33.0 } else { 11.0 });
                    if step % 3 != 0 {
                        continue;
                    }
                    if app.gpu_picture().is_none() {
                        refused += 1;
                        continue;
                    }
                    while let Some(page) = app.next_gpu_page() {
                        bench.compositor.upload(&bench.queue, &page);
                    }
                    let got = bench.draw(app.gpu_picture().expect("just checked"));
                    let what = format!("{edition:?} round {round} step {step} map {map}");
                    assert_same(&got, app.software_picture(), &what);
                    let stats = app.gpu_stats().expect("drawing");
                    let seen: &mut (usize, usize, u64) = &mut most;
                    *seen = (
                        seen.0.max(stats.quads),
                        seen.1.max(stats.pages_in_frame),
                        stats.evicted,
                    );
                    pictures += 1;
                }
            }
            eprintln!("{edition:?}: most quads, most pages, evicted {most:?}; {refused} refused");
        }
        eprintln!("{pictures} pictures are exactly the same");
    }
}
