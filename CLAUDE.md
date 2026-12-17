# Zasady projektu

- Rozmowa i dokumentacja po polsku; kod, komentarze i nazwy w kodzie po angielsku.
  Wyjątek: `README.md` jest po angielsku, a `README.pl.md` to jego polska wersja;
  przy zmianach aktualizować oba.
- Tylko Linux (Ubuntu), audio i MIDI przez API JACK (w praktyce PipeWire).
- kcompanion to węzeł recordera (repozytorium `sybir6502/recorder`): klocki DSP
  (`dsp::synth`, efekty, korektor) i protokół sieciowy (`netaudio`) bierzemy stamtąd
  jako zależności ze ścieżki `../recorder/crates/...` - oba repozytoria leżą obok siebie
  w jednym katalogu. Nowe ogólne klocki DSP dopisujemy w `dsp`, nie tutaj.
- Plan etapów: `docs/ARCHITECTURE.md` w recorderze (etap 10); aktualizuj go razem z tym
  repozytorium.
- Biblioteka (`src/lib.rs`: MIDI, patch, głos, syntezator, efekty, MIDI learn, silnik z kolejkami,
  presety)
  nie zależy od JACK ani UI i jest testowana offline. `src/audio.rs` to callback JACK
  (silnik + miks z sieci + wysyłka), `src/main.rs` uruchamia całość, `src/gui.rs`
  (egui, jak w recorderze) to okno, a `src/gui/network.rs` pasek sieci. Teksty w oknie
  po polsku. Nowa płynna gałka patcha: wpis w `learn::Param` (zakres i skala są tam),
  w oknie przez `knob()`.
- `src/link.rs` i `src/discovery.rs` są wspólne z gcompanion i acompanion (kopie):
  poprawki przenosimy do wszystkich. Muzyk nie wpisuje żadnych adresów.

## Wątek audio (callback JACK i wszystko, co wywołuje)

- Zero alokacji, locków, I/O, logowania i panik na danych wejściowych. Testy uruchamiają
  kod czasu rzeczywistego wewnątrz `assert_no_alloc`.
- Komunikacja z resztą programu tylko przez kolejki `rtrb`.
- Dane z MIDI i z sieci są niezaufane: każdy komunikat jest walidowany przy dekodowaniu.

## Przed commitem

`cargo fmt`, `cargo clippy --all-targets`, `cargo test` bez błędów i ostrzeżeń.
