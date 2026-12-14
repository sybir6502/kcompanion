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

Stan: etap 10b - głos monofoniczny (ostatnio wciśnięty klawisz, legato). Dalej:
polifonia, okno i presety, węzeł sieciowy, efekty.

## Uruchomienie

```bash
sudo apt install libjack-jackd2-dev pipewire-jack
```

```bash
cargo run --release
```

Program łączy się sam ze wszystkimi sprzętowymi wejściami MIDI i z pierwszymi dwoma
wyjściami audio. Enter kończy.
