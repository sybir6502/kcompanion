# Próby na prawdziwym sprzęcie

Gałąź `claude/adoring-carson-rjthm5`: recorder 715e1db, kcompanion 1b4cca1.
Linux, PipeWire 1.6.2 (pipewire-jack), wbudowana karta dźwiękowa.

## 2026-12-14

- Przygotowanie: `cargo test` daje 37 testów ok i 1 pominięty. `cargo build --release` kcompaniona
  i `cargo build --release -p recorder` kończą się bez błędów.
- Próba 1 (start) działa. Porty `kcompanion:midi_in`, `out_l` i `out_r` są i same się łączą:
  wyjścia z kartą, `midi_in` z „MIDI BLE 1” i z Midi Through.
  - kcompanion zamawia quantum 128 (`pw-top`), ale `jack_bufsize` dla całego grafu pokazuje 1024.
  - Bez grania zajmuje około 22% CPU. Recorder działa równolegle.
- Program bez keyboardu (okno, obsługa) według użytkownika: „działa super”.
- Próby 2–10 z keyboardem MIDI: do zrobienia, kiedy przyjdzie kabel.
