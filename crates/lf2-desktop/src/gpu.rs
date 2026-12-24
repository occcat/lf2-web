//! Pure-Rust `wgpu` 64-bit desktop presenter (Metal / DX12 / Vulkan): uploads the `794x550` software
//! picture when it changed and lets [`Scaler`] enlarge it to the window.

use std::sync::{Arc, Mutex};

use winit::window::Window;

use crate::host::{FB_BYTE_LEN, FB_HEIGHT, FB_WIDTH};
use crate::input::letterbox_rect;
use crate::scaler::Scaler;

/// What happened to one [`DesktopGpu::render`] call.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PresentOutcome {
    /// The picture is on its way to the screen.
    Presented,
    /// The surface had no image to draw into (hidden, outdated, timed out); try again later.
    Skipped,
}

/// Which graphics adapter to use.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AdapterChoice {
    /// The fastest graphics card.
    Hardware,
    /// The system's software implementation (WARP on Windows, llvmpipe on Linux), if it has one.
    Software,
}

/// Active `wgpu` rendering context of one window.
pub struct DesktopGpu {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    picture: wgpu::Texture,
    scaler: Scaler,
    /// Host picture (see `DesktopEngineHost::frame_serial`) already copied to GPU memory.
    uploaded_serial: Option<u32>,
    /// First error the driver reported outside of a call, e.g. a lost device.
    failure: Arc<Mutex<Option<String>>>,
    adapter_name: String,
    backend_name: String,
}

impl DesktopGpu {
    pub fn new(
        window: Arc<Window>,
        choice: AdapterChoice,
        linear_filter: bool,
    ) -> Result<Self, String> {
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
            force_fallback_adapter: choice == AdapterChoice::Software,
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
        let failure = Arc::new(Mutex::new(None));
        let report = |failure: &Arc<Mutex<Option<String>>>, message: String| {
            if let Ok(mut first) = failure.lock() {
                first.get_or_insert(message);
            }
        };
        let on_lost = Arc::clone(&failure);
        device.set_device_lost_callback(move |reason, message| {
            report(&on_lost, format!("GPU device lost ({reason:?}): {message}"));
        });
        let on_error = Arc::clone(&failure);
        device.on_uncaptured_error(Arc::new(move |err| {
            report(&on_error, format!("wgpu error: {err}"));
        }));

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

        // Follow the surface, so that sampling and writing cancel each other out exactly.
        let picture_format = if surface_format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let picture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lf2-picture"),
            size: wgpu::Extent3d {
                width: FB_WIDTH,
                height: FB_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: picture_format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut scaler = Scaler::new(
            &device,
            surface_format,
            &picture.create_view(&Default::default()),
            (FB_WIDTH, FB_HEIGHT),
            linear_filter,
        );
        scaler.set_rect(&queue, letterbox_rect(win_w, win_h));

        let gpu = Self {
            surface,
            device,
            queue,
            config,
            picture,
            scaler,
            uploaded_serial: None,
            failure,
            adapter_name,
            backend_name,
        };
        gpu.check()?;
        Ok(gpu)
    }

    /// Returns the first error the driver reported since the start.
    fn check(&self) -> Result<(), String> {
        match self.failure.lock() {
            Ok(mut failure) => failure.take().map_or(Ok(()), Err),
            Err(_) => Ok(()),
        }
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
        self.scaler
            .set_rect(&self.queue, letterbox_rect(width, height));
    }

    /// Shows the `794x550` software picture. `serial` identifies it; it is uploaded only if it
    /// differs from the last one. After an error this instance is of no use any more.
    pub fn render(&mut self, rgba_fb: &[u8], serial: u32) -> Result<PresentOutcome, String> {
        self.check()?;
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

        if self.uploaded_serial != Some(serial) && rgba_fb.len() >= FB_BYTE_LEN {
            self.queue.write_texture(
                self.picture.as_image_copy(),
                &rgba_fb[..FB_BYTE_LEN],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(FB_WIDTH * 4),
                    rows_per_image: Some(FB_HEIGHT),
                },
                self.picture.size(),
            );
            self.uploaded_serial = Some(serial);
        }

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
                ..Default::default()
            });
            self.scaler.draw(&mut pass);
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        self.queue.present(frame_tex);
        if reconfigure_after {
            self.surface.configure(&self.device, &self.config);
        }
        Ok(PresentOutcome::Presented)
    }
}
