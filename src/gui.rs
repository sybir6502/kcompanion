//! The window: presets, every knob of the patch, the status of the audio side and an
//! on-screen keyboard (mouse, or the computer keyboard: A W S E D F T G Y H U J K,
//! Z and X shift the octave). Changes go to the audio thread as whole patches.
//! The network bar ([`network`]) joins a recorder, as in gcompanion.

mod network;

pub(crate) use network::host_name;

use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use dsp::synth::envelope::{ATTACK_RANGE, DECAY_RANGE};
use dsp::synth::lfo::{MAX_DELAY_S, RATE_RANGE};
use dsp::synth::{EnvelopeSettings, LfoShape, NoiseColor, Wave};
use eframe::egui::{self, Color32, Key, RichText, Sense, Stroke, Vec2};
use kcompanion::engine::{Command, Remote, Status};
use kcompanion::fx::{EQ_MAX_DB, EQ_MID_HZ, EqPatch};
use kcompanion::midi::{MidiMessage, cc};
use kcompanion::patch::{FilterKind, MAX_UNISON, MAX_VOICES, OscPatch, Patch, PlayMode};
use kcompanion::presets::{Config, Preset, Store, factory, valid_name};

use crate::audio::Audio;
use crate::discovery::Discovery;
use crate::link::Link;

/// Width of a knob group.
const GROUP_W: f32 = 250.0;
/// Knob ranges of the effects (from `dsp`).
const CHORUS_RATE: (f32, f32) = (dsp::modulation::MIN_RATE_HZ, dsp::modulation::MAX_RATE_HZ);
const DELAY_MS: (f32, f32) = (dsp::delay::MIN_TIME_MS, dsp::delay::MAX_TIME_MS);
const DELAY_FEEDBACK: f32 = dsp::delay::MAX_FEEDBACK;
const DAMPING_HZ: (f32, f32) = (dsp::delay::MIN_DAMPING_HZ, dsp::delay::MAX_DAMPING_HZ);
const ROOM_M: (f32, f32) = (dsp::reverb::MIN_ROOM_M, dsp::reverb::MAX_ROOM_M);
const REVERB_S: (f32, f32) = (dsp::reverb::MIN_TIME_S, dsp::reverb::MAX_TIME_S);
/// Keys on screen: two octaves and the top C.
const KEYS: u8 = 25;
/// Computer keys for one octave and the next C, starting at the keyboard's base note.
const COMPUTER_KEYS: [Key; 13] = [
    Key::A,
    Key::W,
    Key::S,
    Key::E,
    Key::D,
    Key::F,
    Key::T,
    Key::G,
    Key::Y,
    Key::H,
    Key::U,
    Key::J,
    Key::K,
];
/// The state is saved this long after the last change (and when the window closes).
const SAVE_AFTER: Duration = Duration::from_secs(2);
/// How long the MIDI light stays on after a message.
const MIDI_LIGHT: Duration = Duration::from_millis(150);

/// Where the current patch came from.
#[derive(Clone, Debug, PartialEq)]
enum Source {
    Factory(String),
    User(String),
}

impl Source {
    fn name(&self) -> &str {
        match self {
            Source::Factory(n) | Source::User(n) => n,
        }
    }
}

struct App {
    audio: Audio,
    remote: Remote,
    patch: Patch,
    /// The patch the audio side has.
    sent: Patch,
    /// The patch as loaded or saved, to tell whether it changed.
    loaded: Patch,
    source: Option<Source>,
    factory: Vec<Preset>,
    store: Option<Store>,
    user: Vec<String>,
    name: String,
    confirm_delete: bool,
    message: String,
    status: Status,
    peak_hold: (f32, Instant),
    /// Strongest limiting lately (lowest gain) and when it was seen.
    limit_hold: (f32, Instant),
    midi_seen: (u32, Instant),
    /// Lowest note of the on-screen keyboard.
    base: u8,
    mouse_note: Option<u8>,
    computer: [bool; COMPUTER_KEYS.len()],
    /// Notes this window holds down.
    lit: [bool; 128],
    /// Everything remembered between runs (the patch fields are filled in when saving).
    settings: Config,
    /// Where to save it, what was saved and when it changed since.
    config_dir: Option<PathBuf>,
    saved: Config,
    changed_at: Option<Instant>,
    // Network (see `network.rs`).
    discovery: Result<Discovery, String>,
    link: Option<Link>,
    /// The user left the recorder: do not join it again by itself.
    left: bool,
    /// Connect ports by itself (off with `--no-connect`).
    connect: bool,
    last_second: Instant,
    last_frame: Instant,
    /// Start of the current xrun window and the count at its start.
    xrun_window: (Instant, u64),
    /// Headphone meters, dB: the monitor mix and the synth.
    meters: [f32; 2],
}

