//! The desktop control room.
//!
//! One process owns the gateway and the window. Closing the window minimises
//! it and the gateway keeps serving; the tray brings it back. The UI reads
//! `AppState` directly rather than going out through HTTP, so a number on
//! screen is the number the gateway is using.

pub mod model;
pub mod theme;
pub mod tray;
pub mod views;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{Align, Layout, RichText};

use crate::http::AppState;
use crate::telemetry::Event as TelemetryEvent;
use model::{Snapshot, TurnRow};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Models,
    Keys,
    Traffic,
    Sessions,
    Settings,
}

impl Tab {
    fn title(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::Models => "Models",
            Tab::Keys => "Keys",
            Tab::Traffic => "Traffic",
            Tab::Sessions => "Sessions",
            Tab::Settings => "Settings",
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Tab::Overview => "◉",
            Tab::Models => "▤",
            Tab::Keys => "⚿",
            Tab::Traffic => "⇅",
            Tab::Sessions => "❐",
            Tab::Settings => "⚙",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Tab::Overview => "Lane, accounts and what just happened",
            Tab::Models => "What this gateway is willing to serve",
            Tab::Keys => "Credentials and Theos balance",
            Tab::Traffic => "Every request, with the guard's decision",
            Tab::Sessions => "Transcripts replayed server-side",
            Tab::Settings => "Port, ceilings, background behaviour",
        }
    }

    fn all() -> [Tab; 6] {
        [
            Tab::Overview,
            Tab::Models,
            Tab::Keys,
            Tab::Traffic,
            Tab::Sessions,
            Tab::Settings,
        ]
    }
}

#[derive(Debug, Clone)]
pub enum Command {
    SetModel { id: String, enabled: Option<bool> },
    SetTier { free: bool, enabled: bool },
    AddKey { label: String, api_key: String },
    DeleteKey(String),
    VerifyKey(String),
    MoveServer { host: String, port: u16 },
    PatchSettings { context_cap: Option<u32>, output_cap: Option<u32>, memory_turns: Option<u32>, memory_sessions: Option<u32> },
    DeleteConversation(String),
    ClearConversations,
    RefreshCatalog,
    LoadConversation(String),
    Refresh,
}

#[derive(Clone)]
pub struct Toast {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

#[derive(Debug, Clone, Default)]
pub struct UiOptions {
    pub start_minimized: bool,
    pub screenshot: Option<PathBuf>,
}

pub fn run(state: Arc<AppState>, opts: UiOptions) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1240.0, 800.0])
            .with_min_inner_size([1000.0, 640.0])
            .with_title("deeplane")
            .with_visible(!opts.start_minimized),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "deeplane",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, state, opts)))),
    )
}

pub struct App {
    state: Arc<AppState>,
    tab: Tab,
    last_tab: Tab,
    tab_fade: f32,
    snapshot: Arc<Mutex<Snapshot>>,
    events: Arc<Mutex<VecDeque<TelemetryEvent>>>,
    toast: Arc<Mutex<Option<Toast>>>,
    turns: Arc<Mutex<Vec<TurnRow>>>,
    selected_conversation: Option<String>,
    cmd: tokio::sync::mpsc::UnboundedSender<Command>,
    tray: Option<tray::Tray>,
    tray_queue: Arc<Mutex<Vec<tray::TrayAction>>>,
    quitting: bool,
    pub search: String,
    pub tier_filter: TierFilter,
    pub form: FormState,
    screenshot: Option<PathBuf>,
    frames: u32,
    started_at: Instant,
    /// Last value seen per metric, used to flash a delta cue on change.
    pub seen: HashMap<&'static str, f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TierFilter {
    #[default]
    All,
    Free,
    Paid,
}

