# Loudmouth

A soundboard that talks through your microphone. It mixes your real mic with sound clips and
sends the result into a virtual audio cable (VB-Audio "CABLE Input"); Discord, games and meeting
apps then use "CABLE Output (VB-Audio Virtual Cable)" as their microphone and hear both. Global
hotkeys work while a game has focus.

It keeps its settings (`config.json`) and its `sounds` folder next to the program, in the same
format the original Python version used, so hotkeys, volumes and devices carried over.

## Voice changer

The "Voice changer" tab changes your microphone voice on its way to the game: 42 voices in six
groups (characters, creatures, sci-fi, game voices, radio and places, fun) plus a Custom voice
built from sliders. Each voice has a pitch and an effect-strength slider. "Hear yourself" plays
your changed voice in your headphones. Give the voice changer an on/off hotkey, and any voice its
own hotkey (press it again to go back to your normal voice); a short beep in your headphones
confirms the switch while you're in a game.

Everything runs on the mic's audio thread with about 30 ms of added delay (pitch shifting), and
every voice is kept about as loud as your normal voice.

## Download

The latest `loudmouth.exe` is on the repository's Releases page. My own settings are in
[`my-setup/`](my-setup/).

## Running it

Put `loudmouth.exe` in the Loudmouth folder (next to `config.json` and `sounds`) and run it.
Each time it starts it makes sure there's a "Loudmouth" shortcut in the Start menu pointing at
it, so Windows search finds it (`loudmouth.exe --add-to-start-menu` does only that). If it starts
with Windows, the startup entry is pointed at it too.

## Building it yourself (Windows)

1. Install Rust from <https://rustup.rs> (it offers the Visual Studio C++ build tools if needed).
2. In this folder: `cargo build --release`
3. The program is `target\release\loudmouth.exe`.

Set `LOUDMOUTH_DIR` to use a different folder for sounds and settings (handy for testing).

## Checks

```
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test
```

## Layout

- `src/audio/`: decoding (symphonia, plus a pure-Rust Opus decoder), loudness levelling (BS.1770),
  the mixer, the mic hand-off between devices, the limiter, saving clips, and the device streams (cpal/WASAPI).
- `src/audio/voice/`: the voice changer: effects (pitch shifter, robot/whisper via FFT, filters,
  reverb, echo, chorus, ring modulation, distortion, bit crusher, radio noise) and the voices.
- `src/ui/`: the egui window: board, voice changer page, volume cards, audio setup, dialogs and the clip editor.
- `src/hotkeys.rs`: global hotkeys through `RegisterHotKey` on their own thread.
- `src/platform.rs`: Windows bits: single instance, start with Windows, Recycle Bin, dark title bar.
- `assets/`: the app icon and the Phosphor icon font (MIT licence).
