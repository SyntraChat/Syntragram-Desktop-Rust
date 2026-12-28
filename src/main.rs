mod platform;
mod storage;
mod tdlib;

use slint::{Color, ComponentHandle, ModelRc, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, Mutex},
};
use syntragram_core::{
    capture::{CaptureBackend, CaptureStatus},
    demo::{self, DemoTransport, Message},
    settings::{Palette, Settings, parse_accent},
    telegram::Auth,
};

slint::include_modules!();

impl From<Message> for MessageRow {
    fn from(message: Message) -> Self {
        Self {
            author: message.author.into(),
            body: message.body.into(),
            time: message.time.into(),
            outgoing: message.outgoing,
        }
    }
}

struct Application {
    demo: RefCell<DemoTransport>,
    messages: Rc<VecModel<MessageRow>>,
    chats: Rc<VecModel<ChatRow>>,
    search: RefCell<String>,
    settings: RefCell<Settings>,
    config: storage::Writer,
    settings_loaded: Cell<bool>,
    auth: Arc<Mutex<Auth>>,
    worker: RefCell<Option<tdlib::Worker>>,
    capture: RefCell<syntragram_core::capture::CaptureController<WindowCapture>>,
}

struct WindowCapture(slint::Weak<MainWindow>);

impl CaptureBackend for WindowCapture {
    fn apply(&self, excluded: bool) -> CaptureStatus {
        self.0.upgrade().map_or(CaptureStatus::Unverified, |ui| {
            platform::NativeCapture(ui.window()).apply(excluded)
        })
    }
}

impl Application {
    fn render_chats(&self, ui: &MainWindow) {
        let rows: Vec<_> = demo::chats(&self.search.borrow(), ui.get_projects())
            .map(|chat| ChatRow {
                id: chat.id,
                title: chat.name.into(),
                initials: chat.initials.into(),
                summary: chat.summary.into(),
                time: chat.time.into(),
                unread: chat.unread,
            })
            .collect();
        if !rows.iter().any(|chat| chat.id == ui.get_active_id()) {
            self.select(ui, rows.first().map_or(0, |chat| chat.id));
        }
        self.chats.set_vec(rows);
    }

    fn select(&self, ui: &MainWindow, id: i32) {
        if ui.get_active_id() != id {
            ui.set_demo_draft("".into());
        }
        ui.set_active_id(id);
        if let Some(chat) = demo::CHATS.iter().find(|chat| chat.id == id) {
            ui.set_chat_title(chat.name.into());
            ui.set_chat_initials(chat.initials.into());
            ui.set_chat_kind(if chat.project {
                "Demo project".into()
            } else {
                "Demo conversation".into()
            });
        } else {
            ui.set_chat_title("No conversation selected".into());
            ui.set_chat_kind("Try another search or folder.".into());
        }
        self.messages.set_vec(
            self.demo
                .borrow()
                .history(id)
                .into_iter()
                .map(MessageRow::from)
                .collect::<Vec<_>>(),
        );
        ui.invoke_show_latest();
    }

    fn change_settings(&self, ui: &MainWindow, change: impl FnOnce(&mut Settings)) {
        if !self.settings_loaded.get() {
            ui.set_status("Loading settings. Try again in a moment.".into());
            return;
        }
        let mut settings = self.settings.borrow_mut();
        change(&mut settings);
        apply_settings(ui, &settings);
        self.config.save(settings.clone());
        ui.set_status("".into());
    }
}

