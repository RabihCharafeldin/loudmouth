# Loudmouth

A soundboard that talks through your microphone. It mixes your real mic with sound clips and
sends the result into a virtual audio cable (VB-Audio "CABLE Input"); Discord, games and meeting
apps then use "CABLE Output (VB-Audio Virtual Cable)" as their microphone and hear both. Global
hotkeys work while a game has focus.

Since version 3.0 it is written in [Blood](https://github.com/anomalyco/blood). The last Rust
version is in the history under the tag `v2.2.0`.

While Loudmouth is open it makes "CABLE Output" the Windows default microphone, and when you
close it Windows goes back to your real one. So apps can stay on "Default": they hear you through
Loudmouth while it runs and normally when it doesn't. If Loudmouth is opened or closed in the
middle of a Discord call, leave and rejoin the channel so Discord follows the switch. The
"Automatic" switch in the audio setup panel turns this off.

It keeps its settings (`config.json`) and its `sounds` folder next to the program, in the same
format the original Python version used, so hotkeys, volumes and devices carried over.

## Voice changer

The "Voice changer" tab changes your microphone voice on its way to the game: 112 voices in nine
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

## Sound files

It plays WAV, AIFF, MP3, FLAC and OGG (Vorbis). It can't read Opus, so WhatsApp voice notes
(`.opus`) have to be converted first. Clips made in the editor are saved as WAV, or as FLAC when
they are longer than a minute.

## Download

Ready-made programs are on the repository's Releases page; version 2 there is the Rust one. My
own settings are in [`my-setup/`](my-setup/).

## Running it

Put `loudmouth.exe` in the Loudmouth folder (next to `config.json` and `sounds`) and run it.
Each time it starts it makes sure there's a "Loudmouth" shortcut in the Start menu pointing at
it, so Windows search finds it (`loudmouth.exe --add-to-start-menu` does only that). If it starts
with Windows, the startup entry is pointed at it too.

If it ever crashes, the reason is in `crash.txt` next to the program, and in `loudmouth.log` after
the next start.

## Building it yourself

The build runs on Linux. On a Windows PC, use WSL with Ubuntu 24.04 (`wsl --install -d
Ubuntu-24.04`), then in there:

1. Install Blood: see <https://github.com/anomalyco/blood#get-started>.
2. `sudo apt install clang lld llvm mingw-w64`
3. In this folder: `build/build.sh`

That checks the code, runs the tests and makes `loudmouth.exe`. `build/build.sh --quick` skips
the tests. Blood can also run on Windows itself, but building Loudmouth that way hasn't been tried.

Close Loudmouth before you replace its `loudmouth.exe`. Set `LOUDMOUTH_DIR` to use a different
folder for sounds and settings (handy for testing).

Blood is young and changes between versions, so `workspace.blood` fixes the one this project uses
and Blood offers to download it if you have another. Agree on it before moving to a newer one.
`blood guide` has the language's own documentation.

## Good to know when changing the code

- New Windows calls go in `src/win/calls.blood`; run `python3 build/symbols.py` afterwards, or the
  build refuses them.
- A buffer whose address was given to Windows is freed after its last use in Blood. Call `keep(it)`
  after the Windows call.
- `std.num.clamp` and `std.f32.clamp` stop the program if the low limit is above the high one.
- Blood counts a thread that waits inside a Windows call as busy, so every such thread needs one of
  its own. `build/crt0.c` asks for 16.
- A voice's `id` is what settings and hotkeys remember, so never change one.
- The icon font holds only the icons in use. A new icon has to be added to `src/ui/icon_font.blood`.

## Layout

- `src/main.blood`: starts everything, and the main loop.
- `src/voice/`: the voice changer: the effects, and the voices in `presets.blood`.
- `src/audio/`: loudness levelling, the mixer, the mic hand-off between devices, the limiter, and
  the devices (WASAPI).
- `src/codec/`: reading WAV, AIFF, MP3, Ogg Vorbis and FLAC; saving clips.
- `src/app/`: settings, hotkeys, the sound files and what the app does; `takeover.blood` changes the
  Windows default microphone.
- `src/ui/`: the window: board, voice changer page, volume cards, audio setup, dialogs, the clip
  editor and the in-game card.
- `src/win/`: every Windows call, the window itself, the Start menu entry, starting with Windows.
- `vendor/flac/`: Blood's own FLAC package (MIT licence).
- `assets/`: the app icon and the licence of the Phosphor icon font.
- `build/`: the build script and the startup code it needs.
