//! The configuration window.

use std::time::{Duration, Instant};

use micy_core::device::Device;
use micy_core::protocol::*;
use micy_core::{KeyAction, Snapshot};
use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Layout, Pos2, Rect, RichText, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2,
};

use crate::theme::{self, *};

const BUTTON_LABELS: [&str; 6] = [
    "Left click",
    "Right click",
    "Middle click",
    "Back",
    "Forward",
    "Bottom",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Overview,
    Performance,
    Dpi,
    Buttons,
    Device,
}

impl Tab {
    const ALL: [Tab; 5] = [
        Tab::Overview,
        Tab::Performance,
        Tab::Dpi,
        Tab::Buttons,
        Tab::Device,
    ];

    fn label(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::Performance => "Performance",
            Tab::Dpi => "DPI stages",
            Tab::Buttons => "Buttons",
            Tab::Device => "Device",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::Performance => "Performance",
            Tab::Dpi => "Sensitivity",
            Tab::Buttons => "Button mapping",
            Tab::Device => "Device details",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Tab::Overview => "Battery, link and the settings you change most often.",
            Tab::Performance => "Sensor behaviour, polling and power saving.",
            Tab::Dpi => "Eight stages stored on the mouse. Click a stage to make it active.",
            Tab::Buttons => "Reassign what each physical button sends to the computer.",
            Tab::Device => "Everything the receiver reports about the connected mouse.",
        }
    }
}

#[derive(Clone, PartialEq)]
struct PerfDraft {
    polling: u16,
    lift_mm: f32,
    debounce: u8,
    sleep: u16,
    motion: bool,
    ripple: bool,
    snap: bool,
    sensor: u8,
}

impl PerfDraft {
    fn from_snapshot(snapshot: &Snapshot) -> Self {
        let config = snapshot.config.clone().unwrap_or_default();
        Self {
            polling: polling_hz_from_code(config.polling_code).unwrap_or(1000),
            lift_mm: config.lift_off_mm(),
            debounce: config.debounce_ms,
            sleep: config.sleep_seconds.max(30),
            motion: config.motion_sync,
            ripple: config.ripple_control,
            snap: config.linear_correction,
            sensor: snapshot.sensor_mode.unwrap_or(0),
        }
    }

    fn matches(&self, snapshot: &Snapshot) -> bool {
        let Some(config) = &snapshot.config else {
            return true;
        };
        let polling = polling_hz_from_code(config.polling_code).unwrap_or(1000);
        self.polling == polling
            && (self.lift_mm - config.lift_off_mm()).abs() < 0.05
            && self.debounce == config.debounce_ms
            && self.sleep == config.sleep_seconds.max(30)
            && self.motion == config.motion_sync
            && self.ripple == config.ripple_control
            && self.snap == config.linear_correction
            && snapshot
                .sensor_mode
                .map(|mode| mode == self.sensor)
                .unwrap_or(true)
    }
}

struct Toast {
    message: String,
    error: bool,
    at: Instant,
}

struct RemapDialog {
    index: usize,
    action: KeyAction,
    category: usize,
    search: String,
}

pub struct Micy {
    device: Option<Device>,
    snapshot: Option<Snapshot>,
    error: Option<String>,
    tab: Tab,
    toast: Option<Toast>,
    perf: PerfDraft,
    dpi: [u16; 8],
    active_stage: u8,
    remap: Option<RemapDialog>,
    last_poll: Instant,
}

