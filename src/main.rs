//! Ferrite: a small desktop browser built on the Servo engine.

mod address;
mod bridge;
mod browser;
mod input;
mod prompts;
mod store;

use std::cell::{Cell, RefCell};
use std::error::Error;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use browser::{Action, Browser};
use egui_glow::EguiGlow;
use euclid::Scale;
use servo::{
    ClipboardAction, CompositionEvent, CompositionState, DevicePoint, EventLoopWaker, ImeEvent,
    InputEvent, LoadStatus, MouseButtonAction, MouseButtonEvent, MouseLeftViewportEvent,
    MouseMoveEvent, Opts, Preferences, RenderingContext, ServoBuilder, WheelDelta, WheelEvent,
    WheelMode, WindowRenderingContext,
};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{Window, WindowId};

#[derive(Debug)]
pub enum UserEvent {
    /// The engine or a helper thread has news.
    Wake,
    /// The toolbar wants to be redrawn at this time.
    Repaint(Instant),
    /// Another `ferrite URL` was started; an empty string means "open a tab".
    Open(String),
    /// A system font for scripts the built-in one lacks.
    Font(Vec<u8>, u32),
}

#[derive(Clone)]
struct Waker(EventLoopProxy<UserEvent>);

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        let _ = self.0.send_event(UserEvent::Wake);
    }
}

const HELP: &str = "\
Usage: ferrite [OPTIONS] [URL or search]...

  --private            Keep no history, cookies or cache
  --screenshot FILE    Save the window as a PNG once the page has loaded, then quit
  --help               Show this help
  --version            Show the version";

#[derive(Default)]
struct Args {
    urls: Vec<String>,
    private: bool,
    screenshot: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args::default();
    let mut raw = std::env::args().skip(1);
    while let Some(arg) = raw.next() {
        match arg.as_str() {
            "--private" => args.private = true,
            "--screenshot" => {
                args.screenshot = Some(raw.next().ok_or("--screenshot needs a file name")?.into());
            },
            "--help" | "-h" => {
                println!("{HELP}");
                std::process::exit(0);
            },
            "--version" => {
                println!("ferrite {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            },
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other => args.urls.push(other.into()),
        }
    }
    Ok(args)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = match parse_args() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("ferrite: {error}\n\n{HELP}");
            std::process::exit(2);
        },
    };
    let profile = if args.private {
        None
    } else {
        let dir = dirs::data_dir().ok_or("no home directory")?.join("ferrite");
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        Some(dir)
    };

    let socket = profile.as_ref().map(|dir| dir.join("socket"));
    if let Some(socket) = &socket
        && hand_over(socket, &args.urls)
    {
        return Ok(());
    }

    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| "could not set up TLS")?;
    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    if let Some(socket) = socket {
        listen(&socket, proxy.clone())?;
    }
    let mut app = App { args, profile, proxy, running: None };
    event_loop.run_app(&mut app)?;
    Ok(())
}

/// If Ferrite is already running with this profile, give it the URLs.
fn hand_over(socket: &Path, urls: &[String]) -> bool {
    let Ok(mut stream) = UnixStream::connect(socket) else {
        return false;
    };
    let lines: Vec<String> = urls.iter().map(|u| u.replace('\n', " ")).collect();
    writeln!(stream, "{}", lines.join("\n")).is_ok()
}

fn listen(socket: &Path, proxy: EventLoopProxy<UserEvent>) -> std::io::Result<()> {
    // Nobody answered, so a leftover socket file is stale.
    let _ = std::fs::remove_file(socket);
    let listener = UnixListener::bind(socket)?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                let _ = proxy.send_event(UserEvent::Open(line));
            }
        }
    });
    Ok(())
}

