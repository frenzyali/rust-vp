//! The program's window on Windows, without a graphics driver.
//!
//! eframe draws its window with OpenGL. On Windows that loads the graphics card's whole OpenGL
//! driver into the program, which alone took some 30 MB of memory for a few buttons and a text or
//! two. libmpv draws the video by itself (Direct3D, in a child window), so OpenGL was only there
//! for those buttons. This module does eframe's job instead: it makes the window, passes on what
//! the user does, and draws egui's triangles with the processor (`raster.rs`).
//!
//! It follows eframe (0.38) step by step, so that the app cannot tell the difference. Other systems
//! still use eframe, because there the video itself is drawn with OpenGL.

mod native;
mod raster;

use std::time::{Duration, Instant};

use egui::{Color32, IconData, RawInput, ViewportBuilder, ViewportCommand, ViewportEvent, ViewportId, ViewportInfo};
use egui_winit::ActionRequested;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use crate::ui::App;
use raster::{Area, Damage, Scene, Textures};

/// Makes the app once the window is there.
type Start = Box<dyn FnOnce(&egui::Context, &Window) -> App>;

pub type Error = Box<dyn std::error::Error>;

/// How often a hidden or minimised window may run the app.
const HIDDEN_INTERVAL: Duration = Duration::from_millis(100);
/// Used when Windows does not say how often the monitor shows a new picture.
const USUAL_REFRESH_RATE: f32 = 60.0;
/// The most pixels that are kept in memory at once while painting (8 MB): enough for a full HD window.
const PIXELS_AT_ONCE: usize = 2 * 1024 * 1024;
/// What shows where egui draws nothing: the same colour as eframe's.
const BACKGROUND: Color32 = Color32::from_rgb(8, 8, 8);

/// egui wants to be run again at some moment.
#[derive(Debug)]
struct Repaint {
    when: Instant,
    /// Where egui was when it asked; an old wish has been fulfilled already.
    pass: u64,
}

/// Opens the window and runs the app until the window is closed.
pub fn run(viewport: ViewportBuilder, icon: IconData, start: Start) -> Result<(), Error> {
    let event_loop = EventLoop::<Repaint>::with_user_event().build()?;
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    if let Some(two) = std::num::NonZeroUsize::new(2) {
        ctx.options_mut(|options| options.max_passes = two);
    }
    let proxy = event_loop.create_proxy();
    ctx.set_request_repaint_callback(move |wish| {
        if let Some(when) = Instant::now().checked_add(wish.delay) {
            // It only fails when the program is ending.
            let _ = proxy.send_event(Repaint { when, pass: wish.current_cumulative_pass_nr });
        }
    });
    let mut shell = Shell {
        ctx,
        waiting: Some((viewport, icon, start)),
        running: None,
        beginning: Instant::now(),
        repaint_at: None,
        failure: None,
    };
    event_loop.run_app(&mut shell)?;
    shell.failure.map_or(Ok(()), Err)
}

struct Shell {
    ctx: egui::Context,
    /// What is needed to open the window; gone once that has happened.
    waiting: Option<(ViewportBuilder, IconData, Start)>,
    running: Option<Running>,
    beginning: Instant,
    /// When the window wants to be painted next.
    repaint_at: Option<Instant>,
    failure: Option<Error>,
}

/// The open window with everything that belongs to it. The order matters: the app has to go before
/// its window does.
struct Running {
    app: App,
    input: egui_winit::State,
    painter: Painter,
    info: ViewportInfo,
    /// Input that came while the window was hidden: nothing has looked at it yet.
    unseen: RawInput,
    /// What egui wants from the clipboard.
    actions: Vec<ActionRequested>,
    last_painted: Option<Instant>,
    window: Window,
}

/// Whether to go on.
#[derive(PartialEq, Eq)]
enum After {
    Continue,
    Close,
}

fn is_hidden(window: &Window) -> bool {
    window.is_visible() == Some(false) || window.is_minimized() == Some(true)
}

