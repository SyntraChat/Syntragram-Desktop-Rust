mod account_search;
mod audio_send;
mod chat_details;
mod composer;
mod contacts;
mod drafts;
mod file_io;
mod file_picker;
mod folder_create;
mod forum;
mod forwarding;
mod group_create;
mod invite;
mod live;
mod live_ui;
mod member_add;
mod member_remove;
mod notifications;
mod pins;
mod platform;
mod playback;
mod preview;
mod profiles;
mod public_search;
mod qr_login;
mod reactions;
mod recording;
mod search;
mod setup;
mod storage;
mod tdlib;
mod transfer;
mod video;

use slint::{Color, ComponentHandle, ModelRc, VecModel, winit_030::WinitWindowAccessor};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
    sync::{Arc, Mutex},
};
use syntragram_core::{
    capture::{CaptureBackend, CaptureStatus},
    demo::{self, DemoTransport, Message},
    settings::{Palette, Settings, TEXT_SCALES, parse_accent, readable_accent},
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
    network: setup::Network,
    demo: RefCell<DemoTransport>,
    messages: Rc<VecModel<MessageRow>>,
    chats: Rc<VecModel<ChatRow>>,
    search: RefCell<String>,
    settings: RefCell<Settings>,
    config: storage::Writer,
    settings_loaded: Cell<bool>,
    scope: RefCell<Option<String>>,
    auth: Arc<Mutex<Auth>>,
    worker: RefCell<Option<tdlib::Worker>>,
    live_ui: Arc<Mutex<live_ui::Projection>>,
    visible: RefCell<ReadReports>,
    notifications: notifications::Dispatcher,
    capture: RefCell<syntragram_core::capture::CaptureController<WindowCapture>>,
}

#[derive(Default)]
struct ReadReports {
    chat: i64,
    pending: BTreeSet<i64>,
    reported: BTreeSet<i64>,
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

    fn live_action(&self, ui: &MainWindow, action: live::Action) -> bool {
        let changes_attachment_context = matches!(
            &action,
            live::Action::Show(false)
                | live::Action::Open(_)
                | live::Action::OpenAccountChat { .. }
                | live::Action::OpenContact { .. }
                | live::Action::ForumTopics(_)
                | live::Action::ForumSelect(_, _)
                | live::Action::SearchOpen(_, true)
                | live::Action::ChatDetails(_, true)
                | live::Action::OpenRecovery
        );
        if changes_attachment_context {
            file_picker::reset(ui);
        }
        let sent = !ui.get_auth_busy()
            && self
                .worker
                .borrow()
                .as_ref()
                .is_some_and(|worker| worker.send(tdlib::Command::Live(action)));
        if !sent {
            ui.global::<LiveUi>()
                .set_notice("The Telegram worker is busy or unavailable.".into());
        }
        sent
    }

    fn select_scope(&self, scope: Option<String>) {
        if *self.scope.borrow() != scope {
            self.settings_loaded.set(false);
            self.notifications.preferences(false, false);
            self.scope.replace(scope.clone());
            self.config.select(scope);
        }
    }

    fn start_session(&self, ui: &MainWindow, startup: profiles::Startup) -> bool {
        if ui.get_auth_started() || ui.get_restart_required() || ui.get_setup_running() {
            return false;
        }
        file_picker::reset(ui);
        hide_qr(ui);
        self.worker.borrow_mut().take();
        self.notifications.invalidate();
        let scope = match &startup {
            profiles::Startup::Temporary | profiles::Startup::TemporaryQr => None,
            profiles::Startup::Profile { alias, .. } => Some(alias.clone()),
        };
        let weak = ui.as_weak();
        let latest = Arc::new(Mutex::new(None));
        let auth = Arc::clone(&self.auth);
        let projection = Arc::clone(&self.live_ui);
        match tdlib::Worker::start(
            self.network,
            startup,
            ui.get_runtime_path().to_string(),
            ui.get_message_search_cache(),
            self.notifications.clone(),
            move |view| {
                let must_schedule = latest.lock().expect("view lock").replace(view).is_none();
                if must_schedule {
                    let latest = Arc::clone(&latest);
                    let auth = Arc::clone(&auth);
                    let projection = Arc::clone(&projection);
                    let _ = weak.upgrade_in_event_loop(move |ui| {
                        let view = latest.lock().expect("view lock").take();
                        if let Some(view) = view {
                            update_auth(&ui, &auth, &projection, view);
                        }
                    });
                }
            },
        ) {
            Ok(worker) => {
                worker.set_streamer(ui.get_capture_state() != 0);
                self.worker.replace(Some(worker));
                self.select_scope(scope.clone());
                ui.set_active_profile(scope.unwrap_or_else(|| "Temporary".into()).into());
                ui.set_auth_started(true);
                ui.set_message_search_cache(false);
                update_auth(ui, &self.auth, &self.live_ui, tdlib::View::default());
                true
            }
            Err(_) => {
                ui.set_auth_status("The Telegram worker could not start.".into());
                false
            }
        }
    }

    fn change_settings(&self, ui: &MainWindow, change: impl FnOnce(&mut Settings)) {
        if !self.settings_loaded.get() {
            ui.set_status("Loading settings. Try again in a moment.".into());
            return;
        }
        let mut settings = self.settings.borrow_mut();
        change(&mut settings);
        self.apply_settings(ui, &settings);
        self.config
            .save(self.scope.borrow().clone(), settings.clone());
        ui.set_status("".into());
    }
}

impl Application {
    fn apply_settings(&self, ui: &MainWindow, settings: &Settings) {
        apply_settings(ui, settings);
        self.notifications.preferences(
            settings.desktop_notifications,
            settings.notification_previews,
        );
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
        theme.set_requested_accent(Color::from_rgb_u8(r, g, b));
        let backgrounds = [canvas, rail, panel, surface, selected]
            .map(|color| [color.red(), color.green(), color.blue()]);
        let [r, g, b] =
            readable_accent([r, g, b], &backgrounds, settings.palette == Palette::Light);
        theme.set_accent(Color::from_rgb_u8(r, g, b));
    }
    theme.set_text_scale(f32::from(settings.text_scale) / 100.0);
    ui.set_scale_percent(i32::from(settings.text_scale));
    ui.set_palette(index);
    ui.set_accent_input(settings.accent.clone().into());
    ui.set_compact(settings.compact);
    ui.set_details(settings.details);
    ui.set_shortcut_f10(settings.shortcut_f10);
    ui.set_desktop_notifications(settings.desktop_notifications);
    ui.set_notification_previews(settings.notification_previews);
}

