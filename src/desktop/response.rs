use apiwiz::Response;
use eframe::egui::{self, Frame, Margin, RichText, ScrollArea, TextEdit, Ui};
use wiz_ui::{Button, Icon, Role};

use super::{AMBER, App, ERROR_TONE, OK_TONE, section_title};

const PREVIEW_BYTES: usize = 160 * 1024;
const MAX_FORMATTED_INPUT: usize = 64 * 1024;
const MAX_FORMATTED_OUTPUT: usize = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ResponseTab {
    Body,
    Headers,
}

pub(super) struct Capture {
    response: Response,
    raw: String,
    pretty: Option<String>,
}

impl Capture {
    pub(super) fn new(response: Response) -> Self {
        let raw = response.body_text().into_owned();
        let pretty = (!response.truncated && raw.len() <= MAX_FORMATTED_INPUT)
            .then(|| super::request::format_json(&raw).ok())
            .flatten()
            .filter(|json| json.len() <= MAX_FORMATTED_OUTPUT);
        Self {
            response,
            raw,
            pretty,
        }
    }

    fn body(&self, pretty: bool) -> &str {
        if pretty && let Some(pretty) = &self.pretty {
            pretty
        } else {
            &self.raw
        }
    }
}

impl App {
    pub(super) fn response_ui(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            section_title(ui, "Response");
            if let Some(Ok(capture)) = &self.latest {
                ui.add_space(4.0);
                status_badge(ui, capture.response.status);
                ui.label(RichText::new(format!("{} ms", capture.response.elapsed_ms)).monospace());
                ui.label(RichText::new(size_label(capture.response.body.len())).monospace())
                    .on_hover_text(format!("{} captured bytes", capture.response.body.len()));
                if capture.response.truncated {
                    ui.colored_label(AMBER, "Capture limit reached");
                }
            }
        });
        ui.add_space(4.0);

        if let Some(pending) = &self.pending {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(format!(
                    "Waiting for response · {:.1}s",
                    pending.started.elapsed().as_secs_f32()
                ));
            });
            return;
        }
        let Some(latest) = &self.latest else {
            empty_panel(ui, "Send a request to see the response here.");
            return;
        };
        let capture = match latest {
            Ok(capture) => capture,
            Err(error) => {
                ui.colored_label(ERROR_TONE, RichText::new("Request failed").strong());
                ui.label(error);
                return;
            }
        };
        if capture.response.url != self.draft.url.trim() {
            ui.weak("This response is from the previous request.");
        }
        ui.horizontal_wrapped(|ui| {
            for (tab, label) in [
                (ResponseTab::Body, "Body"),
                (ResponseTab::Headers, "Headers"),
            ] {
                if ui
                    .add(Button::new(
                        Role::Tab {
                            selected: self.response_tab == tab,
                        },
                        None,
                        label,
                    ))
                    .clicked()
                {
                    self.response_tab = tab;
                }
            }
            ui.add_space(7.0);
            if self.response_tab == ResponseTab::Body {
                if capture.pretty.is_some() {
                    if ui
                        .selectable_label(self.response_pretty, "Pretty JSON")
                        .clicked()
                    {
                        self.response_pretty = true;
                    }
                    if ui.selectable_label(!self.response_pretty, "Raw").clicked() {
                        self.response_pretty = false;
                    }
                }
                if ui
                    .add_enabled(
                        !capture.raw.is_empty(),
                        Button::quiet(Icon::Copy, "Copy body"),
                    )
                    .clicked()
                {
                    ui.ctx()
                        .copy_text(capture.body(self.response_pretty).to_owned());
                }
            } else if ui
                .add_enabled(
                    !capture.response.headers.is_empty(),
                    Button::quiet(Icon::Copy, "Copy headers"),
                )
                .clicked()
            {
                let headers = capture
                    .response
                    .headers
                    .iter()
                    .map(|header| format!("{}: {}", header.name, header.value))
                    .collect::<Vec<_>>()
                    .join("\n");
                ui.ctx().copy_text(headers);
            }
        });
        ui.separator();
        match self.response_tab {
            ResponseTab::Body if capture.raw.is_empty() => {
                empty_panel(ui, "The response body is empty.")
            }
            ResponseTab::Body => show_body(ui, capture.body(self.response_pretty)),
            ResponseTab::Headers if capture.response.headers.is_empty() => {
                empty_panel(ui, "The response did not include headers.");
            }
            ResponseTab::Headers => show_headers(ui, &capture.response.headers),
        }
    }
}

fn status_badge(ui: &mut Ui, status: u16) {
    let palette = wiz_ui::palette(ui.ctx());
    let tone = status_tone(status);
    Frame::new()
        .fill(wiz_ui::palette::blend(palette.panel, tone, 0.16))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.label(
                RichText::new(format!("HTTP {status}"))
                    .strong()
                    .monospace()
                    .color(tone),
            );
        });
}

fn status_tone(status: u16) -> egui::Color32 {
    match status {
        200..=299 => OK_TONE,
        300..=399 => AMBER,
        400..=599 => ERROR_TONE,
        _ => egui::Color32::from_rgb(157, 202, 255),
    }
}

fn size_label(bytes: usize) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{:.1} KiB", bytes as f32 / 1024.0),
        _ => format!("{:.1} MiB", bytes as f32 / 1_048_576.0),
    }
}

fn empty_panel(ui: &mut Ui, label: &str) {
    let palette = wiz_ui::palette(ui.ctx());
    Frame::new()
        .fill(palette.panel)
        .stroke(egui::Stroke::new(1.0_f32, palette.line))
        .corner_radius(8)
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (_, icon_rect) = ui.allocate_space(egui::Vec2::splat(18.0));
                wiz_ui::icons::paint(
                    ui.painter(),
                    icon_rect,
                    Icon::Code,
                    palette.muted,
                    palette.accent,
                );
                ui.weak(label);
            });
        });
}

fn show_body(ui: &mut Ui, body: &str) {
    let end = body.floor_char_boundary(body.len().min(PREVIEW_BYTES));
    if end < body.len() {
        ui.weak("Preview limited to 160 KiB. Copy body includes the captured text.");
    }
    let mut preview = &body[..end];
    ScrollArea::both()
        .id_salt("response_body_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let edit = ui.add(
                TextEdit::multiline(&mut preview)
                    .id(egui::Id::new("response_body_preview"))
                    .code_editor()
                    .desired_width(ui.available_width())
                    .desired_rows(7),
            );
            edit.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "Response body")
            });
        });
}

fn show_headers(ui: &mut Ui, headers: &[apiwiz::Header]) {
    ScrollArea::vertical()
        .id_salt("response_headers_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new("response_headers")
                .striped(true)
                .num_columns(2)
                .spacing([16.0, 7.0])
                .show(ui, |ui| {
                    ui.strong("Name");
                    ui.strong("Value");
                    ui.end_row();
                    let name_width = (ui.available_width() * 0.30).clamp(125.0, 250.0);
                    for header in headers {
                        ui.add_sized(
                            [name_width, 18.0],
                            egui::Label::new(RichText::new(&header.name).monospace()).truncate(),
                        )
                        .on_hover_text(&header.name);
                        ui.add(egui::Label::new(RichText::new(&header.value).monospace()).wrap());
                        ui.end_row();
                    }
                });
        });
}
