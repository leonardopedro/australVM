//! L12 C.3 (2): a real present loop, so the cadence under measurement is the
//! compositor's rather than a `sleep` the harness chose.
//!
//! The loop opens one window, one surface and one device on this host, then
//! presents a cleared frame per compositor tick with `PresentMode::Fifo`. The
//! interval between two presented frames is therefore the interval the
//! compositor actually delivered — it contains the vsync wait inside
//! `get_current_texture` — and a batch submitted by another thread either fits
//! inside that interval or shows up here as a longer gap. Nothing in this
//! module submits the kernel: the caller runs its own replay on a helper
//! thread and stops this loop when the trace is spent.
//!
//! A window that the compositor refuses to map (a headless session, no
//! `WAYLAND_DISPLAY`) fails with a message instead of reporting a cadence that
//! was never delivered; the caller turns that into a `[gap]` line.
//!
//! The device here is deliberately *not* the worker's: the worker owns its own
//! device in its own process, and this loop only needs something to present.
//! Both are the same physical adapter, which is what makes the contention the
//! measurement is about real.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowAttributes, WindowId};

/// One present loop's result: the cadence the compositor delivered and what it
/// was delivered on. A sample is the wall time between two presented frames.
#[derive(Debug, Clone)]
pub struct PresentReport {
    /// Frames presented (each one is a completed `present`).
    pub frames: u64,
    /// Gaps between consecutive presents, ms, after the warm-up ones.
    pub gaps_ms: Vec<f64>,
    /// Gaps at or past 1.5x the monitor's refresh interval.
    pub misses: u64,
    /// The monitor's refresh rate as the compositor reports it, if it does.
    pub refresh_mhz: Option<u32>,
    /// Surface size presented to.
    pub size: (u32, u32),
    pub adapter: String,
    pub backend: String,
    /// The present mode actually configured (`Fifo` is what this asks for).
    pub present_mode: String,
}

impl PresentReport {
    /// The refresh interval the compositor advertises, ms.
    pub fn nominal_ms(&self) -> Option<f64> {
        self.refresh_mhz
            .filter(|mhz| *mhz > 0)
            .map(|mhz| 1000.0 / (mhz as f64 / 1000.0))
    }
}

/// Frames dropped from the head of the gap list: the window map, the first
/// swapchain image and the first clear are startup, not cadence.
const WARMUP_FRAMES: u64 = 3;

struct Gpu {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    adapter: String,
    backend: String,
}

struct App {
    stop: Arc<AtomicBool>,
    max_frames: u64,
    gpu: Option<Gpu>,
    started: Option<Instant>,
    last_present: Option<Instant>,
    frames: u64,
    gaps: Vec<f64>,
    misses: u64,
    refresh_mhz: Option<u32>,
    error: Option<String>,
}

