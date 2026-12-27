use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use crate::Header;
use eframe::egui;

use super::{App, PRODUCT, request};

fn test_app(context: &egui::Context) -> App {
    wiz_ui::configure_product_local(context, PRODUCT);
    App::new()
}

fn draw(
    app: &mut App,
    context: &egui::Context,
    width: f32,
    modifiers: egui::Modifiers,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    context.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 600.0),
            )),
            modifiers,
            events,
            ..Default::default()
        },
        |ui| app.draw(ui),
    )
}

fn visible(output: &egui::FullOutput, text: &str) -> bool {
    output.shapes.iter().any(|clipped| {
        let egui::epaint::Shape::Text(label) = &clipped.shape else {
            return false;
        };
        label.galley.text() == text
            && clipped
                .clip_rect
                .contains(label.pos + label.galley.rect.center().to_vec2())
    })
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

#[test]
fn desktop_keeps_request_controls_visible_with_and_without_sidebar() {
    let context = egui::Context::default();
    let mut app = test_app(&context);
    for (width, collection_label) in [(1100.0, "Collection"), (550.0, "Collections")] {
        let output = draw(&mut app, &context, width, egui::Modifiers::NONE, Vec::new());
        for label in [
            collection_label,
            "GET",
            "Send",
            "Save",
            "Params",
            "Environment",
            "Response",
        ] {
            assert!(visible(&output, label), "missing {label} at {width}px");
        }
    }
}

#[test]
fn settings_shortcuts_and_search_work_at_compact_width() {
    let context = egui::Context::default();
    let mut app = test_app(&context);
    let command = egui::Modifiers::COMMAND;
    draw(
        &mut app,
        &context,
        550.0,
        command,
        vec![key(egui::Key::Comma, command)],
    );
    assert!(app.settings_nav.is_some());
    draw(
        &mut app,
        &context,
        550.0,
        command,
        vec![key(egui::Key::F, command)],
    );
    let output = draw(
        &mut app,
        &context,
        550.0,
        egui::Modifiers::NONE,
        vec![egui::Event::Text("maximum bytes".to_owned())],
    );
    assert!(visible(&output, "Response capture"));
    // Escape clears the search, then leaves it, and only then closes the settings.
    for open in [true, true, false] {
        draw(
            &mut app,
            &context,
            550.0,
            egui::Modifiers::NONE,
            vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert_eq!(app.settings_nav.is_some(), open);
        draw(&mut app, &context, 550.0, egui::Modifiers::NONE, Vec::new());
    }
}

#[test]
fn editor_validates_named_fields_and_preserves_values() {
    let mut request = crate::Request {
        url: " http://127.0.0.1/ ".into(),
        ..Default::default()
    };
    request.query.push(Header {
        name: " term ".into(),
        value: " do not trim ".into(),
    });
    request.query.push(Header {
        name: String::new(),
        value: String::new(),
    });
    request.body = Some(String::new());
    let output = request::prepare_request(&request).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(output.url, "http://127.0.0.1/");
    assert_eq!(output.query.len(), 1);
    assert_eq!(output.query[0].name, "term");
    assert_eq!(output.query[0].value, " do not trim ");
    assert!(output.body.is_none());
    request.headers.push(Header {
        name: String::new(),
        value: "orphan".into(),
    });
    assert!(request::prepare_request(&request).is_err());
}

#[test]
fn sends_a_real_request_off_the_ui_thread_and_renders_the_response() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let address = server.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let start = Instant::now();
        let mut connection = loop {
            match server.accept() {
                Ok((connection, _)) => break connection,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(start.elapsed() < Duration::from_secs(8));
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("fixture could not accept request: {error}"),
            }
        };
        connection.set_nonblocking(false).unwrap();
        connection
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut reader = BufReader::new(&connection);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.starts_with("GET /ping?tag=fixture HTTP/"));
        loop {
            line.clear();
            if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                break;
            }
        }
        let body = r#"{"alive":true}"#;
        write!(
            connection,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });

    let context = egui::Context::default();
    let mut app = test_app(&context);
    app.draft.url = format!("http://{address}/ping");
    app.draft.query.push(Header {
        name: "tag".into(),
        value: "{{TAG}}".into(),
    });
    app.environment.push(Header {
        name: "TAG".into(),
        value: "fixture".into(),
    });
    app.send(&context);
    assert!(app.pending.is_some());
    assert!(!app.can_send());
    let start = Instant::now();
    while app.pending.is_some() {
        app.poll(&context);
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "request stayed pending"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    if let Some(Err(error)) = &app.latest {
        panic!("request failed: {error}");
    }
    let output = draw(
        &mut app,
        &context,
        1100.0,
        egui::Modifiers::NONE,
        Vec::new(),
    );
    assert!(visible(&output, "HTTP 200"));
    assert!(visible(&output, "Pretty JSON"));
    assert!(visible(&output, "Copy body"));
    server.join().unwrap();
}

fn named(name: &str) -> crate::NamedRequest {
    crate::NamedRequest {
        name: name.into(),
        request: crate::Request {
            url: "{{BASE_URL}}".into(),
            ..Default::default()
        },
    }
}

fn names(app: &App) -> Vec<&str> {
    let requests = &app.collection.requests;
    requests.iter().map(|item| item.name.as_str()).collect()
}

#[test]
fn saving_and_importing_keep_every_request_under_its_own_name() {
    let context = egui::Context::default();
    let mut app = test_app(&context);
    app.store_request(named("Get user"));
    app.store_request(named("Get user"));
    app.store_request(named("Delete user"));
    app.selected = None;
    app.store_request(named("Get user"));
    assert_eq!(names(&app), ["Get user", "Delete user", "Get user 2"]);

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("collection.json");
    app.save_collection(&path);
    app.load_collection(&path);
    assert_eq!(app.collection.requests.len(), 6);
    app.save_collection(&path);
    assert!(matches!(app.collection_notice, Some((_, false))));
}

#[test]
fn a_refused_export_says_what_to_change() {
    let context = egui::Context::default();
    let mut app = test_app(&context);
    let mut item = named("Login");
    item.request.headers.push(Header {
        name: "X-Api-Key".into(),
        value: "dummy-literal".into(),
    });
    app.store_request(item);
    let folder = tempfile::tempdir().unwrap();
    app.save_collection(&folder.path().join("collection.json"));
    let (notice, failed) = app.collection_notice.as_ref().unwrap();
    assert!(
        *failed && notice.contains("variable placeholder"),
        "{notice}"
    );
}