fn apply_settings(ui: &MainWindow, settings: &Settings) {
    let (index, colors) = match settings.palette {
        Palette::Oled => (
            0,
            [
                0x000000, 0x110d1b, 0x15111e, 0x1d172b, 0x2b2040, 0x30263d, 0xf3edfe, 0xb6abc9,
            ],
        ),
        Palette::Dark => (
            1,
            [
                0x171323, 0x1b1629, 0x221c31, 0x2b233b, 0x392952, 0x493a5b, 0xf3edfe, 0xc3b5d8,
            ],
        ),
        Palette::Light => (
            2,
            [
                0xfcfaff, 0xf4effa, 0xf8f2fe, 0xefe7fa, 0xe7d8f8, 0xcdbbdf, 0x251936, 0x5d4c73,
            ],
        ),
    };
    let [canvas, rail, panel, surface, selected, line, ink, muted] =
        colors.map(|rgb| Color::from_argb_encoded(0xff00_0000 | rgb));
    let theme = ui.global::<Theme>();
    theme.set_canvas(canvas);
    theme.set_rail(rail);
    theme.set_panel(panel);
    theme.set_surface(surface);
    theme.set_selected(selected);
    theme.set_line(line);
    theme.set_ink(ink);
    theme.set_muted(muted);
    if let Some((r, g, b)) = parse_accent(&settings.accent) {
        theme.set_accent(Color::from_rgb_u8(r, g, b));
    }
    ui.set_palette(index);
    ui.set_accent_input(settings.accent.clone().into());
    ui.set_compact(settings.compact);
    ui.set_details(settings.details);
    ui.set_shortcut_f10(settings.shortcut_f10);
}