/// Servo ships many finished-enough features switched off. Real sites need them.
fn preferences(profile: Option<&Path>) -> Preferences {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut prefs = Preferences {
        dom_adoptedstylesheet_enabled: true,
        dom_async_clipboard_enabled: true,
        dom_composition_event_enabled: true,
        dom_cookiestore_enabled: true,
        dom_exec_command_enabled: true,
        dom_fontface_enabled: true,
        dom_indexeddb_enabled: true,
        dom_intersection_observer_enabled: true,
        dom_media_source_extensions_enabled: true,
        dom_notification_enabled: true,
        dom_offscreen_canvas_enabled: true,
        dom_permissions_enabled: true,
        dom_sanitizer_enabled: true,
        dom_storage_manager_api_enabled: true,
        dom_visual_viewport_enabled: true,
        dom_web_animations_enabled: true,
        dom_webgl2_enabled: true,
        layout_css_aspect_ratio_enabled: true,
        layout_css_backdrop_filter_enabled: true,
        layout_css_columns_enabled: true,
        layout_css_container_queries_enabled: true,
        layout_css_font_variations_enabled: true,
        layout_css_webkit_text_fill_color_enabled: true,
        layout_css_writing_mode_enabled: true,
        layout_threads: (cores as u64 / 2).clamp(2, 8),
        js_mem_gc_incremental_enabled: true,
        ..Preferences::default()
    };
    if let Some(dir) = profile {
        prefs.network_http_disk_cache = dir.join("cache").to_string_lossy().into_owned();
    }
    prefs
}

struct App {
    args: Args,
    profile: Option<PathBuf>,
    proxy: EventLoopProxy<UserEvent>,
    running: Option<Running>,
}

struct Running {
    browser: Browser,
    egui: EguiGlow,
    window_context: Rc<WindowRenderingContext>,
    window: Arc<Window>,
    modifiers: ModifiersState,
    cursor: PhysicalPosition<f64>,
    /// The mouse was over the page at the last move.
    in_page: bool,
    /// Buttons pressed inside the page, whose release belongs to it too.
    page_buttons: Vec<MouseButton>,
    repaint_at: Option<Instant>,
    screenshot: Option<PathBuf>,
    loaded_at: Option<Instant>,
}

