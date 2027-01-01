//! Receives callbacks from Servo and queues them for the browser to handle.
//!
//! Servo calls these while it is in the middle of its own work, so nothing here
//! calls back into the engine.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use servo::{
    AuthenticationRequest, CreateNewWebViewRequest, EmbedderControl, EmbedderControlId, LoadStatus,
    Notification, PermissionRequest, WebResourceLoad, WebResourceResponse, WebView, WebViewDelegate,
    WebViewId,
};
use url::Url;
use winit::window::Window;

use crate::address;

pub enum PageEvent {
    Url(WebViewId, Url),
    Title(WebViewId),
    Favicon(WebViewId),
    Load(WebViewId, LoadStatus),
    Closed(WebViewId),
    Crashed(WebViewId, String),
    Fullscreen(WebViewId, bool),
    Open(CreateNewWebViewRequest),
    Control(WebViewId, EmbedderControl),
    HideControl(EmbedderControlId),
    Permission(WebViewId, PermissionRequest),
    Auth(WebViewId, AuthenticationRequest),
}

pub struct Bridge {
    pub window: Arc<Window>,
    pub events: RefCell<Vec<PageEvent>>,
    /// The engine has a new frame that has not been painted yet.
    pub frame_ready: Cell<bool>,
    pub block_trackers: Cell<bool>,
}

impl Bridge {
    fn push(&self, event: PageEvent) {
        self.events.borrow_mut().push(event);
        self.window.request_redraw();
    }
}

impl WebViewDelegate for Bridge {
    fn notify_new_frame_ready(&self, _: WebView) {
        self.frame_ready.set(true);
        self.window.request_redraw();
    }

    fn notify_url_changed(&self, webview: WebView, url: Url) {
        self.push(PageEvent::Url(webview.id(), url));
    }

    fn notify_page_title_changed(&self, webview: WebView, _: Option<String>) {
        self.push(PageEvent::Title(webview.id()));
    }

    fn notify_status_text_changed(&self, _: WebView, _: Option<String>) {
        self.window.request_redraw();
    }

    fn notify_cursor_changed(&self, _: WebView, _: servo::Cursor) {
        self.window.request_redraw();
    }

    fn notify_history_changed(&self, _: WebView, _: Vec<Url>, _: usize) {
        self.window.request_redraw();
    }

    fn notify_favicon_changed(&self, webview: WebView) {
        self.push(PageEvent::Favicon(webview.id()));
    }

    fn notify_load_status_changed(&self, webview: WebView, status: LoadStatus) {
        self.push(PageEvent::Load(webview.id(), status));
    }

    fn notify_closed(&self, webview: WebView) {
        self.push(PageEvent::Closed(webview.id()));
    }

    fn notify_crashed(&self, webview: WebView, reason: String, _: Option<String>) {
        self.push(PageEvent::Crashed(webview.id(), reason));
    }

    fn notify_fullscreen_state_changed(&self, webview: WebView, on: bool) {
        self.push(PageEvent::Fullscreen(webview.id(), on));
    }

    fn request_create_new(&self, _: WebView, request: CreateNewWebViewRequest) {
        self.push(PageEvent::Open(request));
    }

    fn request_permission(&self, webview: WebView, request: PermissionRequest) {
        self.push(PageEvent::Permission(webview.id(), request));
    }

    fn request_authentication(&self, webview: WebView, request: AuthenticationRequest) {
        self.push(PageEvent::Auth(webview.id(), request));
    }

    fn show_embedder_control(&self, webview: WebView, control: EmbedderControl) {
        self.push(PageEvent::Control(webview.id(), control));
    }

    fn hide_embedder_control(&self, _: WebView, id: EmbedderControlId) {
        self.push(PageEvent::HideControl(id));
    }

    fn load_web_resource(&self, _: WebView, load: WebResourceLoad) {
        let request = load.request();
        if self.block_trackers.get() && !request.is_for_main_frame {
            let url = request.url.clone().into_url();
            if address::is_tracker(&url) {
                load.intercept(WebResourceResponse::new(url)).cancel();
            }
        }
    }

    fn show_notification(&self, _: WebView, notification: Notification) {
        let _ = std::process::Command::new("notify-send")
            .args(["--app-name=Ferrite", "--"])
            .args([&notification.title, &notification.body])
            .spawn();
    }
}