impl App {
    fn present(&mut self) -> Result<(), String> {
        let gpu = self.gpu.as_mut().ok_or("no device to present with")?;
        let texture = match gpu.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => texture,
            // A skipped image is a gap the compositor reported, not a frame:
            // count it as a missed deadline and try the next one.
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                self.misses += 1;
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                let size = gpu.window.inner_size();
                gpu.config.width = size.width.max(1);
                gpu.config.height = size.height.max(1);
                gpu.surface.configure(&gpu.device, &gpu.config);
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                return Err("the surface was lost (window closed or display reset)".to_string())
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("surface acquisition raised a validation error".to_string())
            }
        };
        let view = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            // A present loop's work is a clear: the point is the cadence, not
            // the pixels, and a clear is the least work a present can carry.
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("avm-gpu present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.05,
                            g: 0.07,
                            b: 0.12,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                ..Default::default()
            });
        }
        gpu.queue.submit([encoder.finish()]);
        texture.present();
        if self.refresh_mhz.is_none() {
            // A window only knows its monitor once the compositor has placed
            // it, which is later than `resumed`.
            self.refresh_mhz = gpu
                .window
                .current_monitor()
                .and_then(|m| m.refresh_rate_millihertz());
        }
        let now = Instant::now();
        if let Some(last) = self.last_present {
            let gap_ms = now.duration_since(last).as_secs_f64() * 1000.0;
            self.frames += 1;
            if self.frames > WARMUP_FRAMES {
                if let Some(nominal) = self.nominal_ms() {
                    if gap_ms > nominal * 1.5 {
                        self.misses += 1;
                    }
                }
                self.gaps.push(gap_ms);
            }
        } else {
            self.started = Some(now);
        }
        self.last_present = Some(now);
        Ok(())
    }

    fn nominal_ms(&self) -> Option<f64> {
        self.refresh_mhz
            .filter(|mhz| *mhz > 0)
            .map(|mhz| 1000.0 / (mhz as f64 / 1000.0))
    }

    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<Gpu, String> {
        let attributes = WindowAttributes::default()
            .with_title("avm-gpu present loop")
            .with_inner_size(winit::dpi::LogicalSize::new(320.0, 240.0))
            .with_visible(true);
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|e| format!("the compositor refused a window: {e}"))?,
        );

        // The display handle is the event loop's own connection, which is what
        // wgpu 29 asks for when it will present on Wayland through GLES.
        let mut desc = wgpu::InstanceDescriptor::new_with_display_handle(Box::new(
            event_loop.owned_display_handle(),
        ));
        // GLES over EGL, deliberately. The Vulkan WSI path on this host
        // (Mesa's Wayland swapchain against labwc) never returns from the
        // first `get_current_texture`: the surface is configured, the buffer
        // is attached and committed with a frame callback, and the callback
        // never arrives. The compute side is unaffected — the worker still
        // dispatches on Vulkan — and a present loop only needs the cadence.
        desc.backends = wgpu::Backends::GL;
        let instance = wgpu::Instance::new(desc);
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| format!("the window has no surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::None,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
        }))
        .map_err(|e| format!("no adapter can present to this surface: {e}"))?;
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("avm-gpu present"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| format!("request-device failed for the present loop: {e}"))?;
        let size = window.inner_size();
        let (width, height) = (size.width.max(1), size.height.max(1));
        let mut config = surface
            .get_default_config(&adapter, width, height)
            .ok_or("this adapter cannot present to the window")?;
        let caps = surface.get_capabilities(&adapter);
        if let Some(srgb) = caps.formats.iter().copied().find(|f| f.is_srgb()) {
            config.format = srgb;
        }
        config.present_mode = wgpu::PresentMode::Fifo;
        surface.configure(&device, &config);
        Ok(Gpu {
            window,
            surface,
            device,
            queue,
            config,
            adapter: info.name,
            backend: format!("{:?}", info.backend),
        })
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_some() {
            return;
        }
        match self.open(event_loop) {
            Ok(gpu) => self.gpu = Some(gpu),
            Err(message) => {
                self.error = Some(message);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.config.width = size.width.max(1);
                    gpu.config.height = size.height.max(1);
                    gpu.surface.configure(&gpu.device, &gpu.config);
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(message) = self.present() {
                    self.error = Some(message);
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.error.is_some()
            || self.stop.load(Ordering::Relaxed)
            || self.frames >= self.max_frames
        {
            event_loop.exit();
            return;
        }
        if let Some(gpu) = self.gpu.as_ref() {
            gpu.window.request_redraw();
        }
    }
}

/// Present until `stop` is set or `max_frames` frames have been presented.
///
/// `max_frames` bounds a caller that never sets `stop`: a hung replay must end
/// the loop, not leave a window presenting for the rest of the session.
pub fn run(stop: Arc<AtomicBool>, max_frames: u64) -> Result<PresentReport, String> {
    let event_loop = EventLoop::new().map_err(|e| format!("no event loop: {e}"))?;
    let mut app = App {
        stop,
        max_frames,
        gpu: None,
        started: None,
        last_present: None,
        frames: 0,
        gaps: Vec::new(),
        misses: 0,
        refresh_mhz: None,
        error: None,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("the present loop ended with an error: {e}"))?;
    if let Some(message) = app.error {
        return Err(message);
    }
    let gpu = app.gpu.ok_or("the window never opened")?;
    Ok(PresentReport {
        frames: app.frames,
        gaps_ms: app.gaps,
        misses: app.misses,
        refresh_mhz: app.refresh_mhz,
        size: (gpu.config.width, gpu.config.height),
        adapter: gpu.adapter,
        backend: gpu.backend,
        present_mode: format!("{:?}", gpu.config.present_mode),
    })
}
