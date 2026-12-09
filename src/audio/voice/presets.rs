//! The voices: what each one does to the sound, and the settings people can change.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Everything the voice chain needs to know, in DSP terms. Mix amounts are 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(clippy::struct_excessive_bools, reason = "independent on/off switches for effects")]
pub struct VoiceParams {
    /// Which voice this is, so the chain knows when to crossfade to a different one.
    pub id: u16,
    /// Semitones up (or down when negative).
    pub pitch: f32,
    /// Extra voices at other pitches, as (semitones, level).
    pub harmony: [(f32, f32); 2],
    /// Pitch wobble, semitones either way, and its speed.
    pub vibrato: f32,
    pub vibrato_hz: f32,
    /// The robot buzz: how much of it, and its pitch.
    pub robot: f32,
    pub robot_hz: f32,
    pub whisper: f32,
    /// Ring modulation: metallic, "alien" sidebands.
    pub ring: f32,
    pub ring_hz: f32,
    /// Distortion, 0..1.
    pub drive: f32,
    /// Bit depth (0 = untouched) and sample-and-hold length (1 = untouched).
    pub crush_bits: f32,
    pub crush_every: f32,
    /// Radio hiss while talking, and the "kssh" / beep when you stop.
    pub hiss: f32,
    pub squelch: bool,
    pub beep: bool,
    /// Band limits in Hz (0 = none). `steep` doubles the slopes, like a real radio.
    pub highpass: f32,
    pub lowpass: f32,
    pub steep: bool,
    /// A resonance: centre, boost in dB and width.
    pub peak_hz: f32,
    pub peak_db: f32,
    pub peak_q: f32,
    /// Bass below 250 Hz and treble above 4 kHz, in dB.
    pub bass_db: f32,
    pub treble_db: f32,
    /// Chorus / flanger: level, base delay and swing in ms, speed, and feedback.
    pub chorus: f32,
    pub chorus_ms: f32,
    pub chorus_depth_ms: f32,
    pub chorus_hz: f32,
    pub chorus_feedback: f32,
    /// Volume wobble and its speed.
    pub tremolo: f32,
    pub tremolo_hz: f32,
    pub echo: f32,
    pub echo_ms: f32,
    pub echo_feedback: f32,
    pub reverb: f32,
    pub reverb_size: f32,
    pub reverb_damp: f32,
    pub predelay_ms: f32,
    /// Silences room noise between words (heavy distortion would make it loud).
    pub gate: bool,
}

impl VoiceParams {
    /// The voice untouched.
    pub const CLEAN: Self = Self {
        id: 0,
        pitch: 0.0,
        harmony: [(0.0, 0.0); 2],
        vibrato: 0.0,
        vibrato_hz: 5.0,
        robot: 0.0,
        robot_hz: 110.0,
        whisper: 0.0,
        ring: 0.0,
        ring_hz: 30.0,
        drive: 0.0,
        crush_bits: 0.0,
        crush_every: 1.0,
        hiss: 0.0,
        squelch: false,
        beep: false,
        highpass: 0.0,
        lowpass: 0.0,
        steep: false,
        peak_hz: 1000.0,
        peak_db: 0.0,
        peak_q: 1.0,
        bass_db: 0.0,
        treble_db: 0.0,
        chorus: 0.0,
        chorus_ms: 12.0,
        chorus_depth_ms: 3.0,
        chorus_hz: 0.8,
        chorus_feedback: 0.0,
        tremolo: 0.0,
        tremolo_hz: 6.0,
        echo: 0.0,
        echo_ms: 300.0,
        echo_feedback: 0.35,
        reverb: 0.0,
        reverb_size: 0.5,
        reverb_damp: 0.3,
        predelay_ms: 10.0,
        gate: false,
    };

    /// Which building blocks are switched on. Turning one on or off needs a crossfade; changing
    /// how much of something is used doesn't.
    pub fn layout(&self) -> u32 {
        let flags = [
            self.pitch != 0.0,
            self.harmony[0].1 > 0.0,
            self.harmony[1].1 > 0.0,
            self.vibrato > 0.0,
            self.robot > 0.0,
            self.whisper > 0.0,
            self.ring > 0.0,
            self.drive > 0.0,
            self.crush_bits >= 1.0 || self.crush_every > 1.0,
            self.hiss > 0.0 || self.squelch || self.beep,
            self.chorus > 0.0,
            self.tremolo > 0.0,
            self.echo > 0.0,
            self.reverb > 0.0,
            self.gate,
        ];
        flags.iter().enumerate().fold(0, |acc, (i, &on)| acc | (u32::from(on) << i))
    }