/// The largest monitor in points; a window larger than that would not show at all.
fn largest_monitor(event_loop: &ActiveEventLoop, zoom: f32) -> Option<egui::Vec2> {
    event_loop
        .available_monitors()
        .map(|monitor| {
            let size = monitor.size().to_logical::<f32>(f64::from(zoom) * monitor.scale_factor());
            egui::vec2(size.width, size.height)
        })
        .reduce(egui::Vec2::max)
        .filter(|size| size.x > 0.0 && size.y > 0.0)
}

impl Running {
    fn open(
        ctx: &egui::Context,
        event_loop: &ActiveEventLoop,
        mut viewport: ViewportBuilder,
        icon: &IconData,
        start: Start,
    ) -> Result<Self, Error> {
        if let (Some(size), Some(most)) = (viewport.inner_size, largest_monitor(event_loop, ctx.zoom_factor())) {
            viewport = viewport.with_inner_size(size.min(most));
        }
        // It shows when the first picture is ready, see `Painter::paint`.
        let window = egui_winit::create_window(ctx, event_loop, &viewport.with_visible(false))?;
        native::set_icon(&window, icon);

        // The app may ask about its window from the start.
        let mut info = ViewportInfo::default();
        egui_winit::update_viewport_info(&mut info, ctx, &window, true);
        let scale = egui_winit::pixels_per_point(ctx, &window);
        ctx.input_mut(|input| {
            input.raw.viewports.insert(ViewportId::ROOT, info.clone());
            input.pixels_per_point = scale;
        });
        // No size for the largest texture: egui then keeps its letters in a small one.
        let input = egui_winit::State::new(
            ctx.clone(),
            ViewportId::ROOT,
            event_loop,
            Some(window.scale_factor() as f32),
            event_loop.system_theme(),
            None,
        );
        let app = start(ctx, &window);
        Ok(Self {
            app,
            input,
            painter: Painter::default(),
            info,
            unseen: RawInput::default(),
            actions: Vec::new(),
            last_painted: None,
            window,
        })
    }

    /// The shortest time between two pictures: the monitor cannot show more.
    fn frame_time(&self) -> Duration {
        let rate = self.info.monitor_refresh_rate.filter(|rate| *rate >= 1.0).unwrap_or(USUAL_REFRESH_RATE);
        Duration::from_secs_f32(1.0 / rate)
    }

    /// Runs the app once and paints what it wants to show.
    fn frame(&mut self, ctx: &egui::Context, event_loop: &ActiveEventLoop, time: f64) -> After {
        egui_winit::update_viewport_info(&mut self.info, ctx, &self.window, false);
        let mut raw = std::mem::take(&mut self.unseen);
        raw.append(self.input.take_egui_input(&self.window));
        raw.time = Some(time);
        raw.viewports = std::iter::once((ViewportId::ROOT, self.info.clone())).collect();
        let close = self.info.close_requested();

        let commands = if self.info.visible().unwrap_or(true) {
            let app = &mut self.app;
            let output = ctx.run_ui(raw, |ui| {
                app.logic(ui.ctx());
                app.ui(ui);
            });
            self.input.handle_platform_output_with_event_loop(&self.window, event_loop, output.platform_output);
            let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
            self.painter.paint(&self.window, &primitives, output.pixels_per_point, output.textures_delta);
            self.clipboard();
            output.viewport_output.into_iter().find(|(id, _)| *id == ViewportId::ROOT).map(|(_, output)| output.commands)
        } else {
            // Nothing can be seen, so nothing is drawn; but the sleep timer, the media keys and the
            // next file in the playlist must carry on.
            let app = &mut self.app;
            let mut output = ctx.run_logic(&raw, |ctx| app.logic(ctx));
            self.unseen = raw;
            self.input.handle_platform_output_with_event_loop(&self.window, event_loop, output.platform_output);
            output.viewport_commands.remove(&ViewportId::ROOT)
        };
        self.info.events.clear();

        let commands = commands.unwrap_or_default();
        let stay = commands.contains(&ViewportCommand::CancelClose);
        egui_winit::process_viewport_commands(ctx, &mut self.info, commands, &self.window, &mut self.actions);
        if is_hidden(&self.window) {
            // Windows does not slow a hidden window down.
            std::thread::sleep(Duration::from_millis(10));
        }
        if close && !stay { After::Close } else { After::Continue }
    }