impl Micy {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install(&cc.egui_ctx);
        let mut app = Self {
            device: None,
            snapshot: None,
            error: None,
            tab: Tab::Overview,
            toast: None,
            perf: PerfDraft {
                polling: 1000,
                lift_mm: 1.2,
                debounce: 8,
                sleep: 30,
                motion: true,
                ripple: false,
                snap: false,
                sensor: 0,
            },
            dpi: [0; 8],
            active_stage: 0,
            remap: None,
            last_poll: Instant::now(),
        };
        app.connect();
        app
    }

    // -- device plumbing ---------------------------------------------------

    fn connect(&mut self) {
        match Device::connect_any() {
            Ok(device) => {
                self.device = Some(device);
                self.error = None;
                self.refresh();
                match &self.snapshot {
                    Some(snapshot) if snapshot.awake => self.toast_ok("Connected"),
                    Some(_) => self.toast_ok("Mouse asleep — move it to wake it"),
                    None => {}
                }
            }
            Err(error) => {
                self.device = None;
                self.snapshot = None;
                self.error = Some(error.to_string());
            }
        }
    }

    fn refresh(&mut self) {
        let Some(mut device) = self.device.take() else {
            return;
        };
        if device.is_awake() {
            // The first identification can happen while the mouse is asleep,
            // so fill in the CID/MID and firmware once it answers.
            let _ = device.refresh_identity();
        }
        let result = device.read_snapshot();
        self.device = Some(device);
        match result {
            Ok(snapshot) => {
                let awake = snapshot.awake;
                self.snapshot = Some(snapshot);
                self.error = None;
                self.sync_drafts();
                if awake && self.toast.is_none() {
                    self.toast_ok("Read from device");
                }
            }
            Err(error) => {
                self.error = Some(error.to_string());
            }
        }
    }

    fn sync_drafts(&mut self) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        self.perf = PerfDraft::from_snapshot(snapshot);
        if let Some(dpi) = &snapshot.dpi {
            for (slot, stage) in self.dpi.iter_mut().zip(dpi.stages.iter()) {
                *slot = stage.x;
            }
            self.active_stage = dpi.current_index;
        }
    }

    fn refresh_config(&mut self) {
        if let Some(device) = &self.device {
            let config = device.config().ok();
            let sensor = device.sensor_mode().ok();
            if let Some(snapshot) = &mut self.snapshot {
                if config.is_some() {
                    snapshot.config = config;
                }
                if sensor.is_some() {
                    snapshot.sensor_mode = sensor;
                }
            }
        }
        self.sync_drafts();
    }

    fn refresh_dpi(&mut self) {
        if let Some(device) = &self.device {
            if let Ok(block) = device.dpi_block() {
                if let Some(snapshot) = &mut self.snapshot {
                    snapshot.dpi = Some(block);
                }
            }
        }
        self.sync_drafts();
    }

    fn refresh_buttons(&mut self) {
        if let Some(device) = &self.device {
            if let Ok(buttons) = device.buttons() {
                if let Some(snapshot) = &mut self.snapshot {
                    snapshot.buttons = buttons;
                }
            }
        }
    }

    fn poll_battery(&mut self) {
        self.last_poll = Instant::now();
        let Some(device) = &self.device else { return };
        if !device.is_awake() {
            if let Some(snapshot) = &mut self.snapshot {
                snapshot.awake = false;
            }
            return;
        }
        let battery = device.battery().ok();
        let charging = device.charging().ok();
        if let Some(snapshot) = &mut self.snapshot {
            if battery.is_some() {
                snapshot.battery = battery;
            }
            if charging.is_some() {
                snapshot.charging = charging;
            }
        }
    }

    fn toast_ok(&mut self, message: impl Into<String>) {
        self.toast = Some(Toast {
            message: message.into(),
            error: false,
            at: Instant::now(),
        });
    }

    fn toast_err(&mut self, error: impl std::fmt::Display) {
        self.toast = Some(Toast {
            message: error.to_string(),
            error: true,
            at: Instant::now(),
        });
    }

    // -- writes ------------------------------------------------------------

    fn apply_perf(&mut self) {
        if !self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.awake)
        {
            self.toast_err("Wake the mouse before changing settings");
            return;
        }
        let Some(device) = &self.device else { return };
        let perf = self.perf.clone();
        let mut errors: Vec<String> = Vec::new();
        let mut apply = |result: micy_core::Result<()>| {
            if let Err(error) = result {
                errors.push(error.to_string());
            }
        };
        apply(device.set_polling(perf.polling));
        apply(device.set_lift_off_level(lift_off_level(perf.lift_mm).clamp(1, 11)));
        apply(device.set_debounce(perf.debounce));
        apply(device.set_sleep(perf.sleep));
        apply(device.set_motion_sync(perf.motion));
        apply(device.set_ripple_control(perf.ripple));
        apply(device.set_angle_snapping(perf.snap));
        apply(device.set_sensor_mode(perf.sensor));
        drop(apply);

        if errors.is_empty() {
            self.toast_ok("Settings applied");
        } else {
            self.toast_err(errors.join(" · "));
        }
        self.refresh_config();
    }

    fn write_dpi(&mut self, index: usize) {
        if !self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.awake)
        {
            self.toast_err("Wake the mouse before changing settings");
            return;
        }
        let Some(device) = &self.device else { return };
        if self.dpi[index] == 0 {
            return;
        }
        let clamped = device.identity.model.sensor.clamp(self.dpi[index]);
        self.dpi[index] = clamped;
        let result = device.set_dpi_stage(index as u8, clamped);
        match result {
            Ok(()) => {
                if index as u8 == self.active_stage {
                    self.toast_ok(format!("Stage {} set to {clamped} DPI", index + 1));
                }
                self.refresh_dpi();
            }
            Err(error) => self.toast_err(error),
        }
    }

    fn activate_stage(&mut self, index: u8) {
        if !self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.awake)
        {
            self.toast_err("Wake the mouse before changing settings");
            return;
        }
        let Some(device) = &self.device else { return };
        match device.set_active_stage(index) {
            Ok(()) => {
                self.active_stage = index;
                self.toast_ok(format!("Stage {} active", index + 1));
                self.refresh_dpi();
            }
            Err(error) => self.toast_err(error),
        }
    }

    fn write_button(&mut self, index: usize, action: KeyAction) {
        if !self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.awake)
        {
            self.toast_err("Wake the mouse before changing settings");
            return;
        }
        let Some(device) = &self.device else { return };
        let result = device.set_button(index as u8, action, matches!(action, KeyAction::Default));
        match result {
            Ok(()) => {
                self.toast_ok(format!("{} remapped", BUTTON_LABELS[index]));
                self.refresh_buttons();
                self.remap = None;
            }
            Err(error) => self.toast_err(error),
        }
    }

    // -- chrome ------------------------------------------------------------

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.label(RichText::new("ATK").size(11.0).color(ACCENT).strong());
        ui.label(RichText::new("A9 PLUS").size(22.0).color(TEXT).strong());
        ui.add_space(2.0);
        ui.label(
            RichText::new(
                self.snapshot
                    .as_ref()
                    .map(|s| s.identity.display_name())
                    .unwrap_or_else(|| "No device".to_owned()),
            )
            .size(12.0)
            .color(MUTED),
        );
        ui.add_space(22.0);

        for tab in Tab::ALL {
            if nav_item(ui, self.tab == tab, tab.label()).clicked() {
                self.tab = tab;
            }
            ui.add_space(2.0);
        }

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(4.0);
            ui.label(RichText::new("micy · 0.1").size(10.0).color(FAINT));
            ui.add_space(6.0);
            let (dot, label, color) = match &self.snapshot {
                Some(snapshot) if snapshot.awake => ("●", "Mouse connected", ACCENT),
                Some(_) => ("●", "Mouse asleep", WARN),
                None => ("●", "No mouse", DANGER),
            };
            ui.label(
                RichText::new(format!("{dot}  {label}"))
                    .size(11.0)
                    .color(color),
            );
            ui.add_space(10.0);
            if ui
                .add(
                    egui::Button::new(RichText::new("Rescan").size(12.0))
                        .fill(CARD)
                        .stroke(Stroke::new(1.0, BORDER)),
                )
                .clicked()
            {
                self.connect();
            }
        });
    }

    fn header(&mut self, ui: &mut Ui) {
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(self.tab.title()).size(22.0).strong());
                ui.label(RichText::new(self.tab.subtitle()).size(12.0).color(MUTED));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(snapshot) = &self.snapshot {
                    battery_pill(ui, snapshot.battery, snapshot.charging.unwrap_or(false));
                }
                if ui
                    .add(
                        egui::Button::new(RichText::new("Refresh").size(12.0))
                            .fill(CARD)
                            .stroke(Stroke::new(1.0, BORDER)),
                    )
                    .on_hover_text("Re-read every setting from the mouse")
                    .clicked()
                {
                    self.refresh();
                    self.last_poll = Instant::now();
                    self.toast_ok("Read from device");
                }
            });
        });
        ui.add_space(6.0);
        separator(ui);
        ui.add_space(14.0);
    }

    fn content(&mut self, ui: &mut Ui) {
        self.header(ui);
        if self.device.is_none() {
            self.connection_problem(ui);
            return;
        }
        if self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| !snapshot.awake)
        {
            let response = egui::Frame::NONE
                .fill(Color32::from_rgb(0x24, 0x1e, 0x10))
                .stroke(Stroke::new(1.0, WARN))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("The mouse is asleep. Move it to wake it, then retry.")
                                .size(12.0)
                                .color(WARN),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add(
                                egui::Button::new(RichText::new("Retry").size(12.0))
                                    .fill(CARD)
                                    .stroke(Stroke::new(1.0, BORDER)),
                            )
                        })
                        .inner
                    })
                    .inner
                })
                .inner;
            ui.add_space(12.0);
            if response.clicked() {
                self.refresh();
            }
        }
        let asleep = self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| !snapshot.awake);
        if asleep && self.tab != Tab::Device {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Waiting for the mouse").size(18.0).strong());
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Settings will appear as soon as it answers.\n\
                         Move the mouse or click one of its buttons to wake it.",
                    )
                    .size(12.0)
                    .color(MUTED),
                );
            });
            return;
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                ui.add_space(2.0);
                match self.tab {
                    Tab::Overview => self.overview(ui),
                    Tab::Performance => self.performance(ui),
                    Tab::Dpi => self.dpi_panel(ui),
                    Tab::Buttons => self.buttons_panel(ui),
                    Tab::Device => self.device_panel(ui),
                }
                ui.add_space(28.0);
            });
    }

    fn connection_problem(&mut self, ui: &mut Ui) {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("No mouse found").size(20.0).strong());
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Wake the mouse, make sure its receiver is plugged in, then rescan.\n\
                     The app looks for the ATK vendor collection on any hidraw node.",
                )
                .size(13.0)
                .color(MUTED),
            );
            if let Some(error) = &self.error {
                ui.add_space(8.0);
                ui.label(RichText::new(error).size(12.0).color(DANGER));
            }
            ui.add_space(14.0);
            if ui
                .add(
                    egui::Button::new(RichText::new("Rescan devices").size(14.0))
                        .fill(ACCENT_SOFT)
                        .stroke(Stroke::new(1.0, ACCENT)),
                )
                .clicked()
            {
                self.connect();
            }
        });
    }

    // -- pages -------------------------------------------------------------

    fn overview(&mut self, ui: &mut Ui) {
        let snapshot = self.snapshot.clone().unwrap_or_else(empty_snapshot);

        ui.columns(2, |columns| {
            card(&mut columns[0], |ui| {
                ui.horizontal(|ui| {
                    battery_ring(ui, snapshot.battery, snapshot.charging.unwrap_or(false));
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Battery").size(12.0).color(MUTED));
                        ui.label(
                            RichText::new(
                                snapshot
                                    .battery
                                    .map(|level| format!("{level}%"))
                                    .unwrap_or_else(|| "—".to_owned()),
                            )
                            .size(30.0)
                            .strong(),
                        );
                        ui.label(
                            RichText::new(if snapshot.charging.unwrap_or(false) {
                                "Charging"
                            } else {
                                "On battery"
                            })
                            .size(12.0)
                            .color(MUTED),
                        );
                        if let Some(config) = &snapshot.config {
                            let hz = polling_hz_from_code(config.polling_code)
                                .map(|hz| format!("{hz} Hz"))
                                .unwrap_or_else(|| "—".to_owned());
                            ui.label(
                                RichText::new(format!(
                                    "{hz} polling · profile {}",
                                    config.profile + 1
                                ))
                                .size(12.0)
                                .color(FAINT),
                            );
                        }
                    });
                });
            });
            columns[0].add_space(6.0);
            card(&mut columns[1], |ui| {
                ui.label(RichText::new("Connected mouse").size(12.0).color(MUTED));
                ui.add_space(2.0);
                ui.label(
                    RichText::new(snapshot.identity.display_name())
                        .size(19.0)
                        .strong(),
                );
                ui.add_space(6.0);
                stat_line(ui, "Sensor", snapshot.identity.model.sensor.name);
                stat_line(
                    ui,
                    "Firmware",
                    snapshot.identity.firmware.as_deref().unwrap_or("—"),
                );
                stat_line(ui, "Link", snapshot.identity.link_name());
            });
        });

        ui.add_space(12.0);

        card(ui, |ui| {
            ui.label(RichText::new("Active DPI").size(12.0).color(MUTED));
            ui.add_space(6.0);
            if let Some(dpi) = &snapshot.dpi {
                ui.horizontal_wrapped(|ui| {
                    for (index, stage) in dpi.stages.iter().enumerate() {
                        if !stage.is_configured() {
                            continue;
                        }
                        let selected = index as u8 == dpi.current_index;
                        let swatch = Color32::from_rgb(stage.red, stage.green, stage.blue);
                        if dpi_pill(ui, selected, &stage.x.to_string(), swatch).clicked()
                            && !selected
                        {
                            self.activate_stage(index as u8);
                        }
                    }
                });
            } else {
                ui.label(
                    RichText::new("DPI table unavailable")
                        .size(12.0)
                        .color(FAINT),
                );
            }
        });

        ui.add_space(12.0);

        ui.columns(2, |columns| {
            card(&mut columns[0], |ui| {
                ui.label(RichText::new("Polling rate").size(12.0).color(MUTED));
                ui.add_space(8.0);
                self.polling_segments(ui);
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "Link supports up to {} Hz",
                        snapshot.identity.max_polling
                    ))
                    .size(11.0)
                    .color(FAINT),
                );
            });
            columns[0].add_space(6.0);
            card(&mut columns[1], |ui| {
                ui.label(RichText::new("Lift-off distance").size(12.0).color(MUTED));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{:.1} mm", self.perf.lift_mm))
                            .size(24.0)
                            .strong(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("level {}", lift_off_level(self.perf.lift_mm)))
                                .size(11.0)
                                .color(FAINT),
                        );
                    });
                });
                let response = ui.add(
                    egui::Slider::new(&mut self.perf.lift_mm, 0.7..=1.7)
                        .step_by(0.1)
                        .show_value(false),
                );
                if response.drag_stopped() || response.lost_focus() {
                    self.apply_perf();
                }
            });
        });

        ui.add_space(12.0);

        if let Some(config) = &snapshot.config {
            card(ui, |ui| {
                ui.label(RichText::new("At a glance").size(12.0).color(MUTED));
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    chip(ui, &format!("Debounce {} ms", config.debounce_ms));
                    chip(ui, &format!("Sleep {} s", config.sleep_seconds));
                    chip(
                        ui,
                        if config.motion_sync {
                            "Motion sync on"
                        } else {
                            "Motion sync off"
                        },
                    );
                    chip(
                        ui,
                        if config.linear_correction {
                            "Angle snap on"
                        } else {
                            "Angle snap off"
                        },
                    );
                    chip(
                        ui,
                        if config.ripple_control {
                            "Ripple on"
                        } else {
                            "Ripple off"
                        },
                    );
                    if let Some(mode) = snapshot.sensor_mode {
                        chip(ui, sensor_mode_name(mode).unwrap_or("Sensor —"));
                    }
                });
            });
        }
    }

    fn polling_segments(&mut self, ui: &mut Ui) {
        let max = self
            .snapshot
            .as_ref()
            .map(|s| s.identity.max_polling)
            .unwrap_or(1000);
        let options: [u16; 8] = [125, 250, 500, 1000, 2000, 4000, 8000, 16000];
        let mut chosen = None;
        ui.horizontal_wrapped(|ui| {
            for hz in options {
                if hz > max {
                    continue;
                }
                let selected = self.perf.polling == hz;
                let text = if hz >= 1000 {
                    format!("{}K", hz / 1000)
                } else {
                    hz.to_string()
                };
                if segment(ui, selected, &text).clicked() {
                    self.perf.polling = hz;
                    chosen = Some(hz);
                }
            }
        });
        if chosen.is_some() {
            self.apply_perf();
        }
    }

    fn performance(&mut self, ui: &mut Ui) {
        let snapshot = self.snapshot.clone().unwrap_or_else(empty_snapshot);
        let dirty = !self.perf.matches(&snapshot);

        card(ui, |ui| {
            ui.label(RichText::new("Polling rate").size(14.0).strong());
            ui.label(
                RichText::new("Reports per second. Lower rates save battery.")
                    .size(12.0)
                    .color(MUTED),
            );
            ui.add_space(8.0);
            self.polling_segments(ui);
        });
        ui.add_space(12.0);

        card(ui, |ui| {
            setting(
                ui,
                "Lift-off distance",
                "How high the mouse can be lifted before tracking stops.",
                |ui| {
                    ui.label(
                        RichText::new(format!("{:.1} mm", self.perf.lift_mm))
                            .size(13.0)
                            .strong(),
                    );
                    ui.add(
                        egui::Slider::new(&mut self.perf.lift_mm, 0.7..=1.7)
                            .step_by(0.1)
                            .show_value(false),
                    );
                },
            );
            separator(ui);
            setting(
                ui,
                "Debounce time",
                "Wait before accepting a second click. Lower is snappier.",
                |ui| {
                    ui.add(
                        egui::DragValue::new(&mut self.perf.debounce)
                            .range(0..=20)
                            .speed(1)
                            .suffix(" ms"),
                    );
                },
            );
            separator(ui);
            setting(
                ui,
                "Sleep timeout",
                "When idle, the sensor goes to sleep to save power.",
                |ui| {
                    ui.add(
                        egui::DragValue::new(&mut self.perf.sleep)
                            .range(30..=900)
                            .speed(10)
                            .suffix(" s"),
                    );
                },
            );
        });

        ui.add_space(12.0);

        card(ui, |ui| {
            setting(
                ui,
                "Motion sync",
                "Aligns sensor sampling with USB frames. Recommended on.",
                |ui| {
                    toggle(ui, &mut self.perf.motion);
                },
            );
            separator(ui);
            setting(
                ui,
                "Ripple control",
                "Smooths the cursor at very high DPI.",
                |ui| {
                    toggle(ui, &mut self.perf.ripple);
                },
            );
            separator(ui);
            setting(
                ui,
                "Angle snapping",
                "Straightens near-horizontal and near-vertical movement.",
                |ui| {
                    toggle(ui, &mut self.perf.snap);
                },
            );
        });

        ui.add_space(12.0);

        card(ui, |ui| {
            ui.label(RichText::new("Sensor mode").size(14.0).strong());
            ui.label(
                RichText::new("Trading latency against smoothing.")
                    .size(12.0)
                    .color(MUTED),
            );
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                let athletics = self
                    .snapshot
                    .as_ref()
                    .map(|s| s.identity.model.athletics_max)
                    .unwrap_or(false);
                for (code, name) in SENSOR_MODES {
                    let enabled = *code != 5 || athletics;
                    let selected = self.perf.sensor == *code;
                    if enabled {
                        if segment(ui, selected, name).clicked() {
                            self.perf.sensor = *code;
                        }
                    } else {
                        ui.scope(|ui| {
                            ui.disable();
                            segment(ui, false, name);
                        })
                        .response
                        .on_hover_text("Not available on this model");
                    }
                }
            });
        });

        ui.add_space(16.0);
        ui.horizontal(|ui| {
            let label = if dirty { "Apply changes" } else { "Saved" };
            let apply =
                egui::Button::new(RichText::new(label).size(14.0).strong().color(if dirty {
                    BG
                } else {
                    MUTED
                }))
                .fill(if dirty { ACCENT } else { CARD })
                .stroke(if dirty {
                    Stroke::new(1.0, ACCENT)
                } else {
                    Stroke::new(1.0, BORDER)
                });
            let response = ui.add_enabled(dirty, apply);
            if response.clicked() {
                self.apply_perf();
            }
            if dirty {
                ui.label(RichText::new("Unsaved changes").size(11.0).color(WARN));
            }
        });
    }

    fn dpi_panel(&mut self, ui: &mut Ui) {
        let snapshot = self.snapshot.clone().unwrap_or_else(empty_snapshot);
        let sensor = snapshot.identity.model.sensor;
        let stage_count = snapshot
            .dpi
            .as_ref()
            .map(|dpi| dpi.enabled().len())
            .unwrap_or(4);

        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Sensor range").size(12.0).color(MUTED));
                    ui.label(
                        RichText::new(format!(
                            "{}–{} DPI · {} step",
                            sensor.min_dpi, sensor.max_dpi, sensor.step
                        ))
                        .size(13.0),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{} active stages", stage_count))
                            .size(12.0)
                            .color(FAINT),
                    );
                });
            });
        });

        ui.add_space(12.0);

        let mut pending: Option<usize> = None;
        let mut activate: Option<u8> = None;
        card(ui, |ui| {
            for index in 0..DPI_STAGES {
                let is_active = index as u8 == self.active_stage;
                let stage = snapshot
                    .dpi
                    .as_ref()
                    .and_then(|dpi| dpi.stages.get(index))
                    .copied()
                    .unwrap_or_default();

                let configured = stage.is_configured();
                ui.horizontal(|ui| {
                    let dot_color = if is_active { ACCENT } else { BORDER };
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                    ui.painter().circle_filled(
                        rect.center(),
                        5.0,
                        if is_active {
                            ACCENT
                        } else if configured {
                            CARD_HI
                        } else {
                            CARD
                        },
                    );
                    ui.painter()
                        .circle_stroke(rect.center(), 7.0, Stroke::new(1.0, dot_color));
                    if response.clicked() && configured {
                        activate = Some(index as u8);
                    }
                    response.on_hover_text(if configured {
                        "Make this the active stage"
                    } else {
                        "Unused stage"
                    });

                    ui.add_space(4.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(94.0, 24.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            let label = if configured {
                                format!("Stage {}", index + 1)
                            } else {
                                format!("Stage {} · unused", index + 1)
                            };
                            ui.label(RichText::new(label).size(13.0).color(if !configured {
                                FAINT
                            } else if is_active {
                                TEXT
                            } else {
                                MUTED
                            }));
                        },
                    );

                    let drag = ui
                        .scope(|ui| {
                            if !configured {
                                ui.visuals_mut().override_text_color = Some(FAINT);
                            }
                            ui.add(
                                egui::DragValue::new(&mut self.dpi[index])
                                    .range(
                                        (if configured { sensor.min_dpi } else { 0 })
                                            ..=sensor.max_dpi,
                                    )
                                    .speed(sensor.step as f64)
                                    .suffix(if configured { " DPI" } else { "" }),
                            )
                        })
                        .inner;
                    if drag.drag_stopped() || drag.lost_focus() {
                        pending = Some(index);
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if stage.is_configured() {
                            let color = Color32::from_rgb(stage.red, stage.green, stage.blue);
                            if snapshot.identity.model.dpi_rgb {
                                let _ = color;
                            } else {
                                let (rect, _) =
                                    ui.allocate_exact_size(Vec2::new(22.0, 8.0), Sense::hover());
                                ui.painter().rect_filled(
                                    rect,
                                    CornerRadius::same(4),
                                    Color32::from_rgb(
                                        stage.red.max(40),
                                        stage.green.max(40),
                                        stage.blue.max(40),
                                    ),
                                );
                            }
                        }
                        if is_active {
                            ui.label(RichText::new("ACTIVE").size(10.0).color(ACCENT));
                        }
                    });
                });
                if index + 1 < DPI_STAGES {
                    separator(ui);
                }
            }
        });

        if let Some(index) = pending {
            self.write_dpi(index);
        }
        if let Some(index) = activate {
            self.activate_stage(index);
        }

        ui.add_space(10.0);
        ui.label(
            RichText::new(
                "Values are clamped to the sensor grid and written to the mouse. \
                 Click a stage dot to make it the active stage.",
            )
            .size(11.0)
            .color(FAINT),
        );
    }

    fn buttons_panel(&mut self, ui: &mut Ui) {
        let buttons = self.snapshot.as_ref().map(|s| s.buttons);
        card(ui, |ui| {
            for index in 0..KEY_RECORD_COUNT {
                let action = buttons
                    .map(|list| list[index])
                    .unwrap_or(KeyAction::Default);
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(150.0, 24.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(RichText::new(BUTTON_LABELS[index]).size(13.0).strong());
                        },
                    );
                    ui.label(RichText::new("→").size(13.0).color(FAINT));
                    ui.label(RichText::new(action.to_string()).size(13.0).color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Change").size(12.0))
                                    .fill(CARD_HI)
                                    .stroke(Stroke::new(1.0, BORDER)),
                            )
                            .clicked()
                        {
                            let category = match action {
                                KeyAction::DpiCycle | KeyAction::DpiUp | KeyAction::DpiDown => 1,
                                KeyAction::Scroll(_) => 2,
                                KeyAction::Profile(_) | KeyAction::ProfileLoop => 3,
                                KeyAction::Keyboard { .. } => 4,
                                _ => 0,
                            };
                            self.remap = Some(RemapDialog {
                                index,
                                action,
                                category,
                                search: String::new(),
                            });
                        }
                    });
                });
                if index + 1 < KEY_RECORD_COUNT {
                    separator(ui);
                }
            }
        });
        ui.add_space(10.0);
        ui.label(
            RichText::new(
                "Changes are written to the mouse immediately. Pick “Default” to restore \
                 the firmware behaviour for that button.",
            )
            .size(11.0)
            .color(FAINT),
        );
    }

    fn device_panel(&mut self, ui: &mut Ui) {
        let snapshot = self.snapshot.clone().unwrap_or_else(empty_snapshot);
        let identity = &snapshot.identity;
        let device_path = self
            .device
            .as_ref()
            .map(|d| d.path.display().to_string())
            .unwrap_or_default();
        let vendor_product = self
            .device
            .as_ref()
            .map(|d| format!("{:04x}:{:04x}", d.vendor_id, d.product_id))
            .unwrap_or_default();

        card(ui, |ui| {
            ui.label(RichText::new("Identity").size(12.0).color(MUTED));
            ui.add_space(6.0);
            stat_line(ui, "Model", &identity.display_name());
            stat_line(
                ui,
                "CID / MID",
                &identity
                    .cid
                    .map(|cid| format!("{cid}, {}", identity.mid.unwrap_or(0)))
                    .unwrap_or_else(|| "—".to_owned()),
            );
            stat_line(ui, "Sensor", identity.model.sensor.name);
            stat_line(
                ui,
                "Mouse firmware",
                identity.firmware.as_deref().unwrap_or("—"),
            );
            stat_line(
                ui,
                "Receiver firmware",
                identity.dongle_firmware.as_deref().unwrap_or("—"),
            );
            stat_line(ui, "Link", identity.link_name());
            stat_line(ui, "Max polling", &format!("{} Hz", identity.max_polling));
        });

        ui.add_space(12.0);

        card(ui, |ui| {
            ui.label(RichText::new("Connection").size(12.0).color(MUTED));
            ui.add_space(6.0);
            stat_line(ui, "Node", &device_path);
            stat_line(ui, "USB id", &vendor_product);
            stat_line(
                ui,
                "Route",
                if self.device.as_ref().is_some_and(|d| d.is_receiver) {
                    "Receiver → mouse"
                } else {
                    "Direct"
                },
            );
            stat_line(ui, "Product", &identity.product);
        });

        ui.add_space(12.0);

        card(ui, |ui| {
            ui.label(RichText::new("Feature support").size(12.0).color(MUTED));
            ui.add_space(6.0);
            feature(ui, "Per-stage RGB", identity.model.dpi_rgb);
            feature(ui, "Far distance mode", identity.model.far_distance);
            feature(ui, "Competitive Max", identity.model.athletics_max);
            feature(ui, "Profiles", identity.model.profiles > 1);
            ui.add_space(10.0);
            ui.label(
                RichText::new("Features the model does not expose are hidden rather than faked.")
                    .size(11.0)
                    .color(FAINT),
            );
        });

        ui.add_space(16.0);
        if ui
            .add(
                egui::Button::new(RichText::new("Reconnect").size(13.0))
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, BORDER)),
            )
            .clicked()
        {
            self.connect();
        }
    }

    // -- overlays ----------------------------------------------------------

    fn remap_window(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &mut self.remap else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let index = dialog.index;
        let mut closed = false;

        egui::Window::new("Remap button")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_width(420.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(RichText::new(BUTTON_LABELS[index]).size(17.0).strong());
                ui.label(
                    RichText::new("Choose what this button sends.")
                        .size(12.0)
                        .color(MUTED),
                );
                ui.add_space(8.0);

                ui.horizontal_wrapped(|ui| {
                    for (slot, title) in ["Mouse", "DPI", "Scroll", "Profile", "Keyboard"]
                        .iter()
                        .enumerate()
                    {
                        if segment(ui, dialog.category == slot, title).clicked() {
                            dialog.category = slot;
                        }
                    }
                });
                ui.add_space(10.0);
                separator(ui);
                ui.add_space(10.0);

                match dialog.category {
                    0 => {
                        for button in [
                            MouseButton::Left,
                            MouseButton::Right,
                            MouseButton::Middle,
                            MouseButton::Back,
                            MouseButton::Forward,
                        ] {
                            let selected = dialog.action == KeyAction::Mouse(button);
                            if action_row(ui, button.name(), selected).clicked() {
                                dialog.action = KeyAction::Mouse(button);
                            }
                        }
                    }
                    1 => {
                        for (action, name) in [
                            (KeyAction::DpiCycle, "Cycle DPI stages"),
                            (KeyAction::DpiUp, "Increase DPI"),
                            (KeyAction::DpiDown, "Decrease DPI"),
                        ] {
                            let selected = dialog.action == action;
                            if action_row(ui, name, selected).clicked() {
                                dialog.action = action;
                            }
                        }
                    }
                    2 => {
                        for (direction, name) in [
                            (ScrollDirection::Up, "Scroll up"),
                            (ScrollDirection::Down, "Scroll down"),
                            (ScrollDirection::Left, "Scroll left"),
                            (ScrollDirection::Right, "Scroll right"),
                        ] {
                            let action = KeyAction::Scroll(direction);
                            let selected = dialog.action == action;
                            if action_row(ui, name, selected).clicked() {
                                dialog.action = action;
                            }
                        }
                    }
                    3 => {
                        for profile in 0..4u8 {
                            let action = KeyAction::Profile(profile);
                            let selected = dialog.action == action;
                            if action_row(ui, &format!("Profile {}", profile + 1), selected)
                                .clicked()
                            {
                                dialog.action = action;
                            }
                        }
                        let selected = dialog.action == KeyAction::ProfileLoop;
                        if action_row(ui, "Cycle profiles", selected).clicked() {
                            dialog.action = KeyAction::ProfileLoop;
                        }
                    }
                    _ => {
                        let mut modifiers = match dialog.action {
                            KeyAction::Keyboard { modifiers, .. } => modifiers,
                            _ => 0u8,
                        };
                        let mut modifiers_changed = false;
                        ui.horizontal(|ui| {
                            for (mask, label) in [
                                (MOD_CTRL, "Ctrl"),
                                (MOD_SHIFT, "Shift"),
                                (MOD_ALT, "Alt"),
                                (MOD_WIN, "Win"),
                            ] {
                                let mut on = modifiers & mask != 0;
                                if ui.checkbox(&mut on, label).changed() {
                                    if on {
                                        modifiers |= mask;
                                    } else {
                                        modifiers &= !mask;
                                    }
                                    modifiers_changed = true;
                                }
                            }
                        });
                        if modifiers_changed {
                            if let KeyAction::Keyboard { usage, .. } = dialog.action {
                                dialog.action = KeyAction::Keyboard { modifiers, usage };
                            }
                        }
                        ui.add_space(4.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut dialog.search)
                                .hint_text("Search keys…")
                                .desired_width(f32::INFINITY),
                        );
                        let query = dialog.search.to_lowercase();
                        egui::ScrollArea::vertical()
                            .max_height(190.0)
                            .auto_shrink([false; 2])
                            .show(ui, |ui| {
                                for (code, name) in KEYBOARD_KEYS {
                                    if !query.is_empty() && !name.to_lowercase().contains(&query) {
                                        continue;
                                    }
                                    let selected = matches!(
                                        dialog.action,
                                        KeyAction::Keyboard { usage, .. } if usage == *code
                                    );
                                    if action_row(ui, name, selected).clicked() {
                                        dialog.action = KeyAction::Keyboard {
                                            modifiers,
                                            usage: *code,
                                        };
                                    }
                                }
                            });
                    }
                }

                ui.add_space(12.0);
                separator(ui);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Apply").size(13.0).strong().color(BG))
                                .fill(ACCENT)
                                .stroke(Stroke::new(1.0, ACCENT)),
                        )
                        .clicked()
                    {
                        apply = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Restore default").size(13.0))
                                .fill(CARD)
                                .stroke(Stroke::new(1.0, BORDER)),
                        )
                        .clicked()
                    {
                        dialog.action = KeyAction::Default;
                        apply = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(RichText::new("Cancel").size(13.0)).clicked() {
                            closed = true;
                        }
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Disable").size(13.0))
                                    .fill(CARD)
                                    .stroke(Stroke::new(1.0, BORDER)),
                            )
                            .clicked()
                        {
                            dialog.action = KeyAction::Disabled;
                            apply = true;
                        }
                    });
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("Preview: {}", dialog.action))
                        .size(11.0)
                        .color(FAINT),
                );
            });

        if !open || closed {
            self.remap = None;
            return;
        }
        if apply {
            let action = self
                .remap
                .as_ref()
                .map(|d| d.action)
                .unwrap_or(KeyAction::Default);
            self.write_button(index, action);
        }
    }

    fn toast_ui(&mut self, ctx: &egui::Context) {
        let Some(toast) = &self.toast else { return };
        if toast.at.elapsed() > Duration::from_secs(4) {
            self.toast = None;
            return;
        }
        let (fill, stroke, color) = if toast.error {
            (Color32::from_rgb(0x2a, 0x14, 0x13), DANGER, DANGER)
        } else {
            (Color32::from_rgb(0x18, 0x22, 0x0f), ACCENT, ACCENT)
        };
        egui::Area::new(egui::Id::unique("atk-toast"))
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -22.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(fill)
                    .stroke(Stroke::new(1.0, stroke))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(16, 9))
                    .show(ui, |ui| {
                        ui.label(RichText::new(&toast.message).size(12.0).color(color));
                    });
            });
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}

