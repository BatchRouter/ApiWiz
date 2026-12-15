mod collection;
mod request;
mod response;
mod settings;
#[cfg(test)]
mod tests;

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use apiwiz::{Collection, Header as Field, Request};
use eframe::egui::{self, Frame, Key, Margin, Modifiers, Ui, Vec2, vec2};
use wiz_ui::settings::SettingsState;
use wiz_ui::{Button, Header, Icon, Product};

use request::RequestTab;
use response::{Capture, ResponseTab};
use settings::DesktopSettings;

const PRODUCT: Product = Product::ApiWiz;
const SIDEBAR_BREAKPOINT: f32 = 790.0;
const ERROR_TONE: egui::Color32 = egui::Color32::from_rgb(255, 158, 158);
const OK_TONE: egui::Color32 = egui::Color32::from_rgb(127, 229, 174);
const AMBER: egui::Color32 = egui::Color32::from_rgb(255, 202, 124);

pub fn run() -> eframe::Result<()> {
    let pixels: &[u8; 64 * 64 * 4] = include_bytes!("../assets/apiwiz.rgba");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(egui::IconData {
                rgba: pixels.to_vec(),
                width: 64,
                height: 64,
            })
            .with_inner_size([1130.0, 790.0])
            .with_min_inner_size([540.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "ApiWiz",
        options,
        Box::new(|creation| {
            wiz_ui::configure_product(&creation.egui_ctx, PRODUCT);
            let app = App::new();
            #[cfg(windows)]
            let app = App {
                window_border: wiz_ui::WindowBorder::install(creation),
                ..app
            };
            Ok(Box::new(app))
        }),
    )
}

struct App {
    #[cfg(windows)]
    window_border: Option<wiz_ui::WindowBorder>,
    draft: Request,
    request_tab: RequestTab,
    environment: Vec<Field>,
    process_import: Option<String>,
    collection: Collection,
    selected: Option<usize>,
    collection_name: Option<String>,
    collection_notice: Option<(String, bool)>,
    compact_collections: bool,
    save_name: Option<String>,
    editor_error: Option<String>,
    settings: DesktopSettings,
    settings_nav: Option<SettingsState>,
    pending: Option<Pending>,
    latest: Option<Result<Capture, String>>,
    response_tab: ResponseTab,
    response_pretty: bool,
}

struct Pending {
    finished: Receiver<Result<Capture, String>>,
    started: Instant,
}

impl App {
    fn new() -> Self {
        Self {
            #[cfg(windows)]
            window_border: None,
            draft: Request::default(),
            request_tab: RequestTab::Params,
            environment: Vec::new(),
            process_import: None,
            collection: Collection::default(),
            selected: None,
            collection_name: None,
            collection_notice: None,
            compact_collections: false,
            save_name: None,
            editor_error: None,
            settings: DesktopSettings::default(),
            settings_nav: None,
            pending: None,
            latest: None,
            response_tab: ResponseTab::Body,
            response_pretty: true,
        }
    }

    fn can_send(&self) -> bool {
        self.pending.is_none() && !self.draft.url.trim().is_empty()
    }

    fn send(&mut self, context: &egui::Context) {
        if !self.can_send() {
            return;
        }
        let draft = match request::prepare_request(&self.draft) {
            Ok(draft) => draft,
            Err(error) => {
                self.editor_error = Some(error);
                return;
            }
        };
        let environment = match request::prepare_environment(&self.environment) {
            Ok(environment) => environment,
            Err(error) => {
                self.request_tab = RequestTab::Environment;
                self.editor_error = Some(error);
                return;
            }
        };
        self.editor_error = None;
        self.latest = None;
        self.response_tab = ResponseTab::Body;
        self.response_pretty = self.settings.pretty_json;
        let options = self.settings.client_options();
        let (send, finished) = mpsc::sync_channel(1);
        let repaint = context.clone();
        let started = Instant::now();
        match thread::Builder::new()
            .name("apiwiz-request".to_owned())
            .spawn(move || {
                let result = apiwiz::execute(&draft, &environment, options)
                    .map(Capture::new)
                    .map_err(|error| format!("{error:#}"));
                let _ = send.send(result);
                repaint.request_repaint();
            }) {
            Ok(_) => self.pending = Some(Pending { finished, started }),
            Err(error) => self.latest = Some(Err(format!("Could not start the request. {error}"))),
        }
    }

    fn poll(&mut self, context: &egui::Context) {
        let Some(pending) = &self.pending else {
            return;
        };
        let result = match pending.finished.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => {
                Err("The request ended before returning a response.".into())
            }
            Err(TryRecvError::Empty) => {
                context.request_repaint_after(Duration::from_millis(100));
                return;
            }
        };
        self.pending = None;
        self.latest = Some(result);
    }

    fn shortcuts(&mut self, context: &egui::Context) {
        if self.settings_nav.is_some() || self.save_name.is_some() || self.compact_collections {
            return;
        }
        let (settings, send, save) = context.input_mut(|input| {
            (
                input.consume_key(Modifiers::COMMAND, Key::Comma),
                input.consume_key(Modifiers::COMMAND, Key::Enter),
                input.consume_key(Modifiers::COMMAND, Key::S),
            )
        });
        if settings {
            self.settings_nav = Some(SettingsState::default());
        } else if save {
            self.open_save_request();
        } else if send {
            self.send(context);
        }
    }

    fn draw(&mut self, ui: &mut Ui) {
        let context = ui.ctx().clone();
        self.poll(&context);
        let compact = ui.available_width() < SIDEBAR_BREAKPOINT;
        if !compact {
            self.compact_collections = false;
        }
        self.shortcuts(&context);

        Header::new(PRODUCT).show_inside(ui, |bar| {
            if compact {
                bar.leading(|ui| {
                    if ui.add(Button::quiet(Icon::Folder, "Collections")).clicked() {
                        self.compact_collections = true;
                    }
                });
            }
            bar.trailing(|ui| {
                if ui.add(Button::icon(Icon::Settings, "Settings")).clicked() {
                    self.settings_nav = Some(SettingsState::default());
                }
            });
        });
        let palette = wiz_ui::palette(&context);
        if !compact {
            egui::Panel::left("apiwiz_collections")
                .default_size(232.0)
                .size_range(190.0..=355.0)
                .resizable(true)
                .frame(
                    Frame::new()
                        .fill(palette.panel)
                        .inner_margin(Margin::same(14)),
                )
                .show_inside(ui, |ui| self.collections_ui(ui));
        }
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(palette.bg)
                    .inner_margin(Margin::symmetric(18, 12)),
            )
            .show_inside(ui, |ui| {
                self.request_bar(ui);
                ui.add_space(8.0);
                let available_height = ui.available_height();
                let request_height = (available_height * 0.43).clamp(125.0, 320.0);
                egui::Panel::top("apiwiz_request_editor")
                    .default_size(request_height)
                    .size_range(112.0..=(available_height - 120.0).max(112.0))
                    .resizable(true)
                    .frame(
                        Frame::new()
                            .fill(palette.panel)
                            .inner_margin(Margin::same(9)),
                    )
                    .show_inside(ui, |ui| self.request_editor(ui));
                egui::CentralPanel::default()
                    .frame(
                        Frame::new()
                            .fill(palette.bg)
                            .inner_margin(Margin::symmetric(0, 10)),
                    )
                    .show_inside(ui, |ui| self.response_ui(ui));
            });
        self.show_compact_collections(&context);
        self.show_save_request(&context);
        self.show_settings(&context);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
        #[cfg(windows)]
        if let Some(border) = &mut self.window_border {
            border.update(ui.ctx());
        }
    }
}

fn modal_size(context: &egui::Context, max: Vec2) -> Vec2 {
    (context.content_rect().size() - vec2(52.0, 50.0)).min(max)
}

fn section_title(ui: &mut Ui, label: &str) {
    ui.label(wiz_ui::fonts::heading(ui.ctx(), label).size(18.0));
}
