//! Tabs, toolbar and everything else drawn around the page.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, mpsc};

use egui::{
    Align, Align2, Area, Button, CentralPanel, Color32, Context, CursorIcon, FontId, Frame, Id, Key,
    Layout, Margin, Order, PaintCallback, Panel, Pos2, Rect, Response, RichText, ScrollArea, Sense,
    TextEdit, TextureHandle, Ui, Vec2,
};
use euclid::{Point2D, Scale, Size2D};
use servo::{
    EmbedderControl, JSValue, LoadStatus, OffscreenRenderingContext, PixelFormat, RenderingContext,
    Servo, UserContentManager, UserScript, WebView, WebViewBuilder, WebViewId,
};
use url::Url;
use winit::dpi::PhysicalSize;
use winit::event_loop::EventLoopProxy;
use winit::window::{Fullscreen, Window};

use crate::UserEvent;
use crate::address;
use crate::bridge::{Bridge, PageEvent};
use crate::prompts::{Kind, Prompt};
use crate::store::{Bookmark, Session, Store};

const TAB_BAR: Color32 = Color32::from_rgb(28, 27, 34);
const TOOLBAR: Color32 = Color32::from_rgb(43, 42, 51);
const FIELD: Color32 = Color32::from_rgb(28, 27, 34);
const ACCENT: Color32 = Color32::from_rgb(255, 122, 69);
const TEXT: Color32 = Color32::from_rgb(251, 251, 254);
const DIM: Color32 = Color32::from_rgb(160, 160, 172);

pub struct Tab {
    /// Created on first view, so restored tabs cost nothing until they are opened.
    pub webview: Option<WebView>,
    url: String,
    title: String,
    icon: Option<TextureHandle>,
    crashed: Option<String>,
}

impl Tab {
    fn blank() -> Self {
        Self {
            webview: None,
            url: String::new(),
            title: "New Tab".into(),
            icon: None,
            crashed: None,
        }
    }

    fn loading(&self) -> bool {
        self.webview.as_ref().is_some_and(|w| {
            !matches!(w.load_status(), LoadStatus::Complete | LoadStatus::Stopped)
        })
    }
}

/// Something the user asked for, by keyboard or by mouse.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    NewTab,
    OpenTab { url: String, background: bool },
    CloseTab(usize),
    CloseCurrent,
    ReopenTab,
    SelectTab(usize),
    CycleTab(isize),
    MoveTab(usize, usize),
    Go(String),
    Back,
    Forward,
    Reload,
    Home,
    FocusAddress,
    ToggleBookmark,
    ToggleHistory,
    PlayInMpv,
    Find,
    Zoom(f32),
    ResetZoom,
    Fullscreen,
    ClearHistory,
    ClearCookies,
    Quit,
}

#[derive(Default)]
struct Find {
    text: String,
    result: Rc<RefCell<String>>,
    focus: bool,
}

pub struct Browser {
    // Web views must be dropped before the engine.
    pub tabs: Vec<Tab>,
    prompts: Vec<Prompt>,
    /// Fixes injected into every page.
    page_scripts: Rc<UserContentManager>,
    pub servo: Servo,
    pub bridge: Rc<Bridge>,
    pub page_context: Rc<OffscreenRenderingContext>,
    pub window: Arc<Window>,
    pub store: Store,
    pub active: usize,
    closed: Vec<Bookmark>,
    saved_session: Session,
    pub page_rect: Rect,
    pub needs_paint: bool,
    pub quit: bool,
    pub page_wants_ime: bool,
    /// The last click in a page asked for a background tab (middle or Ctrl click).
    pub background_click: bool,
    fullscreen: bool,
    page_fullscreen: bool,
    window_title: String,
    address: String,
    address_focused: bool,
    focus_address: bool,
    select_address: bool,
    suggestion: Option<usize>,
    suggestions_hovered: bool,
    find: Option<Find>,
    show_history: bool,
    history_filter: String,
    files: Vec<(mpsc::Receiver<Option<Vec<std::path::PathBuf>>>, servo::FilePicker)>,
    proxy: EventLoopProxy<UserEvent>,
}