impl eframe::App for Micy {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let asleep = self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| !snapshot.awake);
        let poll_every = if asleep {
            Duration::from_secs(5)
        } else {
            Duration::from_secs(30)
        };
        if self.last_poll.elapsed() > poll_every {
            self.last_poll = Instant::now();
            if self.device.is_some() {
                if asleep {
                    let awake = self.device.as_ref().is_some_and(|device| device.is_awake());
                    if awake {
                        self.refresh();
                        self.toast_ok("Mouse woke up");
                    }
                } else {
                    self.poll_battery();
                }
            }
        }
        ui.ctx()
            .request_repaint_after(poll_every.min(Duration::from_secs(5)));

        egui::Panel::left("atk-nav")
            .exact_size(216.0)
            .resizable(false)
            .frame(
                egui::Frame::NONE
                    .fill(SIDEBAR)
                    .inner_margin(egui::Margin::symmetric(16, 14)),
            )
            .show(ui, |ui| self.sidebar(ui));

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(24, 8)),
            )
            .show(ui, |ui| self.content(ui));

        self.remap_window(ui.ctx());
        self.toast_ui(ui.ctx());
    }
}

// ---------------------------------------------------------------------------
// Small widgets
// ---------------------------------------------------------------------------

fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let width = ui.available_width();
    egui::Frame::NONE
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_min_width((width - 34.0).max(0.0));
            add(ui)
        })
        .inner
}

