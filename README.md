# Loudmouth

A soundboard that talks through your microphone. It mixes your real mic with sound clips and
sends the result into a virtual audio cable (VB-Audio "CABLE Input"); Discord, games and meeting
apps then use "CABLE Output (VB-Audio Virtual Cable)" as their microphone and hear both. Global
hotkeys work while a game has focus.

While Loudmouth is open it makes "CABLE Output" the Windows default microphone, and when you
close it Windows goes back to your real one. So apps can stay on "Default": they hear you through
Loudmouth while it runs and normally when it doesn't. If Loudmouth is opened or closed in the
middle of a Discord call, leave and rejoin the channel so Discord follows the switch. The
"Automatic" switch in the audio setup panel turns this off.

It keeps its settings (`config.json`) and its `sounds` folder next to the program, in the same
format the original Python version used, so hotkeys, volumes and devices carried over.

## Voice changer

The "Voice changer" tab changes your microphone voice on its way to the game: 96 voices in nine
groups (characters, people, creatures, sci-fi, musical, trolls and memes, game voices, radio and
places, fun) plus a Custom voice built from sliders. Each voice has pitch, size and
effect-strength sliders. "Hear yourself" plays your changed voice in your headphones. Give the
voice changer an on/off hotkey, and any voice its own hotkey (press it again to go back to your
normal voice); a short beep in your headphones confirms the switch while you're in a game.

What the voices are built from:

- **Pitch and size, separately.** The pitch of your voice is tracked and the voice is rebuilt
  one vocal pulse at a time, so a voice can go deeper without sounding slowed down, or get a
  tiny throat without going up. "Size" is the second half of that (the formants).
- **Melody.** Because the pitch is known, it can be flattened (monotone), exaggerated, turned
  upside down, snapped to a musical scale (auto-tune), made to crack, or left to wander.
- **Vocoder.** Your mouth shapes a synthesiser chord: the talkbox, robot choir and organ voices.
- **Lag.** Stutters and repeats like a bad connection.
- Wah, record crackle, and everything there was before: robot and whisper (FFT), filters, reverb,
  echo, chorus, ring modulation, distortion, bit crusher, radio noise.

Every voice is kept about as loud as your normal voice. Pitch-changed voices add about 30 ms of
delay.

### Switching in a game

The "In-game quick switch" card on the voice page sets hotkeys for **next voice**, **previous
voice** and **show list**. Right-click a voice and star it to step through just your favourites
(with none starred, the hotkeys step through every voice). When a hotkey changes the voice, a
small card appears on top of the game with the voice's name; "show list" keeps the list of your
quick-switch voices on screen until you press it again.

The card is an ordinary always-on-top window that takes neither the keyboard nor the mouse.
Nothing is injected into the game. A game in exclusive fullscreen covers every other window, so
use borderless or windowed mode to see it.

### No more cut-outs

The microphone and the virtual cable run on separate clocks, and Windows hands audio over in
blocks that arrive a little early or late. The hand-off between them keeps a small reserve
(15 ms, growing if your PC needs it) and plays a few thousandths faster or slower to hold that
reserve steady, rather than dropping or skipping audio. The noise gate on the voices that have
one learns how loud your room is, so a quiet microphone doesn't lose the ends of words.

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

To hear (and measure) every voice on real recordings, put 48 kHz mono WAV files in a folder and run
`cargo test --release render_every_voice -- --ignored --nocapture` with `LOUDMOUTH_RENDER_IN` set
to that folder and `LOUDMOUTH_RENDER_OUT` to where the results should go.

## Layout

- `src/audio/`: decoding (symphonia, plus a pure-Rust Opus decoder), loudness levelling (BS.1770),
  the mixer, the mic hand-off between devices, the limiter, saving clips, and the device streams (cpal/WASAPI).
- `src/audio/voice/`: the voice changer: effects (pitch tracking and pitch/size shifting, auto-tune,
  vocoder, robot/whisper via FFT, filters, reverb, echo, chorus, ring modulation, distortion, bit
  crusher, stutter, wah, radio noise) and the voices.
- `src/endpoints.rs`: reads and changes the Windows default microphone and speakers.
- `src/overlay.rs`: the in-game card: a click-through, always-on-top window drawn with GDI.
- `src/ui/`: the egui window: board, voice changer page, volume cards, audio setup, dialogs and the clip editor.
- `src/hotkeys.rs`: global hotkeys through `RegisterHotKey` on their own thread.
- `src/platform.rs`: Windows bits: single instance, start with Windows, Recycle Bin, dark title bar.
- `assets/`: the app icon and the Phosphor icon font (MIT licence).