    /// Scales every effect level by `k` (1 = as designed), leaving pitch and filters alone.
    fn scaled(mut self, k: f32) -> Self {
        let s = |v: f32| (v * k).clamp(0.0, 1.0);
        self.harmony[0].1 = s(self.harmony[0].1);
        self.harmony[1].1 = s(self.harmony[1].1);
        self.vibrato = (self.vibrato * k).clamp(0.0, 3.0);
        self.robot = s(self.robot);
        self.whisper = s(self.whisper);
        self.ring = s(self.ring);
        self.drive = s(self.drive);
        self.hiss = s(self.hiss);
        self.chorus = s(self.chorus);
        self.tremolo = s(self.tremolo);
        self.echo = s(self.echo);
        self.reverb = s(self.reverb);
        if k <= 0.0 {
            self.crush_bits = 0.0;
            self.crush_every = 1.0;
            self.squelch = false;
            self.beep = false;
        }
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Characters,
    Creatures,
    SciFi,
    Games,
    Radio,
    Fun,
}

impl Category {
    pub const ALL: [Self; 6] = [Self::Characters, Self::Creatures, Self::SciFi, Self::Games, Self::Radio, Self::Fun];

    pub fn title(self) -> &'static str {
        match self {
            Self::Characters => "Characters",
            Self::Creatures => "Creatures & monsters",
            Self::SciFi => "Sci-fi & robots",
            Self::Games => "Game voices",
            Self::Radio => "Radio & places",
            Self::Fun => "Just for fun",
        }
    }
}

pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub blurb: &'static str,
    pub category: Category,
    /// A Phosphor icon.
    pub icon: &'static str,
    pub params: VoiceParams,
}

/// The id of the voice built from the Custom sliders.
pub const CUSTOM: &str = "custom";

macro_rules! voice {
    ($n:expr, { $($field:ident : $value:expr),* $(,)? }) => {
        VoiceParams { id: $n, $($field: $value,)* ..VoiceParams::CLEAN }
    };
}

