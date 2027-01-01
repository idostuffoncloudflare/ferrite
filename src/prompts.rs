//! Things a page asks the user for: dialogs, dropdowns, menus, permissions, logins.

use egui::{Align2, Area, Context, Frame, Id, Key, Modal, Order, Pos2, Rect, ScrollArea, Vec2};
use servo::{
    AuthenticationRequest, ColorPicker, ContextMenu, ContextMenuItem, DeviceIntRect,
    EmbedderControlId, PermissionFeature, PermissionRequest, RgbColor, SelectElement,
    SelectElementOption, SelectElementOptionOrOptgroup, SimpleDialog, WebViewId,
};

pub enum Kind {
    Dialog(EmbedderControlId, SimpleDialog),
    Select(SelectElement),
    Color(ColorPicker, [u8; 3]),
    Menu(ContextMenu),
    Permission(PermissionRequest),
    Auth(AuthenticationRequest, String, String),
}

pub struct Prompt {
    pub webview: WebViewId,
    pub kind: Kind,
    /// False until drawn once, so the click that opened a popup cannot close it.
    pub shown: bool,
}

impl Prompt {
    pub fn control_id(&self) -> Option<EmbedderControlId> {
        match &self.kind {
            Kind::Dialog(id, _) => Some(*id),
            Kind::Select(select) => Some(select.id()),
            Kind::Color(picker, _) => Some(picker.id()),
            Kind::Menu(menu) => Some(menu.id()),
            Kind::Permission(_) | Kind::Auth(..) => None,
        }
    }

