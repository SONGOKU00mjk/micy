//! Minimal winit + softbuffer runner for Micy.
//!
//! egui's usual renderers go through OpenGL or wgpu. For a settings window that
//! redraws only when something changes, a CPU rasterizer is both fast enough
//! and much lighter: no GPU driver (Mesa/LLVM) is loaded at all. The finished
//! frames are handed to the compositor through `softbuffer`.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use micy_render::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, OwnedDisplayHandle};
use winit::window::{Window, WindowId};

/// Runs the window until it is closed.
pub fn run<A: App>(
    viewport: egui::ViewportBuilder,
    make_app: impl FnOnce(&egui::Context) -> A,
) -> Result<(), winit::error::EventLoopError> {
    let event_loop = EventLoop::<Repaint>::with_user_event().build()?;
    let ctx = egui::Context::default();
    let proxy = event_loop.create_proxy();
    ctx.set_request_repaint_callback(move |info| {
        // Fails only once the event loop is gone, when nothing needs drawing.
        let _ = proxy.send_event(Repaint(Instant::now() + info.delay));
    });
    let app = make_app(&ctx);
    let softbuffer = softbuffer::Context::new(event_loop.owned_display_handle())
        .expect("softbuffer supports every platform winit runs on");
    let mut runner = Runner {
        ctx,
        softbuffer,
        viewport,
        app,
        running: None,
        next_repaint: None,
        last_background_frame: None,
    };
    event_loop.run_app(&mut runner)
}

/// What Micy provides to the runner.
pub trait App {
    fn ui(&mut self, ui: &mut egui::Ui);
}

/// Asks for a redraw at the given time.
struct Repaint(Instant);

struct Runner<A> {
    ctx: egui::Context,
    softbuffer: softbuffer::Context<OwnedDisplayHandle>,
    viewport: egui::ViewportBuilder,
    app: A,
    running: Option<Running>,
    /// Earliest pending repaint request that lies in the future.
    next_repaint: Option<Instant>,
    /// When a frame last ran while the window was hidden or minimized.
    last_background_frame: Option<Instant>,
}

/// Least time between frames while the window is hidden or minimized, so the
/// background battery poll still runs without keeping the CPU busy.
const BACKGROUND_FRAME: Duration = Duration::from_millis(500);

/// The window and everything tied to it.
struct Running {
    surface: softbuffer::Surface<OwnedDisplayHandle, Arc<Window>>,
    egui_winit: egui_winit::State,
    renderer: EguiSoftwareRender,
    info: egui::ViewportInfo,
    /// Texture changes not yet handed to the renderer, kept when a frame can't
    /// be drawn so the next one still gets them.
    textures: egui::TexturesDelta,
    window: Arc<Window>,
}