/// Runs the window until it is closed; the configuration is saved in `config_dir` a
/// moment after each change and at the end.
pub fn run(
    audio: Audio,
    remote: Remote,
    config: Config,
    config_dir: Option<PathBuf>,
    connect: bool,
) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("kcompanion")
            .with_app_id("kcompanion")
            .with_inner_size([1120.0, 880.0])
            .with_min_inner_size([800.0, 600.0]),
        ..Default::default()
    };
    let start = config;
    let factory = factory();
    let store = Store::user();
    let source = start.preset.as_ref().map(|name| {
        let user = store.as_ref().is_some_and(|s| s.list().contains(name));
        if user {
            Source::User(name.clone())
        } else {
            Source::Factory(name.clone())
        }
    });
    // "Changed" is measured against the preset as saved.
    let loaded = match &source {
        Some(Source::User(n)) => store.as_ref().and_then(|s| s.load(n).ok()),
        Some(Source::Factory(n)) => factory.iter().find(|p| &p.name == n).map(|p| p.patch),
        None => None,
    }
    .unwrap_or(start.patch);
    eframe::run_native(
        "kcompanion",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            let user = store.as_ref().map(Store::list).unwrap_or_default();
            Ok(Box::new(App {
                audio,
                remote,
                patch: start.patch,
                sent: start.patch,
                loaded,
                name: source
                    .as_ref()
                    .map(|s| s.name().to_owned())
                    .unwrap_or_default(),
                source,
                factory,
                store,
                user,
                confirm_delete: false,
                message: String::new(),
                status: Status::default(),
                peak_hold: (0.0, Instant::now()),
                limit_hold: (1.0, Instant::now()),
                midi_seen: (0, Instant::now() - MIDI_LIGHT),
                base: 48,
                mouse_note: None,
                computer: [false; COMPUTER_KEYS.len()],
                lit: [false; 128],
                settings: start.clone(),
                config_dir,
                saved: start,
                changed_at: None,
                discovery: Discovery::start()
                    .map_err(|e| format!("nie mogę nasłuchiwać recorderów na porcie 9499: {e}")),
                link: None,
                left: false,
                connect,
                last_second: Instant::now() - Duration::from_secs(2),
                last_frame: Instant::now(),
                // The first seconds are left out: PipeWire switching the buffer clicks.
                xrun_window: (Instant::now() + Duration::from_secs(5), 0),
                meters: [f32::NEG_INFINITY; 2],
            }))
        }),
    )
}

/// The error alone in a window, when the program cannot start (e.g. no sound server).
pub fn error_window(text: String) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("kcompanion")
            .with_app_id("kcompanion")
            .with_inner_size([520.0, 200.0]),
        ..Default::default()
    };
    eframe::run_ui_native("kcompanion", options, move |ui, _| {
        ui.ctx().set_visuals(egui::Visuals::dark());
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Nie mogę uruchomić dźwięku");
            ui.add_space(8.0);
            ui.label(&text);
        });
    })
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll();
        self.poll_network();
        if !ctx.egui_wants_keyboard_input() {
            self.computer_keys(&ctx);
        }
        egui::Panel::top("presets").show(ui, |ui| {
            ui.add_space(6.0);
            self.top_bar(ui);
            ui.add_space(4.0);
        });
        egui::Panel::top("network").show(ui, |ui| {
            ui.add_space(4.0);
            self.network_bar(ui);
            ui.add_space(4.0);
        });
        egui::Panel::bottom("keyboard").show(ui, |ui| {
            ui.add_space(6.0);
            self.keyboard(ui);
            ui.add_space(6.0);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.knobs(ui));
        });
        self.send_patch();
        self.keep_config();
        ctx.request_repaint_after(Duration::from_millis(33));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.changed_at = Some(Instant::now() - SAVE_AFTER);
        self.keep_config();
        if let Some(link) = self.link.take() {
            link.close(&mut self.audio);
        }
    }
}