fn separator(ui: &mut Ui) {
    ui.add_space(8.0);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0, BORDER);
    ui.add_space(8.0);
}

fn setting(ui: &mut Ui, title: &str, description: &str, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 230.0).max(140.0);
        ui.allocate_ui_with_layout(Vec2::new(width, 20.0), Layout::top_down(Align::Min), |ui| {
            ui.label(RichText::new(title).size(13.0));
            if !description.is_empty() {
                ui.label(RichText::new(description).size(11.0).color(FAINT));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| control(ui));
    });
}

fn stat_line(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0).color(MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).size(12.0).color(TEXT));
        });
    });
}

fn feature(ui: &mut Ui, label: &str, enabled: bool) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0).color(MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (text, color) = if enabled {
                ("Supported", ACCENT)
            } else {
                ("Not on this model", FAINT)
            };
            ui.label(RichText::new(text).size(12.0).color(color));
        });
    });
}

fn nav_item(ui: &mut Ui, selected: bool, label: &str) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click());
    let hovered = response.hovered();
    let fill = if selected {
        ACCENT_SOFT
    } else if hovered {
        CARD
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    if selected {
        let bar = Rect::from_min_size(
            Pos2::new(rect.left(), rect.top() + 8.0),
            Vec2::new(3.0, rect.height() - 16.0),
        );
        ui.painter().rect_filled(bar, CornerRadius::same(2), ACCENT);
    }
    let color = if selected || hovered { TEXT } else { MUTED };
    ui.painter().text(
        Pos2::new(rect.left() + 14.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        color,
    );
    response
}

fn segment(ui: &mut Ui, selected: bool, label: &str) -> egui::Response {
    let text = RichText::new(label)
        .size(12.0)
        .color(if selected { BG } else { TEXT });
    let button = egui::Button::new(text)
        .fill(if selected { ACCENT } else { CARD_HI })
        .stroke(Stroke::new(1.0, if selected { ACCENT } else { BORDER }))
        .corner_radius(CornerRadius::same(7));
    ui.add(button)
}

fn toggle(ui: &mut Ui, value: &mut bool) -> egui::Response {
    let desired = Vec2::new(40.0, 22.0);
    let (rect, mut response) = ui.allocate_exact_size(desired, Sense::click());
    let t = ui.ctx().animate_bool(response.id, *value);
    let track = if *value {
        ACCENT
    } else {
        Color32::from_rgb(0x2c, 0x32, 0x3b)
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(11), track);
    let knob_x = egui::lerp((rect.left() + 11.0)..=(rect.right() - 11.0), t);
    ui.painter().circle_filled(
        Pos2::new(knob_x, rect.center().y),
        8.0,
        if *value { BG } else { MUTED },
    );
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response
}

fn battery_pill(ui: &mut Ui, level: Option<u8>, charging: bool) {
    let text = match level {
        Some(level) => {
            if charging {
                format!("{level}% · charging")
            } else {
                format!("{level}%")
            }
        }
        None => "Battery —".to_owned(),
    };
    let color = match level {
        Some(0..=15) => DANGER,
        _ => ACCENT,
    };
    egui::Frame::NONE
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(egui::Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).color(color));
        });
}

