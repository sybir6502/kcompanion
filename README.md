# kcompanion

Polifoniczny syntezator w stylu analogowym, sterowany z klawiatury MIDI; węzeł
[recordera](https://github.com/sybir6502/recorder) (tak jak acompanion i gcompanion).
Linux, JACK (PipeWire).

## Głos

- 3 oscylatory (sinus, trójkąt, piła, prostokąt z PWM), strój: oktawa, półtony, centy;
  hard sync VCO2 do VCO1, FM VCO1 przez VCO3.
- Suboscylator (1 lub 2 oktawy w dół), szum biały lub różowy.
- Mikser, filtr: drabinka 24/12 dB/okt. albo SVF (LP/BP/HP/notch); odcięcie z obwiedni,
  klawiatury, LFO i siły uderzenia.
- Wzmacniacz z własną obwiednią ADSR, czułość na siłę uderzenia.
- LFO (7 kształtów, opóźnione wejście): vibrato, PWM, filtr; vibrato także z kółka
  modulacji. Pitch bend, portamento, sustain, analogowy dryf stroju.

Tryby gry: poly (do 16 głosów, liczba ustawiana), mono (ostatnio wciśnięty klawisz,
legato) i unison (do 8 rozstrojonych głosów na jednym klawiszu).

## Okno i presety

Wszystkie gałki patcha, stan (liczba głosów, szczyt poziomu, lampka MIDI), przycisk
„Cisza” i klawiatura ekranowa: myszą (niżej na klawiszu = głośniej) albo klawiszami
komputera A W S E D F T G Y H U J K, oktawa: Z / X.

Presety fabryczne: Init, Brass, Strings, Bass, Sync lead, Pluck, PWM pad, Unison lead,
Wind. Własne zapisują się jako JSON w `~/.config/kcompanion/presets/`. Ostatni stan
(patch i nazwa presetu) jest w `~/.config/kcompanion/config.json`; zapisuje się 2 s po
zmianie i przy zamknięciu okna.

Stan: etap 10d - okno i presety. Dalej: węzeł sieciowy, efekty.

## Uruchomienie

```bash
sudo apt install libjack-jackd2-dev pipewire-jack
```

```bash
cargo run --release
```

Program łączy się sam ze wszystkimi sprzętowymi wejściami MIDI i z pierwszymi dwoma
wyjściami audio. `cargo run --release -- --headless` gra bez okna (Enter kończy).