fn hide_qr(ui: &MainWindow) {
    ui.set_qr_visible(false);
    ui.set_qr_image(slint::Image::default());
}

fn update_auth(
    ui: &MainWindow,
    auth: &Mutex<Auth>,
    projection: &Mutex<live_ui::Projection>,
    view: tdlib::View,
) {
    live_ui::render(ui, projection, view.live, view.auth == Auth::Ready);
    let previous = std::mem::replace(&mut *auth.lock().expect("auth lock"), view.auth);
    let email_revision = view
        .email_revision
        .map_or_else(String::new, |revision| revision.to_string());
    if previous != view.auth || ui.get_auth_email_revision().as_str() != email_revision {
        ui.set_auth_draft("".into());
    }
    ui.set_auth_email(view.auth.is_email());
    ui.set_auth_email_revision(email_revision.into());
    ui.set_auth_status(view.status.into());
    ui.set_restart_required(view.restart_required);
    if view.auth == Auth::Closed {
        ui.set_auth_started(false);
        ui.set_active_profile("".into());
        ui.set_logout_confirm(false);
    }
    ui.set_connection(view.connection.into());
    ui.set_auth_busy(view.busy || view.auth == Auth::Closing);
    ui.set_auth_ready(view.auth == Auth::Ready);
    ui.set_qr_can_request(view.auth == Auth::Phone && view.qr_available);
    ui.set_qr_in_progress(view.auth == Auth::Qr);
    if let Some(frame) = view.qr.filter(|frame| {
        view.auth == Auth::Qr
            && ui.get_capture_state() == 0
            && frame.visible(std::time::Instant::now())
    }) {
        let image = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(
            &frame.rgb, frame.side, frame.side,
        );
        ui.set_qr_image(slint::Image::from_rgb8(image));
        ui.set_qr_visible(true);
    } else {
        hide_qr(ui);
    }
    if view.auth == Auth::Ready {
        ui.set_profile_create(false);
    }
    ui.set_auth_secret(view.auth.is_email() || matches!(view.auth, Auth::Code | Auth::Password));
    ui.set_auth_label(
        match view.auth {
            Auth::Phone => "Phone number with country code",
            Auth::EmailAddress => "Email address",
            Auth::EmailCode => "Email verification code",
            Auth::Code => "Telegram code",
            Auth::Password => "Two-step verification password",
            _ => "",
        }
        .into(),
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1).peekable();
    if arguments
        .peek()
        .is_some_and(|arg| arg == "--preflight-tdlib")
    {
        arguments.next();
        let usage = "Usage: syntragram --preflight-tdlib [/absolute/path/to/libtdjson.so]";
        let path = match arguments.next() {
            Some(path) => path
                .into_string()
                .ok()
                .filter(|path| !path.is_empty())
                .ok_or(usage)?,
            None => String::new(),
        };
        if arguments.next().is_some() {
            return Err(usage.into());
        }
        tdlib::offline_preflight(&path)?;
        println!(
            "TDLib {}: pinned source revision and local JSON text parser verified offline.",
            syntragram_core::telegram::VERSION
        );
        return Ok(());
    }
    let network = setup::Network::parse(arguments)?;
    let ui = MainWindow::new()?;
    ui.set_test_network(network.is_test());
    ui.set_qr_platform_supported(qr_login::PLATFORM_SUPPORTED);
    ui.global::<LiveUi>()
        .set_file_picker_supported(file_picker::SUPPORTED);
    if cfg!(windows) {
        ui.global::<LiveUi>().set_code_font("Consolas".into());
    } else if cfg!(target_os = "macos") {
        ui.global::<LiveUi>().set_code_font("Menlo".into());
    }
    let (id_status, hash_status) = setup::Credentials::from_launcher(network).labels(network);
    ui.set_api_id_status(id_status.into());
    ui.set_api_hash_status(hash_status.into());
    let (writer, updates) = storage::Writer::new(network);
    let app = Rc::new(Application {
        network,
        demo: RefCell::default(),
        messages: Rc::new(VecModel::default()),
        chats: Rc::new(VecModel::default()),
        search: RefCell::default(),
        settings: RefCell::default(),
        config: writer,
        settings_loaded: Cell::new(false),
        scope: RefCell::default(),
        auth: Arc::new(Mutex::new(Auth::Starting)),
        worker: RefCell::default(),
        live_ui: Arc::default(),
        visible: RefCell::default(),
        notifications: notifications::Dispatcher::new(),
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
                if !ui.get_auth_started() && app.scope.borrow().is_some() {
                    app.select_scope(None);
                    app.config.refresh_profiles();
                }
                let notifications_status = app.notifications.status();
                if ui.get_notifications_status() != notifications_status {
                    ui.set_notifications_status(notifications_status.into());
                }
                while let Ok(update) = updates.try_recv() {
                    match update {
                        storage::Update::Loaded(scope, settings, warning)
                            if scope == *app.scope.borrow() =>
                        {
                            app.apply_settings(&ui, &settings);
                            app.settings.replace(settings);
                            app.settings_loaded.set(true);
                            ui.set_status(warning.into());
                        }
                        storage::Update::SaveFailed(scope) if scope == *app.scope.borrow() => {
                            ui.set_status("Settings could not be saved.".into())
                        }
                        storage::Update::Profiles(names) => {
                            ui.set_saved_profiles(ModelRc::new(VecModel::from(
                                names
                                    .into_iter()
                                    .map(slint::SharedString::from)
                                    .collect::<Vec<_>>(),
                            )));
                        }
                        _ => {}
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
    connect!(on_pick_scale, |app, ui, scale| {
        if let Ok(scale) = u16::try_from(scale)
            && TEXT_SCALES.contains(&scale)
        {
            app.change_settings(&ui, |settings| settings.text_scale = scale);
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
        app.change_settings(&ui, Settings::reset_appearance);
    });
    connect!(on_toggle_notifications, |app, ui| {
        app.change_settings(&ui, |settings| {
            settings.desktop_notifications = !settings.desktop_notifications
        });
    });
    connect!(on_toggle_notification_previews, |app, ui| {
        app.change_settings(&ui, |settings| {
            settings.notification_previews = !settings.notification_previews
        });
    });
    connect!(on_toggle_capture, |app, ui| {
        hide_qr(&ui);
        if ui.get_auth_email() {
            ui.set_auth_draft("".into());
        }
        live_ui::clear_public_lookup(&ui.global::<LiveUi>());
        live_ui::clear_invite(&ui.global::<LiveUi>());
        live_ui::clear_find(&ui.global::<LiveUi>());
        live_ui::clear_details(&ui.global::<LiveUi>());
        live_ui::clear_group(&ui.global::<LiveUi>());
        live_ui::clear_folder(&ui.global::<LiveUi>());
        file_picker::invalidate(&ui.global::<LiveUi>());
        app.notifications.streamer(true);
        if let Some(worker) = app.worker.borrow().as_ref() {
            worker.set_streamer(true);
        }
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
        app.notifications.streamer(state != 0);
        if let Some(worker) = app.worker.borrow().as_ref() {
            worker.set_streamer(state != 0);
        }
        ui.set_capture_state(state);
        ui.global::<LiveUi>().set_public_streamer(state != 0);
        ui.global::<LiveUi>().set_file_picker_streamer(state != 0);
        ui.set_capture_status(badge.into());
        ui.set_status(warning.into());
    });
    let shortcut_ui = ui.as_weak();
    let notification_focus = app.notifications.clone();
    let focus_app = Rc::downgrade(&app);
    let mut shortcut_modifiers = slint::winit_030::winit::keyboard::ModifiersState::empty();
    ui.window().on_winit_window_event(move |_, event| {
        use slint::winit_030::{
            EventResult,
            winit::{
                event::{ElementState, WindowEvent},
                keyboard::{Key, NamedKey},
            },
        };
        match event {
            WindowEvent::ModifiersChanged(modifiers) => shortcut_modifiers = modifiers.state(),
            WindowEvent::Focused(focused) => {
                notification_focus.focused(*focused);
                if let Some(app) = focus_app.upgrade()
                    && let Some(worker) = app.worker.borrow().as_ref()
                {
                    let live = shortcut_ui.upgrade().is_some_and(|ui| ui.get_page() == 3);
                    worker.recording_focus(*focused && live);
                }
                if !focused {
                    shortcut_modifiers = Default::default();
                }
            }
            _ => {}
        }
        if let WindowEvent::KeyboardInput { event, .. } = event
            && event.state == ElementState::Pressed
            && !event.repeat
            && let Some(ui) = shortcut_ui.upgrade()
        {
            let key = if ui.get_shortcut_f10() {
                NamedKey::F10
            } else {
                NamedKey::F9
            };
            if event.logical_key == Key::Named(key) {
                ui.invoke_toggle_capture();
                return EventResult::PreventDefault;
            }
            let control_only = shortcut_modifiers.control_key()
                && !shortcut_modifiers.shift_key()
                && !shortcut_modifiers.alt_key()
                && !shortcut_modifiers.super_key();
            if control_only && event.logical_key == Key::Character(",".into()) {
                ui.invoke_open_appearance();
                return EventResult::PreventDefault;
            }
            if ui.get_page() == 1 && event.logical_key == Key::Named(NamedKey::Escape) {
                ui.invoke_close_appearance();
                return EventResult::PreventDefault;
            }
            let pane = ui.global::<LiveUi>();
            if ui.get_page() == 3 && !pane.get_chat().is_empty() {
                if pane.get_forward_open() && event.logical_key == Key::Named(NamedKey::Escape) {
                    pane.invoke_close_forward();
                    return EventResult::PreventDefault;
                }
                if !pane.get_send_photo_token().is_empty()
                    && event.logical_key == Key::Named(NamedKey::Escape)
                {
                    pane.invoke_cancel_transfer();
                    return EventResult::PreventDefault;
                }
                if pane.get_image_open() && event.logical_key == Key::Named(NamedKey::Escape) {
                    pane.invoke_close_image();
                    return EventResult::PreventDefault;
                }
                if pane.get_finding() && event.logical_key == Key::Named(NamedKey::Escape) {
                    if pane.get_find_pin() || pane.get_find_target().is_empty() {
                        pane.invoke_find_open(false);
                    } else {
                        pane.invoke_find_back();
                    }
                    return EventResult::PreventDefault;
                }
                if control_only && let Key::Character(character) = &event.logical_key {
                    let handled = match character.as_str().to_ascii_lowercase().as_str() {
                        "f" => {
                            if pane.get_finding() {
                                ui.invoke_focus_live_find();
                            } else {
                                pane.invoke_find_open(true);
                            }
                            true
                        }
                        "r" => ui.invoke_reply_live_selection(),
                        "e" => ui.invoke_edit_live_selection(),
                        _ => false,
                    };
                    if handled {
                        return EventResult::PreventDefault;
                    }
                }
            }
        }
        EventResult::Propagate
    });
    ui.on_minimize_private({
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.window().set_minimized(true);
            }
        }
    });
    connect!(on_check_setup, |_app, ui| {
        if !ui.get_setup_running() && !ui.get_auth_started() && !ui.get_restart_required() {
            let weak = ui.as_weak();
            let path = ui.get_runtime_path().to_string();
            ui.set_setup_running(true);
            ui.set_runtime_status("Checking the TDLib JSON interface and version…".into());
            if std::thread::Builder::new()
                .name("tdlib-setup".into())
                .spawn(move || {
                    let status = tdlib::check_runtime(&path);
                    let _ = weak.upgrade_in_event_loop(move |ui| {
                        ui.set_runtime_status(status.into());
                        ui.set_setup_running(false);
                    });
                })
                .is_err()
            {
                ui.set_setup_running(false);
                ui.set_runtime_status("Could not start the runtime check. Try again.".into());
            }
        }
    });
    connect!(on_connect_telegram, |app, ui| {
        app.start_session(&ui, profiles::Startup::Temporary);
    });
    connect!(
        on_connect_profile,
        |app, ui, alias, key, confirm_key, create| {
            let mode = if create {
                profiles::Mode::Create
            } else {
                profiles::Mode::Open
            };
            match profiles::Startup::named(alias.as_str(), key.as_str(), confirm_key.as_str(), mode)
            {
                Ok(startup) => app.start_session(&ui, startup),
                Err(message) => {
                    ui.set_auth_status(message.into());
                    false
                }
            }
        }
    );
    connect!(on_begin_qr_auth, |app, ui| {
        if ui.get_capture_state() == 0 {
            app.start_session(&ui, profiles::Startup::TemporaryQr);
        }
    });
    connect!(on_request_qr, |app, ui| {
        if ui.get_qr_can_request() && !ui.get_auth_busy() && ui.get_capture_state() == 0 {
            if app
                .worker
                .borrow()
                .as_ref()
                .is_some_and(tdlib::Worker::request_qr)
            {
                ui.set_auth_busy(true);
                ui.set_auth_status("Waiting for Telegram to create a QR code…".into());
            } else {
                ui.set_auth_status(
                    "QR sign-in is unavailable right now. Try again shortly.".into(),
                );
            }
        }
    });
    connect!(on_disconnect, |app, ui| {
        if let Some(worker) = app.worker.borrow().as_ref() {
            app.notifications.invalidate();
            file_picker::reset(&ui);
            hide_qr(&ui);
            ui.set_auth_draft("".into());
            ui.set_auth_email_revision("".into());
            worker.disconnect();
            ui.set_auth_busy(true);
            ui.set_auth_status("Disconnecting and releasing local data…".into());
        }
    });
    connect!(on_submit_auth, |app, ui, input| {
        if ui.get_auth_busy() {
            return false;
        }
        let state = *app.auth.lock().expect("auth lock");
        let sent = app.worker.borrow().as_ref().is_some_and(|worker| {
            if state.is_email() {
                ui.get_capture_state() == 0
                    && ui.get_auth_email_revision().parse().is_ok_and(|revision| {
                        worker.submit_email(state, revision, input.to_string())
                    })
            } else {
                worker.send(tdlib::Command::Credential {
                    state,
                    input: input.to_string(),
                })
            }
        });
        if sent {
            ui.set_auth_busy(true);
        } else {
            ui.set_auth_status("Telegram input is unavailable right now.".into());
        }
        sent
    });
    connect!(on_logout, |app, ui| {
        if app
            .worker
            .borrow()
            .as_ref()
            .is_some_and(|worker| worker.send(tdlib::Command::Logout))
        {
            ui.set_auth_busy(true);
            file_picker::reset(&ui);
            ui.set_auth_status("Waiting for Telegram to confirm logout…".into());
        } else {
            ui.set_auth_status("Could not queue logout. Try again shortly.".into());
        }
    });
    connect!(on_live_page, |app, ui, shown| {
        *app.visible.borrow_mut() = ReadReports::default();
        if !shown && let Some(worker) = app.worker.borrow().as_ref() {
            worker.recording_focus(false);
        }
        app.live_action(&ui, live::Action::Show(shown));
    });
    let read_timer = register_live_actions(&ui, &app);
    let close_app = Rc::downgrade(&app);
    ui.window().on_close_requested(move || {
        if let Some(app) = close_app.upgrade() {
            app.notifications.preferences(false, false);
            if let Some(worker) = app.worker.borrow().as_ref() {
                worker.recording_focus(false);
            }
        }
        slint::CloseRequestResponse::HideWindow
    });
    let result = ui.run();
    if result.is_ok() || ui.hide().is_ok() {
        app.capture.borrow_mut().restore();
    }
    read_timer.stop();
    app.worker.borrow_mut().take();
    result?;
    Ok(())
}

fn register_live_actions(ui: &MainWindow, app: &Rc<Application>) -> slint::Timer {
    use live::Action;
    use live_ui::key;

    macro_rules! live_callback {
        ($callback:ident, |$owner:ident, $window:ident, $pane:ident $(, $arg:ident)*| $body:block) => {{
            let state = Rc::clone(app);
            let weak = ui.as_weak();
            ui.global::<LiveUi>().$callback(move |$($arg),*| {
                let $window = weak.upgrade().expect("callback belongs to this window");
                let $owner = &state;
                let $pane = $window.global::<LiveUi>();
                $body
            });
        }};
    }
    live_callback!(on_open, |app, ui, _pane, chat| {
        app.live_action(&ui, Action::Open(key(chat)));
    });
    live_callback!(on_search, |app, _ui, pane, query| {
        if let Some(worker) = app.worker.borrow().as_ref() {
            let revision = app
                .live_ui
                .lock()
                .expect("live projection lock")
                .begin_catalog_filter();
            pane.set_catalog_pending(true);
            worker.filter_catalog(revision, query.chars().take(160).collect());
        }
    });
    live_callback!(on_search_account, |app, ui, pane| {
        if !pane.get_catalog_pending() {
            let revision = app
                .live_ui
                .lock()
                .expect("live projection lock")
                .catalog_revision();
            app.live_action(
                &ui,
                Action::SearchAccount {
                    revision,
                    query: pane.get_catalog_input().chars().take(161).collect(),
                },
            );
        }
    });
    live_callback!(on_invite_open_panel, |app, ui, _pane| {
        if ui.get_capture_state() == 0 {
            app.live_action(&ui, Action::Invite(invite::Action::Open));
        }
    });
    live_callback!(on_invite_close_panel, |app, ui, pane| {
        live_ui::clear_invite(&pane);
        app.live_action(&ui, Action::Invite(invite::Action::Close));
    });
    live_callback!(on_invite_edit, |app, ui, _pane, revision| {
        app.live_action(&ui, Action::Invite(invite::Action::Edit(revision)));
    });
    live_callback!(on_invite_review, |app, ui, pane, revision| {
        if ui.get_capture_state() == 0 {
            let input = pane.get_invite_input();
            let link = invite::Link::parse(input.as_str());
            if app.live_action(&ui, Action::Invite(invite::Action::Review(revision, link))) {
                pane.set_invite_input("".into());
            } else {
                pane.set_invite_result_revision(revision);
                pane.set_invite_status("Telegram is busy. Try reviewing again.".into());
            }
        } else {
            pane.set_invite_input("".into());
        }
    });
    live_callback!(on_invite_accept, |app, ui, _pane, revision| {
        if ui.get_capture_state() == 0 {
            app.live_action(&ui, Action::Invite(invite::Action::Accept(revision)));
        }
    });
    live_callback!(on_public_open_panel, |app, ui, _pane| {
        if ui.get_capture_state() == 0 {
            app.live_action(&ui, Action::PublicSearch(public_search::Action::Open));
        }
    });
    live_callback!(on_public_close_panel, |app, ui, _pane| {
        app.live_action(&ui, Action::PublicSearch(public_search::Action::Close));
    });
    live_callback!(on_public_edit, |app, ui, _pane, revision| {
        app.live_action(
            &ui,
            Action::PublicSearch(public_search::Action::Edit(revision)),
        );
    });
    live_callback!(on_public_lookup, |app, ui, _pane, revision, input| {
        if ui.get_capture_state() == 0 {
            app.live_action(
                &ui,
                Action::PublicSearch(public_search::Action::Lookup {
                    revision,
                    input: if input.len() <= 80 {
                        input.to_string()
                    } else {
                        String::new()
                    },
                }),
            );
        }
    });
    live_callback!(on_public_discover, |app, ui, _pane, revision, input| {
        if ui.get_capture_state() == 0 {
            app.live_action(
                &ui,
                Action::PublicSearch(public_search::Action::Discover {
                    revision,
                    input: if input.len() <= 128 {
                        input.to_string()
                    } else {
                        String::new()
                    },
                }),
            );
        }
    });
    live_callback!(
        on_public_select,
        |app, ui, _pane, revision, next_revision, chat| {
            if ui.get_capture_state() == 0
                && let Ok(chat) = chat.parse()
            {
                app.live_action(
                    &ui,
                    Action::PublicSearch(public_search::Action::Select {
                        revision,
                        next_revision,
                        chat,
                    }),
                );
            }
        }
    );
    live_callback!(
        on_public_change_membership,
        |app, ui, _pane, revision, confirm| {
            if ui.get_capture_state() == 0 {
                app.live_action(&ui, Action::PublicMembership { revision, confirm });
            }
        }
    );
    live_callback!(on_public_cancel_membership, |app, ui, _pane, revision| {
        app.live_action(&ui, Action::CancelPublicMembership(revision));
    });
    live_callback!(on_public_preview, |app, ui, _pane, revision| {
        if ui.get_capture_state() == 0 {
            app.live_action(
                &ui,
                Action::PublicSearch(public_search::Action::Preview(revision)),
            );
        }
    });
    live_callback!(on_close_account_search, |app, ui, _pane| {
        app.live_action(&ui, Action::CloseAccountSearch);
    });
    live_callback!(on_open_account_chat, |app, ui, pane, chat| {
        if !pane.get_catalog_pending()
            && let Ok(token) = pane.get_account_search_token().parse()
        {
            app.live_action(
                &ui,
                Action::OpenAccountChat {
                    token,
                    chat: key(chat),
                },
            );
        }
    });
    live_callback!(on_folder_start, |app, ui, pane| {
        app.visible.borrow_mut().pending.clear();
        app.live_action(
            &ui,
            Action::FolderCreate(folder_create::Action::Open(key(pane.get_chat()))),
        );
    });
    live_callback!(on_folder_review, |app, ui, pane, name| {
        if let Ok(token) = pane.get_folder_create_token().parse() {
            app.live_action(
                &ui,
                Action::FolderCreate(folder_create::Action::Review(token, name.to_string())),
            );
        }
    });
    live_callback!(on_folder_confirm, |app, ui, pane| {
        if let Ok(token) = pane.get_folder_create_token().parse() {
            app.live_action(
                &ui,
                Action::FolderCreate(folder_create::Action::Confirm(token)),
            );
        }
    });
    live_callback!(on_folder_close, |app, ui, pane| {
        if let Ok(token) = pane.get_folder_create_token().parse() {
            app.live_action(
                &ui,
                Action::FolderCreate(folder_create::Action::Close(token)),
            );
        }
    });
    live_callback!(on_group_start, |app, ui, _pane| {
        app.visible.borrow_mut().pending.clear();
        app.live_action(&ui, Action::Group(group_create::Action::Open));
    });
    live_callback!(on_review_member_removal, |app, ui, pane, user, roster| {
        if let Ok(roster) = roster.parse() {
            app.live_action(
                &ui,
                Action::RemoveMember(member_remove::Action::Review {
                    chat: key(pane.get_chat()),
                    roster,
                    user: key(user),
                }),
            );
        }
    });
    live_callback!(on_cancel_member_removal, |app, ui, pane| {
        if let Ok(token) = pane.get_member_removal_token().parse() {
            app.live_action(
                &ui,
                Action::RemoveMember(member_remove::Action::Cancel(token)),
            );
        }
    });
    live_callback!(on_confirm_member_removal, |app, ui, pane| {
        if let Ok(token) = pane.get_member_removal_token().parse() {
            app.live_action(
                &ui,
                Action::RemoveMember(member_remove::Action::Confirm(token)),
            );
        }
    });
    live_callback!(on_add_members, |app, ui, pane| {
        app.visible.borrow_mut().pending.clear();
        app.live_action(
            &ui,
            Action::Group(group_create::Action::OpenAdd(key(pane.get_chat()))),
        );
    });
    live_callback!(on_group_close, |app, ui, _pane| {
        app.live_action(&ui, Action::Group(group_create::Action::Close));
    });
    live_callback!(on_group_select, |app, ui, pane, user| {
        if !pane.get_contact_query_dirty()
            && !pane.get_contacts_busy()
            && let (Ok(contacts), Ok(revision)) = (
                pane.get_contacts_token().parse(),
                pane.get_group_revision().parse(),
            )
        {
            app.live_action(
                &ui,
                Action::Group(group_create::Action::Select {
                    contacts,
                    revision,
                    user: key(user),
                }),
            );
        }
    });
    live_callback!(on_group_remove, |app, ui, pane, user| {
        if let Ok(revision) = pane.get_group_revision().parse() {
            app.live_action(
                &ui,
                Action::Group(group_create::Action::Remove {
                    revision,
                    user: key(user),
                }),
            );
        }
    });
    live_callback!(on_group_review, |app, ui, pane, title| {
        if let Ok(revision) = pane.get_group_revision().parse() {
            let title = title.chars().take(129).collect();
            app.live_action(
                &ui,
                Action::Group(group_create::Action::Review { revision, title }),
            );
        }
    });
    live_callback!(on_group_edit, |app, ui, pane| {
        if let Ok(revision) = pane.get_group_revision().parse() {
            app.live_action(&ui, Action::Group(group_create::Action::Edit(revision)));
        }
    });
    live_callback!(on_group_confirm, |app, ui, pane| {
        if let Ok(revision) = pane.get_group_revision().parse() {
            app.live_action(&ui, Action::Group(group_create::Action::Confirm(revision)));
        }
    });
    live_callback!(on_show_contacts, |app, ui, _pane, open| {
        app.live_action(&ui, Action::ShowContacts(open));
    });
    live_callback!(on_find_contacts, |app, ui, pane| {
        if pane.get_contacts_open() && !pane.get_contacts_busy() {
            let query = pane
                .get_contact_query()
                .as_str()
                .trim()
                .chars()
                .take(contacts::QUERY_LIMIT + 1)
                .collect();
            if app.live_action(&ui, Action::FindContacts(query)) {
                pane.set_contact_query_dirty(true);
                pane.set_contacts_busy(true);
            }
        }
    });
    live_callback!(on_open_contact, |app, ui, pane, user| {
        if !pane.get_contact_query_dirty()
            && !pane.get_contacts_busy()
            && let Ok(token) = pane.get_contacts_token().parse()
            && app.live_action(
                &ui,
                Action::OpenContact {
                    token,
                    user: key(user),
                },
            )
        {
            pane.set_contacts_busy(true);
        }
    });
    live_callback!(on_catalog_unread, |app, ui, pane, chat, marked| {
        if !pane.get_catalog_pending()
            && let Some(list) = syntragram_core::live::List::from_key(pane.get_list_key())
        {
            let revision = app
                .live_ui
                .lock()
                .expect("live projection lock")
                .catalog_revision();
            app.live_action(
                &ui,
                Action::CatalogUnread {
                    chat: key(chat),
                    list,
                    revision,
                    marked,
                },
            );
        }
    });
    live_callback!(on_catalog_page, |app, ui, pane, next| {
        if !pane.get_catalog_pending()
            && let Some(list) = syntragram_core::live::List::from_key(pane.get_list_key())
        {
            let revision = app
                .live_ui
                .lock()
                .expect("live projection lock")
                .catalog_revision();
            app.live_action(
                &ui,
                Action::ChatPage {
                    next,
                    revision,
                    list,
                },
            );
        }
    });
    live_callback!(on_select_list, |app, ui, _pane, key| {
        if let Some(list) = syntragram_core::live::List::from_key(key) {
            app.live_action(&ui, Action::List(list));
        }
    });
    live_callback!(on_load_chats, |app, ui, _pane| {
        app.live_action(&ui, Action::LoadChats);
    });
    live_callback!(on_toggle_spoiler, |app, ui, _pane| {
        live_ui::toggle_spoiler(&ui, &app.live_ui);
    });
    live_callback!(on_forum_topics, |app, ui, pane| {
        app.live_action(&ui, Action::ForumTopics(key(pane.get_chat())));
    });
    live_callback!(on_forum_select, |app, ui, pane, topic| {
        app.live_action(&ui, Action::ForumSelect(key(pane.get_chat()), topic));
    });
    live_callback!(on_older, |app, ui, pane| {
        app.live_action(&ui, Action::Older(key(pane.get_chat())));
    });
    live_callback!(on_open_forward, |app, ui, pane| {
        app.live_action(
            &ui,
            Action::Forward(forwarding::Action::Open(forwarding::Source(
                key(pane.get_chat()),
                key(pane.get_selected()),
            ))),
        );
    });
    live_callback!(on_filter_forward, |app, ui, _pane, query| {
        app.live_action(
            &ui,
            Action::Forward(forwarding::Action::Filter(
                query.chars().take(100).collect(),
            )),
        );
    });
    live_callback!(on_choose_forward, |app, ui, _pane, destination| {
        app.live_action(
            &ui,
            Action::Forward(forwarding::Action::Choose(key(destination))),
        );
    });
    live_callback!(on_confirm_forward, |app, ui, pane| {
        let source = forwarding::Source(key(pane.get_chat()), key(pane.get_selected()));
        app.live_action(
            &ui,
            Action::Forward(forwarding::Action::Confirm(
                source,
                key(pane.get_forward_target()),
            )),
        );
    });
    live_callback!(on_close_forward, |app, ui, _pane| {
        app.live_action(&ui, Action::Forward(forwarding::Action::Close));
    });
    live_callback!(on_show_reactions, |app, ui, pane, open| {
        app.live_action(
            &ui,
            Action::Reactions(key(pane.get_chat()), key(pane.get_selected()), open),
        );
    });
    live_callback!(on_check_reactions, |app, ui, pane| {
        app.live_action(
            &ui,
            Action::CheckReactions(key(pane.get_chat()), key(pane.get_selected())),
        );
    });
    live_callback!(on_change_reaction, |app, ui, pane, emoji, add| {
        app.live_action(
            &ui,
            Action::React(
                key(pane.get_chat()),
                key(pane.get_selected()),
                emoji.chars().take(32).collect(),
                add,
            ),
        );
    });
    live_callback!(on_target, |app, ui, pane, message| {
        if let Some(destination) = live_ui::composer_destination(&pane) {
            app.live_action(&ui, Action::Target(destination, key(message)));
        }
    });
    live_callback!(on_draft_changed, |app, _ui, pane, text| {
        if let Some(destination) = live_ui::composer_destination(&pane)
            && app
                .worker
                .borrow()
                .as_ref()
                .is_some_and(|worker| !worker.record_draft(destination, text.as_str()))
        {
            pane.set_notice("This draft edit could not be queued for saving.".into());
        }
    });
    live_callback!(on_open_recovery, |app, ui, _pane| {
        app.live_action(&ui, Action::OpenRecovery);
    });
    live_callback!(on_resolve_recovery, |app, ui, pane, delivered| {
        if let Some(destination) = live_ui::composer_destination(&pane) {
            app.live_action(
                &ui,
                Action::ResolveRecovery {
                    destination,
                    delivered,
                },
            );
        }
    });
    live_callback!(on_write, |app, ui, pane| {
        if !pane.get_writing()
            && !pane.get_recovery_pending()
            && pane.get_send_photo_token().is_empty()
            && let Some(destination) = live_ui::composer_destination(&pane)
        {
            let token = app
                .live_ui
                .lock()
                .expect("live projection lock")
                .write_token();
            let text = pane.get_draft().to_string();
            if app.live_action(
                &ui,
                Action::Send {
                    token,
                    destination,
                    text: text.clone(),
                    reply: key(pane.get_reply()),
                    edit: key(pane.get_edit()),
                },
            ) {
                app.live_ui
                    .lock()
                    .expect("live projection lock")
                    .track_write(token, text);
                pane.set_writing(true);
            }
        }
    });
    live_callback!(on_delete, |app, ui, pane, revoke| {
        app.live_action(
            &ui,
            Action::Delete {
                chat: key(pane.get_chat()),
                message: key(pane.get_selected()),
                revoke,
            },
        );
    });
    live_callback!(on_mark_unread, |app, ui, pane, marked| {
        app.live_action(&ui, Action::Unread(key(pane.get_chat()), marked));
    });
    live_callback!(on_notification, |app, ui, pane, requested| {
        use syntragram_core::live::NotificationChange;
        let change = match requested {
            NotificationAction::Mute => NotificationChange::MuteEightHours,
            NotificationAction::Unmute => NotificationChange::Unmute,
            NotificationAction::MuteDefault => NotificationChange::DefaultMute,
            NotificationAction::HidePreviews => NotificationChange::HidePreviews,
            NotificationAction::PreviewDefault => NotificationChange::DefaultPreviews,
        };
        app.live_action(&ui, Action::Notify(key(pane.get_chat()), change));
    });
    live_callback!(on_pin, |app, ui, pane| {
        app.live_action(&ui, Action::Pin(key(pane.get_chat())));
    });
    live_callback!(on_refresh_pin, |app, ui, pane| {
        app.live_action(&ui, Action::RefreshPin(key(pane.get_chat())));
    });
    live_callback!(on_open_pin, |app, ui, pane| {
        app.visible.borrow_mut().pending.clear();
        app.live_action(
            &ui,
            Action::OpenPin(key(pane.get_chat()), key(pane.get_pin_message_target())),
        );
    });
    live_callback!(on_change_message_pin, |app, ui, pane, message, pinned| {
        app.live_action(
            &ui,
            Action::ChangePin {
                chat: key(pane.get_chat()),
                message: key(message),
                pinned,
            },
        );
    });
    live_callback!(on_move_chat, |app, ui, pane| {
        app.live_action(&ui, Action::Archive(key(pane.get_chat())));
    });
    live_callback!(on_chat_details, |app, ui, pane, open| {
        app.visible.borrow_mut().pending.clear();
        app.live_action(&ui, Action::ChatDetails(key(pane.get_chat()), open));
    });
    live_callback!(on_browse_members, |app, ui, pane| {
        app.live_action(&ui, Action::BrowseMembers(key(pane.get_chat())));
    });
    live_callback!(on_more_members, |app, ui, pane| {
        app.live_action(&ui, Action::MoreMembers(key(pane.get_chat())));
    });
    live_callback!(on_find_open, |app, ui, pane, open| {
        app.visible.borrow_mut().pending.clear();
        if let Some(destination) = live_ui::composer_destination(&pane) {
            app.live_action(&ui, Action::SearchOpen(destination, open));
        }
    });
    live_callback!(on_find_submit, |app, ui, pane, query, loaded| {
        if let Some(destination) = live_ui::composer_destination(&pane) {
            app.live_action(
                &ui,
                Action::SearchQuery(destination, query.to_string(), loaded),
            );
        }
    });
    live_callback!(on_find_older, |app, ui, pane| {
        if let Some(destination) = live_ui::composer_destination(&pane) {
            app.live_action(&ui, Action::SearchOlder(destination));
        }
    });
    live_callback!(on_find_hit, |app, ui, pane, message| {
        app.visible.borrow_mut().pending.clear();
        if let Some(destination) = live_ui::composer_destination(&pane) {
            app.live_action(&ui, Action::SearchHit(destination, key(message)));
        }
    });
    live_callback!(on_find_back, |app, ui, pane| {
        app.visible.borrow_mut().pending.clear();
        if let Some(destination) = live_ui::composer_destination(&pane) {
            app.live_action(&ui, Action::SearchBack(destination));
        }
    });
    live_callback!(on_browse_file, |_app, ui, _pane| {
        file_picker::browse(&ui);
    });
    live_callback!(on_attach, |app, ui, pane, path| {
        let Some(destination) = live_ui::composer_destination(&pane) else {
            return;
        };
        app.live_action(
            &ui,
            Action::Attach {
                destination,
                path: std::path::PathBuf::from(path.as_str()),
            },
        );
    });
    live_callback!(on_prepare_photo, |app, ui, pane, path| {
        let Some(destination) = live_ui::composer_destination(&pane) else {
            return;
        };
        app.live_action(
            &ui,
            Action::PreparePhoto {
                destination,
                path: std::path::PathBuf::from(path.as_str()),
            },
        );
    });
    live_callback!(on_prepare_video, |app, ui, pane, path| {
        let Some(destination) = live_ui::composer_destination(&pane) else {
            return;
        };
        app.live_action(
            &ui,
            Action::PrepareVideo {
                destination,
                path: std::path::PathBuf::from(path.as_str()),
            },
        );
    });
    live_callback!(on_record_voice, |app, ui, pane| {
        if pane.get_focused()
            && let Some(destination) = live_ui::composer_destination(&pane)
        {
            app.live_action(&ui, Action::RecordVoice(destination));
        }
    });
    live_callback!(on_stop_voice_recording, |app, ui, pane| {
        if let Some(destination) = live_ui::composer_destination(&pane) {
            app.live_action(&ui, Action::StopVoiceRecording(destination));
        }
    });
    live_callback!(on_prepare_audio, |app, ui, pane, path, voice| {
        if let Some(destination) = live_ui::composer_destination(&pane) {
            let kind = if voice {
                syntragram_core::live::AudioKind::Voice
            } else {
                syntragram_core::live::AudioKind::Track
            };
            app.live_action(
                &ui,
                Action::PrepareAudio {
                    destination,
                    kind,
                    path: std::path::PathBuf::from(path.as_str()),
                },
            );
        }
    });
    live_callback!(on_confirm_photo, |app, ui, pane| {
        if let Ok(token) = pane.get_send_photo_token().parse()
            && let Some(destination) = live_ui::composer_destination(&pane)
        {
            let caption = pane.get_send_photo_caption().to_string();
            let action = if !pane.get_send_document_name().is_empty() {
                Action::ConfirmDocument {
                    destination,
                    token,
                    caption,
                }
            } else if pane.get_send_audio_kind() != 0 {
                let kind = if pane.get_send_audio_kind() == 2 {
                    syntragram_core::live::AudioKind::Voice
                } else {
                    syntragram_core::live::AudioKind::Track
                };
                Action::ConfirmAudio {
                    destination,
                    kind,
                    token,
                    caption,
                }
            } else if pane.get_send_video_preview() {
                Action::ConfirmVideo {
                    destination,
                    token,
                    caption,
                }
            } else {
                Action::ConfirmPhoto {
                    destination,
                    token,
                    caption,
                }
            };
            app.live_action(&ui, action);
        }
    });
    live_callback!(on_download, |app, ui, pane, path| {
        app.live_action(
            &ui,
            Action::Download {
                key: transfer::MediaKey {
                    chat: key(pane.get_chat()),
                    topic: (pane.get_forum_topic() > 0).then(|| pane.get_forum_topic()),
                    message: key(pane.get_selected()),
                    file: key(pane.get_selected_file_id()),
                },
                path: std::path::PathBuf::from(path.as_str()),
            },
        );
    });
    live_callback!(on_audio_action, |app, ui, pane, pause| {
        let media = transfer::MediaKey {
            chat: key(pane.get_chat()),
            topic: None,
            message: key(pane.get_selected()),
            file: key(pane.get_selected_file_id()),
        };
        app.live_action(&ui, Action::Audio(media, pause));
    });
    live_callback!(on_stop_audio, |app, ui, _pane| {
        app.live_action(&ui, Action::StopAudio);
    });
    live_callback!(on_play_saved_video, |app, ui, pane| {
        app.live_action(
            &ui,
            Action::PlayVideo(transfer::MediaKey {
                chat: key(pane.get_chat()),
                topic: (pane.get_forum_topic() > 0).then(|| pane.get_forum_topic()),
                message: key(pane.get_selected()),
                file: key(pane.get_selected_file_id()),
            }),
        );
    });
    live_callback!(on_stop_saved_video, |app, ui, _pane| {
        app.live_action(&ui, Action::StopVideo);
    });
    live_callback!(on_view_image, |app, ui, pane| {
        app.live_action(
            &ui,
            Action::ViewImage(key(pane.get_chat()), key(pane.get_selected())),
        );
    });
    live_callback!(on_close_image, |app, ui, _pane| {
        app.live_action(&ui, Action::CloseImage);
    });
    live_callback!(on_cancel_transfer, |app, ui, _pane| {
        app.live_action(&ui, Action::CancelTransfer);
    });
    live_callback!(on_visible_message, |app, _ui, pane, message| {
        let chat = key(pane.get_chat());
        let message = key(message);
        if chat != 0 && message > 0 && pane.get_focused() {
            let mut visible = app.visible.borrow_mut();
            if visible.chat != chat {
                *visible = ReadReports {
                    chat,
                    ..ReadReports::default()
                };
            }
            if !visible.reported.contains(&message)
                && visible.pending.len() < syntragram_core::live::HISTORY_LIMIT
            {
                visible.pending.insert(message);
            }
        }
    });

    let read_timer = slint::Timer::default();
    let app = Rc::clone(app);
    let weak = ui.as_weak();
    read_timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(200),
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let pane = ui.global::<LiveUi>();
            let focused = ui.get_page() == 3
                && !ui.window().is_minimized()
                && ui
                    .window()
                    .with_winit_window(|window| window.has_focus())
                    .unwrap_or(false);
            pane.set_focused(focused);
            if let Some(worker) = app.worker.borrow().as_ref() {
                worker.recording_focus(focused);
            }
            if focused && !pane.get_folder_create_open() {
                pane.set_read_probe(pane.get_read_probe().wrapping_add(1));
            }
            let mut visible = app.visible.borrow_mut();
            if !focused || pane.get_folder_create_open() || visible.chat != key(pane.get_chat()) {
                visible.pending.clear();
            } else if !visible.pending.is_empty() {
                let batch: Vec<_> = visible
                    .pending
                    .iter()
                    .take(syntragram_core::live::HISTORY_PAGE)
                    .copied()
                    .collect();
                if app.live_action(&ui, Action::Viewed(visible.chat, batch.clone())) {
                    for id in batch {
                        visible.pending.remove(&id);
                        visible.reported.insert(id);
                    }
                    while visible.reported.len() > syntragram_core::live::HISTORY_LIMIT {
                        visible.reported.pop_first();
                    }
                }
            }
        },
    );
    read_timer
}