impl Browser {
    pub fn new(
        servo: Servo,
        bridge: Rc<Bridge>,
        page_context: Rc<OffscreenRenderingContext>,
        store: Store,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Self {
        bridge.block_trackers.set(store.settings.block_trackers);
        let page_scripts = Rc::new(UserContentManager::new(&servo));
        page_scripts.add_script(Rc::new(UserScript::new(include_str!("page.js").into(), None)));
        Self {
            page_scripts,
            tabs: vec![],
            prompts: vec![],
            servo,
            window: bridge.window.clone(),
            bridge,
            page_context,
            store,
            active: 0,
            closed: vec![],
            saved_session: Session::default(),
            page_rect: Rect::ZERO,
            needs_paint: false,
            quit: false,
            page_wants_ime: false,
            background_click: false,
            fullscreen: false,
            page_fullscreen: false,
            window_title: String::new(),
            address: String::new(),
            address_focused: false,
            focus_address: false,
            select_address: false,
            suggestion: None,
            suggestions_hovered: false,
            find: None,
            show_history: false,
            history_filter: String::new(),
            files: vec![],
            proxy,
        }
    }

    /// Open the given pages, or the previous session if there are none.
    pub fn start(&mut self, urls: Vec<String>) {
        if self.store.settings.restore_session {
            let session = self.store.load_session();
            for page in session.tabs {
                self.tabs.push(Tab { url: page.url, title: page.title, ..Tab::blank() });
            }
            self.active = session.active.min(self.tabs.len().saturating_sub(1));
        }
        for url in urls {
            self.apply(Action::OpenTab { url, background: false });
        }
        if self.tabs.is_empty() {
            self.apply(Action::NewTab);
        } else {
            self.select(self.active);
        }
    }

    pub fn page(&self) -> Option<&WebView> {
        self.tabs.get(self.active)?.webview.as_ref()
    }

    /// True while a dialog or menu belonging to the visible page is open.
    pub fn has_prompt(&self) -> bool {
        self.page().is_some_and(|w| self.prompts.iter().any(|p| p.webview == w.id()))
    }

    fn create_webview(&self, url: Url) -> WebView {
        WebViewBuilder::new(&self.servo, self.page_context.clone())
            .delegate(self.bridge.clone())
            .user_content_manager(self.page_scripts.clone())
            .hidpi_scale_factor(Scale::new(self.window.scale_factor() as f32))
            .url(url)
            .build()
    }

    fn select(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.active = index;
        if self.tabs[index].webview.is_none()
            && let Ok(url) = Url::parse(&self.tabs[index].url)
        {
            self.tabs[index].webview = Some(self.create_webview(url));
        }
        for (i, tab) in self.tabs.iter().enumerate() {
            if let Some(webview) = &tab.webview {
                if i == index {
                    webview.show();
                    webview.set_focused(true);
                } else {
                    webview.hide();
                    webview.set_focused(false);
                }
            }
        }
        self.find = None;
        self.page_wants_ime = false;
        self.address_focused = false;
        self.focus_address = self.tabs[index].webview.is_none();
        self.needs_paint = true;
        self.window.request_redraw();
    }

    fn close(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(index);
        if !tab.url.is_empty() {
            self.closed.push(Bookmark { title: tab.title, url: tab.url });
        }
        if let Some(webview) = &tab.webview {
            self.prompts.retain(|p| p.webview != webview.id());
        }
        if self.tabs.is_empty() {
            self.quit = true;
            return;
        }
        let was_active = index == self.active;
        if index < self.active || self.active == self.tabs.len() {
            self.active -= 1;
        }
        if was_active {
            self.select(self.active);
        }
    }

    fn insert_tab(&mut self, tab: Tab, background: bool) {
        let at = if self.tabs.is_empty() { 0 } else { self.active + 1 };
        self.tabs.insert(at, tab);
        // Selecting also hides a page that was created in the background.
        self.select(if background { self.active } else { at });
    }

    pub fn apply(&mut self, action: Action) {
        self.window.request_redraw();
        match action {
            Action::NewTab => {
                self.tabs.push(Tab::blank());
                self.select(self.tabs.len() - 1);
            },
            Action::OpenTab { url, background } => {
                if let Some(url) = address::resolve(&url, &self.store.settings.search_url) {
                    let webview = self.create_webview(url.clone());
                    let tab = Tab {
                        webview: Some(webview),
                        title: url.to_string(),
                        url: url.into(),
                        ..Tab::blank()
                    };
                    self.insert_tab(tab, background);
                }
            },
            Action::CloseTab(index) => self.close(index),
            Action::CloseCurrent => self.close(self.active),
            Action::ReopenTab => {
                if let Some(page) = self.closed.pop() {
                    self.apply(Action::OpenTab { url: page.url, background: false });
                }
            },
            Action::SelectTab(index) => self.select(index),
            Action::CycleTab(step) => {
                let count = self.tabs.len() as isize;
                self.select((self.active as isize + step).rem_euclid(count) as usize);
            },
            Action::MoveTab(from, to) => {
                if from < self.tabs.len() && to < self.tabs.len() {
                    self.tabs.swap(from, to);
                    if self.active == from {
                        self.active = to;
                    } else if self.active == to {
                        self.active = from;
                    }
                }
            },
            Action::Go(text) => {
                let Some(url) = address::resolve(&text, &self.store.settings.search_url) else {
                    return;
                };
                match self.page() {
                    Some(webview) => {
                        webview.load(url);
                        webview.set_focused(true);
                    },
                    None => {
                        let webview = self.create_webview(url.clone());
                        let tab = &mut self.tabs[self.active];
                        tab.title = url.to_string();
                        tab.url = url.into();
                        tab.webview = Some(webview);
                        self.select(self.active);
                    },
                }
                self.tabs[self.active].crashed = None;
            },
            Action::Back => {
                if let Some(webview) = self.page().filter(|w| w.can_go_back()) {
                    webview.go_back(1);
                }
            },
            Action::Forward => {
                if let Some(webview) = self.page().filter(|w| w.can_go_forward()) {
                    webview.go_forward(1);
                }
            },
            Action::Reload => {
                let index = self.active;
                if self.tabs[index].crashed.take().is_some() {
                    // The old page is gone; start over with a fresh one.
                    self.tabs[index].webview = None;
                    self.select(index);
                } else if let Some(webview) = self.page() {
                    webview.reload();
                }
            },
            Action::Home => {
                self.tabs[self.active] = Tab::blank();
                self.select(self.active);
            },
            Action::FocusAddress => self.focus_address = true,
            Action::ToggleBookmark => {
                let tab = &self.tabs[self.active];
                if !tab.url.is_empty() {
                    self.store.toggle_bookmark(&tab.title, &tab.url);
                }
            },
            Action::PlayInMpv => play_in_mpv(&self.tabs[self.active].url),
            Action::ToggleHistory => self.show_history = !self.show_history,
            Action::Find => {
                if self.page().is_some() {
                    self.find.get_or_insert_default().focus = true;
                }
            },
            Action::Zoom(factor) => {
                if let Some(webview) = self.page() {
                    webview.set_page_zoom((webview.page_zoom() * factor).clamp(0.3, 5.0));
                }
            },
            Action::ResetZoom => {
                if let Some(webview) = self.page() {
                    webview.set_page_zoom(1.0);
                }
            },
            Action::Fullscreen => {
                if self.page_fullscreen {
                    if let Some(webview) = self.page() {
                        webview.exit_fullscreen();
                    }
                } else {
                    self.fullscreen = !self.fullscreen;
                    self.update_fullscreen();
                }
            },
            Action::ClearHistory => self.store.clear_history(),
            Action::ClearCookies => self.servo.site_data_manager().clear_cookies(None),
            Action::Quit => self.quit = true,
        }
    }

    fn update_fullscreen(&self) {
        let on = self.fullscreen || self.page_fullscreen;
        self.window.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
    }

    /// Let the engine work, then handle whatever it reported.
    pub fn pump(&mut self, ctx: &Context) {
        self.servo.spin_event_loop();
        for (answer, mut picker) in std::mem::take(&mut self.files) {
            match answer.try_recv() {
                Ok(Some(paths)) => {
                    picker.select(&paths);
                    picker.submit();
                },
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => picker.dismiss(),
                Err(mpsc::TryRecvError::Empty) => self.files.push((answer, picker)),
            }
        }
        let events = self.bridge.events.take();
        if events.is_empty() {
            return;
        }
        for event in events {
            self.handle(ctx, event);
        }
        self.save_session();
    }

    fn index_of(&self, id: WebViewId) -> Option<usize> {
        self.tabs.iter().position(|t| t.webview.as_ref().is_some_and(|w| w.id() == id))
    }

    fn prompt(&mut self, webview: WebViewId, kind: Kind) {
        self.prompts.push(Prompt { webview, kind, shown: false });
    }

    fn handle(&mut self, ctx: &Context, event: PageEvent) {
        match event {
            PageEvent::Url(id, url) => {
                if let Some(index) = self.index_of(id) {
                    let tab = &mut self.tabs[index];
                    if tab.url.split('#').next() != url.as_str().split('#').next() {
                        tab.icon = None;
                    }
                    tab.url = url.into();
                    // Pages that navigate by script never "load" again.
                    if !tab.loading() {
                        self.store.record_visit(&tab.title, &tab.url);
                    }
                }
            },
            PageEvent::Title(id) => {
                if let Some(index) = self.index_of(id) {
                    let tab = &mut self.tabs[index];
                    let title = tab.webview.as_ref().and_then(WebView::page_title);
                    tab.title = title.filter(|t| !t.trim().is_empty()).unwrap_or(tab.url.clone());
                }
            },
            PageEvent::Favicon(id) => {
                if let Some(index) = self.index_of(id) {
                    let tab = &mut self.tabs[index];
                    let image = tab.webview.as_ref().and_then(|w| w.favicon().map(|i| to_color_image(&i)));
                    tab.icon = image.flatten().map(|i| ctx.load_texture("favicon", i, Default::default()));
                }
            },
            PageEvent::Load(id, LoadStatus::Complete) => {
                if let Some(index) = self.index_of(id) {
                    let tab = &self.tabs[index];
                    self.store.record_visit(&tab.title, &tab.url);
                    self.store.flush();
                }
            },
            PageEvent::Load(id, LoadStatus::Started) => {
                self.prompts.retain(|p| p.webview != id);
            },
            PageEvent::Load(..) => {},
            PageEvent::Closed(id) => {
                if let Some(index) = self.index_of(id) {
                    self.close(index);
                }
            },
            PageEvent::Crashed(id, reason) => {
                if let Some(index) = self.index_of(id) {
                    self.tabs[index].crashed = Some(reason);
                }
            },
            PageEvent::Fullscreen(id, on) => {
                if self.page().is_some_and(|w| w.id() == id) {
                    self.page_fullscreen = on;
                    self.update_fullscreen();
                }
            },
            PageEvent::Open(request) => {
                let webview = request
                    .builder(self.page_context.clone())
                    .delegate(self.bridge.clone())
                    .user_content_manager(self.page_scripts.clone())
                    .hidpi_scale_factor(Scale::new(self.window.scale_factor() as f32))
                    .build();
                let tab = Tab { webview: Some(webview), ..Tab::blank() };
                let background = std::mem::take(&mut self.background_click);
                self.insert_tab(tab, background);
            },
            PageEvent::Control(id, control) => match control {
                EmbedderControl::SimpleDialog(dialog) => {
                    // The id has to be read before the dialog is taken apart.
                    let control = EmbedderControl::SimpleDialog(dialog);
                    let control_id = control.id();
                    if let EmbedderControl::SimpleDialog(dialog) = control {
                        self.prompt(id, Kind::Dialog(control_id, dialog));
                    }
                },
                EmbedderControl::SelectElement(select) => self.prompt(id, Kind::Select(select)),
                EmbedderControl::ColorPicker(picker) => {
                    let color = picker.current_color().map_or([0; 3], |c| [c.red, c.green, c.blue]);
                    self.prompt(id, Kind::Color(picker, color));
                },
                EmbedderControl::ContextMenu(menu) => self.prompt(id, Kind::Menu(menu)),
                EmbedderControl::FilePicker(picker) => self.pick_files(picker),
                EmbedderControl::InputMethod(_) => self.page_wants_ime = true,
                EmbedderControl::Tooltip(_) => {},
            },
            PageEvent::HideControl(id) => {
                let before = self.prompts.len();
                self.prompts.retain(|p| p.control_id() != Some(id));
                if self.prompts.len() == before {
                    self.page_wants_ime = false;
                }
            },
            PageEvent::Permission(id, request) => self.prompt(id, Kind::Permission(request)),
            PageEvent::Auth(id, request) => {
                self.prompt(id, Kind::Auth(request, String::new(), String::new()));
            },
        }
    }

    /// Ask for files on another thread so the browser stays responsive.
    fn pick_files(&mut self, picker: servo::FilePicker) {
        let (send, receive) = mpsc::channel();
        let many = picker.allow_select_multiple();
        let folder = picker.select_directory();
        let types: Vec<String> = picker
            .filter_patterns()
            .iter()
            .map(|p| p.0.trim_start_matches('.').to_owned())
            .filter(|p| !p.is_empty() && !p.contains(['/', '*']))
            .collect();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new();
            if !types.is_empty() && !folder {
                dialog = dialog.add_filter("Allowed files", &types).add_filter("All files", &["*"]);
            }
            let picked = match (folder, many) {
                (true, _) => dialog.pick_folder().map(|p| vec![p]),
                (false, true) => dialog.pick_files(),
                (false, false) => dialog.pick_file().map(|p| vec![p]),
            };
            let _ = send.send(picked);
            let _ = proxy.send_event(UserEvent::Wake);
        });
        self.files.push((receive, picker));
    }

    pub fn save_session(&mut self) {
        let mut session = Session::default();
        for (index, tab) in self.tabs.iter().enumerate() {
            if index == self.active {
                session.active = session.tabs.len();
            }
            if !tab.url.is_empty() {
                session.tabs.push(Bookmark { title: tab.title.clone(), url: tab.url.clone() });
            }
        }
        if session != self.saved_session {
            self.store.save_session(&session);
            self.saved_session = session;
        }
    }

    // ---- Drawing -------------------------------------------------------------

    pub fn ui(&mut self, ui: &mut Ui) -> Vec<Action> {
        let mut actions = vec![];
        let ctx = ui.ctx().clone();
        let title = &self.tabs[self.active].title;
        if self.window_title != *title {
            self.window_title.clone_from(title);
            self.window.set_title(&format!("{title} - Ferrite"));
        }
        if !self.fullscreen && !self.page_fullscreen {
            let bar = |color| Frame::new().fill(color).inner_margin(Margin::symmetric(6, 4));
            Panel::top("tabs").frame(bar(TAB_BAR)).show_separator_line(false)
                .show(ui, |ui| self.tab_strip(ui, &mut actions));
            Panel::top("toolbar").frame(bar(TOOLBAR)).show_separator_line(false)
                .show(ui, |ui| self.toolbar(ui, &mut actions));
            if self.store.settings.show_bookmarks_bar && !self.store.bookmarks.is_empty() {
                Panel::top("bookmarks").frame(bar(TOOLBAR)).show_separator_line(false)
                    .show(ui, |ui| self.bookmarks_bar(ui, &mut actions));
            }
        }
        if self.find.is_some() {
            Panel::bottom("find").frame(Frame::new().fill(TOOLBAR).inner_margin(6))
                .show(ui, |ui| self.find_bar(ui));
        }
        CentralPanel::default().frame(Frame::new().fill(TAB_BAR)).show(ui, |ui| {
            self.page_rect = ui.max_rect();
            self.page_area(ui, &mut actions);
        });
        self.status(&ctx);
        if self.show_history {
            self.history_window(&ctx, &mut actions);
        }
        if let Some(id) = self.page().map(WebView::id) {
            let url = Url::parse(&self.tabs[self.active].url).ok();
            let origin = url.and_then(|u| u.host_str().map(str::to_owned)).unwrap_or("This page".into());
            let page = self.page_rect;
            // One dialog at a time; the rest wait their turn.
            if let Some(index) = self.prompts.iter().position(|p| p.webview == id) {
                let prompt = self.prompts.remove(index);
                match prompt.show(&ctx, page, &origin) {
                    Some(prompt) => self.prompts.insert(index, prompt),
                    None => ctx.request_repaint(),
                }
            }
        }
        actions
    }

    fn tab_strip(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let room = ui.available_width() - 36.0;
        let width = (room / self.tabs.len() as f32 - 4.0).clamp(70.0, 220.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ScrollArea::horizontal().max_width(room).show(ui, |ui| {
                for (index, tab) in self.tabs.iter().enumerate() {
                    let response = draw_tab(ui, tab, index == self.active, width, |close| {
                        if close {
                            actions.push(Action::CloseTab(index));
                        }
                    });
                    if response.middle_clicked() {
                        actions.push(Action::CloseTab(index));
                    } else if response.is_pointer_button_down_on()
                        && ui.input(|i| i.pointer.primary_pressed())
                        && index != self.active
                    {
                        actions.push(Action::SelectTab(index));
                    }
                    if response.dragged()
                        && let Some(pointer) = response.interact_pointer_pos()
                    {
                        if pointer.x > response.rect.right() + 8.0 && index + 1 < self.tabs.len() {
                            actions.push(Action::MoveTab(index, index + 1));
                        } else if pointer.x < response.rect.left() - 8.0 && index > 0 {
                            actions.push(Action::MoveTab(index, index - 1));
                        }
                    }
                    response.on_hover_text(&tab.title);
                }
            });
            if icon_button(ui, "➕", true).on_hover_text("New tab (Ctrl+T)").clicked() {
                actions.push(Action::NewTab);
            }
        });
    }

    fn toolbar(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let back = self.page().is_some_and(WebView::can_go_back);
        let forward = self.page().is_some_and(WebView::can_go_forward);
        let has_page = self.page().is_some();
        ui.horizontal(|ui| {
            let buttons = [
                ("⬅", back, "Back (Alt+Left)", Action::Back),
                ("➡", forward, "Forward (Alt+Right)", Action::Forward),
                ("⟳", has_page, "Reload (Ctrl+R)", Action::Reload),
            ];
            for (icon, enabled, hint, action) in buttons {
                if icon_button(ui, icon, enabled).on_hover_text(hint).clicked() {
                    actions.push(action);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.menu(ui, actions);
                let marked = self.store.is_bookmarked(&self.tabs[self.active].url);
                let star = if marked { "★" } else { "☆" };
                if icon_button(ui, star, has_page).on_hover_text("Bookmark (Ctrl+D)").clicked() {
                    actions.push(Action::ToggleBookmark);
                }
                if address::is_video_site(&self.tabs[self.active].url) {
                    let play = icon_button(ui, "▶", true);
                    if play.on_hover_text("Play this video in mpv (Ctrl+M)").clicked() {
                        actions.push(Action::PlayInMpv);
                    }
                }
                self.address_bar(ui, actions);
            });
        });
    }

    fn address_bar(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let id = Id::unique("address");
        let url = &self.tabs[self.active].url;
        if !self.address_focused {
            self.address.clone_from(url);
        }
        // Arrow keys belong to the suggestion list while it is open.
        let mut typed_choice = None;
        if self.address_focused {
            let (up, down) = ui.input_mut(|i| {
                (
                    i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                    i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                )
            });
            if down {
                self.suggestion = Some(self.suggestion.map_or(0, |s| s + 1));
            } else if up {
                self.suggestion = self.suggestion.and_then(|s| s.checked_sub(1));
            }
        }
        let icon = if url.starts_with("https://") {
            RichText::new("🔒").color(DIM)
        } else if url.starts_with("http://") {
            RichText::new("Not secure").color(ACCENT)
        } else {
            RichText::new("🔍").color(DIM)
        };
        let border = if self.address_focused { ACCENT } else { Color32::TRANSPARENT };
        let response = Frame::new()
            .fill(FIELD)
            .stroke(egui::Stroke::new(1.5, border))
            .corner_radius(6)
            .inner_margin(Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.label(icon);
                    ui.add(
                        TextEdit::singleline(&mut self.address)
                            .id(id)
                            .frame(Frame::NONE)
                            .hint_text("Search or enter address")
                            .desired_width(f32::INFINITY),
                    )
                })
                .inner
            })
            .inner;
        if std::mem::take(&mut self.focus_address) {
            response.request_focus();
            self.select_address = true;
        }
        if response.gained_focus() {
            self.select_address = true;
        }
        // Wait for the mouse button to come up, or the click would undo the selection.
        if self.select_address && response.has_focus() && !ui.input(|i| i.pointer.any_down()) {
            self.select_address = false;
            if let Some(mut state) = TextEdit::load_state(ui.ctx(), id) {
                let all = egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(self.address.chars().count()),
                );
                state.cursor.set_char_range(Some(all));
                TextEdit::store_state(ui.ctx(), id, state);
                ui.ctx().request_repaint();
            }
        }
        if response.changed() {
            self.suggestion = None;
        }

        let typing = (response.has_focus() || response.lost_focus() || self.suggestions_hovered)
            && self.address != self.tabs[self.active].url;
        let suggestions = if typing { self.store.suggest(&self.address, 8) } else { vec![] };
        if !suggestions.is_empty() {
            self.suggestion = self.suggestion.map(|s| s.min(suggestions.len() - 1));
            let area = Area::new(Id::unique("suggestions"))
                .order(Order::Foreground)
                .fixed_pos(response.rect.left_bottom() + Vec2::new(-10.0, 8.0))
                .show(ui.ctx(), |ui| {
                    Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_width(response.rect.width());
                        for (index, page) in suggestions.iter().enumerate() {
                            let text = format!("{}  —  {}", shorten(&page.title, 60), shorten(&page.url, 90));
                            let row = Button::selectable(self.suggestion == Some(index), text).truncate();
                            let row = ui
                                .with_layout(Layout::top_down_justified(Align::LEFT), |ui| {
                                    ui.add(row.min_size(Vec2::new(0.0, 24.0)))
                                })
                                .inner;
                            if row.is_pointer_button_down_on() {
                                typed_choice = Some(page.url.clone());
                            }
                        }
                    });
                });
            self.suggestions_hovered = ui
                .input(|i| i.pointer.hover_pos())
                .is_some_and(|p| area.response.rect.contains(p));
        } else {
            self.suggestions_hovered = false;
        }

        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            let chosen = self.suggestion.and_then(|s| suggestions.get(s)).map(|p| p.url.clone());
            typed_choice = Some(chosen.unwrap_or_else(|| self.address.clone()));
        }
        self.address_focused = response.has_focus();
        if let Some(text) = typed_choice {
            actions.push(Action::Go(text));
            response.surrender_focus();
            self.address_focused = false;
            self.suggestions_hovered = false;
            self.suggestion = None;
        }
    }

    fn menu(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.menu_button(RichText::new("☰").size(16.0), |ui| {
            ui.set_min_width(220.0);
            let mut item = |ui: &mut Ui, text: &str, keys: &str, action: Action| {
                if ui.add(Button::new(text).shortcut_text(keys)).clicked() {
                    actions.push(action);
                    ui.close();
                }
            };
            item(ui, "New tab", "Ctrl+T", Action::NewTab);
            item(ui, "Reopen closed tab", "Ctrl+Shift+T", Action::ReopenTab);
            item(ui, "History", "Ctrl+H", Action::ToggleHistory);
            item(ui, "Find in page", "Ctrl+F", Action::Find);
            item(ui, "Play video in mpv", "Ctrl+M", Action::PlayInMpv);
            ui.separator();
            item(ui, "Zoom in", "Ctrl++", Action::Zoom(1.1));
            item(ui, "Zoom out", "Ctrl+-", Action::Zoom(1.0 / 1.1));
            item(ui, "Reset zoom", "Ctrl+0", Action::ResetZoom);
            item(ui, "Full screen", "F11", Action::Fullscreen);
            ui.separator();
            let settings = &mut self.store.settings;
            let mut changed = ui.checkbox(&mut settings.block_trackers, "Block ads and trackers").changed();
            changed |= ui.checkbox(&mut settings.show_bookmarks_bar, "Show bookmarks bar").changed();
            changed |= ui.checkbox(&mut settings.restore_session, "Reopen tabs on start").changed();
            if changed {
                self.bridge.block_trackers.set(settings.block_trackers);
                self.store.save_settings();
            }
            ui.separator();
            item(ui, "Clear history", "", Action::ClearHistory);
            item(ui, "Clear cookies", "", Action::ClearCookies);
            item(ui, "Quit", "Ctrl+Q", Action::Quit);
        });
        if self.store.is_private() {
            ui.label(RichText::new("Private").color(ACCENT));
        }
    }

    fn bookmarks_bar(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let mut remove = None;
        ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal(|ui| {
                for page in &self.store.bookmarks {
                    let button = Button::new(shorten(&page.title, 24)).frame_when_inactive(false);
                    let response = ui.add(button).on_hover_text(&page.url);
                    if response.clicked() {
                        actions.push(Action::Go(page.url.clone()));
                    } else if response.middle_clicked() {
                        actions.push(Action::OpenTab { url: page.url.clone(), background: true });
                    }
                    response.context_menu(|ui| {
                        if ui.button("Remove bookmark").clicked() {
                            remove = Some(page.clone());
                            ui.close();
                        }
                    });
                }
            });
        });
        if let Some(page) = remove {
            self.store.toggle_bookmark(&page.title, &page.url);
        }
    }

    fn find_bar(&mut self, ui: &mut Ui) {
        let Some(mut find) = self.find.take() else { return };
        let (mut step, mut restart, mut close) = (0, false, false);
        ui.horizontal(|ui| {
            let edit = ui.add(TextEdit::singleline(&mut find.text).hint_text("Find in page").desired_width(260.0));
            if std::mem::take(&mut find.focus) {
                edit.request_focus();
            }
            restart = edit.changed();
            if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                step = if ui.input(|i| i.modifiers.shift) { -1 } else { 1 };
                edit.request_focus();
            }
            if icon_button(ui, "⏶", true).clicked() {
                step = -1;
            }
            if icon_button(ui, "⏷", true).clicked() {
                step = 1;
            }
            ui.label(find.result.borrow().as_str());
            close = icon_button(ui, "✖", true).clicked() || ui.input(|i| i.key_pressed(Key::Escape));
        });
        if (restart || step != 0)
            && let Some(webview) = self.page()
        {
            let needle = serde_json::to_string(&find.text).unwrap_or_default();
            let script = format!("{}({needle}, {step}, {restart})", include_str!("find.js").trim());
            let (result, window) = (find.result.clone(), self.window.clone());
            webview.evaluate_javascript(script, move |answer| {
                *result.borrow_mut() = match answer {
                    Ok(JSValue::String(text)) => text,
                    _ => "Cannot search this page".into(),
                };
                window.request_redraw();
            });
        }
        if !close {
            self.find = Some(find);
        }
    }

    fn page_area(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let rect = self.page_rect;
        if let Some(reason) = self.tabs[self.active].crashed.clone() {
            ui.vertical_centered(|ui| {
                ui.add_space(rect.height() * 0.3);
                ui.heading("This page crashed");
                ui.label(RichText::new(shorten(&reason, 200)).color(DIM));
                ui.add_space(12.0);
                if ui.button("Reload").clicked() {
                    actions.push(Action::Reload);
                }
            });
            return;
        }
        let Some(webview) = self.page() else {
            self.start_page(ui, actions);
            return;
        };
        let ppp = ui.ctx().pixels_per_point();
        let size = PhysicalSize::new(
            ((rect.width() * ppp).round() as u32).max(1),
            ((rect.height() * ppp).round() as u32).max(1),
        );
        if self.page_context.size() != size {
            webview.resize(size);
        }
        // Show the page's hand, text cursor and so on while the mouse is over it.
        let pointer = ui.input(|i| i.pointer.hover_pos());
        if pointer.is_some_and(|p| rect.contains(p) && !over_popup(ui.ctx(), p)) {
            ui.ctx().set_cursor_icon(crate::input::cursor(webview.cursor()));
        }
        if let Some(draw) = self.page_context.render_to_parent_callback() {
            let callback = egui_glow::CallbackFn::new(move |info, painter| {
                let view = info.viewport_in_pixels();
                let target = euclid::default::Rect::new(
                    Point2D::new(view.left_px, view.from_bottom_px),
                    Size2D::new(view.width_px, view.height_px),
                );
                draw(painter.gl(), target);
            });
            ui.painter().add(PaintCallback { rect, callback: Arc::new(callback) });
        }
    }

    fn start_page(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.vertical_centered(|ui| {
            ui.add_space(self.page_rect.height() * 0.2);
            ui.label(RichText::new("Ferrite").size(44.0).strong().color(ACCENT));
            ui.add_space(28.0);
            let sites = self.store.top_sites(8);
            if sites.is_empty() {
                ui.label(RichText::new("Type an address or a search above.").color(DIM));
            }
            for row in sites.chunks(4) {
                ui.horizontal(|ui| {
                    let width = row.len() as f32 * 178.0 - 8.0;
                    ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
                    for site in row {
                        let tile = Button::new(shorten(&site.title, 40)).truncate().corner_radius(8);
                        let tile = ui.add_sized([170.0, 56.0], tile).on_hover_text(&site.url);
                        if tile.clicked() {
                            actions.push(Action::Go(site.url.clone()));
                        }
                    }
                });
                ui.add_space(8.0);
            }
        });
    }

    /// The link under the mouse, bottom left.
    fn status(&self, ctx: &Context) {
        let Some(text) = self.page().and_then(WebView::status_text).filter(|t| !t.is_empty()) else {
            return;
        };
        let painter = ctx.layer_painter(egui::LayerId::new(Order::Middle, Id::unique("status")));
        let galley = painter.layout_no_wrap(shorten(&text, 110), FontId::proportional(12.0), TEXT);
        let rect = Align2::LEFT_BOTTOM
            .anchor_rect(Rect::from_min_size(self.page_rect.left_bottom(), galley.size() + Vec2::new(14.0, 8.0)));
        painter.rect_filled(rect, 4.0, TOOLBAR);
        painter.galley(rect.min + Vec2::new(7.0, 4.0), galley, TEXT);
    }

    fn history_window(&mut self, ctx: &Context, actions: &mut Vec<Action>) {
        let mut open = true;
        egui::Window::new("History").open(&mut open).default_size([560.0, 420.0])
            .default_pos(self.page_rect.min + Vec2::splat(12.0)).show(ctx, |ui| {
            ui.add(TextEdit::singleline(&mut self.history_filter).hint_text("Filter").desired_width(f32::INFINITY));
            let filter = self.history_filter.to_lowercase();
            let visits: Vec<_> = self
                .store
                .history
                .iter()
                .rev()
                .filter(|v| v.title.to_lowercase().contains(&filter) || v.url.to_lowercase().contains(&filter))
                .collect();
            ScrollArea::vertical().auto_shrink(false).show_rows(ui, 22.0, visits.len(), |ui, rows| {
                for visit in &visits[rows] {
                    let text = format!("{}  —  {}", shorten(&visit.title, 60), visit.url);
                    let row = ui.add(Button::selectable(false, text).truncate());
                    if row.clicked() {
                        actions.push(Action::Go(visit.url.clone()));
                    } else if row.middle_clicked() {
                        actions.push(Action::OpenTab { url: visit.url.clone(), background: true });
                    }
                }
            });
        });
        self.show_history = open;
    }
}

