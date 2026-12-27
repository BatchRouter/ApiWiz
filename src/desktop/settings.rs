use std::time::Duration;

use crate::ClientOptions;
use eframe::egui::{self, Ui};
use wiz_ui::Dropdown;
use wiz_ui::settings::{SettingsPage, SettingsWindow, settings_card, settings_view};

use super::App;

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
        let close = SettingsWindow::new().show(context, |ui| {
            settings_view(ui, &mut navigation, &PAGES, |ui, page| match page {
                "requests" => self.request_settings(ui),
                "response" => self.response_settings(ui),
                _ => {}
            });
        });
        if !close {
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
                    ui.label("Timeout");
                    let choices = [5, 15, 30, 60, 120].map(|s| (s, format!("{s} seconds")));
                    let choices = choices.each_ref().map(|(s, words)| (*s, words.as_str()));
                    let now = &mut self.settings.timeout_seconds;
                    ui.add(Dropdown::new("Timeout", now, &choices).width(128.0));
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
                    ui.label("Maximum body");
                    let choices = [256, 1024, 4096, 8192].map(|kib| (kib, size_label(kib)));
                    let choices = choices
                        .each_ref()
                        .map(|(kib, words)| (*kib, words.as_str()));
                    let now = &mut self.settings.max_body_kib;
                    ui.add(Dropdown::new("Maximum body", now, &choices).width(112.0));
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