impl App {
    fn launch(&mut self, event_loop: &ActiveEventLoop) -> Result<Running, Box<dyn Error>> {
        let attributes = {
            use winit::platform::wayland::WindowAttributesExtWayland;
            Window::default_attributes()
                .with_title("Ferrite")
                .with_inner_size(LogicalSize::new(1280.0, 800.0))
                .with_name("ferrite", "ferrite")
        };
        let window = Arc::new(event_loop.create_window(attributes)?);
        let size = at_least_one(window.inner_size());
        let window_context = Rc::new(
            WindowRenderingContext::new(event_loop.display_handle()?, window.window_handle()?, size)
                .map_err(|e| format!("could not start OpenGL: {e:?}"))?,
        );
        window_context.make_current().map_err(|e| format!("OpenGL context: {e:?}"))?;
        let page_context = Rc::new(window_context.offscreen_context(size));

        let egui = EguiGlow::new(event_loop, window_context.glow_gl_api(), None, None, false);
        style(&egui.egui_ctx);
        let proxy = self.proxy.clone();
        egui.egui_ctx.set_request_repaint_callback(move |info| {
            if let Some(at) = Instant::now().checked_add(info.delay.min(Duration::from_secs(3600))) {
                let _ = proxy.send_event(UserEvent::Repaint(at));
            }
        });
        load_fallback_font(self.proxy.clone());

        let servo = ServoBuilder::default()
            .opts(Opts {
                config_dir: self.profile.clone(),
                temporary_storage: self.profile.is_none(),
                ..Opts::default()
            })
            .preferences(preferences(self.profile.as_deref()))
            .event_loop_waker(Box::new(Waker(self.proxy.clone())))
            .build();
        let bridge = Rc::new(bridge::Bridge {
            window: window.clone(),
            events: RefCell::default(),
            frame_ready: Cell::new(false),
            block_trackers: Cell::new(true),
        });
        let store = store::Store::open(self.profile.clone());
        let mut browser = Browser::new(servo, bridge, page_context, store, self.proxy.clone());
        browser.start(std::mem::take(&mut self.args.urls));
        window.request_redraw();
        Ok(Running {
            browser,
            egui,
            window_context,
            window,
            modifiers: ModifiersState::empty(),
            cursor: PhysicalPosition::default(),
            in_page: false,
            page_buttons: vec![],
            repaint_at: None,
            screenshot: self.args.screenshot.take(),
            loaded_at: None,
        })
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.running.is_none() {
            match self.launch(event_loop) {
                Ok(running) => self.running = Some(running),
                Err(error) => {
                    eprintln!("ferrite: {error}");
                    event_loop.exit();
                },
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        let Some(running) = &mut self.running else { return };
        match event {
            UserEvent::Wake => running.browser.pump(&running.egui.egui_ctx),
            UserEvent::Repaint(at) => {
                running.repaint_at = Some(running.repaint_at.map_or(at, |old| old.min(at)));
            },
            UserEvent::Open(url) => {
                running.browser.apply(if url.is_empty() {
                    Action::NewTab
                } else {
                    Action::OpenTab { url, background: false }
                });
                running.window.focus_window();
            },
            UserEvent::Font(bytes, index) => {
                let mut data = egui::FontData::from_owned(bytes);
                data.index = index;
                running.egui.egui_ctx.add_font(egui::epaint::text::FontInsert::new(
                    "system-fallback",
                    data,
                    vec![egui::epaint::text::InsertFontFamily {
                        family: egui::FontFamily::Proportional,
                        priority: egui::epaint::text::FontPriority::Lowest,
                    }],
                ));
                running.window.request_redraw();
            },
        }
        self.finish(event_loop);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(running) = &mut self.running else { return };
        running.window_event(event);
        running.browser.pump(&running.egui.egui_ctx);
        self.finish(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(running) = &mut self.running else { return };
        running.take_screenshot();
        let now = Instant::now();
        if running.repaint_at.is_some_and(|at| at <= now) {
            running.repaint_at = None;
            running.window.request_redraw();
        }
        let mut next = running.repaint_at;
        if running.screenshot.is_some() {
            let poll = now + Duration::from_millis(100);
            next = Some(next.map_or(poll, |at| at.min(poll)));
        }
        event_loop.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
        self.finish(event_loop);
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(mut running) = self.running.take() {
            running.browser.save_session();
            running.browser.store.flush();
            running.egui.destroy();
        }
        if let Some(dir) = &self.profile {
            let _ = std::fs::remove_file(dir.join("socket"));
        }
    }
}

impl App {
    fn finish(&self, event_loop: &ActiveEventLoop) {
        if self.running.as_ref().is_some_and(|r| r.browser.quit) {
            event_loop.exit();
        }
    }
}

impl Running {
    fn window_event(&mut self, event: WindowEvent) {
        match &event {
            WindowEvent::CloseRequested => self.browser.quit = true,
            WindowEvent::RedrawRequested => return self.redraw(),
            WindowEvent::Resized(size) => {
                self.window_context.resize(at_least_one(*size));
                self.window.request_redraw();
            },
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                for webview in self.browser.tabs.iter().filter_map(|t| t.webview.as_ref()) {
                    webview.set_hidpi_scale_factor(Scale::new(*scale_factor as f32));
                }
            },
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::Focused(focused) => {
                if let Some(webview) = self.browser.page() {
                    webview.set_focused(*focused);
                }
            },
            _ => {},
        }
        let to_toolbar = match &event {
            WindowEvent::KeyboardInput { event, .. } => self.key(event),
            WindowEvent::Ime(ime) => self.ime(ime),
            WindowEvent::CursorMoved { position, .. } => self.mouse_moved(*position),
            WindowEvent::CursorLeft { .. } => {
                self.leave_page();
                true
            },
            WindowEvent::MouseInput { state, button, .. } => self.mouse_button(*state, *button),
            WindowEvent::MouseWheel { delta, .. } => self.wheel(*delta),
            _ => true,
        };
        if to_toolbar && self.egui.on_window_event(&self.window, &event).repaint {
            self.window.request_redraw();
        }
    }

    fn redraw(&mut self) {
        let _ = self.window_context.make_current();
        let fresh = self.browser.bridge.frame_ready.take() | std::mem::take(&mut self.browser.needs_paint);
        if fresh && let Some(webview) = self.browser.page() {
            webview.paint();
        }
        self.window_context.prepare_for_rendering();
        let mut actions = vec![];
        let browser = &mut self.browser;
        self.egui.run(&self.window, |ui| actions.extend(browser.ui(ui)));
        self.egui.paint(&self.window);
        self.window.pre_present_notify();
        self.window_context.present();
        for action in actions {
            if self.browser.quit {
                break;
            }
            self.browser.apply(action);
        }
        // The toolbar turns text input off whenever its own fields lose focus.
        if self.browser.page_wants_ime && !self.egui.egui_ctx.egui_wants_keyboard_input()
            && !self.egui.egui_winit.allow_ime()
        {
            self.window.set_ime_allowed(true);
            self.egui.egui_winit.set_allow_ime(true);
        }
    }

    /// Mouse position relative to the page, in physical pixels.
    fn page_point(&self) -> DevicePoint {
        let origin = self.browser.page_rect.min * self.egui.egui_ctx.pixels_per_point();
        DevicePoint::new(self.cursor.x as f32 - origin.x, self.cursor.y as f32 - origin.y)
    }

    /// Should the page, rather than the toolbar, get mouse events here?
    fn over_page(&self) -> bool {
        let ctx = &self.egui.egui_ctx;
        let ppp = ctx.pixels_per_point();
        let at = egui::pos2(self.cursor.x as f32 / ppp, self.cursor.y as f32 / ppp);
        self.browser.page().is_some()
            && self.browser.page_rect.contains(at)
            && !self.browser.has_prompt()
            && !ctx.any_popup_open()
            && !browser::over_popup(ctx, at)
    }

    fn send(&self, event: InputEvent) {
        if let Some(webview) = self.browser.page() {
            webview.notify_input_event(event);
        }
    }

    fn leave_page(&mut self) {
        if std::mem::take(&mut self.in_page) {
            self.send(InputEvent::MouseLeftViewport(MouseLeftViewportEvent::default()));
        }
    }

    // The handlers below return true if the toolbar should see the event as well.

    fn mouse_moved(&mut self, position: PhysicalPosition<f64>) -> bool {
        self.cursor = position;
        let dragging = !self.page_buttons.is_empty();
        if !dragging && !self.over_page() {
            self.leave_page();
            return true;
        }
        let entered = !std::mem::replace(&mut self.in_page, true);
        self.send(InputEvent::MouseMove(MouseMoveEvent::new(self.page_point().into())));
        // Redrawing the toolbar for every move inside the page would be wasted work.
        entered
    }

    fn mouse_button(&mut self, state: ElementState, button: MouseButton) -> bool {
        let action = match (state, button) {
            (ElementState::Pressed, MouseButton::Back) => Some(Action::Back),
            (ElementState::Pressed, MouseButton::Forward) => Some(Action::Forward),
            _ => None,
        };
        if let Some(action) = action {
            self.browser.apply(action);
            return false;
        }
        let held = self.page_buttons.iter().position(|b| *b == button);
        let for_page = match state {
            ElementState::Pressed => self.over_page(),
            ElementState::Released => held.is_some(),
        };
        if !for_page {
            return true;
        }
        let action = match state {
            ElementState::Pressed => {
                self.page_buttons.push(button);
                self.browser.background_click =
                    button == MouseButton::Middle || self.modifiers.control_key();
                // Typing should go to the page from now on.
                self.egui.egui_ctx.memory_mut(|memory| {
                    if let Some(id) = memory.focused() {
                        memory.surrender_focus(id);
                    }
                });
                if let Some(webview) = self.browser.page() {
                    webview.set_focused(true);
                }
                self.window.request_redraw();
                MouseButtonAction::Down
            },
            ElementState::Released => {
                held.map(|index| self.page_buttons.remove(index));
                MouseButtonAction::Up
            },
        };
        self.send(InputEvent::MouseButton(MouseButtonEvent::new(
            action,
            input::mouse_button(button),
            self.page_point().into(),
        )));
        false
    }

    fn wheel(&mut self, delta: MouseScrollDelta) -> bool {
        if !self.over_page() {
            return true;
        }
        let (x, y, mode) = match delta {
            MouseScrollDelta::LineDelta(x, y) => (x as f64 * 76.0, y as f64 * 76.0, WheelMode::DeltaLine),
            MouseScrollDelta::PixelDelta(p) => (p.x, p.y, WheelMode::DeltaPixel),
        };
        if self.modifiers.control_key() {
            if y != 0.0 {
                self.browser.apply(Action::Zoom(if y > 0.0 { 1.1 } else { 1.0 / 1.1 }));
            }
            return false;
        }
        self.send(InputEvent::Wheel(WheelEvent::new(
            WheelDelta { x, y, z: 0.0, mode },
            self.page_point().into(),
            input::modifiers(self.modifiers),
        )));
        false
    }

    /// Typing goes to the page unless a toolbar field or dialog has the focus.
    fn page_has_keyboard(&self) -> bool {
        self.browser.page().is_some()
            && !self.browser.has_prompt()
            && !self.egui.egui_ctx.egui_wants_keyboard_input()
            && !self.egui.egui_ctx.any_popup_open()
    }

    fn key(&mut self, event: &KeyEvent) -> bool {
        if event.state == ElementState::Pressed
            && let Some(action) = shortcut(event, self.modifiers)
        {
            self.browser.apply(action);
            return false;
        }
        if !self.page_has_keyboard() {
            return true;
        }
        if event.state == ElementState::Pressed
            && self.modifiers.control_key()
            && !self.modifiers.alt_key()
            && !self.modifiers.shift_key()
            && let PhysicalKey::Code(_) = event.physical_key
            && let Key::Character(text) = &event.logical_key
        {
            let edit = match text.as_str() {
                "c" => Some(ClipboardAction::Copy),
                "x" => Some(ClipboardAction::Cut),
                "v" => Some(ClipboardAction::Paste),
                _ => None,
            };
            if let Some(edit) = edit {
                self.send(InputEvent::EditingAction(edit));
                return false;
            }
        }
        self.send(InputEvent::Keyboard(input::keyboard(event, self.modifiers)));
        false
    }

    fn ime(&mut self, ime: &Ime) -> bool {
        if !self.page_has_keyboard() {
            return true;
        }
        let event = match ime {
            Ime::Preedit(text, _) if !text.is_empty() => ImeEvent::Composition(CompositionEvent {
                state: CompositionState::Update,
                data: text.clone(),
            }),
            Ime::Commit(text) => ImeEvent::Commit(text.clone()),
            Ime::Disabled => ImeEvent::Dismissed,
            _ => return false,
        };
        self.send(InputEvent::Ime(event));
        false
    }

    /// For `--screenshot`: wait for the page, give it a moment to settle, save and quit.
    fn take_screenshot(&mut self) {
        let Some(path) = &self.screenshot else { return };
        let loaded = self.browser.page().is_none_or(|w| w.load_status() == LoadStatus::Complete);
        if !loaded {
            self.loaded_at = None;
            return;
        }
        if self.loaded_at.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(2) {
            return;
        }
        let path = path.clone();
        self.screenshot = None;
        // Draw the page without presenting, so the pixels are still there to read.
        self.browser.needs_paint = true;
        let _ = self.window_context.make_current();
        if let Some(webview) = self.browser.page() {
            webview.paint();
        }
        self.window_context.prepare_for_rendering();
        let browser = &mut self.browser;
        self.egui.run(&self.window, |ui| {
            browser.ui(ui);
        });
        self.egui.paint(&self.window);
        let size = self.window_context.size();
        let [width, height] = [size.width, size.height];
        let pixels = self.egui.painter.read_screen_rgba([width, height]);
        let bytes: Vec<u8> = pixels.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b(), 255]).collect();
        match servo::RgbaImage::from_raw(width, height, bytes).map(|image| image.save(&path)) {
            Some(Ok(())) => println!("saved {}", path.display()),
            Some(Err(error)) => eprintln!("ferrite: could not save {}: {error}", path.display()),
            None => eprintln!("ferrite: could not read the window"),
        }
        self.browser.quit = true;
    }
}

