use crate::theme::{self, *};
use eframe::egui::{self, Align, Layout, RichText, Stroke, Vec2};
use egui_plot::{Line, Plot, PlotBounds, PlotPoints};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs,
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};
use uni_t_multimeter_dashboard::{
    device::{self, Command, DeviceInfo, Event},
    protocol::range_label,
    session::{self, Sample, Statistics},
    storage::StoragePaths,
};

const HISTORY_LIMIT: usize = 50_000;
#[derive(Clone, Copy, PartialEq)]
enum Page {
    Live,
    Sessions,
    Settings,
}
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    interval_ms: u64,
    window_s: f64,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            interval_ms: 500,
            window_s: 120.0,
        }
    }
}
enum FileResult {
    Loaded(PathBuf, Result<Vec<Sample>, String>),
    Saved(Result<(PathBuf, usize), String>),
}

pub struct Dashboard {
    commands: Sender<Command>,
    events: Receiver<Event>,
    worker: Option<thread::JoinHandle<()>>,
    file_tx: Sender<FileResult>,
    file_rx: Receiver<FileResult>,
    file_worker: Option<thread::JoinHandle<()>>,
    page: Page,
    settings: Settings,
    paths: StoragePaths,
    samples: VecDeque<Sample>,
    stats: Statistics,
    segment_start: f64,
    last_received: Option<Instant>,
    connected: bool,
    demo: bool,
    model: String,
    detail: String,
    devices: Vec<DeviceInfo>,
    selected_device: Option<String>,
    recording: Option<(PathBuf, u64)>,
    recording_pending: bool,
    replay: Option<PathBuf>,
    segments: Vec<(usize, usize, String)>,
    selected_segment: usize,
    files: Vec<(PathBuf, u64)>,
    file_busy: bool,
    open_dialog: bool,
    open_path: String,
    error: Option<String>,
    notice: Option<(String, Instant)>,
    paused: Option<f64>,
    follow: bool,
    screenshot: Option<PathBuf>,
    capture_requested: bool,
    started: Instant,
}