fn chip(ui: &mut Ui, label: &str) {
    egui::Frame::NONE
        .fill(CARD_HI)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(9, 5))
        .show(ui, |ui| {
            ui.label(RichText::new(label).size(11.0).color(MUTED));
        });
}

fn dpi_pill(ui: &mut Ui, selected: bool, label: &str, swatch: Color32) -> egui::Response {
    let text = RichText::new(label)
        .size(13.0)
        .strong()
        .color(if selected { BG } else { TEXT });
    let button = egui::Button::new(text)
        .fill(if selected { ACCENT } else { CARD_HI })
        .stroke(Stroke::new(1.0, if selected { ACCENT } else { BORDER }))
        .corner_radius(CornerRadius::same(8));
    let swatch = (swatch.r() > 20 || swatch.g() > 20 || swatch.b() > 20).then_some(swatch);
    let response = ui.scope(|ui| {
        if let Some(swatch) = swatch {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(10.0, 10.0), Sense::hover());
            ui.painter().circle_filled(rect.center(), 4.5, swatch);
        }
        ui.add(button)
    });
    response.inner
}

fn action_row(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
    let fill = if selected {
        ACCENT_SOFT
    } else if response.hovered() {
        CARD_HI
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
    if selected {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(7),
            Stroke::new(1.0, ACCENT),
            StrokeKind::Inside,
        );
    }
    ui.painter().text(
        Pos2::new(rect.left() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.5),
        if selected { ACCENT } else { TEXT },
    );
    response
}