/// Every voice, in the order they are shown.
pub const PRESETS: &[Preset] = &[
    // ------------------------------------------------------------------ characters
    Preset {
        id: "chipmunk",
        name: "Chipmunk",
        blurb: "Tiny, fast and squeaky",
        category: Category::Characters,
        icon: "\u{E648}", // paw-print
        params: voice!(1, { pitch: 9.0, treble_db: 2.0, bass_db: -4.0 }),
    },
    Preset {
        id: "helium",
        name: "Helium",
        blurb: "Just breathed a balloon",
        category: Category::Characters,
        icon: "\u{E76C}", // balloon
        params: voice!(2, { pitch: 5.0, chorus: 0.25, chorus_ms: 8.0, chorus_depth_ms: 1.5, chorus_hz: 1.4 }),
    },
    Preset {
        id: "kid",
        name: "Little kid",
        blurb: "A few years younger",
        category: Category::Characters,
        icon: "\u{E774}", // baby
        params: voice!(3, { pitch: 4.0, bass_db: -5.0, treble_db: 2.0 }),
    },
    Preset {
        id: "giant",
        name: "Giant",
        blurb: "Huge, slow and booming",
        category: Category::Characters,
        icon: "\u{ECFE}", // person-arms-spread
        params: voice!(4, { pitch: -7.0, bass_db: 4.0, reverb: 0.18, reverb_size: 0.55, reverb_damp: 0.5 }),
    },
    Preset {
        id: "dark-lord",
        name: "Dark Lord",
        blurb: "Deep voice inside a black helmet",
        category: Category::Characters,
        icon: "\u{E5BA}", // sword
        params: voice!(5, {
            pitch: -4.0,
            bass_db: 5.0,
            lowpass: 4200.0,
            chorus: 0.45,
            chorus_ms: 2.2,
            chorus_depth_ms: 0.05,
            chorus_hz: 0.2,
            chorus_feedback: 0.55,
            drive: 0.15,
            reverb: 0.12,
            reverb_size: 0.2,
            reverb_damp: 0.6,
            gate: true,
        }),
    },
    Preset {
        id: "masked-caller",
        name: "Masked caller",
        blurb: "The horror-movie phone call",
        category: Category::Characters,
        icon: "\u{E636}", // knife
        params: voice!(6, {
            pitch: -5.0,
            drive: 0.45,
            highpass: 250.0,
            lowpass: 4500.0,
            peak_hz: 1800.0,
            peak_db: 5.0,
            ring: 0.12,
            ring_hz: 45.0,
            gate: true,
        }),
    },
    Preset {
        id: "old-wizard",
        name: "Old wizard",
        blurb: "Shaky, wise and a little hoarse",
        category: Category::Characters,
        icon: "\u{E6B6}", // magic-wand
        params: voice!(7, {
            pitch: -2.0,
            vibrato: 0.35,
            vibrato_hz: 5.5,
            tremolo: 0.15,
            tremolo_hz: 5.5,
            drive: 0.1,
            lowpass: 6500.0,
            reverb: 0.15,
            reverb_size: 0.45,
        }),
    },
    Preset {
        id: "trailer",
        name: "Trailer voice",
        blurb: "“In a world…”",
        category: Category::Characters,
        icon: "\u{E75C}", // microphone-stage
        params: voice!(8, {
            pitch: -3.0,
            bass_db: 6.0,
            peak_hz: 2500.0,
            peak_db: 2.0,
            drive: 0.12,
            reverb: 0.22,
            reverb_size: 0.75,
            predelay_ms: 30.0,
        }),
    },
    // ------------------------------------------------------------------ creatures
    Preset {
        id: "demon",
        name: "Demon",
        blurb: "Two voices from below, growling",
        category: Category::Creatures,
        icon: "\u{E624}", // flame
        params: voice!(20, {
            pitch: -6.0,
            harmony: [(-13.0, 0.65), (0.0, 0.0)],
            drive: 0.4,
            bass_db: 4.0,
            reverb: 0.22,
            reverb_size: 0.6,
            reverb_damp: 0.5,
            gate: true,
        }),
    },
    Preset {
        id: "orc",
        name: "Orc warlord",
        blurb: "Big, rough and angry",
        category: Category::Creatures,
        icon: "\u{E9FC}", // axe
        params: voice!(21, { pitch: -5.0, drive: 0.55, bass_db: 3.0, peak_hz: 900.0, peak_db: 4.0, gate: true }),
    },
    Preset {
        id: "goblin",
        name: "Goblin",
        blurb: "Small, sneaky and raspy",
        category: Category::Creatures,
        icon: "\u{EC62}", // smiley-angry
        params: voice!(22, { pitch: 5.0, drive: 0.35, ring: 0.18, ring_hz: 55.0, highpass: 180.0, gate: true }),
    },
    Preset {
        id: "zombie",
        name: "Zombie",
        blurb: "Slow, rotten and moaning",
        category: Category::Creatures,
        icon: "\u{E916}", // skull
        params: voice!(23, {
            pitch: -3.0,
            vibrato: 0.6,
            vibrato_hz: 0.7,
            drive: 0.45,
            tremolo: 0.3,
            tremolo_hz: 7.0,
            lowpass: 3200.0,
            gate: true,
        }),
    },
    Preset {
        id: "ghost",
        name: "Ghost",
        blurb: "A whisper from the other side",
        category: Category::Creatures,
        icon: "\u{E62A}", // ghost
        params: voice!(24, {
            pitch: 2.0,
            whisper: 0.55,
            chorus: 0.5,
            chorus_ms: 14.0,
            chorus_depth_ms: 4.0,
            chorus_hz: 0.3,
            echo: 0.2,
            echo_ms: 420.0,
            echo_feedback: 0.4,
            reverb: 0.5,
            reverb_size: 0.9,
            reverb_damp: 0.2,
            predelay_ms: 40.0,
        }),
    },
    Preset {
        id: "dragon",
        name: "Dragon",
        blurb: "Ancient, enormous, in its cave",
        category: Category::Creatures,
        icon: "\u{E242}", // fire
        params: voice!(25, {
            pitch: -9.0,
            harmony: [(-16.0, 0.35), (0.0, 0.0)],
            drive: 0.35,
            bass_db: 5.0,
            reverb: 0.35,
            reverb_size: 0.85,
            reverb_damp: 0.55,
            predelay_ms: 45.0,
            gate: true,
        }),
    },
    Preset {
        id: "werewolf",
        name: "Werewolf",
        blurb: "Half human, half snarl",
        category: Category::Creatures,
        icon: "\u{E330}", // moon
        params: voice!(26, { pitch: -4.0, ring: 0.3, ring_hz: 28.0, drive: 0.5, bass_db: 3.0, gate: true }),
    },
    Preset {
        id: "fairy",
        name: "Fairy",
        blurb: "Tiny, bright and sparkling",
        category: Category::Creatures,
        icon: "\u{E6A2}", // sparkle
        params: voice!(27, {
            pitch: 10.0,
            harmony: [(17.0, 0.2), (0.0, 0.0)],
            chorus: 0.4,
            chorus_ms: 9.0,
            chorus_depth_ms: 2.0,
            chorus_hz: 1.1,
            reverb: 0.35,
            reverb_size: 0.6,
            reverb_damp: 0.1,
            bass_db: -6.0,
        }),
    },
    // ------------------------------------------------------------------ sci-fi
    Preset {
        id: "robot",
        name: "Robot",
        blurb: "Flat, buzzing and mechanical",
        category: Category::SciFi,
        icon: "\u{E762}", // robot
        params: voice!(40, { robot: 1.0, robot_hz: 105.0, peak_hz: 1500.0, peak_db: 3.0 }),
    },
    Preset {
        id: "cyborg",
        name: "Cyborg",
        blurb: "Still part human",
        category: Category::SciFi,
        icon: "\u{E610}", // cpu
        params: voice!(41, {
            pitch: -2.0,
            robot: 0.5,
            robot_hz: 80.0,
            ring: 0.3,
            ring_hz: 60.0,
            chorus: 0.4,
            chorus_ms: 3.0,
            chorus_depth_ms: 1.0,
            chorus_hz: 0.4,
            chorus_feedback: 0.4,
        }),
    },
    Preset {
        id: "rogue-ai",
        name: "Rogue AI",
        blurb: "Calm, metallic, in control",
        category: Category::SciFi,
        icon: "\u{E9C2}", // circuitry
        params: voice!(42, {
            pitch: -1.0,
            chorus: 0.6,
            chorus_ms: 4.5,
            chorus_depth_ms: 0.1,
            chorus_hz: 0.1,
            chorus_feedback: 0.6,
            highpass: 150.0,
            treble_db: 3.0,
            reverb: 0.15,
            reverb_size: 0.4,
            reverb_damp: 0.1,
        }),
    },
    Preset {
        id: "tin-tyrant",
        name: "Tin tyrant",
        blurb: "Harsh, buzzing robot conqueror",
        category: Category::SciFi,
        icon: "\u{E9DC}", // radioactive
        params: voice!(43, {
            pitch: 2.0,
            ring: 1.0,
            ring_hz: 32.0,
            drive: 0.4,
            highpass: 300.0,
            lowpass: 5000.0,
            gate: true,
        }),
    },
    Preset {
        id: "alien",
        name: "Alien",
        blurb: "Definitely not from here",
        category: Category::SciFi,
        icon: "\u{E8A6}", // alien
        params: voice!(44, {
            pitch: 3.0,
            ring: 0.5,
            ring_hz: 330.0,
            vibrato: 0.6,
            vibrato_hz: 9.0,
            chorus: 0.4,
            chorus_ms: 5.0,
            chorus_depth_ms: 2.0,
            chorus_hz: 0.5,
            chorus_feedback: 0.4,
        }),
    },
    Preset {
        id: "space-marine",
        name: "Space marine",
        blurb: "Talking from inside power armour",
        category: Category::SciFi,
        icon: "\u{E3FC}", // rocket
        params: voice!(45, {
            pitch: -1.0,
            highpass: 300.0,
            lowpass: 3800.0,
            drive: 0.35,
            chorus: 0.35,
            chorus_ms: 2.8,
            chorus_depth_ms: 0.05,
            chorus_hz: 0.2,
            chorus_feedback: 0.45,
            hiss: 0.05,
            squelch: true,
            gate: true,
        }),
    },
    Preset {
        id: "hologram",
        name: "Glitchy hologram",
        blurb: "A broken transmission",
        category: Category::SciFi,
        icon: "\u{E1DA}", // cube
        params: voice!(46, {
            pitch: 1.0,
            crush_bits: 7.0,
            crush_every: 3.0,
            chorus: 0.5,
            chorus_ms: 6.0,
            chorus_depth_ms: 3.0,
            chorus_hz: 2.2,
            tremolo: 0.35,
            tremolo_hz: 11.0,
            gate: true,
        }),
    },
    // ------------------------------------------------------------------ games
    Preset {
        id: "8-bit",
        name: "8-bit hero",
        blurb: "Straight off a retro console",
        category: Category::Games,
        icon: "\u{E26E}", // game-controller
        params: voice!(60, { pitch: 3.0, crush_bits: 5.0, crush_every: 6.0, lowpass: 7000.0, gate: true }),
    },
    Preset {
        id: "squad-radio",
        name: "Squad radio",
        blurb: "Shooter team comms, with the click",
        category: Category::Games,
        icon: "\u{E1D6}", // crosshair
        params: voice!(61, {
            highpass: 450.0,
            lowpass: 2900.0,
            steep: true,
            drive: 0.5,
            hiss: 0.12,
            squelch: true,
            beep: true,
            gate: true,
        }),
    },
    Preset {
        id: "announcer",
        name: "Arena announcer",
        blurb: "“Round one… FIGHT!”",
        category: Category::Games,
        icon: "\u{E67E}", // trophy
        params: voice!(62, {
            pitch: -2.0,
            bass_db: 4.0,
            drive: 0.15,
            echo: 0.22,
            echo_ms: 260.0,
            echo_feedback: 0.35,
            reverb: 0.3,
            reverb_size: 0.95,
            reverb_damp: 0.35,
            predelay_ms: 50.0,
        }),
    },
    Preset {
        id: "final-boss",
        name: "Final boss",
        blurb: "Your doom, in surround",
        category: Category::Games,
        icon: "\u{E614}", // crown
        params: voice!(63, {
            pitch: -5.0,
            harmony: [(-12.0, 0.5), (7.0, 0.12)],
            drive: 0.25,
            bass_db: 4.0,
            reverb: 0.4,
            reverb_size: 0.9,
            reverb_damp: 0.4,
            predelay_ms: 40.0,
        }),
    },
    Preset {
        id: "dungeon",
        name: "Dungeon",
        blurb: "Echoing off cold stone walls",
        category: Category::Games,
        icon: "\u{E9D0}", // castle-turret
        params: voice!(64, {
            echo: 0.25,
            echo_ms: 340.0,
            echo_feedback: 0.4,
            reverb: 0.5,
            reverb_size: 0.85,
            reverb_damp: 0.6,
            predelay_ms: 25.0,
        }),
    },
    Preset {
        id: "underwater",
        name: "Underwater",
        blurb: "Glub glub",
        category: Category::Games,
        icon: "\u{E6DE}", // waves
        params: voice!(65, {
            lowpass: 750.0,
            steep: true,
            vibrato: 0.5,
            vibrato_hz: 1.6,
            chorus: 0.5,
            chorus_ms: 18.0,
            chorus_depth_ms: 6.0,
            chorus_hz: 0.6,
            tremolo: 0.2,
            tremolo_hz: 3.0,
            bass_db: 3.0,
        }),
    },
    Preset {
        id: "mech-pilot",
        name: "Mech pilot",
        blurb: "Cockpit intercom over the engines",
        category: Category::Games,
        icon: "\u{E584}", // headset
        params: voice!(66, {
            highpass: 350.0,
            lowpass: 3400.0,
            steep: true,
            drive: 0.4,
            crush_bits: 10.0,
            crush_every: 2.0,
            hiss: 0.06,
            squelch: true,
            gate: true,
        }),
    },
    // ------------------------------------------------------------------ radio & places
    Preset {
        id: "telephone",
        name: "Old telephone",
        blurb: "Thin, tinny and far away",
        category: Category::Radio,
        icon: "\u{E3B8}", // phone
        params: voice!(80, { highpass: 400.0, lowpass: 3200.0, steep: true, drive: 0.25, crush_bits: 9.0 }),
    },
    Preset {
        id: "walkie-talkie",
        name: "Walkie-talkie",
        blurb: "Over and out (beep, kssh)",
        category: Category::Radio,
        icon: "\u{E0F2}", // broadcast
        params: voice!(81, {
            highpass: 600.0,
            lowpass: 2600.0,
            steep: true,
            drive: 0.6,
            hiss: 0.18,
            squelch: true,
            beep: true,
            gate: true,
        }),
    },
    Preset {
        id: "megaphone",
        name: "Megaphone",
        blurb: "Loud, honky and harsh",
        category: Category::Radio,
        icon: "\u{E324}", // megaphone
        params: voice!(82, {
            highpass: 550.0,
            lowpass: 4200.0,
            peak_hz: 2000.0,
            peak_db: 8.0,
            peak_q: 1.2,
            drive: 0.7,
            gate: true,
        }),
    },
    Preset {
        id: "radio-dj",
        name: "AM radio",
        blurb: "Late-night broadcast",
        category: Category::Radio,
        icon: "\u{E77E}", // radio
        params: voice!(83, { highpass: 200.0, lowpass: 5000.0, bass_db: 3.0, drive: 0.2, hiss: 0.03 }),
    },
    Preset {
        id: "cathedral",
        name: "Cathedral",
        blurb: "Huge stone hall",
        category: Category::Radio,
        icon: "\u{ECEA}", // church
        params: voice!(84, { reverb: 0.55, reverb_size: 1.0, reverb_damp: 0.25, predelay_ms: 60.0 }),
    },
    Preset {
        id: "stadium",
        name: "Stadium PA",
        blurb: "Bouncing round the stands",
        category: Category::Radio,
        icon: "\u{E68E}", // users-three
        params: voice!(85, {
            highpass: 200.0,
            peak_hz: 2500.0,
            peak_db: 4.0,
            drive: 0.15,
            echo: 0.3,
            echo_ms: 180.0,
            echo_feedback: 0.25,
            reverb: 0.4,
            reverb_size: 0.9,
            reverb_damp: 0.4,
        }),
    },
    Preset {
        id: "whisper",
        name: "Whisper",
        blurb: "Every word breathed",
        category: Category::Radio,
        icon: "\u{E70C}", // ear
        params: voice!(86, { whisper: 1.0, highpass: 150.0 }),
    },
    // ------------------------------------------------------------------ fun
    Preset {
        id: "woozy",
        name: "Woozy",
        blurb: "The room is spinning",
        category: Category::Fun,
        icon: "\u{E9FA}", // spiral
        params: voice!(100, { vibrato: 1.2, vibrato_hz: 2.2, tremolo: 0.15, tremolo_hz: 1.1 }),
    },
    Preset {
        id: "slow-mo",
        name: "Slow-mo",
        blurb: "Nooooooooo…",
        category: Category::Fun,
        icon: "\u{E2B2}", // hourglass
        params: voice!(101, { pitch: -12.0, reverb: 0.3, reverb_size: 0.7, bass_db: 2.0 }),
    },
    Preset {
        id: "choir",
        name: "Choir",
        blurb: "Three of you at once",
        category: Category::Fun,
        icon: "\u{E4D6}", // users
        params: voice!(102, {
            harmony: [(4.0, 0.55), (-5.0, 0.55)],
            chorus: 0.3,
            chorus_ms: 15.0,
            chorus_depth_ms: 3.0,
            chorus_hz: 0.5,
            reverb: 0.35,
            reverb_size: 0.8,
        }),
    },
    Preset {
        id: "echo",
        name: "Echo echo",
        blurb: "Shouting across a canyon",
        category: Category::Fun,
        icon: "\u{E7AE}", // mountains
        params: voice!(103, { echo: 0.5, echo_ms: 420.0, echo_feedback: 0.5, reverb: 0.15, reverb_size: 0.7 }),
    },
    Preset {
        id: "squeaky-toy",
        name: "Squeaky toy",
        blurb: "Highest it goes",
        category: Category::Fun,
        icon: "\u{E436}", // smiley
        params: voice!(104, { pitch: 12.0, bass_db: -6.0, chorus: 0.2, chorus_ms: 6.0, chorus_depth_ms: 1.0 }),
    },
    Preset {
        id: CUSTOM,
        name: "Custom",
        blurb: "Build your own with the sliders",
        category: Category::Fun,
        icon: "\u{E434}", // sliders-horizontal
        params: voice!(200, {}),
    },
];