fn update_auth(ui: &MainWindow, auth: &Mutex<Auth>, view: tdlib::View) {
    let previous = std::mem::replace(&mut *auth.lock().expect("auth lock"), view.auth);
    if previous != view.auth {
        ui.set_auth_draft("".into());
    }
    ui.set_auth_status(view.status.into());
    ui.set_connection(view.connection.into());
    ui.set_auth_busy(view.busy);
    ui.set_auth_ready(view.auth == Auth::Ready);
    ui.set_auth_secret(matches!(view.auth, Auth::Code | Auth::Password));
    ui.set_auth_label(
        match view.auth {
            Auth::Phone => "Phone number with country code",
            Auth::Code => "Telegram code",
            Auth::Password => "Two-step verification password",
            _ => "",
        }
        .into(),
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let ui = MainWindow::new()?;
    let (writer, updates) = storage::Writer::new();
    let app = Rc::new(Application {
        demo: RefCell::default(),
        messages: Rc::new(VecModel::default()),
        chats: Rc::new(VecModel::default()),
        search: RefCell::default(),
        settings: RefCell::default(),
        config: writer,
        settings_loaded: Cell::new(false),
        auth: Arc::new(Mutex::new(Auth::Starting)),
        worker: RefCell::default(),
        capture: RefCell::new(syntragram_core::capture::CaptureController::new(
            WindowCapture(ui.as_weak()),
        )),
    });
    let config_timer = slint::Timer::default();
    {
        let app = Rc::clone(&app);
        let ui = ui.as_weak();
        config_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(100),
            move || {
                let Some(ui) = ui.upgrade() else { return };
                while let Ok(update) = updates.try_recv() {
                    match update {
                        storage::Update::Loaded(settings, warning) => {
                            apply_settings(&ui, &settings);
                            app.settings.replace(settings);
                            app.settings_loaded.set(true);
                            ui.set_status(warning.into());
                        }
                        storage::Update::SaveFailed => {
                            ui.set_status("Settings could not be saved.".into())
                        }
                    }
                }
            },
        );
    }
    ui.set_chats(ModelRc::from(Rc::clone(&app.chats)));
    ui.set_messages(ModelRc::from(Rc::clone(&app.messages)));
    app.render_chats(&ui);

    macro_rules! connect {
        ($name:ident, |$app:ident, $ui:ident $(, $arg:ident)*| $body:block) => {{
            let app_handle = Rc::clone(&app);
            let weak = ui.as_weak();
            ui.$name(move |$($arg),*| {
                let $app = &app_handle;
                let $ui = weak.upgrade().expect("callback runs while its window owns it");
                $body
            });
        }};
    }

    connect!(on_select_chat, |app, ui, id| {
        app.select(&ui, id);
    });
    connect!(on_filter, |app, ui, query| {
        app.search.replace(query.to_string());
        app.render_chats(&ui);
    });
    connect!(on_set_folder, |app, ui, projects| {
        ui.set_projects(projects);
        app.render_chats(&ui);
    });
    connect!(on_send_message, |app, ui, input| {
        match app
            .demo
            .borrow_mut()
            .send(ui.get_active_id(), input.as_str())
        {
            Ok(message) => {
                app.messages.push(message.into());
                ui.set_status("".into());
                let weak = ui.as_weak();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.invoke_show_latest();
                    }
                });
                true
            }
            Err(error) => {
                ui.set_status(error.into());
                false
            }
        }
    });
    connect!(on_pick_palette, |app, ui, palette| {
        app.change_settings(&ui, |settings| {
            settings.palette = match palette {
                1 => Palette::Dark,
                2 => Palette::Light,
                _ => Palette::Oled,
            };
        });
    });
    connect!(on_set_accent, |app, ui, input| {
        let input = input.trim();
        if parse_accent(input).is_some() {
            app.change_settings(&ui, |settings| settings.accent = input.to_ascii_uppercase());
        } else {
            ui.set_status("Enter a six-digit hex color beginning with #.".into());
        }
    });
    connect!(on_toggle_density, |app, ui| {
        app.change_settings(&ui, |settings| settings.compact = !settings.compact);
    });
    connect!(on_toggle_details, |app, ui| {
        app.change_settings(&ui, |settings| settings.details = !settings.details);
    });
    connect!(on_toggle_shortcut, |app, ui| {
        app.change_settings(&ui, |settings| {
            settings.shortcut_f10 = !settings.shortcut_f10
        });
    });
    connect!(on_reset_settings, |app, ui| {
        app.change_settings(&ui, |settings| *settings = Settings::default());
    });
    connect!(on_toggle_capture, |app, ui| {
        let (state, badge, warning) = match app.capture.borrow_mut().toggle() {
            CaptureStatus::Off => (0, "Capture protection off", ""),
            CaptureStatus::Excluded => (
                1,
                "Windows affinity active",
                "Check OBS or your recorder before sharing. Capture behavior depends on the recorder.",
            ),
            CaptureStatus::Unsupported => (
                2,
                "Capture exclusion unavailable",
                "Whole-window exclusion is unavailable. Use Minimize to hide the window locally.",
            ),
            CaptureStatus::Unverified => (
                3,
                "Capture exclusion unverified",
                "Windows affinity could not be verified. Treat this window as visible to capture.",
            ),
        };
        ui.set_capture_state(state);
        ui.set_capture_status(badge.into());
        ui.set_status(warning.into());
    });
    ui.on_minimize_private({
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.window().set_minimized(true);
            }
        }
    });
    connect!(on_connect_telegram, |app, ui| {
        if app.worker.borrow().is_some() {
            return;
        }
        let weak = ui.as_weak();
        let latest = Arc::new(Mutex::new(None));
        let auth = Arc::clone(&app.auth);
        match tdlib::Worker::start(move |view| {
            let must_schedule = latest.lock().expect("view lock").replace(view).is_none();
            if must_schedule {
                let latest = Arc::clone(&latest);
                let auth = Arc::clone(&auth);
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    let view = latest.lock().expect("view lock").take();
                    if let Some(view) = view {
                        update_auth(&ui, &auth, view);
                    }
                });
            }
        }) {
            Ok(worker) => {
                app.worker.replace(Some(worker));
                ui.set_auth_started(true);
                update_auth(&ui, &app.auth, tdlib::View::default());
            }
            Err(_) => ui.set_auth_status("The Telegram worker could not start.".into()),
        }
    });
    connect!(on_submit_auth, |app, ui, input| {
        let sent = app.worker.borrow().as_ref().is_some_and(|worker| {
            worker.send(tdlib::Command::Credential {
                state: *app.auth.lock().expect("auth lock"),
                input: input.to_string(),
            })
        });
        if sent {
            ui.set_auth_busy(true);
        } else {
            ui.set_auth_status("Telegram input is unavailable right now.".into());
        }
        sent
    });
    connect!(on_logout, |app, ui| {
        if let Some(worker) = app.worker.borrow().as_ref()
            && !worker.send(tdlib::Command::Logout)
        {
            ui.set_auth_status("Could not queue logout. Try again shortly.".into());
        }
    });
    let close_app = Rc::downgrade(&app);
    ui.window().on_close_requested(move || {
        if let Some(app) = close_app.upgrade() {
            app.capture.borrow_mut().restore();
        }
        slint::CloseRequestResponse::HideWindow
    });
    let result = ui.run();
    app.worker.borrow_mut().take();
    result?;
    Ok(())
}