impl App {
    fn poll(&mut self) {
        if let Some(s) = self.remote.poll() {
            self.status = s;
        }
        let now = Instant::now();
        if self.status.peak >= self.peak_hold.0 || now - self.peak_hold.1 > Duration::from_secs(1) {
            self.peak_hold = (self.status.peak, now);
        }
        if self.status.limiter <= self.limit_hold.0
            || now - self.limit_hold.1 > Duration::from_secs(1)
        {
            self.limit_hold = (self.status.limiter, now);
        }
        if self.status.midi != self.midi_seen.0 {
            self.midi_seen = (self.status.midi, now);
        }
    }

    /// Updates the shared configuration and saves it once changes stop for a moment.
    fn keep_config(&mut self) {
        self.settings.patch = self.patch;
        self.settings.preset = self.source.as_ref().map(|s| s.name().to_owned());
        let now = self.settings.clone();
        if now == self.saved {
            self.changed_at = None;
            return;
        }
        let since = *self.changed_at.get_or_insert_with(Instant::now);
        if since.elapsed() >= SAVE_AFTER
            && let Some(dir) = &self.config_dir
        {
            if let Err(e) = now.save(dir) {
                self.message = format!("Nie zapisano ustawień: {e:#}");
            }
            self.saved = now;
            self.changed_at = None;
        }
    }

    fn send_patch(&mut self) {
        if self.patch != self.sent {
            self.patch = self.patch.clamped();
            if self.remote.send(Command::Patch(self.patch)) {
                self.sent = self.patch;
            }
        }
    }

    fn midi(&mut self, msg: MidiMessage) {
        match msg {
            MidiMessage::NoteOn { note, .. } => self.lit[note as usize & 127] = true,
            MidiMessage::NoteOff { note } => self.lit[note as usize & 127] = false,
            _ => {}
        }
        if !self.remote.send(Command::Midi(msg)) {
            self.message = "Dźwięk nie odpowiada (JACK?)".into();
        }
    }

    fn panic(&mut self) {
        self.midi(MidiMessage::Control {
            controller: cc::ALL_SOUND_OFF,
            value: 0,
        });
        self.lit = [false; 128];
        self.mouse_note = None;
    }