pub fn find(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// The two sliders every built-in voice has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tweak {
    /// Semitones added to the voice's own pitch, -12..=12.
    pub pitch: i32,
    /// Effect strength in percent, 0..=200 (100 = as designed).
    pub effects: i32,
}

impl Default for Tweak {
    fn default() -> Self {
        Self { pitch: 0, effects: 100 }
    }
}

/// The Custom voice's sliders: pitch in semitones, everything else 0..=100.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomVoice {
    pub pitch: i32,
    pub robot: i32,
    pub monster: i32,
    pub alien: i32,
    pub wobble: i32,
    pub distortion: i32,
    pub radio: i32,
    pub retro: i32,
    pub echo: i32,
    pub reverb: i32,
    pub whisper: i32,
}

impl CustomVoice {
    /// (label, field, minimum, maximum) for every slider, in the order they are shown.
    pub fn sliders(&mut self) -> [(&'static str, &mut i32, i32, i32); 11] {
        [
            ("Pitch", &mut self.pitch, -12, 12),
            ("Robot", &mut self.robot, 0, 100),
            ("Monster", &mut self.monster, 0, 100),
            ("Alien", &mut self.alien, 0, 100),
            ("Wobble", &mut self.wobble, 0, 100),
            ("Distortion", &mut self.distortion, 0, 100),
            ("Radio", &mut self.radio, 0, 100),
            ("Retro", &mut self.retro, 0, 100),
            ("Echo", &mut self.echo, 0, 100),
            ("Reverb", &mut self.reverb, 0, 100),
            ("Whisper", &mut self.whisper, 0, 100),
        ]
    }

    pub fn params(&self, id: u16) -> VoiceParams {
        let f = |v: i32| v.clamp(0, 100) as f32 / 100.0;
        let (monster, alien, wobble, radio, retro) =
            (f(self.monster), f(self.alien), f(self.wobble), f(self.radio), f(self.retro));
        let mut p = VoiceParams { id, pitch: self.pitch.clamp(-12, 12) as f32, ..VoiceParams::CLEAN };
        p.robot = f(self.robot);
        p.robot_hz = 100.0;
        if monster > 0.0 {
            p.harmony[0] = (-12.0, 0.7 * monster);
            p.bass_db = 5.0 * monster;
            p.gate = true;
        }
        p.ring = 0.8 * alien;
        p.ring_hz = 120.0 + 300.0 * alien;
        p.vibrato = 1.0 * wobble;
        p.vibrato_hz = 5.0;
        p.tremolo = 0.3 * wobble;
        p.tremolo_hz = 5.0;
        p.drive = (f(self.distortion) + 0.3 * monster + 0.5 * radio).min(1.0);
        if radio > 0.0 {
            p.highpass = 200.0 + 400.0 * radio;
            p.lowpass = 6000.0 - 3200.0 * radio;
            p.steep = radio > 0.5;
            p.hiss = 0.15 * radio;
            p.squelch = radio >= 0.5;
            p.gate = true;
        }
        if retro > 0.0 {
            p.crush_bits = 12.0 - 8.0 * retro;
            p.crush_every = 1.0 + 7.0 * retro;
            p.gate = true;
        }
        p.echo = 0.6 * f(self.echo);
        p.echo_ms = 320.0;
        p.echo_feedback = 0.45;
        p.reverb = 0.7 * f(self.reverb);
        p.reverb_size = 0.5 + 0.45 * f(self.reverb);
        p.whisper = f(self.whisper);
        if p.drive > 0.3 {
            p.gate = true;
        }
        p
    }
}

/// The voice changer's settings, saved in `config.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSettings {
    /// Whether the voice changer is on.
    pub enabled: bool,
    /// The chosen voice's id.
    pub preset: String,
    /// Play your own (changed) voice in your headphones.
    pub hear: bool,
    /// Per-voice slider positions, only for voices that were changed.
    pub tweaks: BTreeMap<String, Tweak>,
    pub custom: CustomVoice,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            preset: "robot".into(),
            hear: false,
            tweaks: BTreeMap::new(),
            custom: CustomVoice { pitch: -3, robot: 30, reverb: 30, ..CustomVoice::default() },
        }
    }
}

