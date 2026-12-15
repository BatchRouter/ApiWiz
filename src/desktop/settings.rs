use std::time::Duration;

use apiwiz::ClientOptions;
use eframe::egui::{self, Frame, Margin, Ui, vec2};
use wiz_ui::settings::{SettingsPage, settings_card, settings_view};

use super::{App, modal_size};

const PAGES: [SettingsPage<'static>; 2] = [
    SettingsPage {
        id: "requests",
        title: "Requests",
        keywords: &["network", "connection", "timeout", "duration"],
    },
    SettingsPage {
        id: "response",
        title: "Response",
        keywords: &[
            "preview", "body", "limit", "maximum", "bytes", "pretty", "json", "raw",
        ],
    },
];

pub(super) struct DesktopSettings {
    timeout_seconds: u64,
    max_body_kib: usize,
    pub(super) pretty_json: bool,
}

impl Default for DesktopSettings {
    fn default() -> Self {
        let client = ClientOptions::default();
        Self {
            timeout_seconds: client.timeout.as_secs(),
            max_body_kib: client.max_body_bytes / 1024,
            pretty_json: true,
        }
    }
}

impl DesktopSettings {
    pub(super) fn client_options(&self) -> ClientOptions {
        ClientOptions {
            timeout: Duration::from_secs(self.timeout_seconds),
            max_body_bytes: self.max_body_kib * 1024,
        }
    }
}

impl App {
    pub(super) fn show_settings(&mut self, context: &egui::Context) {
        let Some(mut navigation) = self.settings_nav.take() else {
            return;
        };
        let size = modal_size(context, vec2(720.0, 480.0));
        let response = egui::Modal::new(egui::Id::new("apiwiz_settings"))
            .frame(Frame::popup(&context.global_style()).inner_margin(Margin::same(18)))
            .show(context, |ui| {
                ui.set_width(size.x);
                ui.set_height(size.y);
                let close = ui
                    .horizontal(|ui| {
                        ui.label(wiz_ui::fonts::heading(ui.ctx(), "Settings").size(22.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add(wiz_ui::Button::quiet(wiz_ui::Icon::Close, "Close"))
                                .clicked()
                        })
                        .inner
                    })
                    .inner;
                ui.add_space(7.0);
                settings_view(ui, &mut navigation, &PAGES, |ui, page| match page {
                    "requests" => self.request_settings(ui),
                    "response" => self.response_settings(ui),
                    _ => {}
                });
                close
            });
        if !response.inner && !response.should_close() {
            self.settings_nav = Some(navigation);
        }
    }

    fn request_settings(&mut self, ui: &mut Ui) {
        settings_card(
            ui,
            "Request timeout",
            Some("Stop waiting for a request after this time. Changes apply to the next request."),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    let label = ui.label("Timeout");
                    egui::ComboBox::from_id_salt("request_timeout")
                        .selected_text(format!("{} seconds", self.settings.timeout_seconds))
                        .width(112.0)
                        .show_ui(ui, |ui| {
                            for seconds in [5, 15, 30, 60, 120] {
                                ui.selectable_value(
                                    &mut self.settings.timeout_seconds,
                                    seconds,
                                    format!("{seconds} seconds"),
                                );
                            }
                        })
                        .response
                        .labelled_by(label.id);
                });
            },
        );
    }

    fn response_settings(&mut self, ui: &mut Ui) {
        settings_card(
            ui,
            "Response capture",
            Some(
                "ApiWiz retains at most this much of the response body. Changes apply to the next request.",
            ),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    let label = ui.label("Maximum body");
                    egui::ComboBox::from_id_salt("max_body")
                        .selected_text(size_label(self.settings.max_body_kib))
                        .width(94.0)
                        .show_ui(ui, |ui| {
                            for kib in [256, 1024, 4096, 8192] {
                                ui.selectable_value(
                                    &mut self.settings.max_body_kib,
                                    kib,
                                    size_label(kib),
                                );
                            }
                        })
                        .response
                        .labelled_by(label.id);
                });
            },
        );
        settings_card(ui, "Display", None, |ui| {
            wiz_ui::checkbox(ui, &mut self.settings.pretty_json, "Prefer formatted JSON");
        });
    }
}

fn size_label(kib: usize) -> String {
    if kib < 1024 {
        format!("{kib} KiB")
    } else {
        format!("{} MiB", kib / 1024)
    }
}