    // ---- presets and status ----

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("kcompanion").strong().size(18.0));
            ui.separator();
            let changed = self.source.is_some() && self.patch != self.loaded;
            let title = match &self.source {
                Some(s) => format!("{}{}", s.name(), if changed { " *" } else { "" }),
                None => "(bez nazwy)".to_owned(),
            };
            let mut pick: Option<Source> = None;
            egui::ComboBox::from_id_salt("preset")
                .width(200.0)
                .height(600.0)
                .selected_text(title)
                .show_ui(ui, |ui| {
                    ui.label(RichText::new("Fabryczne").weak());
                    for p in &self.factory {
                        let s = Source::Factory(p.name.clone());
                        if ui
                            .selectable_label(self.source.as_ref() == Some(&s), &p.name)
                            .clicked()
                        {
                            pick = Some(s);
                        }
                    }
                    if !self.user.is_empty() {
                        ui.separator();
                        ui.label(RichText::new("Własne").weak());
                    }
                    for n in &self.user {
                        let s = Source::User(n.clone());
                        if ui
                            .selectable_label(self.source.as_ref() == Some(&s), n)
                            .clicked()
                        {
                            pick = Some(s);
                        }
                    }
                });
            if let Some(s) = pick {
                self.load(s);
            }
            if ui
                .add_enabled(changed, egui::Button::new("Cofnij zmiany"))
                .on_hover_text("Wraca do presetu, jak był zapisany")
                .clicked()
            {
                self.patch = self.loaded;
            }
            ui.separator();
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .desired_width(150.0)
                    .hint_text("nazwa"),
            );
            let can_save = self.store.is_some() && valid_name(&self.name);
            if ui
                .add_enabled(can_save, egui::Button::new("Zapisz"))
                .on_hover_text("Zapisuje jako własny preset (nadpisuje o tej nazwie)")
                .clicked()
            {
                self.save();
            }
            let user = matches!(self.source, Some(Source::User(_)));
            let label = if self.confirm_delete {
                "Na pewno usunąć?"
            } else {
                "Usuń"
            };
            if ui.add_enabled(user, egui::Button::new(label)).clicked() {
                if self.confirm_delete {
                    self.delete();
                } else {
                    self.confirm_delete = true;
                }
            }
            if !user {
                self.confirm_delete = false;
            }
            ui.separator();
            if ui
                .button("Cisza")
                .on_hover_text("Wycisza wszystkie głosy (all sound off)")
                .clicked()
            {
                self.panic();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.status_view(ui);
            });
        });
    }

    fn load(&mut self, source: Source) {
        let patch = match &source {
            Source::Factory(n) => self.factory.iter().find(|p| &p.name == n).map(|p| p.patch),
            Source::User(n) => match self.store.as_ref().map(|s| s.load(n)) {
                Some(Ok(p)) => Some(p),
                Some(Err(e)) => {
                    self.message = format!("Nie wczytano: {e:#}");
                    None
                }
                None => None,
            },
        };
        if let Some(p) = patch {
            self.patch = p;
            self.loaded = p;
            self.name = source.name().to_owned();
            self.source = Some(source);
            self.message.clear();
        }
    }

    fn save(&mut self) {
        let Some(store) = &self.store else { return };
        match store.save(&self.name, &self.patch) {
            Ok(()) => {
                self.user = store.list();
                self.loaded = self.patch;
                self.source = Some(Source::User(self.name.clone()));
                self.message = format!("Zapisano w {}", store.dir().display());
            }
            Err(e) => self.message = format!("Nie zapisano: {e:#}"),
        }
    }

    fn delete(&mut self) {
        self.confirm_delete = false;
        let (Some(store), Some(Source::User(name))) = (&self.store, &self.source) else {
            return;
        };
        match store.delete(name) {
            Ok(()) => {
                self.message = format!("Usunięto „{name}” (ustawienia zostają w oknie)");
                self.user = store.list();
                self.source = None;
                self.loaded = Patch::default();
            }
            Err(e) => self.message = format!("Nie usunięto: {e:#}"),
        }
    }

    fn status_view(&mut self, ui: &mut egui::Ui) {
        // Right to left.
        let lit = self.midi_seen.1.elapsed() < MIDI_LIGHT;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
        let color = if lit {
            Color32::from_rgb(90, 220, 110)
        } else {
            Color32::from_gray(60)
        };
        ui.painter().circle_filled(rect.center(), 5.0, color);
        ui.label("MIDI");
        ui.separator();
        let db = 20.0 * self.peak_hold.0.max(1e-6).log10();
        let fill = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        let bar =
            egui::ProgressBar::new(fill)
                .desired_width(120.0)
                .fill(if self.peak_hold.0 >= 1.0 {
                    Color32::from_rgb(230, 70, 60)
                } else {
                    Color32::from_rgb(80, 170, 90)
                });
        ui.add(bar)
            .on_hover_text(format!("Szczyt {db:.1} dBFS na wyjściu"));
        let cut = -20.0 * self.limit_hold.0.max(1e-6).log10();
        let color = if cut >= 6.0 {
            Color32::from_rgb(230, 70, 60)
        } else if cut >= 0.5 {
            Color32::from_rgb(230, 160, 40)
        } else {
            Color32::from_gray(140)
        };
        let text = if cut < 0.05 {
            "Limiter 0 dB".to_owned()
        } else {
            format!("Limiter −{cut:.1} dB")
        };
        ui.label(RichText::new(text).color(color)).on_hover_text(
            "Ogranicznik na wyjściu trzyma szczyty poniżej −1 dBFS. Pomarańczowy: \
                 ścisza głośne fragmenty; czerwony: ścisza mocno - zmniejsz głośność patcha.",
        );
        ui.separator();
        ui.label(format!("Głosy: {}", self.status.voices));
    }

    // ---- knobs ----

    fn knobs(&mut self, ui: &mut egui::Ui) {
        let p = &mut self.patch;
        ui.horizontal_top(|ui| {
            for (i, o) in p.osc.iter_mut().enumerate() {
                group(ui, &format!("VCO {}", i + 1), |ui| osc_knobs(ui, o));
            }
            group(ui, "Sub, szum, modulacje", |ui| {
                slider(ui, "Sub", &mut p.sub_level, 0.0..=1.0, "", false);
                ui.horizontal(|ui| {
                    ui.label("Sub w dół");
                    ui.selectable_value(&mut p.sub_octaves, 1, "1 okt.");
                    ui.selectable_value(&mut p.sub_octaves, 2, "2 okt.");
                });
                slider(ui, "Szum", &mut p.noise_level, 0.0..=1.0, "", false);
                ui.horizontal(|ui| {
                    ui.label("Barwa szumu");
                    ui.selectable_value(&mut p.noise_color, NoiseColor::White, "biały");
                    ui.selectable_value(&mut p.noise_color, NoiseColor::Pink, "różowy");
                });
                ui.separator();
                ui.checkbox(&mut p.sync, "Sync VCO 2 do VCO 1");
                slider(ui, "FM z VCO 3", &mut p.fm, 0.0..=1.0, "", false);
            });
        });
        ui.horizontal_top(|ui| {
            group(ui, "Filtr (VCF)", |ui| {
                let f = &mut p.filter;
                egui::ComboBox::from_id_salt("filter")
                    .selected_text(filter_name(f.kind))
                    .show_ui(ui, |ui| {
                        for k in [
                            FilterKind::Ladder24,
                            FilterKind::Ladder12,
                            FilterKind::LowPass,
                            FilterKind::BandPass,
                            FilterKind::HighPass,
                            FilterKind::Notch,
                        ] {
                            ui.selectable_value(&mut f.kind, k, filter_name(k));
                        }
                    });
                slider(
                    ui,
                    "Odcięcie",
                    &mut f.cutoff_hz,
                    20.0..=20_000.0,
                    " Hz",
                    true,
                );
                slider(ui, "Rezonans", &mut f.resonance, 0.0..=1.0, "", false);
                if matches!(f.kind, FilterKind::Ladder24 | FilterKind::Ladder12) {
                    slider(ui, "Przester", &mut f.drive, 0.1..=10.0, "", true);
                }
                slider(
                    ui,
                    "Obwiednia",
                    &mut f.env_octaves,
                    -8.0..=8.0,
                    " okt.",
                    false,
                );
                slider(ui, "Klawiatura", &mut f.key_track, 0.0..=1.0, "", false);
                slider(ui, "LFO", &mut f.lfo_octaves, 0.0..=4.0, " okt.", false);
                slider(
                    ui,
                    "Dynamika",
                    &mut f.velocity_octaves,
                    0.0..=4.0,
                    " okt.",
                    false,
                );
            });
            group(ui, "Obwiednia filtra", |ui| {
                envelope_knobs(ui, &mut p.filter_env)
            });
            group(ui, "Wzmacniacz (VCA)", |ui| {
                envelope_knobs(ui, &mut p.amp_env);
                slider(ui, "Dynamika", &mut p.velocity, 0.0..=1.0, "", false);
            });
            group(ui, "LFO", |ui| {
                egui::ComboBox::from_id_salt("lfo")
                    .selected_text(lfo_name(p.lfo.shape))
                    .show_ui(ui, |ui| {
                        for s in [
                            LfoShape::Sine,
                            LfoShape::Triangle,
                            LfoShape::SawUp,
                            LfoShape::SawDown,
                            LfoShape::Square,
                            LfoShape::SampleHold,
                            LfoShape::Smooth,
                        ] {
                            ui.selectable_value(&mut p.lfo.shape, s, lfo_name(s));
                        }
                    });
                slider(
                    ui,
                    "Tempo",
                    &mut p.lfo.rate_hz,
                    RATE_RANGE.0..=RATE_RANGE.1,
                    " Hz",
                    true,
                );
                slider(
                    ui,
                    "Wejście",
                    &mut p.lfo.delay_s,
                    0.0..=MAX_DELAY_S,
                    " s",
                    false,
                );
                slider(
                    ui,
                    "Vibrato",
                    &mut p.lfo_pitch_cents,
                    0.0..=1200.0,
                    " ct",
                    true,
                );
                slider(
                    ui,
                    "Kółko",
                    &mut p.wheel_pitch_cents,
                    0.0..=1200.0,
                    " ct",
                    true,
                );
                slider(ui, "PWM", &mut p.lfo_width, 0.0..=0.45, "", false);
            });
        });
        ui.horizontal_top(|ui| {
            group(ui, "Głosy", |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut p.mode, PlayMode::Poly, "Poly");
                    ui.selectable_value(&mut p.mode, PlayMode::Mono, "Mono");
                    ui.selectable_value(&mut p.mode, PlayMode::Unison, "Unison");
                });
                match p.mode {
                    PlayMode::Poly => {
                        ui.add(
                            egui::Slider::new(&mut p.polyphony, 1..=MAX_VOICES as u8).text("Głosy"),
                        );
                    }
                    PlayMode::Mono => {}
                    PlayMode::Unison => {
                        ui.add(
                            egui::Slider::new(&mut p.unison_voices, 2..=MAX_UNISON as u8)
                                .text("Głosy"),
                        );
                        slider(
                            ui,
                            "Rozstrojenie",
                            &mut p.unison_detune_cents,
                            0.0..=100.0,
                            " ct",
                            false,
                        );
                    }
                }
                slider(ui, "Portamento", &mut p.glide_s, 0.0..=5.0, " s", false);
            });
            group(ui, "Ogólne", |ui| {
                slider(
                    ui,
                    "Pitch bend",
                    &mut p.bend_semitones,
                    0.0..=24.0,
                    " pt",
                    false,
                );
                slider(ui, "Dryf", &mut p.drift_cents, 0.0..=20.0, " ct", false);
                slider(ui, "Głośność", &mut p.volume, 0.0..=1.0, "", false);
            });
        });
        let fx = &mut p.fx;
        ui.horizontal_top(|ui| {
            group(ui, "Korektor", |ui| {
                let db = -EQ_MAX_DB..=EQ_MAX_DB;
                slider(ui, "Bas", &mut fx.eq.low_db, db.clone(), " dB", false);
                slider(ui, "Środek", &mut fx.eq.mid_db, db.clone(), " dB", false);
                slider(
                    ui,
                    "Częst. środka",
                    &mut fx.eq.mid_hz,
                    EQ_MID_HZ.0..=EQ_MID_HZ.1,
                    " Hz",
                    true,
                );
                slider(ui, "Góra", &mut fx.eq.high_db, db, " dB", false);
                if ui.button("Płasko").clicked() {
                    fx.eq = EqPatch::default();
                }
            });
            group(ui, "Chorus", |ui| {
                ui.checkbox(&mut fx.chorus_on, "Włączony");
                ui.add_enabled_ui(fx.chorus_on, |ui| {
                    let c = &mut fx.chorus;
                    slider(
                        ui,
                        "Tempo",
                        &mut c.rate_hz,
                        CHORUS_RATE.0..=CHORUS_RATE.1,
                        " Hz",
                        true,
                    );
                    slider(ui, "Głębokość", &mut c.depth, 0.0..=1.0, "", false);
                    slider(ui, "Mieszanie", &mut c.mix, 0.0..=1.0, "", false);
                });
            });
            group(ui, "Echo", |ui| {
                ui.checkbox(&mut fx.delay_on, "Włączone");
                ui.add_enabled_ui(fx.delay_on, |ui| {
                    let d = &mut fx.delay;
                    slider(
                        ui,
                        "Czas",
                        &mut d.time_ms,
                        DELAY_MS.0..=DELAY_MS.1,
                        " ms",
                        true,
                    );
                    slider(
                        ui,
                        "Powtórzenia",
                        &mut d.feedback,
                        0.0..=DELAY_FEEDBACK,
                        "",
                        false,
                    );
                    slider(
                        ui,
                        "Tłumienie",
                        &mut d.damping_hz,
                        DAMPING_HZ.0..=DAMPING_HZ.1,
                        " Hz",
                        true,
                    );
                    ui.checkbox(&mut d.ping_pong, "Ping-pong (lewo-prawo)");
                    slider(ui, "Poziom", &mut fx.delay_mix, 0.0..=1.0, "", false);
                });
            });
            group(ui, "Pogłos", |ui| {
                ui.checkbox(&mut fx.reverb_on, "Włączony");
                ui.add_enabled_ui(fx.reverb_on, |ui| {
                    let r = &mut fx.reverb;
                    slider(ui, "Sala", &mut r.room_m, ROOM_M.0..=ROOM_M.1, " m", false);
                    slider(
                        ui,
                        "Czas",
                        &mut r.time_s,
                        REVERB_S.0..=REVERB_S.1,
                        " s",
                        true,
                    );
                    slider(ui, "Tłumienie", &mut r.damping, 0.0..=1.0, "", false);
                    slider(ui, "Poziom", &mut fx.reverb_mix, 0.0..=1.0, "", false);
                });
            });
        });
    }

    // ---- keyboard ----

    fn computer_keys(&mut self, ctx: &egui::Context) {
        let (down, lower, higher) = ctx.input(|i| {
            (
                COMPUTER_KEYS.map(|k| i.key_down(k)),
                i.key_pressed(Key::Z),
                i.key_pressed(Key::X),
            )
        });
        if lower && self.base >= 12 {
            self.release_computer();
            self.base -= 12;
        }
        if higher && self.base + KEYS + 12 <= 128 {
            self.release_computer();
            self.base += 12;
        }
        for (k, &d) in down.iter().enumerate() {
            if d != self.computer[k] {
                self.computer[k] = d;
                let note = self.base + k as u8;
                self.midi(if d {
                    MidiMessage::NoteOn {
                        note,
                        velocity: 100,
                    }
                } else {
                    MidiMessage::NoteOff { note }
                });
            }
        }
    }

    fn release_computer(&mut self) {
        for k in 0..COMPUTER_KEYS.len() {
            if std::mem::take(&mut self.computer[k]) {
                self.midi(MidiMessage::NoteOff {
                    note: self.base + k as u8,
                });
            }
        }
    }

    fn keyboard(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui
                .button("Okt. −")
                .on_hover_text("Oktawa niżej (Z)")
                .clicked()
                && self.base >= 12
            {
                self.release_computer();
                self.base -= 12;
            }
            ui.label(format!("C{}", self.base as i32 / 12 - 1));
            if ui
                .button("Okt. +")
                .on_hover_text("Oktawa wyżej (X)")
                .clicked()
                && self.base + KEYS + 12 <= 128
            {
                self.release_computer();
                self.base += 12;
            }
            ui.label(
                RichText::new(
                    "Klawisze komputera: A W S E D F T G Y H U J K; niżej przy klawiszu = głośniej",
                )
                .weak(),
            );
            if !self.message.is_empty() {
                ui.separator();
                ui.label(&self.message);
            }
        });
        let size = Vec2::new(ui.available_width(), 90.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let whites = (0..KEYS).filter(|&k| !is_black(self.base + k)).count() as f32;
        let w = rect.width() / whites;
        // Key rectangles: white ones first, black ones on top.
        let key_rect = |k: u8| -> egui::Rect {
            let note = self.base + k;
            let white_index = (0..k).filter(|&j| !is_black(self.base + j)).count() as f32;
            if is_black(note) {
                let x = rect.left() + white_index * w - w * 0.3;
                egui::Rect::from_min_size(
                    egui::pos2(x, rect.top()),
                    Vec2::new(w * 0.6, rect.height() * 0.6),
                )
            } else {
                egui::Rect::from_min_size(
                    egui::pos2(rect.left() + white_index * w, rect.top()),
                    Vec2::new(w, rect.height()),
                )
            }
        };
        let painter = ui.painter_at(rect);
        for pass_black in [false, true] {
            for k in (0..KEYS).filter(|&k| is_black(self.base + k) == pass_black) {
                let note = self.base + k;
                let r = key_rect(k);
                let on = self.lit[note as usize];
                let fill = match (pass_black, on) {
                    (_, true) => Color32::from_rgb(240, 160, 60),
                    (false, false) => Color32::from_gray(225),
                    (true, false) => Color32::from_gray(25),
                };
                painter.rect_filled(r.shrink(0.5), 2.0, fill);
                painter.rect_stroke(
                    r,
                    2.0,
                    Stroke::new(1.0, Color32::from_gray(80)),
                    egui::StrokeKind::Inside,
                );
                if note.is_multiple_of(12) {
                    painter.text(
                        r.center_bottom() - Vec2::new(0.0, 4.0),
                        egui::Align2::CENTER_BOTTOM,
                        format!("C{}", note as i32 / 12 - 1),
                        egui::FontId::proportional(11.0),
                        Color32::from_gray(90),
                    );
                }
            }
        }
        // Mouse: black keys are on top, so they are hit first.
        let hit = resp
            .is_pointer_button_down_on()
            .then(|| resp.interact_pointer_pos())
            .flatten()
            .and_then(|pos| {
                let black = (0..KEYS).filter(|&k| is_black(self.base + k));
                let white = (0..KEYS).filter(|&k| !is_black(self.base + k));
                black
                    .chain(white)
                    .find(|&k| key_rect(k).contains(pos))
                    .map(|k| {
                        (
                            self.base + k,
                            ((pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0),
                        )
                    })
            });
        let new = hit.map(|(n, _)| n);
        if new != self.mouse_note {
            if let Some(old) = self.mouse_note.take() {
                self.midi(MidiMessage::NoteOff { note: old });
            }
            if let Some((note, depth)) = hit {
                let velocity = (30.0 + 97.0 * depth) as u8;
                self.midi(MidiMessage::NoteOn { note, velocity });
                self.mouse_note = Some(note);
            }
        }
    }
}

