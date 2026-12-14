use apiwiz::{Auth, BodyFormat, Environment, Header, Request};
use eframe::egui::{self, Frame, Margin, RichText, ScrollArea, TextEdit, Ui};
use wiz_ui::{Button, Icon, Role};

use super::{AMBER, App, ERROR_TONE, OK_TONE};

const METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RequestTab {
    Params,
    Headers,
    Body,
    Auth,
    Environment,
}

impl RequestTab {
    const ALL: [Self; 5] = [
        Self::Params,
        Self::Headers,
        Self::Body,
        Self::Auth,
        Self::Environment,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Params => "Params",
            Self::Headers => "Headers",
            Self::Body => "Body",
            Self::Auth => "Auth",
            Self::Environment => "Environment",
        }
    }
}

pub(super) fn method_tone(method: &str) -> egui::Color32 {
    match method {
        "GET" | "HEAD" => OK_TONE,
        "POST" | "PUT" | "PATCH" => AMBER,
        "DELETE" => ERROR_TONE,
        _ => egui::Color32::from_rgb(157, 202, 255),
    }
}

impl App {
    pub(super) fn request_bar(&mut self, ui: &mut Ui) {
        let palette = wiz_ui::palette(ui.ctx());
        Frame::new()
            .fill(palette.panel)
            .stroke(egui::Stroke::new(1.0_f32, palette.line))
            .corner_radius(10)
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let method_label = RichText::new(&self.draft.method)
                        .monospace()
                        .strong()
                        .color(method_tone(&self.draft.method));
                    egui::ComboBox::from_id_salt("request_method")
                        .width(94.0)
                        .selected_text(method_label)
                        .show_ui(ui, |ui| {
                            for method in METHODS {
                                if ui
                                    .selectable_label(self.draft.method == method, method)
                                    .clicked()
                                {
                                    self.draft.method = method.to_owned();
                                }
                            }
                        })
                        .response
                        .on_hover_text("HTTP method");
                    let reserved = 192.0;
                    let url_width = (ui.available_width() - reserved).max(75.0);
                    let url = wiz_ui::text_edit(ui, &mut self.draft.url)
                        .id(egui::Id::new("request_url"))
                        .hint_text("https://example.com/api")
                        .desired_width(url_width)
                        .font(egui::TextStyle::Monospace)
                        .show(ui)
                        .response;
                    url.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "Request URL")
                    });
                    if url.changed() {
                        self.editor_error = None;
                    }
                    let entered = url.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter))
                        && self.settings_nav.is_none()
                        && self.save_name.is_none()
                        && !self.compact_collections;
                    if ui
                        .add_enabled(self.can_send(), Button::primary(Icon::Play, "Send"))
                        .on_hover_text("Send request (Ctrl+Enter or ⌘+Enter)")
                        .clicked()
                        || entered
                    {
                        self.send(ui.ctx());
                    }
                    if ui
                        .add(Button::secondary(Icon::Document, "Save"))
                        .on_hover_text("Save request in the collection (Ctrl+S or ⌘+S)")
                        .clicked()
                    {
                        self.open_save_request();
                    }
                });
            });
        if let Some(error) = &self.editor_error {
            ui.colored_label(ERROR_TONE, error);
        }
    }

    pub(super) fn request_editor(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for tab in RequestTab::ALL {
                if ui
                    .add(Button::new(
                        Role::Tab {
                            selected: self.request_tab == tab,
                        },
                        None,
                        tab.label(),
                    ))
                    .clicked()
                {
                    self.request_tab = tab;
                    self.editor_error = None;
                }
            }
        });
        ui.separator();
        ScrollArea::vertical()
            .id_salt(("request_editor_scroll", self.request_tab.label()))
            .auto_shrink([false, false])
            .show(ui, |ui| match self.request_tab {
                RequestTab::Params => field_rows(
                    ui,
                    &mut self.draft.query,
                    "Parameter",
                    "Value",
                    false,
                    "Add parameter",
                    "Parameters are appended to the request URL.",
                ),
                RequestTab::Headers => field_rows(
                    ui,
                    &mut self.draft.headers,
                    "Header name",
                    "Value",
                    false,
                    "Add header",
                    "Add request headers such as Accept or Content-Type.",
                ),
                RequestTab::Body => self.body_editor(ui),
                RequestTab::Auth => self.auth_editor(ui),
                RequestTab::Environment => self.environment_editor(ui),
            });
    }

    fn body_editor(&mut self, ui: &mut Ui) {
        let is_json = matches!(self.draft.body_format, BodyFormat::Json);
        ui.horizontal_wrapped(|ui| {
            if ui.selectable_label(!is_json, "Text").clicked() {
                self.draft.body_format = BodyFormat::Text;
                self.editor_error = None;
            }
            if ui.selectable_label(is_json, "JSON").clicked() {
                self.draft.body_format = BodyFormat::Json;
                self.editor_error = None;
            }
            if is_json
                && ui
                    .small_button("Format JSON")
                    .on_hover_text("Indent the request body as JSON")
                    .clicked()
            {
                let raw = self.draft.body.as_deref().unwrap_or_default();
                match format_json(raw) {
                    Ok(formatted) => {
                        self.draft.body = Some(formatted);
                        self.editor_error = None;
                    }
                    Err(error) => {
                        self.editor_error =
                            Some(format!("Could not format the request body. {error}"));
                    }
                }
            }
        });
        ui.add_space(4.0);
        let body = self.draft.body.get_or_insert_with(String::new);
        let edit = ui.add(
            TextEdit::multiline(body)
                .hint_text(if is_json {
                    "Enter JSON or a {{VARIABLE}}"
                } else {
                    "Enter text or a {{VARIABLE}}"
                })
                .code_editor()
                .desired_rows(5)
                .desired_width(f32::INFINITY),
        );
        edit.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "Request body")
        });
        if edit.changed() {
            self.editor_error = None;
        }
    }

    fn auth_editor(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(matches!(self.draft.auth, Auth::None), "None")
                .clicked()
            {
                self.draft.auth = Auth::None;
            }
            if ui
                .selectable_label(
                    matches!(self.draft.auth, Auth::BearerEnv { .. }),
                    "Bearer token",
                )
                .clicked()
                && !matches!(self.draft.auth, Auth::BearerEnv { .. })
            {
                self.draft.auth = Auth::BearerEnv {
                    token_var: "API_TOKEN".into(),
                };
            }
            if ui
                .selectable_label(
                    matches!(self.draft.auth, Auth::BasicEnv { .. }),
                    "Basic auth",
                )
                .clicked()
                && !matches!(self.draft.auth, Auth::BasicEnv { .. })
            {
                self.draft.auth = Auth::BasicEnv {
                    username_var: "API_USERNAME".into(),
                    password_var: "API_PASSWORD".into(),
                };
            }
        });
        match &mut self.draft.auth {
            Auth::None => {}
            Auth::BearerEnv { token_var } => {
                auth_field(ui, "Token variable", token_var);
            }
            Auth::BasicEnv {
                username_var,
                password_var,
            } => {
                auth_field(ui, "Username variable", username_var);
                auth_field(ui, "Password variable", password_var);
            }
        }
        if !matches!(self.draft.auth, Auth::None) {
            ui.weak("Set the credential in Environment. You can enter a value or explicitly load a named process variable.");
        }
    }

    fn environment_editor(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(Button::quiet(Icon::Open, "Import environment…"))
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Environment JSON", &["json"])
                    .pick_file()
            {
                match Environment::load(path) {
                    Ok(environment) => {
                        self.merge_environment(environment);
                        self.editor_error = None;
                    }
                    Err(error) => {
                        self.editor_error =
                            Some(format!("Could not import environment. {error:#}"));
                    }
                }
            }
            if ui
                .add(Button::quiet(Icon::Lock, "Load process variable…"))
                .clicked()
            {
                self.process_import = Some(String::new());
            }
        });
        if let Some(name) = &mut self.process_import {
            let (load, cancel) = ui
                .horizontal_wrapped(|ui| {
                    let input = wiz_ui::text_edit(ui, name)
                        .hint_text("Process variable name")
                        .desired_width(185.0)
                        .show(ui)
                        .response;
                    let entered = input.lost_focus()
                        && ui.input(|events| events.key_pressed(egui::Key::Enter));
                    let load = ui
                        .add_enabled(!name.trim().is_empty(), egui::Button::new("Load"))
                        .clicked();
                    let cancel = ui.button("Cancel").clicked();
                    ((load || entered) && !name.trim().is_empty(), cancel)
                })
                .inner;
            if load {
                let name = name.trim().to_owned();
                let mut environment = Environment::default();
                if let Some(value) = self
                    .environment
                    .iter()
                    .find(|row| row.name.trim() == name && !row.value.is_empty())
                {
                    environment
                        .variables
                        .insert(name.clone(), value.value.clone());
                }
                match environment.import_process_variable(&name) {
                    Ok(()) => {
                        self.merge_environment(environment);
                        self.process_import = None;
                        self.editor_error = None;
                    }
                    Err(error) => self.editor_error = Some(format!("{error:#}")),
                }
            } else if cancel {
                self.process_import = None;
            }
        }
        ui.weak("Use {{VARIABLE}} in requests. Values stay in this session.");
        field_rows(
            ui,
            &mut self.environment,
            "Variable name",
            "Secret or value",
            true,
            "Add variable",
            "",
        );
    }

    fn merge_environment(&mut self, environment: Environment) {
        for (name, value) in environment.variables {
            if let Some(existing) = self
                .environment
                .iter_mut()
                .find(|row| row.name.trim() == name)
            {
                existing.name = name;
                existing.value = value;
            } else {
                self.environment.push(Header { name, value });
            }
        }
    }
}