#[derive(Debug, Default)]
pub struct FormState {
    pub host: String,
    pub port: String,
    pub context_cap: String,
    pub output_cap: String,
    pub memory_turns: String,
    pub memory_sessions: String,
    pub key_label: String,
    pub key_value: String,
    pub start_minimized: bool,
    pub autostart: bool,
    pub form_loaded: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, state: Arc<AppState>, opts: UiOptions) -> Self {
        theme::install(&cc.egui_ctx);

        let snapshot = Arc::new(Mutex::new(Snapshot::default()));
        let events = Arc::new(Mutex::new(VecDeque::new()));
        let toast = Arc::new(Mutex::new(None));
        let turns = Arc::new(Mutex::new(Vec::new()));
        let tray_queue = Arc::new(Mutex::new(Vec::new()));
        let (cmd, rx) = tokio::sync::mpsc::unbounded_channel();

        let tray = match tray::Tray::create(crate::VERSION) {
            Some((tray, handles)) => {
                tray::Tray::install(handles, cc.egui_ctx.clone(), tray_queue.clone());
                Some(tray)
            }
            None => {
                tracing::warn!("tray icon unavailable; close will minimise instead");
                None
            }
        };

        spawn_refresh(cc.egui_ctx.clone(), state.clone(), snapshot.clone());
        spawn_events(cc.egui_ctx.clone(), state.clone(), events.clone());
        spawn_commands(state.clone(), rx, toast.clone(), turns.clone(), snapshot.clone());

        Self {
            state,
            tab: Tab::Overview,
            last_tab: Tab::Overview,
            tab_fade: 1.0,
            snapshot,
            events,
            toast,
            turns,
            selected_conversation: None,
            cmd,
            tray,
            tray_queue,
            quitting: false,
            search: String::new(),
            tier_filter: TierFilter::All,
            form: FormState {
                start_minimized: opts.start_minimized,
                ..Default::default()
            },
            screenshot: opts.screenshot,
            frames: 0,
            started_at: Instant::now(),
            seen: HashMap::new(),
        }
    }

    pub fn send(&self, command: Command) {
        let _ = self.cmd.send(command);
    }

    pub fn notify(&self, text: impl Into<String>, error: bool) {
        *self.toast.lock().unwrap() = Some(Toast {
            text: text.into(),
            error,
            at: Instant::now(),
        });
    }

    fn load_form_from(&mut self, snapshot: &Snapshot) {
        if self.form.form_loaded {
            return;
        }
        self.form.host = snapshot
            .addr
            .map(|addr| addr.ip().to_string())
            .unwrap_or_else(|| self.state.cfg.server.host.clone());
        self.form.port = snapshot
            .addr
            .map(|addr| addr.port().to_string())
            .unwrap_or_else(|| self.state.cfg.server.port.to_string());
        self.form.context_cap = snapshot.context_cap.to_string();
        self.form.output_cap = snapshot.output_cap.to_string();
        self.form.memory_turns = snapshot.memory_turns.to_string();
        self.form.memory_sessions = snapshot.memory_sessions.to_string();
        self.form.autostart = crate::autostart::enabled();
        self.form.start_minimized = crate::autostart::start_minimized_preference(&self.state);
        self.form.form_loaded = true;
    }

    fn drain_tray(&mut self, ctx: &egui::Context) {
        let actions: Vec<tray::TrayAction> = {
            let mut queue = self.tray_queue.lock().unwrap();
            queue.drain(..).collect()
        };
        for action in actions {
            match action {
                // The handler already restored the window; nothing to do.
                tray::TrayAction::Show => {}
                tray::TrayAction::CopyUrl => {
                    if let Some(addr) = self.snapshot.lock().unwrap().addr {
                        ctx.copy_text(format!("http://{addr}/v1"));
                        self.notify("Base URL copied to the clipboard", false);
                    } else {
                        self.notify("The listener is not running", true);
                    }
                }
                tray::TrayAction::Refresh => {
                    self.send(Command::RefreshCatalog);
                    self.send(Command::Refresh);
                }
                tray::TrayAction::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    fn chrome(&mut self, ctx: &egui::Context, snapshot: &Snapshot) {
        egui::SidePanel::left("nav")
            .exact_width(212.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(14, 18)),
            )
            .show(ctx, |ui| self.nav(ui, snapshot));

        egui::TopBottomPanel::top("top")
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(20, 12)),
            )
            .show(ctx, |ui| self.top_bar(ui, snapshot));

        egui::TopBottomPanel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(20, 6)),
            )
            .show(ctx, |ui| self.status_bar(ui, snapshot));
    }

    fn nav(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        // Brand: the ring from the tray icon, drawn, plus the wordmark.
        let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
        let centre = rect.center();
        let breath = theme::breath(ui.ctx());
        ui.painter()
            .circle_filled(centre, 10.0, theme::alpha(theme::ACCENT, 0.10 + breath * 0.08));
        ui.painter().circle_stroke(
            centre,
            7.0,
            egui::Stroke::new(2.0_f32, theme::ACCENT),
        );
        ui.painter()
            .circle_filled(centre, 2.5, theme::alpha(theme::TEXT, 0.9));
        ui.horizontal(|ui| {
            ui.add_space(26.0);
            ui.label(
                RichText::new("deeplane")
                    .size(16.0)
                    .color(theme::TEXT)
                    .strong(),
            );
        });
        ui.add_space(-18.0);
        ui.horizontal(|ui| {
            ui.add_space(26.0);
            ui.label(theme::label(format!("v{}", crate::VERSION)));
        });
        ui.add_space(theme::S5);

        for tab in Tab::all() {
            let selected = self.tab == tab;
            let heat = ui
                .ctx()
                .animate_bool_with_time(egui::Id::new(("nav", tab.title())), selected, theme::MED);
            let width = ui.available_width();
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(width, 34.0), egui::Sense::click());
            let hover = ui
                .ctx()
                .animate_bool_with_time(egui::Id::new(("navhover", tab.title())), response.hovered() && !selected, theme::FAST);

            if heat > 0.01 || hover > 0.01 {
                let fill = if heat > 0.01 {
                    theme::mix(theme::alpha(theme::ACCENT, 0.10), theme::ACCENT_SOFT, heat)
                } else {
                    theme::alpha(theme::PANEL_HI, hover)
                };
                ui.painter().rect_filled(rect, egui::CornerRadius::same(7), fill);
            }
            if heat > 0.01 {
                let bar = egui::Rect::from_min_size(
                    rect.left_top() + egui::vec2(0.0, 7.0),
                    egui::vec2(2.0 + heat, 20.0),
                );
                ui.painter()
                    .rect_filled(bar, egui::CornerRadius::same(2), theme::ACCENT);
            }

            let text_color = theme::mix(theme::TEXT_DIM, theme::TEXT, heat.max(hover * 0.7));
            ui.painter().text(
                rect.left_center() + egui::vec2(14.0, 0.0),
                egui::Align2::LEFT_CENTER,
                tab.glyph(),
                egui::FontId::new(theme::BODY, egui::FontFamily::Proportional),
                theme::mix(text_color, theme::ACCENT, heat * 0.8),
            );
            ui.painter().text(
                rect.left_center() + egui::vec2(38.0, 0.0),
                egui::Align2::LEFT_CENTER,
                tab.title(),
                egui::FontId::new(theme::BODY, egui::FontFamily::Proportional),
                text_color,
            );
            if response.clicked() {
                self.tab = tab;
            }
            ui.add_space(2.0);
        }

        ui.add_space(theme::S4);
        theme::hairline(ui);
        ui.add_space(theme::S3);

        let served = snapshot.models.iter().filter(|m| m.enabled).count();
        let hidden = snapshot.models.len().saturating_sub(served);
        ui.label(theme::caps("Serving"));
        ui.add_space(theme::S1);
        ui.horizontal(|ui| {
            ui.label(theme::metric(format!("{served}")));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if hidden > 0 {
                    ui.label(theme::label(format!("{hidden} off")));
                }
            });
        });
        ui.label(theme::label(format!(
            "of {} discovered",
            snapshot.catalog_models
        )));

        ui.add_space(theme::S3);
        ui.label(theme::caps("Endpoint"));
        ui.add_space(theme::S1);
        match snapshot.addr {
            Some(addr) => {
                ui.horizontal(|ui| {
                    theme::live_dot(ui, snapshot.running, theme::OK);
                    ui.label(theme::mono_small(
                        format!("{}", addr),
                        if snapshot.running {
                            theme::TEXT
                        } else {
                            theme::DANGER
                        },
                    ));
                });
            }
            None => {
                ui.label(theme::mono_small("not listening", theme::DANGER));
            }
        }

        // Footer sits at the bottom of the panel where it belongs.
        let remaining = ui.available_height();
        if remaining > 60.0 {
            ui.add_space(remaining - 52.0);
        }
        theme::hairline(ui);
        ui.add_space(theme::S2);
        ui.label(theme::label(if self.tray.is_some() {
            "closing keeps it running"
        } else {
            "closing minimises it"
        }));
    }

    fn top_bar(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(theme::heading(self.tab.title()));
                ui.label(theme::label(self.tab.hint()));
            });

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button(RichText::new("↻  Refresh").size(theme::BODY))
                    .clicked()
                {
                    self.send(Command::RefreshCatalog);
                    self.send(Command::Refresh);
                }
                ui.add_space(theme::S2);

                if snapshot.gateway_token_set {
                    theme::pill(ui, "token required", theme::WARN);
                    ui.add_space(theme::S2);
                }

                // Balance chip: the number you actually care about.
                let balance = snapshot
                    .keys
                    .iter()
                    .find_map(|k| k.key.balance.clone());
                match balance {
                    Some(balance) => {
                        let glow = ui.ctx().animate_bool_with_time(
                            egui::Id::new(("balance", &balance)),
                            true,
                            0.8,
                        );
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(150.0, 40.0), egui::Sense::hover());
                        ui.painter().rect_filled(
                            rect,
                            egui::CornerRadius::same(9),
                            theme::PANEL_HI,
                        );
                        ui.painter().rect_stroke(
                            rect,
                            egui::CornerRadius::same(9),
                            egui::Stroke::new(1.0_f32, theme::alpha(theme::ACCENT, 0.25 + 0.25 * glow)),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().text(
                            rect.left_top() + egui::vec2(12.0, 8.0),
                            egui::Align2::LEFT_TOP,
                            "THEOS",
                            egui::FontId::new(theme::LABEL, egui::FontFamily::Proportional),
                            theme::TEXT_MUTED,
                        );
                        ui.painter().text(
                            rect.right_bottom() - egui::vec2(12.0, 8.0),
                            egui::Align2::RIGHT_BOTTOM,
                            trim_balance(&balance),
                            egui::FontId::new(18.0, egui::FontFamily::Monospace),
                            theme::ACCENT,
                        );
                    }
                    None => {
                        theme::pill(ui, "no balance", theme::TEXT_MUTED);
                    }
                }

                ui.add_space(theme::S3);
                ui.horizontal(|ui| {
                    theme::live_dot(ui, snapshot.running, theme::OK);
                    ui.label(theme::dim(if snapshot.running {
                        "serving"
                    } else {
                        "stopped"
                    }));
                });
            });
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.horizontal(|ui| {
            ui.label(theme::label(format!(
                "ctx {}  ·  out {}  ·  {}  ·  memory {}/{}",
                snapshot.context_cap,
                snapshot.output_cap,
                if snapshot.estimator_bpe {
                    "bpe:cl100k"
                } else {
                    "heuristic"
                },
                snapshot.memory_turns,
                snapshot.memory_sessions
            )));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(theme::label(format!(
                    "{} trimmed  ·  {} requests  ·  up {}",
                    format_int(snapshot.stats.trimmed),
                    format_int(snapshot.stats.requests),
                    format_secs(self.started_at.elapsed().as_secs())
                )));
            });
        });
    }

    fn toast_layer(&mut self, ctx: &egui::Context) {
        let toast = self.toast.lock().unwrap().clone();
        let Some(toast) = toast else { return };
        let age = toast.at.elapsed();
        if age > Duration::from_secs(4) {
            *self.toast.lock().unwrap() = None;
            return;
        }
        let color = if toast.error { theme::DANGER } else { theme::OK };
        let progress = 1.0 - (age.as_secs_f32() / 4.0).clamp(0.0, 1.0);

        egui::TopBottomPanel::bottom("toast")
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL_HI)
                    .stroke(egui::Stroke::new(1.0_f32, theme::alpha(color, 0.5)))
                    .corner_radius(egui::CornerRadius::same(9))
                    .inner_margin(egui::Margin::symmetric(14, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    theme::live_dot(ui, true, color);
                    ui.label(theme::body(toast.text.clone()));
                });
                let rect = egui::Rect::from_min_size(
                    ui.cursor().min + egui::vec2(0.0, 2.0),
                    egui::vec2(ui.available_width(), 2.0),
                );
                theme::progress(ui, rect, progress, theme::alpha(color, 0.7));
                ui.add_space(4.0);
            });
    }

    /// Save one frame as a PNG so the UI can be reviewed without a screenshot
    /// tool that understands a native window.
    fn screenshot_tick(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else {
            return;
        };
        self.frames += 1;
        if self.frames == 40 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let image = ctx.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = image {
            let width = image.size[0] as u32;
            let height = image.size[1] as u32;
            let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
            match image::RgbaImage::from_raw(width, height, bytes) {
                Some(buffer) => {
                    if let Err(err) = buffer.save(&path) {
                        eprintln!("screenshot failed: {err}");
                    } else {
                        println!("screenshot written to {}", path.display());
                    }
                }
                None => eprintln!("screenshot buffer mismatch"),
            }
            self.screenshot = None;
            self.quitting = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let dt = ctx.input(|input| input.stable_dt).clamp(0.001, 0.1);

        if self.last_tab != self.tab {
            self.last_tab = self.tab;
            self.tab_fade = 0.0;
        }
        self.tab_fade = (self.tab_fade + dt / theme::MED).min(1.0);

        // Close means "get out of the way", not "stop serving".
        if ctx.input(|input| input.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            self.notify(
                if self.tray.is_some() {
                    "Still serving — reopen it from the tray"
                } else {
                    "Still serving — restore it from the taskbar"
                },
                false,
            );
        }

        self.drain_tray(ctx);
        let snapshot = self.snapshot.lock().unwrap().clone();
        self.load_form_from(&snapshot);

        self.chrome(ctx, &snapshot);

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BG))
            .show(ctx, |ui| {
                // Depth: a gradient from the top edge plus one soft light pool,
                // both painted behind the content.
                let rect = ui.max_rect();
                theme::vertical_gradient(ui, rect, theme::BG_TOP, theme::BG);
                theme::glow(
                    ui,
                    rect.left_top() + egui::vec2(rect.width() * 0.28, -40.0),
                    420.0,
                    theme::ACCENT,
                    0.10,
                );

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let alpha = ease_out(self.tab_fade);
                        ui.scope(|ui| {
                            ui.set_opacity(0.35 + 0.65 * alpha);
                            ui.add_space((1.0 - alpha) * 6.0);
                            match self.tab {
                                Tab::Overview => views::overview(self, ui, &snapshot),
                                Tab::Models => views::models(self, ui, &snapshot),
                                Tab::Keys => views::keys(self, ui, &snapshot),
                                Tab::Traffic => views::traffic(self, ui, &snapshot),
                                Tab::Sessions => views::sessions(self, ui, &snapshot),
                                Tab::Settings => views::settings(self, ui, &snapshot),
                            }
                        });
                    });
            });

        self.toast_layer(ctx);
        self.screenshot_tick(ctx);

        // Animate at 60 fps while something is moving, idle at 4 fps otherwise.
        let animating = self.tab_fade < 0.999 || self.toast.lock().unwrap().is_some();
        ctx.request_repaint_after(Duration::from_millis(if animating { 16 } else { 120 }));
    }
}

fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t)
}

fn spawn_refresh(ctx: egui::Context, state: Arc<AppState>, snapshot: Arc<Mutex<Snapshot>>) {
    tokio::spawn(async move {
        loop {
            let fresh = Snapshot::collect(&state).await;
            *snapshot.lock().unwrap() = fresh;
            ctx.request_repaint();
            tokio::time::sleep(Duration::from_millis(1_200)).await;
        }
    });
}

fn spawn_events(
    ctx: egui::Context,
    state: Arc<AppState>,
    events: Arc<Mutex<VecDeque<TelemetryEvent>>>,
) {
    let mut receiver = state.telemetry.subscribe();
    tokio::spawn(async move {
        loop {
            match receiver.recv().await {
                Ok(event) => {
                    let mut guard = events.lock().unwrap();
                    guard.push_front(event);
                    guard.truncate(300);
                    drop(guard);
                    ctx.request_repaint();
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    });
}

fn spawn_commands(
    state: Arc<AppState>,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<Command>,
    toast: Arc<Mutex<Option<Toast>>>,
    turns: Arc<Mutex<Vec<TurnRow>>>,
    snapshot: Arc<Mutex<Snapshot>>,
) {
    tokio::spawn(async move {
        while let Some(command) = rx.recv().await {
            let outcome = execute(&state, command, &turns).await;
            let text = match &outcome {
                Ok(text) => text.clone(),
                Err(text) => text.clone(),
            };
            *toast.lock().unwrap() = Some(Toast {
                text,
                error: outcome.is_err(),
                at: Instant::now(),
            });
            *snapshot.lock().unwrap() = Snapshot::collect(&state).await;
        }
    });
}

async fn execute(
    state: &Arc<AppState>,
    command: Command,
    turns: &Arc<Mutex<Vec<TurnRow>>>,
) -> std::result::Result<String, String> {
    match command {
        Command::SetModel { id, enabled } => {
            state
                .set_model_pref(&id, enabled)
                .await
                .map(|_| match enabled {
                    Some(true) => format!("{id} enabled"),
                    Some(false) => format!("{id} disabled"),
                    None => format!("{id} is back to its default"),
                })
                .map_err(|err| err.to_string())
        }
        Command::SetTier { free, enabled } => {
            let catalog = state.catalog().await;
            state
                .set_tier_prefs(&catalog, free, enabled)
                .await
                .map(|count| {
                    format!(
                        "{count} {} model(s) {}",
                        if free { "free" } else { "theos" },
                        if enabled { "enabled" } else { "disabled" }
                    )
                })
                .map_err(|err| err.to_string())
        }
        Command::AddKey { label, api_key } => state
            .add_key(Some(label), api_key, None, false, 0)
            .await
            .map(|(label, check)| {
                format!(
                    "key '{label}' {} ({})",
                    if check.status == 200 {
                        "accepted"
                    } else {
                        "stored but not accepted"
                    },
                    check.balance.unwrap_or_else(|| "no balance".into())
                )
            })
            .map_err(|err| err.to_string()),
        Command::DeleteKey(label) => match state.store.delete_key(&label).await {
            Ok(true) => Ok(format!("key '{label}' removed")),
            Ok(false) => Err(format!("no key '{label}'")),
            Err(err) => Err(err.to_string()),
        },
        Command::VerifyKey(label) => {
            let keys = state.store.list_keys().await.map_err(|e| e.to_string())?;
            let Some(key) = keys.into_iter().find(|k| k.label == label) else {
                return Err(format!("no key '{label}'"));
            };
            let check = state.check_key(&key).await;
            if check.status == 200 {
                Ok(format!(
                    "'{label}' is live, balance {}",
                    check.balance.unwrap_or_else(|| "unknown".into())
                ))
            } else {
                Err(format!("'{label}' answered {}: {}", check.status, check.detail))
            }
        }
        Command::MoveServer { host, port } => {
            match state.server.restart(state.clone(), &host, port).await {
                Ok(addr) => Ok(format!("listening on {addr}")),
                Err(err) => Err(err.to_string()),
            }
        }
        Command::PatchSettings {
            context_cap,
            output_cap,
            memory_turns,
            memory_sessions,
        } => {
            let mut runtime = state.runtime.write().await;
            if context_cap.is_some() {
                runtime.context_cap = context_cap;
            }
            if output_cap.is_some() {
                runtime.output_cap = output_cap;
            }
            if memory_turns.is_some() {
                runtime.memory_turns = memory_turns;
            }
            if memory_sessions.is_some() {
                runtime.memory_sessions = memory_sessions;
            }
            let snapshot = runtime.clone();
            drop(runtime);
            if let Ok(text) = serde_json::to_string(&snapshot) {
                let _ = state.store.meta_set("runtime_settings", &text).await;
            }
            let (ctx_cap, out_cap) = state.effective_caps().await;
            state
                .telemetry
                .emit("settings", serde_json::json!({"context_cap": ctx_cap, "output_cap": out_cap}));
            Ok(format!("guard now ctx {ctx_cap} / out {out_cap}"))
        }
        Command::DeleteConversation(id) => match state.store.delete_conversation(&id).await {
            Ok(true) => Ok("conversation removed".to_string()),
            Ok(false) => Err("conversation not found".to_string()),
            Err(err) => Err(err.to_string()),
        },
        Command::ClearConversations => match state.store.clear_conversations().await {
            Ok(()) => Ok("all conversations cleared".to_string()),
            Err(err) => Err(err.to_string()),
        },
        Command::RefreshCatalog => match state.refresh_catalog().await {
            Ok(catalog) => Ok(format!(
                "{} models, {} free",
                catalog.cards.len(),
                catalog.free().len()
            )),
            Err(err) => Err(err.to_string()),
        },
        Command::LoadConversation(id) => {
            let loaded = state.store.load_conversation(&id).await;
            match loaded {
                Ok(Some((messages, _))) => {
                    let estimator = state.guard_settings().await.estimator;
                    let rows: Vec<TurnRow> = messages
                        .iter()
                        .enumerate()
                        .map(|(index, message)| TurnRow {
                            seq: index,
                            role: message.role.clone(),
                            tokens: crate::tokens::estimate_message(estimator, message),
                            chars: message.payload_text().chars().count(),
                            preview: crate::http::truncate(&message.text(), 220),
                            tool_calls: message.has_tool_calls(),
                        })
                        .collect();
                    *turns.lock().unwrap() = rows;
                    Ok(format!("{} turn(s) loaded", messages.len()))
                }
                Ok(None) => Err("conversation not found".to_string()),
                Err(err) => Err(err.to_string()),
            }
        }
        Command::Refresh => Ok("refreshed".to_string()),
    }
}

pub fn format_secs(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3_600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h {:02}m", secs / 3_600, (secs % 3_600) / 60)
    } else {
        format!("{}d", secs / 86_400)
    }
}

pub fn format_int(value: i64) -> String {
    let negative = value < 0;
    let digits = value.abs().to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    if negative {
        format!("-{out}")
    } else {
        out
    }
}

pub fn format_age(secs: Option<i64>) -> String {
    match secs {
        None => "never".to_string(),
        Some(secs) if secs < 60 => format!("{secs}s ago"),
        Some(secs) => format!("{}m ago", secs / 60),
    }
}

/// Trim "59.00000" to "59" and "12.48000" to "12.48" without lying.
fn trim_balance(raw: &str) -> String {
    match raw.parse::<f64>() {
        Ok(value) if (value - value.round()).abs() < f64::EPSILON => format!("{}", value as i64),
        Ok(value) => {
            let text = format!("{value:.2}");
            text.trim_end_matches('0').trim_end_matches('.').to_string()
        }
        Err(_) => raw.to_string(),
    }
}