/// Hand the page to mpv, which finds the video with yt-dlp.
fn play_in_mpv(url: &str) {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return;
    }
    match std::process::Command::new("mpv").args(["--force-window=immediate", "--", url]).spawn() {
        // Wait for it on a thread so it does not linger as a zombie process.
        Ok(mut player) => drop(std::thread::spawn(move || player.wait())),
        Err(error) => {
            eprintln!("ferrite: could not start mpv: {error}");
            let _ = std::process::Command::new("notify-send")
                .args(["--app-name=Ferrite", "Could not start mpv", "Install mpv and yt-dlp."])
                .spawn();
        },
    }
}

/// True if a menu, window or dialog covers this point.
pub fn over_popup(ctx: &Context, at: Pos2) -> bool {
    ctx.layer_id_at(at).is_some_and(|layer| layer.order != Order::Background)
}

fn icon_button(ui: &mut Ui, icon: &str, enabled: bool) -> Response {
    let button = Button::new(RichText::new(icon).size(15.0)).frame_when_inactive(false);
    ui.add_enabled(enabled, button.min_size(Vec2::splat(28.0)))
}

fn draw_tab(ui: &mut Ui, tab: &Tab, active: bool, width: f32, mut close: impl FnMut(bool)) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 30.0), Sense::click_and_drag());
    let fill = match (active, response.hovered()) {
        (true, _) => TOOLBAR.gamma_multiply(1.4),
        (false, true) => TOOLBAR,
        (false, false) => TAB_BAR,
    };
    ui.painter().rect_filled(rect, 6.0, fill);
    let icon = Rect::from_center_size(Pos2::new(rect.left() + 17.0, rect.center().y), Vec2::splat(16.0));
    if tab.loading() {
        egui::Spinner::new().color(ACCENT).paint_at(ui, icon);
    } else if let Some(texture) = &tab.icon {
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        ui.painter().image(texture.id(), icon, uv, Color32::WHITE);
    } else {
        ui.painter().circle_filled(icon.center(), 4.0, DIM);
    }
    let close_rect = Rect::from_center_size(Pos2::new(rect.right() - 15.0, rect.center().y), Vec2::splat(20.0));
    let button = ui.interact(close_rect, response.id.with("close"), Sense::click());
    if button.hovered() {
        ui.painter().rect_filled(close_rect, 4.0, Color32::from_white_alpha(30));
        ui.ctx().set_cursor_icon(CursorIcon::Default);
    }
    ui.painter().text(close_rect.center(), Align2::CENTER_CENTER, "✖", FontId::proportional(11.0), DIM);
    close(button.clicked());

    let color = if active { TEXT } else { DIM };
    let title = tab.title.replace('\n', " ");
    let mut job = egui::text::LayoutJob::simple_singleline(title, FontId::proportional(13.0), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(close_rect.left() - icon.right() - 10.0);
    let galley = ui.painter().layout_job(job);
    let at = Pos2::new(icon.right() + 6.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, color);
    response
}

