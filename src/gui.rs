//! The window: presets, every knob of the patch, the status of the audio side and an
//! on-screen keyboard (mouse, or the computer keyboard: A W S E D F T G Y H U J K,
//! Z and X shift the octave). Changes go to the audio thread as whole patches.
//! The network bar ([`network`]) joins a recorder, as in gcompanion.

mod network;

pub(crate) use network::host_name;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use dsp::synth::{EnvelopeSettings, LfoShape, NoiseColor, Wave};
use eframe::egui::{self, Color32, Key, RichText, Sense, Stroke, Vec2};
use kcompanion::engine::{Command, Remote, Status};
use kcompanion::fx::EqPatch;
use kcompanion::learn::{MidiMap, Param};
use kcompanion::midi::{MidiMessage, cc};
use kcompanion::patch::{
    FilterKind, LfoSync, MAX_UNISON, MAX_VOICES, OscPatch, Patch, PlayMode, TEMPO_RANGE,
};
use kcompanion::presets::{Config, Preset, Store, factory, valid_name};

use crate::audio::Audio;
use crate::discovery::Discovery;
use crate::link::Link;

/// Width of a knob group.
const GROUP_W: f32 = 250.0;
/// Label colour of a knob waiting for a controller.
const LEARN_COLOR: Color32 = Color32::from_rgb(240, 170, 60);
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
    /// The knob waiting for a controller (MIDI learn).
    learning: Option<Param>,
    /// Tempo last sent to the audio thread.
    sent_tempo: f32,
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
                learning: None,
                sent_tempo: f32::NAN,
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
        while let Some((cc, value)) = self.remote.next_control() {
            if let Some(param) = self.learning.take() {
                self.settings.midi_map.assign(cc, param);
                self.message = format!("CC{cc} kręci teraz: {}", param.info().name);
            } else {
                self.settings.midi_map.apply(&mut self.patch, cc, value);
            }
        }
        if self.settings.tempo_bpm != self.sent_tempo
            && self.remote.send(Command::Tempo(self.settings.tempo_bpm))
        {
            self.sent_tempo = self.settings.tempo_bpm;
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
        ui.separator();
        if self.status.clock {
            ui.label(RichText::new(format!("{:.1} BPM", self.status.tempo)).strong())
                .on_hover_text("Tempo z zegara MIDI (klawiatura albo inny program).");
            ui.label("Zegar MIDI:");
        } else {
            ui.add(
                egui::DragValue::new(&mut self.settings.tempo_bpm)
                    .range(TEMPO_RANGE.0..=TEMPO_RANGE.1)
                    .speed(0.2)
                    .max_decimals(1)
                    .suffix(" BPM"),
            )
            .on_hover_text(
                "Tempo dla LFO zsynchronizowanego z nutami. Gdy klawiatura wysyła zegar \
                 MIDI, tempo idzie za nim.",
            );
            ui.label("Tempo");
        }
    }

    // ---- knobs ----

    fn knobs(&mut self, ui: &mut egui::Ui) {
        let p = &mut self.patch;
        let l = &mut Learn {
            map: &mut self.settings.midi_map,
            waiting: &mut self.learning,
        };
        let bpm = self.status.tempo;
        ui.horizontal_top(|ui| {
            for (i, o) in p.osc.iter_mut().enumerate() {
                group(ui, &format!("VCO {}", i + 1), |ui| osc_knobs(ui, l, i, o));
            }
            group(ui, "Sub, szum, modulacje", |ui| {
                knob(ui, l, "Sub", Param::Sub, &mut p.sub_level);
                ui.horizontal(|ui| {
                    ui.label("Sub w dół");
                    ui.selectable_value(&mut p.sub_octaves, 1, "1 okt.");
                    ui.selectable_value(&mut p.sub_octaves, 2, "2 okt.");
                });
                knob(ui, l, "Szum", Param::Noise, &mut p.noise_level);
                ui.horizontal(|ui| {
                    ui.label("Barwa szumu");
                    ui.selectable_value(&mut p.noise_color, NoiseColor::White, "biały");
                    ui.selectable_value(&mut p.noise_color, NoiseColor::Pink, "różowy");
                });
                ui.separator();
                ui.checkbox(&mut p.sync, "Sync VCO 2 do VCO 1");
                knob(ui, l, "FM z VCO 3", Param::Fm, &mut p.fm);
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
                knob(ui, l, "Odcięcie", Param::Cutoff, &mut f.cutoff_hz);
                knob(ui, l, "Rezonans", Param::Resonance, &mut f.resonance);
                if matches!(f.kind, FilterKind::Ladder24 | FilterKind::Ladder12) {
                    knob(ui, l, "Przester", Param::Drive, &mut f.drive);
                }
                knob(ui, l, "Obwiednia", Param::FilterEnv, &mut f.env_octaves);
                knob(ui, l, "Klawiatura", Param::KeyTrack, &mut f.key_track);
                knob(ui, l, "LFO", Param::FilterLfo, &mut f.lfo_octaves);
                knob(
                    ui,
                    l,
                    "Dynamika",
                    Param::FilterVelocity,
                    &mut f.velocity_octaves,
                );
            });
            group(ui, "Obwiednia filtra", |ui| {
                envelope_knobs(ui, l, &mut p.filter_env, FILTER_ENV)
            });
            group(ui, "Wzmacniacz (VCA)", |ui| {
                envelope_knobs(ui, l, &mut p.amp_env, AMP_ENV);
                knob(ui, l, "Dynamika", Param::Velocity, &mut p.velocity);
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
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("lfo_sync")
                        .selected_text(p.lfo_sync.label())
                        .height(600.0)
                        .show_ui(ui, |ui| {
                            for s in LfoSync::ALL {
                                ui.selectable_value(&mut p.lfo_sync, s, s.label());
                            }
                        });
                    ui.label("Synchro");
                })
                .response
                .on_hover_text(
                    "Wartość nuty: jeden cykl LFO na tyle taktu, w tempie z paska u góry \
                     (albo z zegara MIDI klawiatury).",
                );
                match p.lfo_sync.rate_hz(bpm) {
                    Some(rate) => {
                        ui.label(
                            RichText::new(format!("Tempo: {rate:.2} Hz przy {bpm:.1} BPM")).weak(),
                        );
                    }
                    None => knob(ui, l, "Tempo", Param::LfoRate, &mut p.lfo.rate_hz),
                }
                knob(ui, l, "Wejście", Param::LfoDelay, &mut p.lfo.delay_s);
                knob(ui, l, "Vibrato", Param::Vibrato, &mut p.lfo_pitch_cents);
                knob(
                    ui,
                    l,
                    "Kółko",
                    Param::WheelVibrato,
                    &mut p.wheel_pitch_cents,
                );
                knob(ui, l, "PWM", Param::Pwm, &mut p.lfo_width);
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
                        knob(
                            ui,
                            l,
                            "Rozstrojenie",
                            Param::UnisonDetune,
                            &mut p.unison_detune_cents,
                        );
                    }
                }
                knob(ui, l, "Portamento", Param::Glide, &mut p.glide_s);
            });
            group(ui, "Ogólne", |ui| {
                knob(ui, l, "Pitch bend", Param::Bend, &mut p.bend_semitones);
                knob(ui, l, "Dryf", Param::Drift, &mut p.drift_cents);
                knob(ui, l, "Głośność", Param::Volume, &mut p.volume);
            });
        });
        let fx = &mut p.fx;
        ui.horizontal_top(|ui| {
            group(ui, "Korektor", |ui| {
                knob(ui, l, "Bas", Param::EqLow, &mut fx.eq.low_db);
                knob(ui, l, "Środek", Param::EqMid, &mut fx.eq.mid_db);
                knob(ui, l, "Częst. środka", Param::EqMidHz, &mut fx.eq.mid_hz);
                knob(ui, l, "Góra", Param::EqHigh, &mut fx.eq.high_db);
                if ui.button("Płasko").clicked() {
                    fx.eq = EqPatch::default();
                }
            });
            group(ui, "Chorus", |ui| {
                ui.checkbox(&mut fx.chorus_on, "Włączony");
                ui.add_enabled_ui(fx.chorus_on, |ui| {
                    let c = &mut fx.chorus;
                    knob(ui, l, "Tempo", Param::ChorusRate, &mut c.rate_hz);
                    knob(ui, l, "Głębokość", Param::ChorusDepth, &mut c.depth);
                    knob(ui, l, "Mieszanie", Param::ChorusMix, &mut c.mix);
                });
            });
            group(ui, "Echo", |ui| {
                ui.checkbox(&mut fx.delay_on, "Włączone");
                ui.add_enabled_ui(fx.delay_on, |ui| {
                    let d = &mut fx.delay;
                    knob(ui, l, "Czas", Param::DelayTime, &mut d.time_ms);
                    knob(ui, l, "Powtórzenia", Param::DelayFeedback, &mut d.feedback);
                    knob(ui, l, "Tłumienie", Param::DelayDamping, &mut d.damping_hz);
                    ui.checkbox(&mut d.ping_pong, "Ping-pong (lewo-prawo)");
                    knob(ui, l, "Poziom", Param::DelayMix, &mut fx.delay_mix);
                });
            });
            group(ui, "Pogłos", |ui| {
                ui.checkbox(&mut fx.reverb_on, "Włączony");
                ui.add_enabled_ui(fx.reverb_on, |ui| {
                    let r = &mut fx.reverb;
                    knob(ui, l, "Sala", Param::ReverbRoom, &mut r.room_m);
                    knob(ui, l, "Czas", Param::ReverbTime, &mut r.time_s);
                    knob(ui, l, "Tłumienie", Param::ReverbDamping, &mut r.damping);
                    knob(ui, l, "Poziom", Param::ReverbMix, &mut fx.reverb_mix);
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
            if let Some(param) = self.learning {
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "Przekręć gałkę na klawiaturze MIDI: {}",
                        param.info().name
                    ))
                    .color(LEARN_COLOR),
                );
                if ui.button("Anuluj").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    self.learning = None;
                }
            } else if !self.message.is_empty() {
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

/// MIDI learn as the knobs see it: the map and the knob waiting for a controller.
struct Learn<'a> {
    map: &'a mut MidiMap,
    waiting: &'a mut Option<Param>,
}

/// A slider for a patch knob, with its range from [`Param`]. A right click offers MIDI
/// learn; the controller turning it shows after the label.
fn knob(ui: &mut egui::Ui, l: &mut Learn, label: &str, param: Param, value: &mut f32) {
    let info = param.info();
    let cc = l.map.cc(param);
    let waiting = *l.waiting == Some(param);
    let text = if waiting {
        RichText::new(format!("{label} · kręć…")).color(LEARN_COLOR)
    } else if let Some(cc) = cc {
        RichText::new(format!("{label} · CC{cc}"))
    } else {
        RichText::new(label)
    };
    let before = *value;
    let response = ui
        .add(
            egui::Slider::new(value, info.lo..=info.hi)
                .text(text)
                .suffix(info.suffix)
                .logarithmic(info.log)
                .max_decimals(if info.hi >= 1000.0 {
                    0
                } else if info.log {
                    3
                } else {
                    2
                }),
        )
        // A slider only senses drags; the menu needs clicks.
        .interact(Sense::click());
    // The right button opens the menu; it must not move the knob (a slider follows any
    // button).
    let secondary = ui.input(|i| {
        i.pointer.button_down(egui::PointerButton::Secondary)
            || i.pointer.button_released(egui::PointerButton::Secondary)
    });
    if secondary && response.contains_pointer() {
        *value = before;
    }
    response.context_menu(|ui| {
        ui.label(RichText::new(info.name).strong());
        if waiting {
            if ui.button("Anuluj uczenie").clicked() {
                *l.waiting = None;
                ui.close();
            }
        } else if ui
            .button("Ucz MIDI: potem przekręć gałkę na klawiaturze")
            .clicked()
        {
            *l.waiting = Some(param);
            ui.close();
        }
        if let Some(cc) = cc
            && ui.button(format!("Zapomnij CC{cc}")).clicked()
        {
            l.map.forget(param);
            ui.close();
        }
    });
}

fn osc_knobs(ui: &mut egui::Ui, l: &mut Learn, i: usize, o: &mut OscPatch) {
    const PARAMS: [[Param; 3]; 3] = [
        [Param::Osc1Cents, Param::Osc1Level, Param::Osc1Width],
        [Param::Osc2Cents, Param::Osc2Level, Param::Osc2Width],
        [Param::Osc3Cents, Param::Osc3Level, Param::Osc3Width],
    ];
    let [cents, level, width] = PARAMS[i.min(2)];
    ui.horizontal(|ui| {
        for w in [Wave::Sine, Wave::Triangle, Wave::Saw, Wave::Pulse] {
            ui.selectable_value(&mut o.wave, w, wave_name(w));
        }
    });
    ui.add(egui::Slider::new(&mut o.octave, -3..=3).text("Oktawa"));
    ui.add(egui::Slider::new(&mut o.semitones, -12..=12).text("Półtony"));
    knob(ui, l, "Centy", cents, &mut o.cents);
    knob(ui, l, "Poziom", level, &mut o.level);
    ui.add_enabled_ui(o.wave == Wave::Pulse, |ui| {
        knob(ui, l, "Szerokość", width, &mut o.width);
    });
}

/// Knobs of the filter envelope and the amplifier envelope.
const FILTER_ENV: [Param; 4] = [
    Param::FilterAttack,
    Param::FilterDecay,
    Param::FilterSustain,
    Param::FilterRelease,
];
const AMP_ENV: [Param; 4] = [
    Param::AmpAttack,
    Param::AmpDecay,
    Param::AmpSustain,
    Param::AmpRelease,
];

fn envelope_knobs(ui: &mut egui::Ui, l: &mut Learn, e: &mut EnvelopeSettings, params: [Param; 4]) {
    let [a, d, s, r] = params;
    knob(ui, l, "Atak", a, &mut e.attack_s);
    knob(ui, l, "Opadanie", d, &mut e.decay_s);
    knob(ui, l, "Podtrzymanie", s, &mut e.sustain);
    knob(ui, l, "Wybrzmienie", r, &mut e.release_s);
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