fn auth_field(ui: &mut Ui, label: &str, value: &mut String) {
    ui.horizontal_wrapped(|ui| {
        let label = ui.label(label);
        ui.add(wiz_ui::text_edit(ui, value).desired_width(165.0))
            .labelled_by(label.id);
    });
}

fn field_rows(
    ui: &mut Ui,
    rows: &mut Vec<Header>,
    name_hint: &str,
    value_hint: &str,
    secret: bool,
    add_label: &str,
    hint: &str,
) {
    if rows.is_empty() && !hint.is_empty() {
        ui.weak(hint);
    }
    let mut remove = None;
    for (index, row) in rows.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            ui.horizontal(|ui| {
                let content = (ui.available_width() - wiz_ui::CONTROL_HEIGHT - 20.0).max(80.0);
                let name_width = (content * 0.34).min(200.0);
                let name = wiz_ui::text_edit(ui, &mut row.name)
                    .hint_text(name_hint)
                    .desired_width(name_width)
                    .show(ui)
                    .response;
                name.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, name_hint)
                });
                let value = wiz_ui::text_edit(ui, &mut row.value)
                    .hint_text(value_hint)
                    .password(secret || credential_field(&row.name))
                    .desired_width((content - name_width).max(60.0))
                    .show(ui)
                    .response;
                value.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, value_hint)
                });
                if ui.add(Button::icon(Icon::Close, "Remove row")).clicked() {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        rows.remove(index);
    }
    if ui.add(Button::quiet(Icon::Plus, add_label)).clicked() {
        rows.push(Header {
            name: String::new(),
            value: String::new(),
        });
    }
}