impl Dashboard {
    pub fn new(
        ctx: &egui::Context,
        paths: StoragePaths,
        demo: bool,
        replay: Option<PathBuf>,
        screenshot: Option<PathBuf>,
    ) -> Self {
        theme::setup(ctx);
        let mut settings: Settings = fs::read(&paths.settings)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        settings.interval_ms = settings.interval_ms.clamp(250, 60_000);
        if ![30.0, 120.0, 600.0, 0.0].contains(&settings.window_s) {
            settings.window_s = 120.0;
        }
        let wake_ctx = ctx.clone();
        let (commands, events, worker) = device::spawn(move || wake_ctx.request_repaint());
        let _ = commands.send(Command::SetInterval(settings.interval_ms));
        if demo {
            let _ = commands.send(Command::Demo);
        }
        let (file_tx, file_rx) = mpsc::channel();
        let mut app = Self {
            commands,
            events,
            worker: Some(worker),
            file_tx,
            file_rx,
            file_worker: None,
            page: Page::Live,
            settings,
            paths,
            samples: VecDeque::new(),
            stats: Statistics::default(),
            segment_start: 0.0,
            last_received: None,
            connected: false,
            demo,
            model: String::new(),
            detail: "Finding your meter…".into(),
            devices: vec![],
            selected_device: None,
            recording: None,
            recording_pending: false,
            replay: None,
            segments: vec![],
            selected_segment: 0,
            files: vec![],
            file_busy: false,
            open_dialog: false,
            open_path: String::new(),
            error: None,
            notice: None,
            paused: None,
            follow: true,
            screenshot,
            capture_requested: false,
            started: Instant::now(),
        };
        if let Some(path) = replay {
            app.open_session(path, ctx.clone());
        }
        app
    }
    fn send(&mut self, c: Command) {
        if self.commands.send(c).is_err() {
            self.error = Some("The device worker stopped. Restart the application.".into());
        }
    }
    fn clear_history(&mut self) {
        self.samples.clear();
        self.stats = Statistics::default();
        self.segment_start = 0.0;
        self.paused = None;
        self.follow = true;
        self.last_received = None;
        self.segments.clear();
    }
    fn change_source(&mut self, demo: bool) {
        if self.recording.is_some() || self.recording_pending || self.file_busy {
            return;
        }
        self.replay = None;
        self.clear_history();
        self.error = None;
        self.connected = false;
        self.demo = demo;
        self.send(if demo {
            Command::Demo
        } else {
            Command::Connect(self.selected_device.clone())
        });
    }
    fn ingest(&mut self, s: Sample, stats: Statistics, acquired: Instant, segment_started: f64) {
        if let Some(last) = self.samples.back() {
            if s.elapsed_s < last.elapsed_s {
                self.clear_history();
            } else if self.segment_start != segment_started || !s.same_segment(last) {
                self.follow = true;
                self.paused = None;
            }
        }
        self.segment_start = segment_started;
        self.stats = stats;
        self.last_received = Some(acquired);
        self.samples.push_back(s);
        if self.samples.len() > HISTORY_LIMIT {
            self.samples.pop_front();
        }
    }
    fn poll(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Devices(d) => self.devices = d,
                Event::Status {
                    connected,
                    demo,
                    model,
                    detail,
                } => {
                    self.connected = connected;
                    self.demo = demo;
                    self.model = model;
                    self.detail = detail;
                }
                Event::Sample {
                    sample,
                    stats,
                    acquired,
                    segment_started,
                } => {
                    if self.replay.is_none() {
                        self.ingest(sample, stats, acquired, segment_started);
                    }
                }
                Event::Recording { path, count } => {
                    self.recording = Some((path, count));
                    self.recording_pending = false;
                }
                Event::RecordingStopped => {
                    self.recording = None;
                    self.recording_pending = false;
                    self.refresh_files();
                    self.notice("Recording saved");
                }
                Event::Error(e) => {
                    self.error = Some(e);
                    self.recording_pending = false;
                }
            }
        }
        while let Ok(result) = self.file_rx.try_recv() {
            if let Some(worker) = self.file_worker.take() {
                let _ = worker.join();
            }
            self.file_busy = false;
            match result {
                FileResult::Loaded(path, Ok(samples)) => {
                    if samples.is_empty() {
                        self.error = Some("This recording contains no measurements".into());
                        continue;
                    }
                    self.clear_history();
                    self.samples = VecDeque::from(samples);
                    self.replay = Some(path);
                    self.page = Page::Live;
                    self.build_segments();
                    self.notice("Recording opened");
                }
                FileResult::Loaded(_, Err(e)) | FileResult::Saved(Err(e)) => self.error = Some(e),
                FileResult::Saved(Ok((p, n))) => {
                    self.notice(format!(
                        "Saved {n} readings to {}",
                        p.file_name().unwrap_or_default().to_string_lossy()
                    ));
                    self.refresh_files();
                }
            }
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(7))
        {
            self.notice = None;
        }
    }
    fn notice(&mut self, s: impl Into<String>) {
        self.notice = Some((s.into(), Instant::now()));
    }
    fn build_segments(&mut self) {
        self.segments.clear();
        let mut start = 0;
        for i in 1..=self.samples.len() {
            if i == self.samples.len() || !self.samples[i].same_segment(&self.samples[start]) {
                let r = &self.samples[start].reading;
                self.segments.push((
                    start,
                    i,
                    format!(
                        "{} · {} · {}",
                        r.mode_name,
                        r.unit,
                        duration(self.samples[start].elapsed_s)
                    ),
                ));
                start = i;
            }
        }
        self.selected_segment = self.segments.len().saturating_sub(1);
        self.select_segment();
    }
    fn select_segment(&mut self) {
        self.stats = Statistics::default();
        self.paused = None;
        self.follow = true;
        if let Some(&(start, end, _)) = self.segments.get(self.selected_segment) {
            self.segment_start = self.samples[start].elapsed_s;
            for s in self.samples.range(start..end) {
                if let Some(v) = s.reading.value {
                    self.stats.push(v);
                }
            }
        }
    }
    fn latest(&self) -> Option<&Sample> {
        if self.replay.is_some() {
            self.segments
                .get(self.selected_segment)
                .and_then(|(_, end, _)| self.samples.get(end - 1))
        } else {
            self.samples.back()
        }
    }
    fn recording_dir(&self) -> PathBuf {
        self.paths.recordings.clone()
    }
    fn new_file(&self, prefix: &str) -> PathBuf {
        self.recording_dir()
            .join(format!("{prefix}-{}.csv", file_stamp(device::timestamp())))
    }
    fn toggle_recording(&mut self) {
        if self.recording.is_some() {
            self.send(Command::StopRecording);
            self.recording_pending = true;
        } else if let Err(e) = fs::create_dir_all(self.recording_dir()) {
            self.error = Some(format!("Cannot create recording folder: {e}"));
        } else {
            let path = self.new_file(if self.demo { "demo" } else { "capture" });
            self.send(Command::StartRecording(path));
            self.recording_pending = true;
        }
    }
    fn export(&mut self, ctx: egui::Context) {
        if let Err(e) = fs::create_dir_all(self.recording_dir()) {
            self.error = Some(e.to_string());
            return;
        }
        let path = self.new_file("snapshot");
        let samples: Vec<_> = self.samples.iter().cloned().collect();
        let tx = self.file_tx.clone();
        self.file_busy = true;
        self.file_worker = Some(thread::spawn(move || {
            let result = session::export_csv(&path, samples.iter()).map(|n| (path, n));
            if let Err(error) = &result {
                eprintln!("Export failed: {error}");
            }
            let _ = tx.send(FileResult::Saved(result));
            ctx.request_repaint();
        }));
    }
    fn open_session(&mut self, path: PathBuf, ctx: egui::Context) {
        if self.recording.is_some() || self.recording_pending || self.file_busy {
            return;
        }
        self.send(Command::Disconnect);
        self.file_busy = true;
        let tx = self.file_tx.clone();
        self.file_worker = Some(thread::spawn(move || {
            let result = session::load_csv(&path);
            let _ = tx.send(FileResult::Loaded(path, result));
            ctx.request_repaint();
        }));
    }
    fn refresh_files(&mut self) {
        self.files = fs::read_dir(self.recording_dir())
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|s| s == "csv"))
            .filter_map(|e| e.metadata().ok().map(|m| (e.path(), m.len())))
            .collect();
        self.files.sort_by(|a, b| b.0.cmp(&a.0));
    }
    fn save_settings(&mut self) {
        let result = serde_json::to_vec_pretty(&self.settings)
            .map_err(|e| e.to_string())
            .and_then(|b| fs::write(&self.paths.settings, b).map_err(|e| e.to_string()));
        if let Err(e) = result {
            self.error = Some(format!("Cannot save settings: {e}"));
        }
    }
    fn sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("navigation")
            .exact_width(208.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(PANEL).inner_margin(20))
            .show(ctx, |ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    theme::logo(ui, 36.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("UNI-T").size(20.0).strong());
                        theme::label(ui, "MULTIMETER");
                    });
                });
                ui.add_space(34.0);
                theme::label(ui, "WORKSPACE");
                ui.add_space(8.0);
                for (page, title, number) in [
                    (Page::Live, "Live measurement", "01"),
                    (Page::Sessions, "Sessions", "02"),
                    (Page::Settings, "Connection", "03"),
                ] {
                    let active = self.page == page;
                    let text = RichText::new(format!("{number}   {title}")).color(if active {
                        ACCENT
                    } else {
                        MUTED
                    });
                    let b = egui::Button::new(text)
                        .fill(if active { RAISED } else { PANEL })
                        .stroke(Stroke::NONE)
                        .min_size(Vec2::new(ui.available_width(), 42.0));
                    if ui.add(b).clicked() {
                        self.page = page;
                        if page == Page::Sessions {
                            self.refresh_files();
                        }
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    theme::label(ui, "v0.1.0");
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new("UNI-T measurement workspace")
                            .size(11.0)
                            .color(MUTED),
                    );
                    ui.add_space(20.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 160.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            theme::card().inner_margin(14).show(ui, |ui| {
                                ui.set_min_width(138.0);
                                let (status, color) = self.status_label();
                                theme::badge(ui, status, color);
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(if self.replay.is_some() {
                                        "Saved recording"
                                    } else if self.model.is_empty() {
                                        "UT61B+"
                                    } else {
                                        &self.model
                                    })
                                    .strong(),
                                );
                                theme::label(
                                    ui,
                                    if self.replay.is_some() {
                                        "Session review"
                                    } else if self.demo {
                                        "Simulated source"
                                    } else if self.connected {
                                        "USB connected"
                                    } else {
                                        "Waiting for connection"
                                    },
                                );
                                ui.add_space(6.0);
                                ui.add_enabled_ui(
                                    self.recording.is_none()
                                        && !self.recording_pending
                                        && !self.file_busy,
                                    |ui| {
                                        if self.replay.is_some() || self.demo || !self.connected {
                                            if theme::button(ui, "Connect meter", false).clicked() {
                                                self.change_source(false);
                                            }
                                        } else if ui.small_button("Disconnect").clicked() {
                                            self.send(Command::Disconnect);
                                        }
                                    },
                                );
                            })
                        },
                    );
                });
            });
    }
    fn status_label(&self) -> (&'static str, egui::Color32) {
        if self.replay.is_some() {
            ("REPLAY", MUTED)
        } else if self.demo {
            ("DEMO", AMBER)
        } else if !self.connected {
            ("OFFLINE", MUTED)
        } else if self.is_stale() {
            ("WAITING", AMBER)
        } else {
            ("LIVE", ACCENT)
        }
    }
    fn is_stale(&self) -> bool {
        self.last_received.is_none_or(|t| {
            t.elapsed() > Duration::from_millis(self.settings.interval_ms * 3 + 500)
        })
    }
    fn footer(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(35.0)
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(24, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some((text, _)) = &self.notice {
                        ui.label(RichText::new(text).size(12.0).color(ACCENT));
                    } else {
                        theme::label(
                            ui,
                            if self.replay.is_some() {
                                "Reviewing recorded measurements"
                            } else if self.demo {
                                "Demo signal · no instrument measurements"
                            } else if self.connected {
                                "Receiving measurements"
                            } else {
                                "Connect your meter and enable USB transmission"
                            },
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        theme::label(ui, &format!("{} readings", self.samples.len()));
                        if self.replay.is_none() {
                            theme::label(ui, &format!("{} ms interval", self.settings.interval_ms));
                        }
                    });
                });
            });
    }
    fn page_header(&mut self, ui: &mut egui::Ui, title: &str, subtitle: &str) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.heading(title);
                ui.label(RichText::new(subtitle).size(13.0).color(MUTED));
            });
        });
        ui.add_space(16.0);
    }
    fn live(&mut self, ui: &mut egui::Ui) {
        let subtitle = if let Some(p) = &self.replay {
            p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        } else if self.demo {
            "Simulated DC voltage · explore the workspace".into()
        } else {
            "Live instrument readings and measurement history".into()
        };
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.heading(if self.replay.is_some() {
                    "Recorded session"
                } else {
                    "Live measurement"
                });
                ui.label(RichText::new(&subtitle).size(13.0).color(MUTED));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let record_enabled = self.replay.is_none()
                    && (self.connected || self.demo || self.recording.is_some())
                    && !self.recording_pending;
                ui.add_enabled_ui(record_enabled, |ui| {
                    let recording = self.recording.is_some();
                    if theme::button(
                        ui,
                        if recording {
                            "Stop recording"
                        } else {
                            "Record"
                        },
                        !recording,
                    )
                    .clicked()
                    {
                        self.toggle_recording();
                    }
                });
                ui.add_enabled_ui(!self.samples.is_empty() && !self.file_busy, |ui| {
                    if theme::button(ui, "Export CSV", false).clicked() {
                        self.export(ui.ctx().clone());
                    }
                });
            });
        });
        ui.add_space(18.0);
        if let Some((path, count)) = &self.recording {
            egui::Frame::new()
                .fill(RED.gamma_multiply(0.1))
                .inner_margin(10)
                .corner_radius(6)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        theme::badge(ui, "REC", RED);
                        ui.label(format!("{} readings saved", count));
                        theme::label(ui, &path.file_name().unwrap_or_default().to_string_lossy());
                    });
                });
            ui.add_space(10.0);
        }
        if self.replay.is_some() && self.segments.len() > 1 {
            let old = self.selected_segment;
            egui::ComboBox::from_id_salt("segment")
                .selected_text(&self.segments[self.selected_segment].2)
                .show_ui(ui, |ui| {
                    for (i, (_, _, label)) in self.segments.iter().enumerate() {
                        ui.selectable_value(&mut self.selected_segment, i, label);
                    }
                });
            if old != self.selected_segment {
                self.select_segment();
            }
            ui.add_space(10.0);
        }
        let latest = self.latest().cloned();
        theme::card().inner_margin(18).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                theme::label(ui, "CURRENT READING");
                if let Some(s) = &latest {
                    theme::badge(ui, &s.reading.mode_name.to_uppercase(), ACCENT);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (s, c) = self.status_label();
                    theme::badge(ui, s, c);
                    ui.add_enabled_ui(
                        self.connected && !self.demo && self.replay.is_none(),
                        |ui| {
                            ui.menu_button("Meter controls", |ui| {
                                let hold = latest.as_ref().is_some_and(|s| s.reading.flags.hold);
                                for (label, code, tip) in [
                                    (
                                        if hold { "Release hold" } else { "Hold reading" },
                                        0x4a,
                                        "Toggle HOLD on the physical meter",
                                    ),
                                    ("Auto range", 0x47, "Enable automatic range selection"),
                                    ("Relative", 0x48, "Toggle relative measurement mode"),
                                    ("Backlight", 0x4b, "Toggle the meter backlight"),
                                ] {
                                    if ui.button(label).on_hover_text(tip).clicked() {
                                        self.send(Command::MeterCommand(code));
                                        ui.close();
                                    }
                                }
                            });
                        },
                    );
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let color = if self.replay.is_none()
                    && !self.demo
                    && (!self.connected || self.is_stale())
                {
                    MUTED
                } else {
                    TEXT
                };
                let display = latest
                    .as_ref()
                    .map(|s| s.reading.display.as_str())
                    .unwrap_or("— — —");
                let unit = latest
                    .as_ref()
                    .map(|s| s.reading.unit.as_str())
                    .unwrap_or("");
                let size = (ui.available_width() * 0.09).clamp(48.0, 76.0);
                ui.label(RichText::new(display).monospace().size(size).color(color));
                ui.label(RichText::new(unit).size(32.0).color(ACCENT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.vertical(|ui| {
                        if let Some(s) = &latest {
                            theme::label(ui, "RANGE");
                            ui.label(
                                RichText::new(
                                    range_label(s.reading.mode, s.reading.range).unwrap_or("—"),
                                )
                                .size(18.0),
                            );
                            theme::label(
                                ui,
                                if s.reading.flags.auto_range {
                                    "Automatic"
                                } else {
                                    "Manual"
                                },
                            );
                        } else {
                            theme::label(ui, "Ready when you are");
                        }
                    });
                });
            });
            ui.horizontal_wrapped(|ui| {
                if let Some(s) = &latest {
                    for (active, text, color) in [
                        (s.reading.flags.hold, "METER HOLD", AMBER),
                        (s.reading.flags.relative, "RELATIVE", AMBER),
                        (s.reading.flags.low_battery, "LOW BATTERY", AMBER),
                        (s.reading.flags.high_voltage, "HIGH VOLTAGE", RED),
                        (s.reading.value.is_none(), "OVER RANGE", AMBER),
                        (s.reading.flags.max, "MAX", MUTED),
                        (s.reading.flags.min, "MIN", MUTED),
                    ] {
                        if active {
                            theme::badge(ui, text, color);
                        }
                    }
                    let stamp = if self.replay.is_some() {
                        format!("Captured {} UTC", clock_time(s.unix_ms))
                    } else {
                        format!(
                            "Received {:.1}s ago",
                            self.last_received
                                .map(|t| t.elapsed().as_secs_f32())
                                .unwrap_or(0.0)
                        )
                    };
                    theme::label(ui, &stamp);
                } else {
                    theme::label(
                        ui,
                        if self.connected {
                            "Waiting for the first reading…"
                        } else {
                            "Connect the meter to start measuring."
                        },
                    );
                    if ui.small_button("Connection settings").clicked() {
                        self.page = Page::Settings;
                    }
                }
                if self.replay.is_none() && latest.is_some() && !self.connected && !self.demo {
                    theme::badge(ui, "LAST KNOWN VALUE", AMBER);
                }
            });
        });
        ui.add_space(14.0);
        self.stat_cards(
            ui,
            latest
                .as_ref()
                .map(|s| s.reading.unit.as_str())
                .unwrap_or(""),
        );
        ui.add_space(14.0);
        self.chart(ui);
    }
    fn stat_cards(&self, ui: &mut egui::Ui, unit: &str) {
        let values = [
            ("MINIMUM", self.stats.min),
            ("MAXIMUM", self.stats.max),
            ("AVERAGE", self.stats.mean),
            ("SPAN", self.stats.max - self.stats.min),
        ];
        ui.columns(4, |columns| {
            for (column, (name, v)) in columns.iter_mut().zip(values) {
                theme::card().inner_margin(14).show(column, |ui| {
                    ui.set_min_width(ui.available_width());
                    theme::label(ui, name);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(if self.stats.count > 0 {
                                format_value(v)
                            } else {
                                "—".into()
                            })
                            .size(23.0)
                            .monospace(),
                        );
                        theme::label(ui, unit);
                    });
                });
            }
        });
    }
    fn chart(&mut self, ui: &mut egui::Ui) {
        theme::card().inner_margin(18).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Measurement trend").size(17.0).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .small_button(if self.paused.is_some() {
                            "Resume plot"
                        } else {
                            "Pause plot"
                        })
                        .clicked()
                    {
                        self.paused = if self.paused.is_some() {
                            None
                        } else {
                            Some(self.latest().map(|s| s.elapsed_s).unwrap_or(0.0))
                        };
                        self.follow = true;
                    }
                    if ui.small_button("Fit view").clicked() {
                        self.follow = true;
                    }
                    for (value, label) in
                        [(0.0, "All"), (600.0, "10m"), (120.0, "2m"), (30.0, "30s")]
                    {
                        if ui
                            .selectable_value(&mut self.settings.window_s, value, label)
                            .changed()
                        {
                            self.follow = true;
                        }
                    }
                });
            });
            let end = self
                .paused
                .unwrap_or_else(|| self.latest().map(|s| s.elapsed_s).unwrap_or(0.0));
            let start = if self.settings.window_s == 0.0 {
                self.segment_start
            } else {
                (end - self.settings.window_s).max(self.segment_start)
            };
            let mut lines: Vec<Vec<[f64; 2]>> = vec![vec![]];
            let expected_gap = self.settings.interval_ms as f64 / 1000.0 * 3.0 + 1.0;
            let mut last_t = None;
            let mut last_sequence = None;
            let mut min = f64::INFINITY;
            let mut max = f64::NEG_INFINITY;
            for s in &self.samples {
                if s.elapsed_s < start
                    || s.elapsed_s > end
                    || self.latest().is_some_and(|latest| !s.same_segment(latest))
                {
                    continue;
                }
                if (s.reading.value.is_none()
                    || last_sequence.is_some_and(|n| s.sequence != n + 1)
                    || last_t.is_some_and(|t| s.elapsed_s - t > expected_gap))
                    && !lines.last().unwrap().is_empty()
                {
                    lines.push(vec![]);
                }
                if let Some(v) = s.reading.value {
                    min = min.min(v);
                    max = max.max(v);
                    lines.last_mut().unwrap().push([s.elapsed_s, v]);
                }
                last_t = Some(s.elapsed_s);
                last_sequence = Some(s.sequence);
            }
            let no_data = !min.is_finite();
            if no_data {
                min = 0.0;
                max = 1.0;
            }
            let padding = ((max - min) * 0.15).max(max.abs() * 0.001).max(0.0005);
            let x_end = if end <= start {
                start + 10.0
            } else {
                end + (end - start) * 0.025
            };
            let height = (ui.ctx().content_rect().height() - 660.0).clamp(160.0, 250.0);
            let unit = self
                .latest()
                .map(|s| s.reading.unit.clone())
                .unwrap_or_default();
            let plot = Plot::new("measurement_trend")
                .height(height)
                .show_background(false)
                .show_grid([false, true])
                .allow_scroll(false)
                .allow_drag(true)
                .allow_zoom(true)
                .x_axis_label("Elapsed time (s)")
                .y_axis_label(unit)
                .label_formatter(|_, p| format!("{:.2} s\n{}", p.x, format_value(p.y)));
            let response = plot.show(ui, |plot_ui| {
                if self.follow {
                    plot_ui.set_plot_bounds(PlotBounds::from_min_max(
                        [start, min - padding],
                        [x_end, max + padding],
                    ));
                }
                for (i, points) in lines.into_iter().enumerate() {
                    if !points.is_empty() {
                        plot_ui.line(
                            Line::new(format!("Signal {i}"), PlotPoints::from(points))
                                .color(ACCENT)
                                .width(2.0_f32),
                        );
                    }
                }
            });
            if response.response.dragged()
                || response.response.hovered()
                    && ui.input(|i| i.zoom_delta() != 1.0 || i.raw_scroll_delta.y != 0.0)
            {
                self.follow = false;
            }
            if no_data {
                ui.painter().text(
                    response.response.rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "Measurements will appear here",
                    egui::FontId::proportional(15.0),
                    MUTED,
                );
            }
            ui.horizontal(|ui| {
                theme::label(
                    ui,
                    if self.paused.is_some() {
                        "Plot paused · acquisition and recording continue"
                    } else {
                        "Drag to inspect · scroll to zoom · double-click to reset"
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    theme::label(
                        ui,
                        &format!(
                            "{} valid samples in this measurement segment",
                            self.stats.count
                        ),
                    );
                });
            });
        });
    }
    fn sessions(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.heading("Sessions");
                ui.label(
                    RichText::new("Recorded measurements and CSV files")
                        .size(13.0)
                        .color(MUTED),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(!self.file_busy && self.recording.is_none(), |ui| {
                    if theme::button(ui, "Open CSV…", true).clicked() {
                        self.open_dialog = true;
                    }
                });
                if ui.button("Refresh").clicked() {
                    self.refresh_files();
                }
            });
        });
        ui.add_space(20.0);
        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            theme::label(ui, "RECORDINGS");
            ui.add_space(8.0);
            if self.files.is_empty() {
                ui.add_space(50.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("No recordings yet").size(19.0));
                    ui.label(
                        RichText::new(
                            "Start a recording from Live measurement. Sessions are saved as CSV.",
                        )
                        .color(MUTED),
                    );
                    ui.add_space(14.0);
                    if theme::button(ui, "Go to live measurement", false).clicked() {
                        self.page = Page::Live;
                    }
                });
                ui.add_space(50.0);
            } else {
                let mut open = None;
                egui::ScrollArea::vertical()
                    .max_height(520.0)
                    .show(ui, |ui| {
                        for (path, bytes) in &self.files {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(
                                            path.file_name().unwrap_or_default().to_string_lossy(),
                                        )
                                        .strong(),
                                    );
                                    theme::label(
                                        ui,
                                        &format!(
                                            "{:.1} KB · CSV recording",
                                            *bytes as f64 / 1024.0
                                        ),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add_enabled(
                                            !self.file_busy && self.recording.is_none(),
                                            egui::Button::new("Review"),
                                        )
                                        .clicked()
                                    {
                                        open = Some(path.clone());
                                    }
                                });
                            });
                            ui.add_space(4.0);
                            ui.separator();
                            ui.add_space(4.0);
                        }
                    });
                if let Some(path) = open {
                    self.open_session(path, ui.ctx().clone());
                }
            }
        });
        ui.add_space(12.0);
        theme::label(ui, &format!("Saved in {}", self.recording_dir().display()));
        if self.file_busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Reading session…");
            });
        }
    }
    fn settings(&mut self, ui: &mut egui::Ui) {
        self.page_header(ui, "Connection", "Device access and acquisition settings.");
        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("Instrument").size(18.0).strong());
            ui.label(RichText::new(&self.detail).color(if self.connected {
                ACCENT
            } else {
                MUTED
            }));
            ui.add_space(8.0);
            egui::ComboBox::from_id_salt("cable")
                .width(420.0)
                .selected_text(
                    self.selected_device
                        .as_deref()
                        .unwrap_or("Automatic · single connected cable"),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.selected_device,
                        None,
                        "Automatic · single connected cable",
                    );
                    for d in &self.devices {
                        ui.selectable_value(
                            &mut self.selected_device,
                            Some(d.path.clone()),
                            format!("{} · {} · {}", d.label, d.serial, d.path),
                        );
                    }
                });
            ui.add_enabled_ui(
                self.recording.is_none() && !self.recording_pending && !self.file_busy,
                |ui| {
                    ui.horizontal(|ui| {
                        if theme::button(ui, "Connect", true).clicked() {
                            self.change_source(false);
                        }
                        if ui.button("Rescan").clicked() {
                            self.send(Command::Scan);
                        }
                        if ui
                            .add_enabled(
                                self.connected || self.demo,
                                egui::Button::new("Disconnect"),
                            )
                            .clicked()
                        {
                            self.send(Command::Disconnect);
                        }
                    });
                },
            );
            ui.add_space(8.0);
            theme::label(
                ui,
                "Supported: UNI-T UT61B+ with CH9329 USB cable (1a86:e429)",
            );
        });
        ui.add_space(16.0);
        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("Acquisition").size(18.0).strong());
            ui.horizontal(|ui| {
                ui.label("Request interval");
                let old = self.settings.interval_ms;
                egui::ComboBox::from_id_salt("interval")
                    .selected_text(format!("{old} ms"))
                    .show_ui(ui, |ui| {
                        for ms in [250, 500, 1000, 2000, 5000] {
                            ui.selectable_value(&mut self.settings.interval_ms, ms, format!("{ms} ms"));
                        }
                    });
                if old != self.settings.interval_ms {
                    self.send(Command::SetInterval(self.settings.interval_ms));
                    self.save_settings();
                }
            });
            theme::label(ui, "The meter determines how often its measurement changes. Faster requests can repeat a value.");
            theme::label(ui, "Statistics restart on reconnect or when the mode, unit, or relative setting changes.");
        });
        ui.add_space(16.0);
        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("Device access").size(18.0).strong());
            if cfg!(target_os = "linux") {
                ui.label("Linux uses its standard USB HID driver. A udev rule grants device access.");
                ui.label(RichText::new("packaging/70-uni-t-multimeter.rules").monospace().color(ACCENT));
                theme::label(ui, "Install the rule using the README instructions, then reconnect the cable.");
            } else {
                ui.label("The application uses the operating system's USB HID driver.");
            }
            theme::label(ui, "Enable USB transmission on the meter. Keep the optical connector seated against its port.");
        });
        ui.add_space(16.0);
        theme::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Demo signal").size(18.0).strong());
                    theme::label(
                        ui,
                        "Explore the interface with a clearly labeled simulated 3.3 V signal.",
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(
                        self.recording.is_none() && !self.recording_pending && !self.file_busy,
                        |ui| {
                            if ui.button("Start demo").clicked() {
                                self.change_source(true);
                                self.page = Page::Live;
                            }
                        },
                    );
                });
            });
        });
    }
    fn dialogs(&mut self, ctx: &egui::Context) {
        let mut open = self.open_dialog;
        let mut chosen = None;
        egui::Window::new("Open recording")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.label("CSV file path");
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.open_path)
                        .desired_width(f32::INFINITY)
                        .hint_text("recordings/capture-….csv"),
                );
                if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    || theme::button(ui, "Open session", true).clicked()
                {
                    chosen = Some(PathBuf::from(self.open_path.trim()));
                }
            });
        self.open_dialog = open;
        if let Some(path) = chosen {
            self.open_dialog = false;
            self.open_session(path, ctx.clone());
        }
    }
    fn capture(&mut self, ctx: &egui::Context) {
        if let Some(path) = self.screenshot.clone() {
            if !self.capture_requested && self.started.elapsed() > Duration::from_secs(4) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
                self.capture_requested = true;
            }
            let image = ctx.input(|i| {
                i.events.iter().find_map(|e| {
                    if let egui::Event::Screenshot { image, .. } = e {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
            });
            if let Some(image) = image {
                let result = (|| -> Result<(), String> {
                    let file = fs::File::create(&path).map_err(|e| e.to_string())?;
                    let mut encoder =
                        png::Encoder::new(file, image.width() as u32, image.height() as u32);
                    encoder.set_color(png::ColorType::Rgba);
                    encoder.set_depth(png::BitDepth::Eight);
                    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
                    let bytes: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                    writer.write_image_data(&bytes).map_err(|e| e.to_string())?;
                    Ok(())
                })();
                if let Err(e) = result {
                    eprintln!("Screenshot failed: {e}");
                }
                self.screenshot = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
    fn render(&mut self, ctx: &egui::Context) {
        self.poll();
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S))
            && !self.samples.is_empty()
            && !self.file_busy
        {
            self.export(ctx.clone());
        }
        self.sidebar(ctx);
        self.footer(ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(24))
            .show(ctx, |ui| {
                if let Some(error) = self.error.clone() {
                    egui::Frame::new()
                        .fill(RED.gamma_multiply(0.12))
                        .inner_margin(12)
                        .corner_radius(8)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(error).color(RED));
                                if ui.small_button("Dismiss").clicked() {
                                    self.error = None;
                                }
                            });
                        });
                    ui.add_space(12.0);
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.page {
                        Page::Live => self.live(ui),
                        Page::Sessions => self.sessions(ui),
                        Page::Settings => self.settings(ui),
                    });
            });
        self.dialogs(ctx);
        self.capture(ctx);
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}
impl eframe::App for Dashboard {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.render(ctx);
    }
}
impl Drop for Dashboard {
    fn drop(&mut self) {
        self.save_settings();
        let _ = self.commands.send(Command::Shutdown);
        let (_, replacement) = mpsc::channel();
        drop(std::mem::replace(&mut self.events, replacement));
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Some(worker) = self.file_worker.take() {
            let _ = worker.join();
        }
    }
}