    /// Draw the prompt. Returns it again while it is still waiting for an answer.
    pub fn show(self, ctx: &Context, page: Rect, origin: &str) -> Option<Self> {
        let Self { webview, kind, shown } = self;
        let escape = ctx.input(|i| i.key_pressed(Key::Escape));
        let enter = ctx.input(|i| i.key_pressed(Key::Enter));
        let kind = match kind {
            Kind::Dialog(id, mut dialog) => {
                let (mut ok, mut cancel) = (enter, escape);
                modal(ctx, origin, |ui| {
                    ScrollArea::vertical().max_height(300.0).show(ui, |ui| ui.label(dialog.message()));
                    if let SimpleDialog::Prompt(prompt) = &mut dialog {
                        let mut text = prompt.current_value().to_owned();
                        let edit = ui.text_edit_singleline(&mut text);
                        if !shown {
                            edit.request_focus();
                        }
                        if edit.changed() {
                            prompt.set_current_value(&text);
                        }
                    }
                    ui.horizontal(|ui| {
                        ok |= ui.button("OK").clicked();
                        if !matches!(dialog, SimpleDialog::Alert(_)) {
                            cancel |= ui.button("Cancel").clicked();
                        }
                    });
                });
                if cancel {
                    dialog.dismiss();
                    return None;
                }
                if ok {
                    dialog.confirm();
                    return None;
                }
                Kind::Dialog(id, dialog)
            },
            Kind::Select(mut select) => {
                let at = to_points(ctx, select.position(), page);
                let multiple = select.allow_select_multiple();
                let mut picked = None;
                let outside = popup(ctx, "select", at.left_bottom(), |ui| {
                    ui.set_min_width(at.width().max(80.0));
                    let chosen = select.selected_options();
                    let mut row = |ui: &mut egui::Ui, option: &SelectElementOption| {
                        let label = egui::Button::selectable(chosen.contains(&option.id), &option.label);
                        if ui.add_enabled(!option.is_disabled, label).clicked() {
                            picked = Some(option.id);
                        }
                    };
                    for entry in select.options() {
                        match entry {
                            SelectElementOptionOrOptgroup::Option(option) => row(ui, option),
                            SelectElementOptionOrOptgroup::Optgroup { label, options } => {
                                ui.strong(label);
                                options.iter().for_each(|option| row(ui, option));
                            },
                        }
                    }
                });
                if let Some(id) = picked {
                    let mut chosen = select.selected_options();
                    if !multiple {
                        chosen = vec![id];
                    } else if chosen.contains(&id) {
                        chosen.retain(|c| *c != id);
                    } else {
                        chosen.push(id);
                    }
                    select.select(chosen);
                }
                if (picked.is_some() && !multiple) || escape || (outside && shown) {
                    select.submit();
                    return None;
                }
                Kind::Select(select)
            },
            Kind::Color(mut picker, mut color) => {
                let (mut ok, mut cancel) = (enter, escape);
                modal(ctx, "Choose a colour", |ui| {
                    ui.color_edit_button_srgb(&mut color);
                    ui.horizontal(|ui| {
                        ok |= ui.button("OK").clicked();
                        cancel |= ui.button("Cancel").clicked();
                    });
                });
                if ok {
                    let [red, green, blue] = color;
                    picker.select(Some(RgbColor { red, green, blue }));
                }
                if ok || cancel {
                    picker.submit();
                    return None;
                }
                Kind::Color(picker, color)
            },
            Kind::Menu(menu) => {
                let at = to_points(ctx, menu.position(), page);
                let mut picked = None;
                let outside = popup(ctx, "context-menu", at.left_top(), |ui| {
                    ui.set_min_width(180.0);
                    for item in menu.items() {
                        match item {
                            ContextMenuItem::Item { label, action, enabled } => {
                                let button = egui::Button::selectable(false, label);
                                if ui.add_enabled(*enabled, button).clicked() {
                                    picked = Some(*action);
                                }
                            },
                            ContextMenuItem::Separator => {
                                ui.separator();
                            },
                        }
                    }
                });
                if let Some(action) = picked {
                    menu.select(action);
                    return None;
                }
                if escape || (outside && shown) {
                    menu.dismiss();
                    return None;
                }
                Kind::Menu(menu)
            },
            Kind::Permission(request) => {
                let (mut allow, mut deny) = (false, escape);
                let what = match request.feature() {
                    PermissionFeature::Geolocation => "know your location".to_owned(),
                    PermissionFeature::Notifications => "show notifications".to_owned(),
                    PermissionFeature::Camera => "use your camera".to_owned(),
                    PermissionFeature::Microphone => "use your microphone".to_owned(),
                    PermissionFeature::PersistentStorage => "store data permanently".to_owned(),
                    other => format!("use: {other:?}"),
                };
                modal(ctx, origin, |ui| {
                    ui.label(format!("This site wants to {what}."));
                    ui.horizontal(|ui| {
                        allow |= ui.button("Allow").clicked();
                        deny |= ui.button("Block").clicked();
                    });
                });
                if deny {
                    request.deny();
                    return None;
                }
                if allow {
                    request.allow();
                    return None;
                }
                Kind::Permission(request)
            },
            Kind::Auth(request, mut user, mut password) => {
                let (mut ok, mut cancel) = (enter, escape);
                let host = request.url().host_str().unwrap_or_default().to_owned();
                let who = if request.for_proxy() { "The proxy" } else { "The site" };
                modal(ctx, "Sign in", |ui| {
                    ui.label(format!("{who} {host} asks for a username and password."));
                    let edit = ui.add(egui::TextEdit::singleline(&mut user).hint_text("Username"));
                    if !shown {
                        edit.request_focus();
                    }
                    ui.add(egui::TextEdit::singleline(&mut password).password(true).hint_text("Password"));
                    ui.horizontal(|ui| {
                        ok |= ui.button("Sign in").clicked();
                        cancel |= ui.button("Cancel").clicked();
                    });
                });
                if cancel {
                    return None;
                }
                if ok {
                    request.authenticate(user, password);
                    return None;
                }
                Kind::Auth(request, user, password)
            },
        };
        Some(Self { webview, kind, shown: true })
    }
}

fn modal(ctx: &Context, heading: &str, content: impl FnOnce(&mut egui::Ui)) {
    Modal::new(Id::unique("page-prompt")).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.strong(heading);
        ui.add_space(6.0);
        content(ui);
    });
}

/// A floating list. Returns true if the user pressed the mouse outside it.
fn popup(ctx: &Context, id: &str, at: Pos2, content: impl FnOnce(&mut egui::Ui)) -> bool {
    let area = Area::new(Id::unique(id))
        .order(Order::Foreground)
        .pivot(Align2::LEFT_TOP)
        .fixed_pos(at)
        .constrain(true)
        .show(ctx, |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), content);
                });
            });
        });
    ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p))
    })
}

/// Convert a rectangle in page pixels to window points.
fn to_points(ctx: &Context, rect: DeviceIntRect, page: Rect) -> Rect {
    let ppp = ctx.pixels_per_point();
    let min = page.min + Vec2::new(rect.min.x as f32, rect.min.y as f32) / ppp;
    Rect::from_min_size(min, Vec2::new(rect.width() as f32, rect.height() as f32) / ppp)
}
