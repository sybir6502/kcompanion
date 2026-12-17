# kcompanion

[English](README.md) | **Polski**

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

## Efekty

Za głosami: trzypasmowy korektor (bas, środek z wyborem częstotliwości, góra), chorus
stereo (z mono robi szeroki dźwięk), echo (z ping-pongiem) i pogłos, a na wyjściu
ogranicznik (limiter), który trzyma szczyty poniżej −1 dBFS. Efekty są częścią presetu;
włączanie i wyłączanie nie trzaska, a echo i pogłos po wyłączeniu wybrzmiewają.
Lampka „Limiter” w pasku stanu pokazuje, o ile ogranicznik ścisza dźwięk.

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

## MIDI learn i tempo

Prawy klik na suwaku → „Ucz MIDI”, potem przekręć gałkę na klawiaturze: od tej chwili
ten kontroler (CC) kręci suwakiem w całym jego zakresie, a przy nazwie suwaka widać
numer, np. „Odcięcie · CC74”. Jedna gałka steruje jednym suwakiem. Esc albo „Anuluj”
przerywa uczenie, „Zapomnij CC…” w tym samym menu usuwa przypisanie. Przypisania
należą do klawiatury, nie do presetu: są w `config.json`.

LFO może iść w tempie: pole „Synchro” (od 4 taktów do 1/32, z triolami i 1/8 z kropką)
zamiast tempa w Hz. Tempo jest w pasku sieci, obok lampki transportu. Po dołączeniu do
recordera obowiązuje tempo sesji ustawione przez realizatora („Tempo sesji”). Bez
recordera: gdy klawiatura albo inny program wysyła zegar MIDI, tempo idzie za nim
(„Zegar MIDI”), a po pół sekundzie ciszy wraca do ustawionego w oknie. LFO każdego głosu startuje od nowa z każdą
nutą, więc tempo wyznacza jego szybkość, nie położenie w takcie.

## Węzeł sieciowy

Jak gcompanion: kcompanion sam znajduje recordery w sieci lokalnej (pasek u góry okna,
przycisk „Dołącz”), wysyła do nich swój dźwięk (stereo, na dwie ścieżki konsoli)
i odbiera miks do odsłuchu. Suwaki „Miks” i „Ja” ustawiają głośność miksu i własnego
syntezatora w słuchawkach. Lampka transportu pokazuje stan recordera (stop, gra,
NAGRYWANIE) z zegarem. Nazwa węzła (domyślnie nazwa komputera), ostatnia sesja
i głośności zapisują się w `config.json`; po ponownym uruchomieniu kcompanion sam
dołącza do tej samej sesji.

Stan: etap 10h - tempo sesji z recordera. Dalej: próby na prawdziwym sprzęcie.

## Uruchomienie

```bash
sudo apt install libjack-jackd2-dev pipewire-jack
```

Repozytorium recordera musi leżeć obok (`../recorder`), bo stamtąd pochodzą biblioteki
`dsp` i `netaudio`:

```bash
git clone https://github.com/sybir6502/recorder ../recorder
```

```bash
./install.sh
```

Skrypt buduje program i dodaje go do menu programów (z ikoną). Bez instalacji:

```bash
cargo run --release
```

Program łączy się sam ze wszystkimi sprzętowymi wejściami MIDI i z pierwszymi dwoma
wyjściami audio. `cargo run --release -- --headless` gra bez okna i bez sieci (Enter
kończy), `--no-connect` zostawia porty JACK niepodłączone.
