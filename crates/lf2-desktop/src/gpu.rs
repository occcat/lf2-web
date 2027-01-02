//! Pure-Rust `wgpu` 64-bit desktop presenter (Metal / DX12 / Vulkan): draws each new `794x550`
//! picture with [`Compositor`], or uploads the one of the software rasterizer, and lets [`Scaler`]
//! enlarge it to the window.

use std::sync::{Arc, Mutex};

use lf2_app::Lf2App;
use winit::window::Window;

use crate::compositor::Compositor;
use crate::host::{DesktopEngineHost, FB_BYTE_LEN, FB_HEIGHT, FB_WIDTH};
use crate::input::letterbox_rect;
use crate::offscreen::read_rgba;
use crate::overlay::Overlay;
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
    /// The fastest graphics card. On Android with Vulkan.
    Hardware,
    /// The graphics card with OpenGL ES, for phones whose Vulkan is missing or does not work.
    OpenGlEs,
    /// The system's software implementation (WARP on Windows, llvmpipe on Linux), if it has one.
    Software,
}

impl AdapterChoice {
    /// What can work on this system, the best first.
    pub const fn of_system() -> [Self; 2] {
        if cfg!(target_os = "android") {
            // It has no software implementation.
            [Self::Hardware, Self::OpenGlEs]
        } else {
            [Self::Hardware, Self::Software]
        }
    }

    fn backends(self) -> wgpu::Backends {
        match self {
            Self::OpenGlEs => wgpu::Backends::GL,
            // Not OpenGL ES at the same time: once Vulkan has the window, OpenGL ES cannot draw there,
            // even if Vulkan has no device for it.
            Self::Hardware if cfg!(target_os = "android") => wgpu::Backends::VULKAN,
            Self::Hardware | Self::Software => wgpu::Backends::all(),
        }
    }
}

/// What the shaders and textures here need: no more than WebGL 2 has, so that old phones do too.
/// Windows can be as large as `adapter` allows.
pub(crate) fn needed_limits(adapter: &wgpu::Adapter) -> wgpu::Limits {
    wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())
}

/// The game's pixels as they are, without any colour conversion.
const PICTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Active `wgpu` rendering context of one window.
pub struct DesktopGpu {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    choice: AdapterChoice,
    picture: wgpu::Texture,
    /// Draws the picture. Without it, the software rasterizer does.
    compositor: Option<Compositor>,
    scaler: Scaler,
    overlay: Overlay,
    /// Host picture (see `DesktopEngineHost::frame_serial`) that `picture` shows.
    shown_serial: Option<u32>,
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

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: choice.backends(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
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
            required_limits: needed_limits(&adapter),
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
        let sampled_format = if surface_format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            PICTURE_FORMAT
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
            format: PICTURE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[sampled_format],
        });
        let scaler = Scaler::new(
            &device,
            surface_format,
            &picture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(sampled_format),
                usage: Some(wgpu::TextureUsages::TEXTURE_BINDING),
                ..Default::default()
            }),
            (FB_WIDTH, FB_HEIGHT),
            linear_filter,
        );
        let overlay = Overlay::new(&device, surface_format);

        let gpu = Self {
            surface,
            device,
            queue,
            config,
            choice,
            picture,
            compositor: None,
            scaler,
            overlay,
            shown_serial: None,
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

    /// Takes over drawing `app` from the software rasterizer, unless this device gets a single pixel
    /// of the test picture wrong.
    pub fn start_drawing(&mut self, app: &mut Lf2App) -> Result<(), String> {
        self.compositor = None;
        self.shown_serial = None;
        if self.choice == AdapterChoice::Software {
            app.set_gpu_drawing(false);
            return Err("no hardware acceleration".to_string());
        }
        let compositor = Compositor::new(&self.device, PICTURE_FORMAT);
        let expected = app.begin_gpu_self_test().to_vec();
        let drawn = self.compose(&compositor, app);
        let got = read_rgba(&self.device, &self.queue, &self.picture);
        let wrong = got
            .iter()
            .zip(expected.as_chunks().0)
            .filter(|(got, expected)| got != expected)
            .count();
        let result = match self.check() {
            Err(err) => Err(err),
            Ok(()) if !drawn || got.len() * 4 != expected.len() => {
                Err("self-check: no picture".to_string())
            }
            Ok(()) if wrong > 0 => Err(format!("self-check: {wrong} wrong pixels")),
            Ok(()) => Ok(()),
        };
        app.set_gpu_drawing(result.is_ok());
        if result.is_ok() {
            self.compositor = Some(compositor);
        }
        result
    }

    /// Draws the app's current picture. Returns false if the software rasterizer has it.
    fn compose(&self, compositor: &Compositor, app: &mut Lf2App) -> bool {
        if app.gpu_picture().is_none() {
            return false;
        }
        while let Some(page) = app.next_gpu_page() {
            compositor.upload(&self.queue, &page);
        }
        let Some(picture) = app.gpu_picture() else {
            return false;
        };
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let target = self.picture.create_view(&Default::default());
        compositor.draw(&self.queue, &mut encoder, picture, &target);
        self.queue.submit([encoder.finish()]);
        true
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
    }

    /// Shows the current picture of `host` and what it draws over it. `serial` identifies the picture;
    /// nothing but the enlarging is done for it if it is still the last one. After an error this
    /// instance is of no use any more.
    pub fn render(
        &mut self,
        host: &mut dyn DesktopEngineHost,
        serial: u32,
    ) -> Result<PresentOutcome, String> {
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

        if self.shown_serial != Some(serial) {
            let composed = match (&self.compositor, host.game()) {
                (Some(compositor), Some(app)) => self.compose(compositor, app),
                _ => false,
            };
            if !composed {
                self.upload(host.rgba_framebuffer());
            }
            self.shown_serial = Some(serial);
        }

        let size = self.surface_size();
        let rect = host
            .picture_rect()
            .unwrap_or_else(|| letterbox_rect(size.0, size.1));
        self.scaler.set_rect(&self.queue, rect.within(size));
        self.overlay
            .set(&self.device, &self.queue, size, host.overlay());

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
            self.overlay.draw(&mut pass);
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        self.queue.present(frame_tex);
        if reconfigure_after {
            self.surface.configure(&self.device, &self.config);
        }
        Ok(PresentOutcome::Presented)
    }

    fn upload(&self, rgba_fb: &[u8]) {
        let Some(pixels) = rgba_fb.get(..FB_BYTE_LEN) else {
            return;
        };
        self.queue.write_texture(
            self.picture.as_image_copy(),
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(FB_WIDTH * 4),
                rows_per_image: Some(FB_HEIGHT),
            },
            self.picture.size(),
        );
    }
}