fn format_value(value: f64) -> String {
    if value != 0.0 && (value.abs() < 0.0001 || value.abs() >= 1_000_000.0) {
        format!("{value:.3e}")
    } else {
        let s = format!("{value:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}
fn duration(t: f64) -> String {
    let s = t.max(0.0) as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}
fn clock_time(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}:{:02}", s / 3600 % 24, s / 60 % 60, s % 60)
}
fn file_stamp(ms: u64) -> String {
    time::OffsetDateTime::from_unix_timestamp((ms / 1000) as i64)
        .ok()
        .and_then(|t| {
            time::format_description::parse_borrowed::<2>(
                "[year][month][day]-[hour][minute][second]",
            )
            .ok()
            .and_then(|f| t.format(&f).ok())
        })
        .map(|s| format!("{s}-{:03}", ms % 1000))
        .unwrap_or_else(|| ms.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(
        app: &mut Dashboard,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 880.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| app.render(ctx),
        )
    }

    fn text_position(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.rect.center().to_vec2())
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| text_position(s, label)),
            _ => None,
        }
    }

    fn click(app: &mut Dashboard, ctx: &egui::Context, label: &str) {
        frame(app, ctx, vec![]);
        let output = frame(app, ctx, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|s| text_position(&s.shape, label))
            .unwrap_or_else(|| panic!("Missing control: {label}"));
        for pressed in [true, false] {
            frame(
                app,
                ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::default(),
                    },
                ],
            );
        }
    }

    fn wait_for(app: &mut Dashboard, condition: impl Fn(&Dashboard) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app.poll();
            assert!(app.error.is_none(), "{:?}", app.error);
            if condition(app) {
                return;
            }
            assert!(Instant::now() < deadline, "UI operation timed out");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn record_pause_stop_offline_and_replay_through_ui() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-data")
            .join(format!("ui-{}-{}", std::process::id(), device::timestamp()));
        fs::create_dir_all(&root).unwrap();
        let ctx = egui::Context::default();
        let mut app = Dashboard::new(&ctx, StoragePaths::portable(root.clone()), true, None, None);
        app.send(Command::SetInterval(250));
        wait_for(&mut app, |app| !app.samples.is_empty());
        click(&mut app, &ctx, "Record");
        wait_for(&mut app, |app| {
            app.recording.as_ref().is_some_and(|(_, n)| *n >= 2)
        });
        let path = app.recording.as_ref().unwrap().0.clone();
        click(&mut app, &ctx, "Pause plot");
        assert!(app.paused.is_some());
        let count = app.samples.len();
        wait_for(&mut app, |app| app.samples.len() > count);
        app.demo = false;
        app.connected = false;
        click(&mut app, &ctx, "Stop recording");
        wait_for(&mut app, |app| {
            app.recording.is_none() && !app.recording_pending
        });
        assert!(session::load_csv(&path).unwrap().len() >= 2);
        click(&mut app, &ctx, "02   Sessions");
        assert!(matches!(app.page, Page::Sessions));
        click(&mut app, &ctx, "Review");
        wait_for(&mut app, |app| app.replay.is_some());
        assert_eq!(app.replay.as_ref(), Some(&path));
        assert!(app.stats.count >= 2);
        click(&mut app, &ctx, "Export CSV");
        wait_for(&mut app, |app| !app.file_busy);
        assert_eq!(app.files.len(), 2);
        click(&mut app, &ctx, "03   Connection");
        assert!(matches!(app.page, Page::Settings));
        frame(&mut app, &ctx, vec![]);
        drop(app);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn values_keep_sign_and_small_magnitudes() {
        assert_eq!(format_value(0.0), "0");
        assert_eq!(format_value(-0.006), "-0.006");
        assert!(format_value(0.0000004).contains("e-"));
    }
    #[test]
    fn file_names_are_stable_utc() {
        assert_eq!(file_stamp(0), "19700101-000000-000");
    }
}
