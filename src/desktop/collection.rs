use std::path::Path;

use apiwiz::{Collection, NamedRequest, Request};
use eframe::egui::{self, Frame, Key, Margin, RichText, ScrollArea, Ui, vec2};
use wiz_ui::{Button, Icon};

use super::request::{RequestTab, method_tone, prepare_request};
use super::{App, ERROR_TONE, modal_size, section_title};

impl App {
    pub(super) fn collections_ui(&mut self, ui: &mut Ui) {
        section_title(ui, "Collection");
        ui.add_space(5.0);
        if ui
            .add(Button::secondary(Icon::Plus, "New request"))
            .clicked()
        {
            self.draft = Request::default();
            self.selected = None;
            self.request_tab = RequestTab::Params;
            self.editor_error = None;
            self.compact_collections = false;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.add(Button::quiet(Icon::Open, "Import…")).clicked() {
                self.import_collection();
            }
            if ui
                .add_enabled(
                    !self.collection.requests.is_empty(),
                    Button::quiet(Icon::Extract, "Export…"),
                )
                .clicked()
            {
                self.export_collection();
            }
        });
        ui.separator();
        if let Some((notice, failed)) = &self.collection_notice {
            if *failed {
                ui.colored_label(ERROR_TONE, notice);
            } else {
                ui.weak(notice);
            }
        } else if let Some(name) = &self.collection_name {
            ui.add(egui::Label::new(RichText::new(name).small()).truncate());
        }
        if self.collection.requests.is_empty() {
            ui.weak("Save a request to add it here.");
            return;
        }
        let mut open = None;
        let mut remove = None;
        let palette = wiz_ui::palette(ui.ctx());
        ScrollArea::vertical()
            .id_salt("collection_requests")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (index, item) in self.collection.requests.iter().enumerate() {
                    let name = &item.name;
                    let method = &item.request.method;
                    let active = self.selected == Some(index);
                    ui.push_id(index, |ui| {
                        let label = egui::Button::selectable(
                            active,
                            RichText::new(name).color(if active {
                                palette.text
                            } else {
                                palette.muted
                            }),
                        )
                        .truncate();
                        let response = ui
                            .horizontal(|ui| {
                                ui.add_sized(
                                    [63.0, 26.0],
                                    egui::Label::new(
                                        RichText::new(method)
                                            .small()
                                            .monospace()
                                            .strong()
                                            .color(method_tone(method)),
                                    )
                                    .truncate(),
                                );
                                ui.add_sized([ui.available_width(), 26.0], label)
                            })
                            .inner
                            .on_hover_text(name);
                        if response.clicked() {
                            open = Some(index);
                        }
                        response.context_menu(|ui| {
                            if ui.button("Open request").clicked() {
                                open = Some(index);
                                ui.close();
                            }
                            if ui.button("Remove from collection").clicked() {
                                remove = Some(index);
                                ui.close();
                            }
                        });
                    });
                }
            });
        if let Some(index) = open {
            self.draft = self.collection.requests[index].request.clone();
            self.selected = Some(index);
            self.editor_error = None;
            self.compact_collections = false;
        }
        if let Some(index) = remove {
            self.collection.requests.remove(index);
            self.selected = self
                .selected
                .and_then(|selected| match selected.cmp(&index) {
                    std::cmp::Ordering::Less => Some(selected),
                    std::cmp::Ordering::Equal => None,
                    std::cmp::Ordering::Greater => Some(selected - 1),
                });
            self.collection_notice = None;
        }
    }

    fn import_collection(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("ApiWiz collection", &["json"])
            .pick_file()
        else {
            return;
        };
        self.load_collection(&path);
    }

    pub(super) fn load_collection(&mut self, path: &Path) {
        match Collection::load(path) {
            Ok(collection) => {
                let count = collection.requests.len();
                for item in collection.requests {
                    self.add_request(item);
                }
                self.collection_notice = Some((format!("Imported {count} requests."), false));
            }
            Err(error) => {
                self.collection_notice =
                    Some((format!("Could not import collection. {error:#}"), true));
            }
        }
    }

    fn export_collection(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("ApiWiz collection", &["json"])
            .set_file_name("apiwiz-collection.json")
            .save_file()
        else {
            return;
        };
        self.save_collection(&path);
    }

    pub(super) fn save_collection(&mut self, path: &Path) {
        match self.collection.save(path) {
            Ok(()) => {
                self.collection_name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned());
                self.collection_notice = Some(("Collection exported.".to_owned(), false));
            }
            Err(error) => {
                self.collection_notice =
                    Some((format!("Could not export collection. {error:#}"), true));
            }
        }
    }

    pub(super) fn show_compact_collections(&mut self, context: &egui::Context) {
        if !self.compact_collections {
            return;
        }
        let size = modal_size(context, vec2(360.0, 440.0));
        let response = egui::Modal::new(egui::Id::new("compact_collections"))
            .frame(Frame::popup(&context.global_style()).inner_margin(Margin::same(18)))
            .show(context, |ui| {
                ui.set_width(size.x);
                ui.set_height(size.y);
                let close = ui
                    .with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        ui.add(Button::icon(Icon::Close, "Close collections"))
                            .clicked()
                    })
                    .inner;
                self.collections_ui(ui);
                close
            });
        if response.inner || response.should_close() {
            self.compact_collections = false;
        }
    }

    pub(super) fn open_save_request(&mut self) {
        if self.draft.url.trim().is_empty() {
            self.editor_error = Some("Enter a request URL before saving.".to_owned());
            return;
        }
        self.save_name = Some(
            self.selected
                .and_then(|index| self.collection.requests.get(index))
                .map_or_else(
                    || format!("{} request", self.draft.method),
                    |item| item.name.clone(),
                ),
        );
    }

    pub(super) fn show_save_request(&mut self, context: &egui::Context) {
        let Some(mut name) = self.save_name.take() else {
            return;
        };
        let response = egui::Modal::new(egui::Id::new("save_request"))
            .frame(Frame::popup(&context.global_style()).inner_margin(Margin::same(18)))
            .show(context, |ui| {
                ui.set_width(modal_size(context, vec2(380.0, 300.0)).x);
                section_title(ui, "Save request");
                ui.weak("Saved requests stay in this session until you export the collection.");
                let edit = wiz_ui::text_edit(ui, &mut name)
                    .id(egui::Id::new("request_name"))
                    .hint_text("Request name")
                    .desired_width(f32::INFINITY)
                    .show(ui)
                    .response;
                edit.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "Request name")
                });
                if ui.memory(|memory| memory.focused().is_none()) {
                    edit.request_focus();
                }
                let entered = edit.lost_focus()
                    && ui.input(|input| input.key_pressed(Key::Enter))
                    && !name.trim().is_empty();
                ui.horizontal(|ui| {
                    let save = ui
                        .add_enabled(
                            !name.trim().is_empty(),
                            Button::primary(Icon::Document, "Save"),
                        )
                        .clicked();
                    let cancel = ui.button("Cancel").clicked();
                    (save || entered, cancel)
                })
                .inner
            });
        if response.inner.0 {
            match prepare_request(&self.draft) {
                Ok(request) => {
                    self.store_request(NamedRequest {
                        name: name.trim().to_owned(),
                        request,
                    });
                    self.collection_notice = None;
                    self.editor_error = None;
                }
                Err(error) => self.editor_error = Some(error),
            }
        } else if !response.inner.1 && !response.should_close() {
            self.save_name = Some(name);
        }
    }

    /// Replace the open request if it keeps its name. Another name adds a new request.
    pub(super) fn store_request(&mut self, item: NamedRequest) {
        let open = self
            .selected
            .and_then(|index| self.collection.requests.get_mut(index));
        match open {
            Some(open) if open.name == item.name => *open = item,
            _ => {
                self.selected = Some(self.collection.requests.len());
                self.add_request(item);
            }
        }
    }

    /// Names must differ for the collection to be exported, so a taken one gets a number.
    fn add_request(&mut self, mut item: NamedRequest) {
        let taken = |name: &str| self.collection.requests.iter().any(|r| r.name == name);
        if taken(&item.name) {
            let mut number = 2;
            while taken(&format!("{} {number}", item.name)) {
                number += 1;
            }
            item.name = format!("{} {number}", item.name);
        }
        self.collection.requests.push(item);
    }
}