fn battery_ring(ui: &mut Ui, level: Option<u8>, charging: bool) {
    let size = 128.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let painter = ui.painter();
    let center = rect.center();
    let radius = size / 2.0 - 10.0;
    painter.circle_stroke(center, radius, Stroke::new(9.0, CARD_HI));

    if let Some(level) = level {
        let fraction = (level.min(100) as f32 / 100.0).max(0.02);
        let color = if level <= 15 { DANGER } else { ACCENT };
        let start = -std::f32::consts::FRAC_PI_2;
        let steps = ((fraction * 90.0) as usize).max(2);
        let points: Vec<Pos2> = (0..=steps)
            .map(|step| {
                let angle = start + std::f32::consts::TAU * fraction * step as f32 / steps as f32;
                center + Vec2::new(angle.cos(), angle.sin()) * radius
            })
            .collect();
        painter.add(Shape::line(points, Stroke::new(9.0, color)));
    }

    painter.text(
        center + Vec2::new(0.0, -2.0),
        Align2::CENTER_CENTER,
        level
            .map(|level| format!("{level}%"))
            .unwrap_or_else(|| "—".to_owned()),
        FontId::proportional(22.0),
        TEXT,
    );
    painter.text(
        center + Vec2::new(0.0, 20.0),
        Align2::CENTER_CENTER,
        if charging { "CHARGING" } else { "BATTERY" },
        FontId::proportional(8.0),
        MUTED,
    );
}

fn empty_snapshot() -> Snapshot {
    Snapshot {
        identity: micy_core::Identity {
            model: micy_core::model::fallback(""),
            cid: None,
            mid: None,
            firmware: None,
            dongle_firmware: None,
            link_code: None,
            max_polling: 1000,
            product: String::new(),
        },
        battery: None,
        charging: None,
        config: None,
        dpi: None,
        buttons: [KeyAction::Default; KEY_RECORD_COUNT],
        sensor_mode: None,
        far_distance: None,
        awake: false,
    }
}
