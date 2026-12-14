# Zasady projektu

- Rozmowa i dokumentacja po polsku; kod, komentarze i nazwy w kodzie po angielsku.
- Tylko Linux (Ubuntu), audio i MIDI przez API JACK (w praktyce PipeWire).
- kcompanion to węzeł recordera (repozytorium `sybir6502/recorder`): klocki DSP
  (`dsp::synth`, efekty, korektor) i później protokół sieciowy (`netaudio`) bierzemy
  stamtąd jako zależności z gita. Nowe ogólne klocki DSP dopisujemy w `dsp`, nie tutaj.
- Plan etapów: `docs/ARCHITECTURE.md` w recorderze (etap 10); aktualizuj go razem z tym
  repozytorium.
- Biblioteka (`src/lib.rs`: MIDI, patch, głos, syntezator, silnik z kolejkami, presety)
  nie zależy od JACK ani UI i jest testowana offline; `src/main.rs` łączy ją z JACK,
  a `src/gui.rs` (egui, jak w recorderze) to okno. Teksty w oknie po polsku.

## Wątek audio (callback JACK i wszystko, co wywołuje)

- Zero alokacji, locków, I/O, logowania i panik na danych wejściowych. Testy uruchamiają
  kod czasu rzeczywistego wewnątrz `assert_no_alloc`.
- Komunikacja z resztą programu tylko przez kolejki `rtrb`.
- Dane z MIDI i z sieci są niezaufane: każdy komunikat jest walidowany przy dekodowaniu.

## Przed commitem

`cargo fmt`, `cargo clippy --all-targets`, `cargo test` bez błędów i ostrzeżeń.