impl VoiceSettings {
    pub fn preset(&self) -> &'static Preset {
        find(&self.preset).unwrap_or(&PRESETS[0])
    }

    pub fn tweak(&self, id: &str) -> Tweak {
        self.tweaks.get(id).copied().unwrap_or_default()
    }

    /// Stores a voice's sliders, forgetting them again once they're back at the defaults.
    pub fn set_tweak(&mut self, id: &str, t: Tweak) {
        if t == Tweak::default() {
            self.tweaks.remove(id);
        } else {
            self.tweaks.insert(id.to_owned(), t);
        }
    }

    /// What the audio thread should do with the voice right now.
    pub fn params(&self) -> VoiceParams {
        let preset = self.preset();
        if preset.id == CUSTOM {
            return self.custom.params(preset.params.id);
        }
        let t = self.tweak(preset.id);
        let mut p = preset.params.scaled(t.effects.clamp(0, 200) as f32 / 100.0);
        let shift = t.pitch.clamp(-12, 12) as f32;
        p.pitch = (p.pitch + shift).clamp(-24.0, 24.0);
        for h in &mut p.harmony {
            h.0 = (h.0 + shift).clamp(-24.0, 24.0);
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_ids_and_numbers_are_unique() {
        let mut ids: Vec<&str> = PRESETS.iter().map(|p| p.id).collect();
        let mut nums: Vec<u16> = PRESETS.iter().map(|p| p.params.id).collect();
        ids.sort_unstable();
        nums.sort_unstable();
        ids.dedup();
        nums.dedup();
        assert_eq!(ids.len(), PRESETS.len());
        assert_eq!(nums.len(), PRESETS.len());
        assert!(nums.iter().all(|&n| n != 0), "0 is the clean voice");
        assert!(PRESETS.len() >= 35);
    }

    #[test]
    fn every_category_has_voices() {
        for c in Category::ALL {
            assert!(PRESETS.iter().filter(|p| p.category == c).count() >= 5, "{c:?}");
        }
    }

    #[test]
    fn tweaks_shift_pitch_and_scale_effects() {
        let mut s = VoiceSettings { preset: "demon".into(), ..VoiceSettings::default() };
        let base = s.params();
        s.set_tweak("demon", Tweak { pitch: 3, effects: 50 });
        let p = s.params();
        assert!((p.pitch - (base.pitch + 3.0)).abs() < 1e-6);
        assert!((p.drive - base.drive * 0.5).abs() < 1e-6);
        assert!((p.harmony[0].1 - base.harmony[0].1 * 0.5).abs() < 1e-6);
        assert!((p.harmony[0].0 - (base.harmony[0].0 + 3.0)).abs() < 1e-6, "the harmony moves with the voice");
        s.set_tweak("demon", Tweak::default());
        assert!(s.tweaks.is_empty(), "defaults aren't stored");
    }

    #[test]
    fn unknown_presets_fall_back_and_settings_round_trip() {
        let s: VoiceSettings = serde_json::from_str(r#"{"preset": "gone", "enabled": true}"#).unwrap();
        assert_eq!(s.preset().id, PRESETS[0].id);
        assert!(s.enabled);
        let back: VoiceSettings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn custom_sliders_map_to_effects() {
        let mut c = CustomVoice::default();
        assert_eq!(c.params(200).layout(), VoiceParams::CLEAN.layout(), "all zero is the plain voice");
        c.robot = 100;
        c.radio = 80;
        let p = c.params(200);
        assert!(p.robot > 0.99 && p.highpass > 0.0 && p.squelch && p.gate);
        assert_eq!(c.sliders().len(), 11);
    }
}