fn shorten(text: &str, max: usize) -> String {
    let text = text.replace('\n', " ");
    if text.chars().count() <= max {
        return text;
    }
    text.chars().take(max - 1).chain(['…']).collect()
}

fn to_color_image(image: &servo::Image) -> Option<egui::ColorImage> {
    let size = [image.width as usize, image.height as usize];
    let data = image.data();
    let pixels = size[0].checked_mul(size[1]).filter(|n| *n > 0)?;
    let bytes = match image.format {
        PixelFormat::K8 => 1,
        PixelFormat::KA8 => 2,
        PixelFormat::RGB8 => 3,
        PixelFormat::RGBA8 | PixelFormat::BGRA8 => 4,
    };
    let rgba: Vec<u8> = data
        .get(..pixels * bytes)?
        .chunks_exact(bytes)
        .flat_map(|p| match image.format {
            PixelFormat::K8 => [p[0], p[0], p[0], 255],
            PixelFormat::KA8 => [p[0], p[0], p[0], p[1]],
            PixelFormat::RGB8 => [p[0], p[1], p[2], 255],
            PixelFormat::RGBA8 => [p[0], p[1], p[2], p[3]],
            PixelFormat::BGRA8 => [p[2], p[1], p[0], p[3]],
        })
        .collect();
    Some(egui::ColorImage::from_rgba_unmultiplied(size, &rgba))
}