fn shortcut(event: &KeyEvent, mods: ModifiersState) -> Option<Action> {
    let (ctrl, shift, alt) = (mods.control_key(), mods.shift_key(), mods.alt_key());
    if let Key::Named(named) = event.logical_key {
        return match (named, ctrl, alt) {
            (NamedKey::Tab, true, false) => Some(Action::CycleTab(if shift { -1 } else { 1 })),
            (NamedKey::PageDown, true, false) => Some(Action::CycleTab(1)),
            (NamedKey::PageUp, true, false) => Some(Action::CycleTab(-1)),
            (NamedKey::ArrowLeft, false, true) => Some(Action::Back),
            (NamedKey::ArrowRight, false, true) => Some(Action::Forward),
            (NamedKey::Home, false, true) => Some(Action::Home),
            (NamedKey::F5, _, false) => Some(Action::Reload),
            (NamedKey::F6, false, false) => Some(Action::FocusAddress),
            (NamedKey::F11, false, false) => Some(Action::Fullscreen),
            _ => None,
        };
    }
    if !ctrl || alt {
        return None;
    }
    if !shift && let PhysicalKey::Code(code) = event.physical_key {
        let digit = match code {
            KeyCode::Digit1 => Some(0),
            KeyCode::Digit2 => Some(1),
            KeyCode::Digit3 => Some(2),
            KeyCode::Digit4 => Some(3),
            KeyCode::Digit5 => Some(4),
            KeyCode::Digit6 => Some(5),
            KeyCode::Digit7 => Some(6),
            KeyCode::Digit8 => Some(7),
            _ => None,
        };
        if let Some(index) = digit {
            return Some(Action::SelectTab(index));
        }
    }
    let Key::Character(text) = &event.logical_key else { return None };
    match (text.to_lowercase().as_str(), shift) {
        ("t", false) => Some(Action::NewTab),
        ("t", true) => Some(Action::ReopenTab),
        ("w", false) => Some(Action::CloseCurrent),
        ("l" | "k", false) => Some(Action::FocusAddress),
        ("r", _) => Some(Action::Reload),
        ("d", false) => Some(Action::ToggleBookmark),
        ("h", false) => Some(Action::ToggleHistory),
        ("f", false) => Some(Action::Find),
        ("m", false) => Some(Action::PlayInMpv),
        ("q", false) => Some(Action::Quit),
        ("+" | "=", _) => Some(Action::Zoom(1.1)),
        ("-", _) => Some(Action::Zoom(1.0 / 1.1)),
        ("0", _) => Some(Action::ResetZoom),
        _ => None,
    }
}

fn at_least_one(size: PhysicalSize<u32>) -> PhysicalSize<u32> {
    PhysicalSize::new(size.width.max(1), size.height.max(1))
}

fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.global_style_mut(|style| {
        style.interaction.selectable_labels = false;
        style.visuals.selection.bg_fill = egui::Color32::from_rgb(150, 70, 40);
        style.visuals.text_cursor.blink = false;
    });
}

/// Page titles can be in any script. Load a font with wide coverage in the background.
fn load_fallback_font(proxy: EventLoopProxy<UserEvent>) {
    std::thread::spawn(move || {
        let output = std::process::Command::new("fc-match")
            .args(["--format=%{file}\n%{index}", "sans-serif:lang=ja"])
            .output()
            .ok()?;
        let text = String::from_utf8(output.stdout).ok()?;
        let (file, index) = text.split_once('\n')?;
        let bytes = std::fs::read(file).ok()?;
        proxy.send_event(UserEvent::Font(bytes, index.trim().parse().unwrap_or(0))).ok()
    });
}