fn is_black(note: u8) -> bool {
    matches!(note % 12, 1 | 3 | 6 | 8 | 10)
}

/// A titled box of knobs.
fn group(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.group(|ui| {
        ui.set_width(GROUP_W);
        ui.vertical(|ui| {
            ui.label(RichText::new(title).strong());
            ui.add_space(2.0);
            add(ui);
        });
    });
}

fn slider(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: RangeInclusive<f32>,
    suffix: &str,
    log: bool,
) {
    ui.add(
        egui::Slider::new(value, range)
            .text(label)
            .suffix(suffix)
            .logarithmic(log)
            .max_decimals(if log { 3 } else { 2 }),
    );
}

fn osc_knobs(ui: &mut egui::Ui, o: &mut OscPatch) {
    ui.horizontal(|ui| {
        for w in [Wave::Sine, Wave::Triangle, Wave::Saw, Wave::Pulse] {
            ui.selectable_value(&mut o.wave, w, wave_name(w));
        }
    });
    ui.add(egui::Slider::new(&mut o.octave, -3..=3).text("Oktawa"));
    ui.add(egui::Slider::new(&mut o.semitones, -12..=12).text("Półtony"));
    slider(ui, "Centy", &mut o.cents, -100.0..=100.0, "", false);
    slider(ui, "Poziom", &mut o.level, 0.0..=1.0, "", false);
    ui.add_enabled_ui(o.wave == Wave::Pulse, |ui| {
        slider(ui, "Szerokość", &mut o.width, 0.05..=0.95, "", false);
    });
}