impl<A: App> Runner<A> {
    fn open(&mut self, event_loop: &ActiveEventLoop) {
        let viewport = self.viewport.clone();
        let attributes = egui_winit::create_winit_window_attributes(&self.ctx, viewport.clone());
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                eprintln!("Couldn't open the window: {error}");
                event_loop.exit();
                return;
            }
        };
        egui_winit::apply_viewport_builder_to_window(&self.ctx, &window, &viewport);
        let surface = match softbuffer::Surface::new(&self.softbuffer, window.clone()) {
            Ok(surface) => surface,
            Err(error) => {
                eprintln!("Couldn't draw to the window: {error}");
                event_loop.exit();
                return;
            }
        };
        let egui_winit = egui_winit::State::new(
            self.ctx.clone(),
            egui::ViewportId::ROOT,
            window.as_ref(),
            Some(window.scale_factor() as f32),
            window.theme(),
            None,
        );
        let mut info = egui::ViewportInfo::default();
        egui_winit::update_viewport_info(&mut info, &self.ctx, &window, true);
        self.running = Some(Running {
            surface,
            egui_winit,
            renderer: EguiSoftwareRender::new(ColorFieldOrder::Bgra),
            info,
            textures: Default::default(),
            window,
        });
        self.wake();
    }

    fn schedule(&mut self, when: Instant) {
        if when <= Instant::now() {
            self.wake();
        } else if self.next_repaint.is_none_or(|next| when < next) {
            self.next_repaint = Some(when);
        }
    }

    /// Runs a frame soon. A hidden or minimized window may get no redraw
    /// events, but the app still polls the mouse in the background.
    fn wake(&mut self) {
        let Some(running) = &self.running else {
            return;
        };
        let window = &running.window;
        if window.is_visible() != Some(false) && window.is_minimized() != Some(true) {
            window.request_redraw();
            return;
        }
        let now = Instant::now();
        if let Some(next) = self.last_background_frame.map(|t| t + BACKGROUND_FRAME) {
            if next > now {
                self.schedule(next);
                return;
            }
        }
        self.last_background_frame = Some(now);
        self.redraw();
    }

    /// Runs the app for one frame and draws it. While hidden or minimized the
    /// app still runs, but nothing is drawn.
    fn redraw(&mut self) {
        let Some(running) = &mut self.running else {
            return;
        };

        egui_winit::update_viewport_info(&mut running.info, &self.ctx, &running.window, false);
        let mut input = running.egui_winit.take_egui_input(&running.window);
        input
            .viewports
            .insert(egui::ViewportId::ROOT, running.info.clone());
        let app = &mut self.app;
        let mut output = self.ctx.run_ui(input, |ui| app.ui(ui));
        running
            .egui_winit
            .handle_platform_output(&running.window, std::mem::take(&mut output.platform_output));

        let repaint_delay =
            output
                .viewport_output
                .remove(&egui::ViewportId::ROOT)
                .map(|viewport| {
                    let mut actions = Vec::new();
                    egui_winit::process_viewport_commands(
                        &self.ctx,
                        &mut running.info,
                        viewport.commands,
                        &running.window,
                        &mut actions,
                    );
                    viewport.repaint_delay
                });
        running
            .textures
            .append(std::mem::take(&mut output.textures_delta));

        let size = running.window.inner_size();
        if running.window.is_visible() != Some(false) {
            if let (Some(width), Some(height)) =
                (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
            {
                let primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);
                running.draw(width, height, &primitives, output.pixels_per_point);
            }
        }

        if let Some(delay) = repaint_delay {
            if let Some(when) = Instant::now().checked_add(delay) {
                self.schedule(when);
            }
        }
    }
}

impl Running {
    fn draw(
        &mut self,
        width: NonZeroU32,
        height: NonZeroU32,
        primitives: &[egui::ClippedPrimitive],
        pixels_per_point: f32,
    ) {
        if let Err(error) = self.surface.resize(width, height) {
            eprintln!("Couldn't resize the window buffer: {error}");
            return;
        }
        let mut buffer = match self.surface.buffer_mut() {
            Ok(buffer) => buffer,
            Err(error) => {
                eprintln!("Couldn't get the window buffer: {error}");
                return;
            }
        };
        self.renderer.render(
            &mut BufferMutRef::new(
                bytemuck::cast_slice_mut(&mut buffer),
                width.get() as usize,
                height.get() as usize,
            ),
            primitives,
            &self.textures,
            pixels_per_point,
        );
        self.textures.clear();
        if let Err(error) = buffer.present() {
            eprintln!("Couldn't show the frame: {error}");
        }
    }
}

impl<A: App> ApplicationHandler<Repaint> for Runner<A> {
    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: StartCause) {
        if let StartCause::ResumeTimeReached { .. } = cause {
            self.next_repaint = None;
            self.wake();
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.running.is_none() {
            self.open(event_loop);
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, Repaint(when): Repaint) {
        self.schedule(when);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(running) = &mut self.running else {
            return;
        };
        match event {
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::CloseRequested => event_loop.exit(),
            event => {
                if running
                    .egui_winit
                    .on_window_event(&running.window, &event)
                    .repaint
                {
                    running.window.request_redraw();
                }
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(match self.next_repaint {
            Some(when) => ControlFlow::WaitUntil(when),
            None => ControlFlow::Wait,
        });
    }
}