fn credential_field(name: &str) -> bool {
    [
        "authorization",
        "proxy-authorization",
        "cookie",
        "x-api-key",
    ]
    .iter()
    .any(|secret| name.eq_ignore_ascii_case(secret))
}

pub(super) fn prepare_request(request: &Request) -> Result<Request, String> {
    let mut draft = request.clone();
    draft.url = draft.url.trim().to_owned();
    clean_rows(&mut draft.query, "parameter")?;
    clean_rows(&mut draft.headers, "header")?;
    draft.body = draft.body.filter(|body| !body.is_empty());
    Ok(draft)
}

fn clean_rows(rows: &mut Vec<Header>, label: &str) -> Result<(), String> {
    rows.retain(|row| !(row.name.trim().is_empty() && row.value.is_empty()));
    for row in rows {
        row.name = row.name.trim().to_owned();
        if row.name.is_empty() {
            return Err(format!("Enter a {label} name or remove the row."));
        }
    }
    Ok(())
}

pub(super) fn prepare_environment(fields: &[Header]) -> Result<Environment, String> {
    let mut fields = fields.to_vec();
    clean_rows(&mut fields, "variable")?;
    let mut environment = Environment::default();
    for field in fields {
        if environment.variables.contains_key(&field.name) {
            return Err(format!(
                "The variable {} appears more than once.",
                field.name
            ));
        }
        environment.variables.insert(field.name, field.value);
    }
    Ok(environment)
}

pub(super) fn format_json(raw: &str) -> Result<String, serde_json::Error> {
    let value = serde_json::from_str::<serde_json::Value>(raw)?;
    serde_json::to_string_pretty(&value)
}