fn envelope_knobs(ui: &mut egui::Ui, e: &mut EnvelopeSettings) {
    slider(
        ui,
        "Atak",
        &mut e.attack_s,
        ATTACK_RANGE.0..=ATTACK_RANGE.1,
        " s",
        true,
    );
    slider(
        ui,
        "Opadanie",
        &mut e.decay_s,
        DECAY_RANGE.0..=DECAY_RANGE.1,
        " s",
        true,
    );
    slider(ui, "Podtrzymanie", &mut e.sustain, 0.0..=1.0, "", false);
    slider(
        ui,
        "Wybrzmienie",
        &mut e.release_s,
        DECAY_RANGE.0..=DECAY_RANGE.1,
        " s",
        true,
    );
}

fn wave_name(w: Wave) -> &'static str {
    match w {
        Wave::Sine => "sin",
        Wave::Triangle => "trójkąt",
        Wave::Saw => "piła",
        Wave::Pulse => "prostokąt",
    }
}

fn filter_name(k: FilterKind) -> &'static str {
    match k {
        FilterKind::Ladder24 => "Drabinka 24 dB",
        FilterKind::Ladder12 => "Drabinka 12 dB",
        FilterKind::LowPass => "SVF dolnoprzepustowy",
        FilterKind::BandPass => "SVF pasmowy",
        FilterKind::HighPass => "SVF górnoprzepustowy",
        FilterKind::Notch => "SVF zaporowy",
    }
}

fn lfo_name(s: LfoShape) -> &'static str {
    match s {
        LfoShape::Sine => "sinus",
        LfoShape::Triangle => "trójkąt",
        LfoShape::SawUp => "piła w górę",
        LfoShape::SawDown => "piła w dół",
        LfoShape::Square => "prostokąt",
        LfoShape::SampleHold => "sample & hold",
        LfoShape::Smooth => "losowy gładki",
    }
}