    /// Does what the menus' "Copy" and "Paste" ask for.
    fn clipboard(&mut self) {
        for action in std::mem::take(&mut self.actions) {
            let event = match action {
                ActionRequested::Cut => Some(egui::Event::Cut),
                ActionRequested::Copy => Some(egui::Event::Copy),
                ActionRequested::Paste => match self.input.clipboard_text() {
                    Some(text) => Some(text.replace("\r\n", "\n")).filter(|text| !text.is_empty()).map(egui::Event::Paste),
                    None => self.input.clipboard_image().map(|image| egui::Event::PasteImage(image.into())),
                },
                // The app does not use the others.
                _ => None,
            };
            self.input.egui_input_mut().events.extend(event);
        }
    }
}

impl Shell {
    /// Runs the app and paints now.
    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let Some(running) = &mut self.running else { return };
        let now = Instant::now();
        self.repaint_at = self.repaint_at.filter(|at| *at > now);
        running.last_painted = Some(now);
        if running.frame(&self.ctx, event_loop, self.beginning.elapsed().as_secs_f64()) == After::Close {
            self.close(event_loop);
        }
    }

    /// Lets the app put its things in order, and ends the program.
    fn close(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(mut running) = self.running.take() {
            self.ctx.on_exit();
            running.app.on_exit();
        }
        event_loop.exit();
    }

    fn repaint_by(&mut self, when: Instant) {
        self.repaint_at = Some(self.repaint_at.map_or(when, |at| at.min(when)));
    }

    /// Starts painting if it is time, and says when to wake up otherwise.
    fn check_repaint(&mut self, event_loop: &ActiveEventLoop) {
        let mut due = None;
        if let (Some(running), Some(wanted)) = (&self.running, self.repaint_at) {
            let hidden = is_hidden(&running.window);
            let interval = if hidden { HIDDEN_INTERVAL } else { running.frame_time() };
            let at = running.last_painted.map_or(wanted, |last| wanted.max(last + interval));
            if Instant::now() < at {
                due = Some(at);
            } else {
                self.repaint_at = None;
                if hidden {
                    // Windows never asks a hidden window to paint itself.
                    self.frame(event_loop);
                    return self.check_repaint(event_loop);
                }
                // The answer is `RedrawRequested`, after everything else that is waiting.
                running.window.request_redraw();
            }
        }
        event_loop.set_control_flow(due.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

impl ApplicationHandler<Repaint> for Shell {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some((viewport, icon, start)) = self.waiting.take() else { return };
        match Running::open(&self.ctx, event_loop, viewport, &icon, start) {
            Ok(running) => {
                self.running = Some(running);
                self.frame(event_loop);
                self.check_repaint(event_loop);
            }
            Err(error) => {
                self.failure = Some(error);
                event_loop.exit();
            }
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, _cause: StartCause) {
        self.check_repaint(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, wish: Repaint) {
        let pass = self.ctx.cumulative_pass_nr_for(ViewportId::ROOT);
        if pass == wish.pass || pass == wish.pass + 1 {
            self.repaint_by(wish.when);
        }
        self.check_repaint(event_loop);
    }

    fn device_event(&mut self, event_loop: &ActiveEventLoop, _device: DeviceId, event: DeviceEvent) {
        if let (DeviceEvent::MouseMotion { delta }, Some(running)) = (event, &mut self.running)
            && running.input.on_mouse_motion(delta)
        {
            self.repaint_by(Instant::now());
            self.check_repaint(event_loop);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _window: WindowId, event: WindowEvent) {
        let Some(running) = &mut self.running else { return };
        let mut at_once = false;
        match &event {
            WindowEvent::RedrawRequested => {
                native::run_due_timers();
                self.frame(event_loop);
                return self.check_repaint(event_loop);
            }
            // While the user drags the window's edge, only painting right here keeps up with it.
            // (A minimised window has no size.)
            WindowEvent::Resized(_) => {
                let size = running.window.inner_size();
                at_once = size.width > 0 && size.height > 0;
            }
            WindowEvent::Occluded(occluded) => running.info.occluded = Some(*occluded),
            // The app hears about it in the next frame and may say no.
            WindowEvent::CloseRequested => {
                running.info.events.push(ViewportEvent::Close);
                self.ctx.request_repaint_of(ViewportId::ROOT);
            }
            _ => {}
        }
        if running.input.on_window_event(&running.window, &event).repaint {
            self.repaint_by(Instant::now());
            if at_once {
                self.frame(event_loop);
                if let Some(running) = &self.running {
                    native::all_drawn(&running.window);
                }
            }
        }
        self.check_repaint(event_loop);
    }

    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        self.close(event_loop);
    }
}

/// Puts what egui wants to show onto the window.
#[derive(Default)]
struct Painter {
    textures: Textures,
    damage: Damage,
    shown: bool,
}

impl Painter {
    fn paint(
        &mut self,
        window: &Window,
        primitives: &[egui::ClippedPrimitive],
        scale: f32,
        mut changes: egui::TexturesDelta,
    ) {
        for (id, deltas) in changes.set.drain() {
            for delta in &deltas {
                self.textures.set(id, delta);
            }
        }
        let size = window.inner_size();
        let (width, height) = (size.width.min(1 << 15) as i32, size.height.min(1 << 15) as i32);
        let scene = Scene { primitives, textures: &self.textures, scale };
        let areas = self.damage.update(&scene, width, height, native::lost_area(window));
        // Whole batches are drawn before anything is shown, so that no half-finished picture is seen.
        let mut batch: Vec<Area> = Vec::new();
        for area in areas.iter().flat_map(bands) {
            if batch.iter().map(Area::pixels).sum::<usize>() + area.pixels() > PIXELS_AT_ONCE {
                draw(window, &scene, &batch, &mut self.shown);
                batch.clear();
            }
            batch.push(area);
        }
        draw(window, &scene, &batch, &mut self.shown);
        for id in changes.free.drain() {
            self.textures.free(id);
        }
    }
}

/// Cuts an area that is too large to be painted at once into strips.
fn bands(area: &Area) -> impl Iterator<Item = Area> + use<> {
    let area = *area;
    let height = (PIXELS_AT_ONCE / area.width().max(1)).max(1) as i32;
    (area.top..area.bottom)
        .step_by(height as usize)
        .map(move |top| Area { top, bottom: area.bottom.min(top.saturating_add(height)), ..area })
}

/// Paints the areas and shows them. The memory for the pixels is given back right away.
fn draw(window: &Window, scene: &Scene<'_>, areas: &[Area], shown: &mut bool) {
    let mut pixels = vec![0; areas.iter().map(Area::pixels).sum()];
    let mut rest = pixels.as_mut_slice();
    let mut pieces: Vec<(Area, &[u32])> = Vec::with_capacity(areas.len());
    for area in areas {
        let (piece, after) = rest.split_at_mut(area.pixels());
        scene.draw(*area, BACKGROUND, piece);
        pieces.push((*area, piece));
        rest = after;
    }
    if !*shown {
        // Now that there is something to see. (A hidden window does not keep what is put onto it.)
        window.set_visible(true);
        *shown = true;
    }
    native::show(window, &pieces);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_window_is_painted_in_strips_that_fit_together() {
        let area = Area { left: 0, top: 3, right: 3840, bottom: 2160 };
        let strips: Vec<Area> = bands(&area).collect();
        assert!(strips.len() > 1);
        assert!(strips.iter().all(|strip| strip.pixels() <= PIXELS_AT_ONCE && !strip.is_empty()));
        assert_eq!((strips[0].top, strips[strips.len() - 1].bottom), (3, 2160));
        assert!(strips.windows(2).all(|pair| pair[0].bottom == pair[1].top));

        let small = Area { left: 5, top: 6, right: 7, bottom: 8 };
        assert_eq!(bands(&small).collect::<Vec<_>>(), [small]);
    }
}