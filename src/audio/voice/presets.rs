//! The voices: what each one does to the sound, and the settings people can change.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::pitch::scale;

/// Everything the voice chain needs to know, in DSP terms. Mix amounts are 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(clippy::struct_excessive_bools, reason = "independent on/off switches for effects")]
pub struct VoiceParams {
    /// Which voice this is, so the chain knows when to crossfade to a different one.
    pub id: u16,
    /// Semitones up (or down when negative).
    pub pitch: f32,
    /// How big the speaker sounds, in semitones: positive is smaller (a chipmunk's throat),
    /// negative bigger (a giant's). Moving it with `pitch` is the plain "sped up" sound.
    pub formant: f32,
    /// How much the pitch moves as you speak: 1 as spoken, 0 a monotone, 2 twice as lively,
    /// negative upside down.
    pub intonation: f32,
    /// A fixed pitch in Hz to speak around instead of your own (0 = your own).
    pub centre_hz: f32,
    /// Notes the pitch snaps to, the auto-tune sound (see `pitch::scale`; 0 = free).
    pub scale: u16,
    /// How often the voice cracks into a squeak, 0..1.
    pub crack: f32,
    /// A slow drunken wander of the pitch, semitones either way.
    pub drift: f32,
    /// Extra voices at other pitches, as (semitones, level).
    pub harmony: [(f32, f32); 2],
    /// Pitch wobble, semitones either way, and its speed.
    pub vibrato: f32,
    pub vibrato_hz: f32,
    /// The robot buzz: how much of it, and its pitch.
    pub robot: f32,
    pub robot_hz: f32,
    pub whisper: f32,
    /// The singing-synth vocoder: how much, its lowest note in Hz (0 = follow your own pitch)
    /// and which chord (an index into `extras::CHORDS`).
    pub vocoder: f32,
    pub vocoder_hz: f32,
    pub vocoder_chord: u8,
    /// The "lagging connection" stutter: how often syllables get stuck, 0..1.
    pub glitch: f32,
    /// Wah-wah: how much, and its wobble speed in Hz (0 = each word opens it).
    pub wah: f32,
    pub wah_hz: f32,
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
    /// Old-record pops while talking.
    pub crackle: f32,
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
        formant: 0.0,
        intonation: 1.0,
        centre_hz: 0.0,
        scale: 0,
        crack: 0.0,
        drift: 0.0,
        harmony: [(0.0, 0.0); 2],
        vibrato: 0.0,
        vibrato_hz: 5.0,
        robot: 0.0,
        robot_hz: 110.0,
        whisper: 0.0,
        vocoder: 0.0,
        vocoder_hz: 0.0,
        vocoder_chord: 0,
        glitch: 0.0,
        wah: 0.0,
        wah_hz: 0.0,
        ring: 0.0,
        ring_hz: 30.0,
        drive: 0.0,
        crush_bits: 0.0,
        crush_every: 1.0,
        hiss: 0.0,
        crackle: 0.0,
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
            self.reshapes_pitch(),
            self.listens_for_pitch(),
            self.vocoder > 0.0,
            self.glitch > 0.0,
            self.wah > 0.0,
            self.harmony[0].1 > 0.0,
            self.harmony[1].1 > 0.0,
            self.vibrato > 0.0,
            self.robot > 0.0,
            self.whisper > 0.0,
            self.ring > 0.0,
            self.drive > 0.0,
            self.crush_bits >= 1.0 || self.crush_every > 1.0,
            self.hiss > 0.0 || self.crackle > 0.0 || self.squelch || self.beep,
            self.chorus > 0.0,
            self.tremolo > 0.0,
            self.echo > 0.0,
            self.reverb > 0.0,
            self.gate,
        ];
        flags.iter().enumerate().fold(0, |acc, (i, &on)| acc | (u32::from(on) << i))
    }

    /// The voice's pitch or size is changed (the grain shifter is needed).
    pub fn reshapes_pitch(&self) -> bool {
        self.pitch != 0.0
            || self.formant != 0.0
            || (self.intonation - 1.0).abs() > 1e-6
            || self.centre_hz > 0.0
            || self.scale != 0
            || self.crack > 0.0
            || self.drift > 0.0
    }

    /// Something needs to know the pitch you are speaking at.
    pub fn listens_for_pitch(&self) -> bool {
        self.reshapes_pitch() || (self.vocoder > 0.0 && self.vocoder_hz <= 0.0)
    }

    /// Scales every effect level by `k` (1 = as designed), leaving pitch and filters alone.
    fn scaled(mut self, k: f32) -> Self {
        let s = |v: f32| (v * k).clamp(0.0, 1.0);
        self.intonation = (1.0 + (self.intonation - 1.0) * k).clamp(-2.0, 3.0);
        self.crack = s(self.crack);
        self.drift = (self.drift * k).clamp(0.0, 6.0);
        self.vocoder = s(self.vocoder);
        self.glitch = s(self.glitch);
        self.wah = s(self.wah);
        self.crackle = s(self.crackle);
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
            self.scale = 0;
            self.centre_hz = 0.0;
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
    People,
    Creatures,
    SciFi,
    Musical,
    Trolls,
    Games,
    Radio,
    Fun,
}

impl Category {
    pub const ALL: [Self; 9] = [
        Self::Characters,
        Self::People,
        Self::Creatures,
        Self::SciFi,
        Self::Musical,
        Self::Trolls,
        Self::Games,
        Self::Radio,
        Self::Fun,
    ];

    /// Which of the app's tile colours this group uses.
    pub fn color_index(self) -> usize {
        match self {
            Self::Characters => 1,
            Self::People => 6,
            Self::Creatures => 2,
            Self::SciFi => 5,
            Self::Musical => 7,
            Self::Trolls => 8,
            Self::Games => 4,
            Self::Radio => 3,
            Self::Fun => 9,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Characters => "Characters",
            Self::People => "People",
            Self::Creatures => "Creatures & monsters",
            Self::SciFi => "Sci-fi & robots",
            Self::Musical => "Musical",
            Self::Trolls => "Trolls & memes",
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

macro_rules! preset {
    ($id:expr, $name:expr, $blurb:expr, $category:ident, $icon:expr, $n:expr, { $($body:tt)* }) => {
        Preset {
            id: $id,
            name: $name,
            blurb: $blurb,
            category: Category::$category,
            icon: $icon,
            params: voice!($n, { $($body)* }),
        }
    };
}

/// Every voice, in the order they are shown. A voice's `id` is what settings and hotkeys remember,
/// so ids never change; the number only has to be unique.
pub const PRESETS: &[Preset] = &[
    // ------------------------------------------------------------------ characters
    preset!("chipmunk", "Chipmunk", "Tiny, fast and squeaky", Characters, "\u{E648}", 1, {
        pitch: 10.0, formant: 7.0, treble_db: 2.0, bass_db: -4.0,
    }),
    preset!("helium", "Helium", "Just breathed a balloon", Characters, "\u{E76C}", 2, {
        pitch: 2.0, formant: 7.0, treble_db: 1.0,
    }),
    preset!("kid", "Little kid", "A few years younger", Characters, "\u{E774}", 3, {
        pitch: 6.0, formant: 4.0, bass_db: -4.0, treble_db: 1.0,
    }),
    preset!("giant", "Giant", "Huge, slow and booming", Characters, "\u{ECFE}", 4, {
        pitch: -7.0, formant: -5.0, bass_db: 4.0, reverb: 0.18, reverb_size: 0.55, reverb_damp: 0.5,
    }),
    preset!("dark-lord", "Dark Lord", "Deep voice inside a black helmet", Characters, "\u{E5BA}", 5, {
        pitch: -4.0, formant: -2.0, bass_db: 5.0, lowpass: 4200.0,
        chorus: 0.45, chorus_ms: 2.2, chorus_depth_ms: 0.05, chorus_hz: 0.2, chorus_feedback: 0.55,
        drive: 0.15, reverb: 0.12, reverb_size: 0.2, reverb_damp: 0.6, gate: true,
    }),
    preset!("masked-caller", "Masked caller", "The horror-movie phone call", Characters, "\u{E636}", 6, {
        pitch: -5.0, formant: -2.0, drive: 0.45, highpass: 250.0, lowpass: 4500.0,
        peak_hz: 1800.0, peak_db: 5.0, ring: 0.12, ring_hz: 45.0, gate: true,
    }),
    preset!("old-wizard", "Old wizard", "Shaky, wise and a little hoarse", Characters, "\u{E6B6}", 7, {
        pitch: -2.0, formant: -1.0, vibrato: 0.35, vibrato_hz: 5.5, tremolo: 0.15, tremolo_hz: 5.5,
        drive: 0.1, lowpass: 6500.0, reverb: 0.15, reverb_size: 0.45,
    }),
    preset!("trailer", "Trailer voice", "“In a world…”", Characters, "\u{E75C}", 8, {
        pitch: -3.0, formant: -2.0, bass_db: 6.0, peak_hz: 2500.0, peak_db: 2.0, drive: 0.12,
        reverb: 0.22, reverb_size: 0.75, predelay_ms: 30.0,
    }),
    preset!("pocket", "Pocket-sized", "Your voice from a tiny throat", Characters, "\u{EE58}", 9, {
        pitch: 2.0, formant: 9.0, highpass: 250.0, bass_db: -5.0,
    }),
    preset!("barrel", "Barrel chest", "Same notes, a throat like a cave", Characters, "\u{E0B6}", 10, {
        formant: -6.0, bass_db: 3.0,
    }),
    preset!("villain", "Cartoon villain", "Muahaha, with extra drama", Characters, "\u{E9F4}", 11, {
        pitch: -3.0, formant: -1.0, intonation: 1.8, drive: 0.12, bass_db: 2.0,
        reverb: 0.2, reverb_size: 0.7, predelay_ms: 20.0,
    }),
    preset!("pirate", "Old sea dog", "Gravel, rum and salt", Characters, "\u{E514}", 12, {
        pitch: -3.0, formant: -2.0, drive: 0.4, vibrato: 0.2, vibrato_hz: 4.5, peak_hz: 700.0, peak_db: 4.0,
        intonation: 1.3, gate: true,
    }),
    // ------------------------------------------------------------------ people
    preset!("deep-voice", "Deep voice", "You, after a very good night's sleep", People, "\u{E6E2}", 120, {
        pitch: -4.0, formant: -1.5, bass_db: 3.0,
    }),
    preset!("tough-guy", "Tough guy", "Bigger, lower, not to be argued with", People, "\u{E57A}", 121, {
        pitch: -3.0, formant: -3.0, bass_db: 2.0, drive: 0.06,
    }),
    preset!("lady", "Lady", "Higher and lighter, still natural", People, "\u{E6E0}", 122, {
        pitch: 6.0, formant: 3.0, treble_db: 1.0, bass_db: -2.0,
    }),
    preset!("baby", "Baby", "Goo goo, ga ga", People, "\u{E818}", 123, {
        pitch: 9.0, formant: 6.5, vibrato: 0.2, vibrato_hz: 6.0, treble_db: -1.0, bass_db: -4.0,
    }),
    preset!("teenager", "Voice crack", "Puberty strikes mid-sentence", People, "\u{E43C}", 124, {
        pitch: 1.0, formant: 0.5, crack: 0.8,
    }),
    preset!("grandma", "Grandma", "Wobbly, sweet, offers you food", People, "\u{E6CA}", 125, {
        pitch: 5.0, formant: 2.5, vibrato: 0.35, vibrato_hz: 6.0, tremolo: 0.12, tremolo_hz: 6.0,
        crack: 0.12, lowpass: 6000.0,
    }),
    preset!("grandpa", "Grandpa", "Back in my day…", People, "\u{E7BA}", 126, {
        pitch: -1.0, formant: 1.0, vibrato: 0.3, vibrato_hz: 5.0, tremolo: 0.15, tremolo_hz: 5.0,
        drive: 0.1, crack: 0.08, highpass: 140.0, lowpass: 5500.0,
    }),
    preset!("nerd", "Nerd", "Well, actually…", People, "\u{E73E}", 127, {
        pitch: 2.0, formant: 2.0, peak_hz: 1100.0, peak_db: 9.0, peak_q: 3.0, highpass: 250.0, bass_db: -4.0,
    }),
    preset!("bored-clerk", "Bored clerk", "Next. Please. Take. A number.", People, "\u{E43A}", 128, {
        pitch: -1.0, intonation: 0.08, lowpass: 7000.0,
    }),
    preset!("drama-queen", "Drama queen", "Every sentence is a tragedy", People, "\u{EB9E}", 129, {
        pitch: 1.0, intonation: 2.3, reverb: 0.12, reverb_size: 0.5,
    }),
    preset!("opposite-day", "Opposite day", "Questions fall, statements rise", People, "\u{E756}", 130, {
        intonation: -1.0,
    }),
    preset!("sleepy", "Just woke up", "Five more minutes", People, "\u{E0CC}", 131, {
        pitch: -3.0, formant: -1.0, intonation: 0.45, lowpass: 3800.0, drive: 0.1, drift: 0.6,
    }),
    // ------------------------------------------------------------------ creatures
    preset!("demon", "Demon", "Two voices from below, growling", Creatures, "\u{E624}", 20, {
        pitch: -6.0, formant: -4.0, harmony: [(-13.0, 0.65), (0.0, 0.0)], drive: 0.4, bass_db: 4.0,
        reverb: 0.22, reverb_size: 0.6, reverb_damp: 0.5, gate: true,
    }),
    preset!("orc", "Orc warlord", "Big, rough and angry", Creatures, "\u{E9FC}", 21, {
        pitch: -5.0, formant: -4.0, drive: 0.55, bass_db: 3.0, peak_hz: 900.0, peak_db: 4.0, gate: true,
    }),
    preset!("goblin", "Goblin", "Small, sneaky and raspy", Creatures, "\u{EC62}", 22, {
        pitch: 5.0, formant: 6.0, drive: 0.35, ring: 0.18, ring_hz: 55.0, highpass: 180.0, gate: true,
    }),
    preset!("zombie", "Zombie", "Slow, rotten and moaning", Creatures, "\u{E916}", 23, {
        pitch: -3.0, formant: -2.0, intonation: 0.4, drift: 1.2, vibrato: 0.6, vibrato_hz: 0.7, drive: 0.45,
        tremolo: 0.3, tremolo_hz: 7.0, lowpass: 3200.0, gate: true,
    }),
    preset!("ghost", "Ghost", "A whisper from the other side", Creatures, "\u{E62A}", 24, {
        pitch: 2.0, formant: 1.0, whisper: 0.55,
        chorus: 0.5, chorus_ms: 14.0, chorus_depth_ms: 4.0, chorus_hz: 0.3,
        echo: 0.2, echo_ms: 420.0, echo_feedback: 0.4,
        reverb: 0.5, reverb_size: 0.9, reverb_damp: 0.2, predelay_ms: 40.0,
    }),
    preset!("dragon", "Dragon", "Ancient, enormous, in its cave", Creatures, "\u{E242}", 25, {
        pitch: -9.0, formant: -6.0, harmony: [(-16.0, 0.35), (0.0, 0.0)], drive: 0.35, bass_db: 5.0,
        reverb: 0.35, reverb_size: 0.85, reverb_damp: 0.55, predelay_ms: 45.0, gate: true,
    }),
    preset!("werewolf", "Werewolf", "Half human, half snarl", Creatures, "\u{E330}", 26, {
        pitch: -4.0, formant: -3.0, ring: 0.3, ring_hz: 28.0, drive: 0.5, bass_db: 3.0, gate: true,
    }),
    preset!("fairy", "Fairy", "Tiny, bright and sparkling", Creatures, "\u{E6A2}", 27, {
        pitch: 10.0, formant: 6.0, harmony: [(17.0, 0.2), (0.0, 0.0)],
        chorus: 0.4, chorus_ms: 9.0, chorus_depth_ms: 2.0, chorus_hz: 1.1,
        reverb: 0.35, reverb_size: 0.6, reverb_damp: 0.1, bass_db: -6.0,
    }),
    preset!("great-ape", "Great ape", "King of the jungle, chest-beating", Creatures, "\u{E57A}", 28, {
        pitch: -10.0, formant: -8.0, drive: 0.3, bass_db: 5.0, reverb: 0.2, reverb_size: 0.6, gate: true,
    }),
    preset!("possessed", "Possessed", "You, and something that isn't", Creatures, "\u{EE5C}", 29, {
        harmony: [(-12.0, 0.75), (12.0, 0.22)], drive: 0.2, ring: 0.1, ring_hz: 40.0,
        reverb: 0.3, reverb_size: 0.7, reverb_damp: 0.4, gate: true,
    }),
    preset!("gremlin", "Gremlin", "Chaos in a small, cracking package", Creatures, "\u{E5F4}", 30, {
        pitch: 7.0, formant: 9.0, drive: 0.3, crack: 0.35, highpass: 200.0, gate: true,
    }),
    preset!("cave-troll", "Cave troll", "Slow thoughts, heavy club", Creatures, "\u{E7F2}", 31, {
        pitch: -8.0, formant: -7.0, intonation: 0.6, lowpass: 3500.0, bass_db: 4.0,
        reverb: 0.3, reverb_size: 0.8, reverb_damp: 0.6,
    }),
    preset!("bug-queen", "Bug queen", "Buzzing orders to the hive", Creatures, "\u{E5F6}", 32, {
        pitch: 6.0, formant: 4.0, ring: 0.6, ring_hz: 140.0, tremolo: 0.5, tremolo_hz: 30.0,
        chorus: 0.4, chorus_ms: 4.0, chorus_depth_ms: 1.5, chorus_hz: 3.0, highpass: 250.0,
    }),
    preset!("vampire", "Vampire count", "Good eeevening", Creatures, "\u{E6B2}", 33, {
        pitch: -2.0, formant: -1.0, intonation: 1.35, bass_db: 2.0,
        echo: 0.12, echo_ms: 300.0, reverb: 0.35, reverb_size: 0.8, reverb_damp: 0.3, predelay_ms: 30.0,
    }),
    preset!("banshee", "Banshee", "A wail across the moor", Creatures, "\u{E5D2}", 34, {
        pitch: 7.0, formant: 3.0, harmony: [(12.0, 0.4), (19.0, 0.2)], whisper: 0.3,
        vibrato: 0.5, vibrato_hz: 7.0, reverb: 0.5, reverb_size: 0.9, reverb_damp: 0.15, predelay_ms: 30.0,
    }),
    // ------------------------------------------------------------------ sci-fi
    preset!("robot", "Robot", "Flat, buzzing and mechanical", SciFi, "\u{E762}", 40, {
        robot: 1.0, robot_hz: 105.0, peak_hz: 1500.0, peak_db: 3.0,
    }),
    preset!("cyborg", "Cyborg", "Still part human", SciFi, "\u{E610}", 41, {
        pitch: -2.0, formant: -1.0, robot: 0.5, robot_hz: 80.0, ring: 0.3, ring_hz: 60.0,
        chorus: 0.4, chorus_ms: 3.0, chorus_depth_ms: 1.0, chorus_hz: 0.4, chorus_feedback: 0.4,
    }),
    preset!("rogue-ai", "Rogue AI", "Calm, metallic, in control", SciFi, "\u{E9C2}", 42, {
        pitch: -1.0, intonation: 0.35,
        chorus: 0.6, chorus_ms: 4.5, chorus_depth_ms: 0.1, chorus_hz: 0.1, chorus_feedback: 0.6,
        highpass: 150.0, treble_db: 3.0, reverb: 0.15, reverb_size: 0.4, reverb_damp: 0.1,
    }),
    preset!("tin-tyrant", "Tin tyrant", "Harsh, buzzing robot conqueror", SciFi, "\u{E9DC}", 43, {
        pitch: 2.0, formant: 1.0, intonation: 1.4, ring: 1.0, ring_hz: 32.0, drive: 0.4,
        highpass: 300.0, lowpass: 5000.0, gate: true,
    }),
    preset!("alien", "Alien", "Definitely not from here", SciFi, "\u{E8A6}", 44, {
        pitch: 3.0, formant: 5.0, intonation: -1.0, ring: 0.5, ring_hz: 330.0, vibrato: 0.6, vibrato_hz: 9.0,
        chorus: 0.4, chorus_ms: 5.0, chorus_depth_ms: 2.0, chorus_hz: 0.5, chorus_feedback: 0.4,
    }),
    preset!("space-marine", "Space marine", "Talking from inside power armour", SciFi, "\u{E3FC}", 45, {
        pitch: -1.0, formant: -1.0, highpass: 300.0, lowpass: 3800.0, drive: 0.35,
        chorus: 0.35, chorus_ms: 2.8, chorus_depth_ms: 0.05, chorus_hz: 0.2, chorus_feedback: 0.45,
        hiss: 0.05, squelch: true, gate: true,
    }),
    preset!("hologram", "Glitchy hologram", "A broken transmission", SciFi, "\u{E1DA}", 46, {
        pitch: 1.0, formant: 1.0, glitch: 0.45, crush_bits: 7.0, crush_every: 3.0,
        chorus: 0.5, chorus_ms: 6.0, chorus_depth_ms: 3.0, chorus_hz: 2.2,
        tremolo: 0.35, tremolo_hz: 11.0, gate: true,
    }),
    preset!("android", "Polite android", "Almost human. Almost.", SciFi, "\u{E008}", 47, {
        intonation: 0.15, formant: 0.5,
        chorus: 0.35, chorus_ms: 3.5, chorus_depth_ms: 0.08, chorus_hz: 0.15, chorus_feedback: 0.5,
        treble_db: 2.0,
    }),
    preset!("toy-computer", "Toy computer", "Spells it out, one flat word at a time", SciFi, "\u{E2D8}", 48, {
        intonation: 0.0, centre_hz: 120.0, crush_bits: 8.0, crush_every: 4.0, lowpass: 4000.0, gate: true,
    }),
    preset!("hive-mind", "Hive mind", "We are many. We agree.", SciFi, "\u{E68C}", 49, {
        pitch: -2.0, formant: -2.0, harmony: [(-12.0, 0.6), (-5.0, 0.4)], intonation: 0.5,
        chorus: 0.5, chorus_ms: 16.0, chorus_depth_ms: 4.0, chorus_hz: 0.4,
        reverb: 0.3, reverb_size: 0.7,
    }),
    preset!("mission-control", "Mission control", "Houston, with the beep", SciFi, "\u{E652}", 50, {
        highpass: 350.0, lowpass: 3200.0, steep: true, drive: 0.3, hiss: 0.08, beep: true, squelch: true,
        echo: 0.08, echo_ms: 120.0, gate: true,
    }),
    preset!("abductor", "Abductor", "Beaming down for a chat", SciFi, "\u{EB4A}", 51, {
        pitch: 4.0, formant: 6.0, vocoder: 0.65, vocoder_chord: 1, ring: 0.3, ring_hz: 70.0,
        vibrato: 0.5, vibrato_hz: 8.0, reverb: 0.2, reverb_size: 0.6,
    }),
    preset!("lab-ai", "Lab AI", "Cheerful, helpful, probably lying", SciFi, "\u{E79E}", 52, {
        pitch: 3.0, formant: 2.0, intonation: 1.6, scale: scale::CHROMATIC,
        chorus: 0.3, chorus_ms: 3.0, chorus_depth_ms: 0.06, chorus_hz: 0.2, chorus_feedback: 0.45,
        reverb: 0.15, reverb_size: 0.5, reverb_damp: 0.1,
    }),
    // ------------------------------------------------------------------ musical
    preset!("autotune", "Auto-tune", "Every word lands on a note", Musical, "\u{E340}", 140, {
        scale: scale::MAJOR, chorus: 0.2, chorus_ms: 14.0, chorus_depth_ms: 2.0, chorus_hz: 0.6,
        reverb: 0.18, reverb_size: 0.6,
    }),
    preset!("robo-pop", "Robo-pop", "Chart-topping, hard-tuned, shameless", Musical, "\u{ED98}", 141, {
        formant: 1.0, intonation: 1.5, scale: scale::PENTATONIC,
        chorus: 0.25, chorus_ms: 12.0, chorus_depth_ms: 2.5, chorus_hz: 0.7,
        echo: 0.15, echo_ms: 250.0, echo_feedback: 0.3, reverb: 0.2, reverb_size: 0.6,
    }),
    preset!("two-notes", "Two-note singer", "Knows exactly two notes. Uses both.", Musical, "\u{E33C}", 142, {
        intonation: 1.6, scale: scale::FIFTHS, reverb: 0.15, reverb_size: 0.5,
    }),
    preset!("opera", "Opera singer", "Figaro! Figaro! Fiiigaro!", Musical, "\u{E9F4}", 143, {
        formant: -2.0, intonation: 1.4, scale: scale::MAJOR, vibrato: 0.55, vibrato_hz: 5.8,
        reverb: 0.4, reverb_size: 0.9, reverb_damp: 0.3, predelay_ms: 40.0,
    }),
    preset!("talkbox", "Talkbox", "A synth that says what you say", Musical, "\u{E9C8}", 144, {
        vocoder: 1.0, vocoder_chord: 0, scale: scale::CHROMATIC, treble_db: 2.0,
    }),
    preset!("robot-choir", "Robot choir", "One mouth, a whole chord", Musical, "\u{E68E}", 145, {
        vocoder: 1.0, vocoder_hz: 110.0, vocoder_chord: 2, reverb: 0.3, reverb_size: 0.8,
    }),
    preset!("magic-chords", "Magic chords", "Harmonies that follow your melody", Musical, "\u{E6A4}", 146, {
        vocoder: 0.85, vocoder_chord: 3, scale: scale::PENTATONIC, reverb: 0.3, reverb_size: 0.8,
    }),
    preset!("evil-organ", "Evil organ", "Phantom of the voice chat", Musical, "\u{ECEA}", 147, {
        vocoder: 1.0, vocoder_hz: 73.42, vocoder_chord: 5, bass_db: 3.0,
        reverb: 0.4, reverb_size: 0.95, reverb_damp: 0.3, predelay_ms: 30.0,
    }),
    preset!("rock-guitar", "Guitar voice", "Your words through a stack of amps", Musical, "\u{EA8A}", 148, {
        vocoder: 1.0, vocoder_chord: 1, scale: scale::PENTATONIC, drive: 0.45, lowpass: 5500.0,
        reverb: 0.15, reverb_size: 0.5,
    }),
    preset!("barbershop", "Barbershop trio", "You, you and you, in harmony", Musical, "\u{E4D6}", 149, {
        scale: scale::MAJOR, harmony: [(4.0, 0.5), (7.0, 0.45)], reverb: 0.2, reverb_size: 0.6,
    }),
    preset!("funky-wah", "Funky wah", "Wacka-wacka on every word", Musical, "\u{EA9A}", 150, {
        wah: 0.9, drive: 0.15,
    }),
    preset!("monk-chant", "Monk chant", "One note, a stone hall, eternity", Musical, "\u{ECC8}", 151, {
        intonation: 0.0, centre_hz: 98.0, formant: -2.0, harmony: [(-12.0, 0.5), (7.0, 0.3)],
        reverb: 0.5, reverb_size: 0.95, reverb_damp: 0.4, predelay_ms: 50.0,
    }),
    // ------------------------------------------------------------------ trolls & memes
    preset!("blown-mic", "Blown-out mic", "Maximum volume, minimum quality", Trolls, "\u{E4E0}", 160, {
        drive: 1.0, crush_bits: 6.0, crush_every: 2.0, bass_db: 8.0, lowpass: 5000.0, gate: true,
    }),
    preset!("potato-mic", "Potato mic", "Recorded on a baked potato", Trolls, "\u{E328}", 161, {
        highpass: 700.0, lowpass: 2400.0, steep: true, crush_bits: 7.0, crush_every: 5.0, drive: 0.5,
        hiss: 0.1, gate: true,
    }),
    preset!("laggy", "Bad connection", "Can you he-he-he-hear me?", Trolls, "\u{E4F2}", 162, {
        glitch: 0.9, crush_every: 2.0, lowpass: 5500.0,
    }),
    preset!("buffering", "Buffering…", "A robot on hotel wifi", Trolls, "\u{E14E}", 163, {
        glitch: 1.0, robot: 0.35, robot_hz: 110.0, crush_bits: 9.0, crush_every: 3.0, lowpass: 4500.0,
    }),
    preset!("fan", "Talking into a fan", "Luuuke, I aaam your faaather", Trolls, "\u{E9F2}", 164, {
        tremolo: 0.85, tremolo_hz: 26.0, ring: 0.25, ring_hz: 26.0,
        chorus: 0.2, chorus_ms: 5.0, chorus_depth_ms: 1.0, chorus_hz: 2.0,
    }),
    preset!("drunk", "One too many", "I'm fiiine, you're my best friend", Trolls, "\u{EB62}", 165, {
        pitch: -1.0, formant: -1.0, intonation: 1.4, drift: 2.5, vibrato: 0.4, vibrato_hz: 1.3, lowpass: 7000.0,
    }),
    preset!("too-close", "Mic in mouth", "Every breath, in glorious detail", Trolls, "\u{E326}", 166, {
        bass_db: 9.0, treble_db: 4.0, drive: 0.25, peak_hz: 180.0, peak_db: 4.0,
    }),
    preset!("bathroom", "Bathroom stall", "Taking this call somewhere private", Trolls, "\u{E79A}", 167, {
        peak_hz: 500.0, peak_db: 4.0, reverb: 0.45, reverb_size: 0.3, reverb_damp: 0.1, predelay_ms: 5.0,
    }),
    preset!("drive-thru", "Drive-thru", "Would you like fries with that?", Trolls, "\u{E790}", 168, {
        highpass: 500.0, lowpass: 3000.0, steep: true, drive: 0.65, peak_hz: 1500.0, peak_db: 6.0,
        crackle: 0.5, hiss: 0.08, beep: true, gate: true,
    }),
    preset!("jackhammer", "Jackhammer", "Talking while drilling the road", Trolls, "\u{E4D8}", 169, {
        vibrato: 1.5, vibrato_hz: 13.0, tremolo: 0.5, tremolo_hz: 13.0,
    }),
    preset!("mosquito", "Mosquito", "The whine by your ear at 3 a.m.", Trolls, "\u{E72C}", 170, {
        pitch: 12.0, formant: 12.0, ring: 0.4, ring_hz: 480.0, highpass: 600.0,
    }),
    preset!("parrot", "Annoying parrot", "Says everything twice. Twice.", Trolls, "\u{E3F6}", 171, {
        echo: 0.95, echo_ms: 650.0, echo_feedback: 0.0,
    }),
    preset!("inner-voice", "Inner monologue", "Thinking out loud, literally", Trolls, "\u{E74E}", 172, {
        lowpass: 3500.0, chorus: 0.3, chorus_ms: 20.0, chorus_depth_ms: 3.0, chorus_hz: 0.3,
        reverb: 0.6, reverb_size: 0.7, reverb_damp: 0.5, predelay_ms: 0.0,
    }),
    // ------------------------------------------------------------------ games
    preset!("8-bit", "8-bit hero", "Straight off a retro console", Games, "\u{E26E}", 60, {
        pitch: 3.0, formant: 3.0, scale: scale::CHROMATIC, crush_bits: 5.0, crush_every: 6.0,
        lowpass: 7000.0, gate: true,
    }),
    preset!("squad-radio", "Squad radio", "Shooter team comms, with the click", Games, "\u{E1D6}", 61, {
        highpass: 450.0, lowpass: 2900.0, steep: true, drive: 0.5, hiss: 0.12, squelch: true, beep: true,
        gate: true,
    }),
    preset!("announcer", "Arena announcer", "“Round one… FIGHT!”", Games, "\u{E67E}", 62, {
        pitch: -2.0, formant: -1.0, intonation: 1.4, bass_db: 4.0, drive: 0.15,
        echo: 0.22, echo_ms: 260.0, echo_feedback: 0.35,
        reverb: 0.3, reverb_size: 0.95, reverb_damp: 0.35, predelay_ms: 50.0,
    }),
    preset!("final-boss", "Final boss", "Your doom, in surround", Games, "\u{E614}", 63, {
        pitch: -5.0, formant: -3.0, harmony: [(-12.0, 0.5), (7.0, 0.12)], drive: 0.25, bass_db: 4.0,
        reverb: 0.4, reverb_size: 0.9, reverb_damp: 0.4, predelay_ms: 40.0,
    }),
    preset!("dungeon", "Dungeon", "Echoing off cold stone walls", Games, "\u{E9D0}", 64, {
        echo: 0.25, echo_ms: 340.0, echo_feedback: 0.4,
        reverb: 0.5, reverb_size: 0.85, reverb_damp: 0.6, predelay_ms: 25.0,
    }),
    preset!("underwater", "Underwater", "Glub glub", Games, "\u{E6DE}", 65, {
        lowpass: 750.0, steep: true, vibrato: 0.5, vibrato_hz: 1.6,
        chorus: 0.5, chorus_ms: 18.0, chorus_depth_ms: 6.0, chorus_hz: 0.6,
        tremolo: 0.2, tremolo_hz: 3.0, bass_db: 3.0,
    }),
    preset!("mech-pilot", "Mech pilot", "Cockpit intercom over the engines", Games, "\u{E584}", 66, {
        highpass: 350.0, lowpass: 3400.0, steep: true, drive: 0.4, crush_bits: 10.0, crush_every: 2.0,
        hiss: 0.06, squelch: true, gate: true,
    }),
    preset!("arcade", "Arcade cabinet", "Insert coin to continue", Games, "\u{EA5E}", 67, {
        pitch: 5.0, formant: 5.0, scale: scale::WHOLE_TONE, crush_bits: 6.0, crush_every: 4.0,
        echo: 0.15, echo_ms: 180.0, gate: true,
    }),
    preset!("stealth", "Stealth whisper", "Enemy spotted. Keep it down.", Games, "\u{E83E}", 68, {
        whisper: 0.75, highpass: 200.0, lowpass: 5000.0, hiss: 0.04, squelch: true,
    }),
    preset!("villager", "Mumbling villager", "Hrmm. Hrrm? Hrmmm.", Games, "\u{E2C2}", 69, {
        pitch: 2.0, formant: 3.0, intonation: 1.6, lowpass: 900.0, steep: true, peak_hz: 600.0, peak_db: 5.0,
    }),
    preset!("race-radio", "Race radio", "Box, box, box!", Games, "\u{EA38}", 70, {
        highpass: 500.0, lowpass: 3000.0, steep: true, drive: 0.55, hiss: 0.15,
        tremolo: 0.25, tremolo_hz: 45.0, squelch: true, gate: true,
    }),
    preset!("storyteller", "Storyteller", "Once upon a time, by the fire", Games, "\u{E9D8}", 71, {
        pitch: -2.0, formant: -1.0, intonation: 1.2, bass_db: 3.0, reverb: 0.2, reverb_size: 0.5, reverb_damp: 0.5,
    }),
    // ------------------------------------------------------------------ radio & places
    preset!("telephone", "Old telephone", "Thin, tinny and far away", Radio, "\u{E3B8}", 80, {
        highpass: 400.0, lowpass: 3200.0, steep: true, drive: 0.25, crush_bits: 9.0,
    }),
    preset!("walkie-talkie", "Walkie-talkie", "Over and out (beep, kssh)", Radio, "\u{E0F2}", 81, {
        highpass: 600.0, lowpass: 2600.0, steep: true, drive: 0.6, hiss: 0.18, squelch: true, beep: true,
        gate: true,
    }),
    preset!("megaphone", "Megaphone", "Loud, honky and harsh", Radio, "\u{E324}", 82, {
        highpass: 550.0, lowpass: 4200.0, peak_hz: 2000.0, peak_db: 8.0, peak_q: 1.2, drive: 0.7, gate: true,
    }),
    preset!("radio-dj", "AM radio", "Late-night broadcast", Radio, "\u{E77E}", 83, {
        highpass: 200.0, lowpass: 5000.0, bass_db: 3.0, drive: 0.2, hiss: 0.03,
    }),
    preset!("cathedral", "Cathedral", "Huge stone hall", Radio, "\u{ECEA}", 84, {
        reverb: 0.55, reverb_size: 1.0, reverb_damp: 0.25, predelay_ms: 60.0,
    }),
    preset!("stadium", "Stadium PA", "Bouncing round the stands", Radio, "\u{E68E}", 85, {
        highpass: 200.0, peak_hz: 2500.0, peak_db: 4.0, drive: 0.15,
        echo: 0.3, echo_ms: 180.0, echo_feedback: 0.25, reverb: 0.4, reverb_size: 0.9, reverb_damp: 0.4,
    }),
    preset!("whisper", "Whisper", "Every word breathed", Radio, "\u{E70C}", 86, {
        whisper: 1.0, highpass: 150.0,
    }),
    preset!("cave", "Cave", "Hello… hello… hello…", Radio, "\u{E7AE}", 87, {
        lowpass: 6000.0, echo: 0.35, echo_ms: 240.0, echo_feedback: 0.45,
        reverb: 0.5, reverb_size: 0.95, reverb_damp: 0.5, predelay_ms: 35.0,
    }),
    preset!("tunnel", "Subway tunnel", "Mind the gap", Radio, "\u{E498}", 88, {
        chorus: 0.5, chorus_ms: 9.0, chorus_depth_ms: 0.5, chorus_hz: 0.15, chorus_feedback: 0.7,
        reverb: 0.35, reverb_size: 0.6, reverb_damp: 0.3,
    }),
    preset!("gramophone", "Gramophone", "A voice from 1925, crackles included", Radio, "\u{ECAC}", 89, {
        highpass: 300.0, lowpass: 3500.0, peak_hz: 1200.0, peak_db: 5.0, drive: 0.2, crackle: 0.8,
        vibrato: 0.25, vibrato_hz: 0.55,
    }),
    preset!("next-room", "Through the wall", "The neighbours, arguing again", Radio, "\u{E688}", 90, {
        lowpass: 450.0, steep: true, bass_db: 4.0, reverb: 0.2, reverb_size: 0.4, reverb_damp: 0.7,
    }),
    preset!("tin-can", "Tin-can phone", "Two cans and a piece of string", Radio, "\u{E7DE}", 91, {
        highpass: 700.0, lowpass: 2800.0, peak_hz: 1900.0, peak_db: 12.0, peak_q: 5.0,
        chorus: 0.4, chorus_ms: 1.5, chorus_depth_ms: 0.02, chorus_hz: 0.2, chorus_feedback: 0.6,
    }),
    preset!("airport", "Airport PA", "Final call for flight 404", Radio, "\u{E002}", 92, {
        highpass: 300.0, lowpass: 4000.0, peak_hz: 1800.0, peak_db: 5.0, drive: 0.3,
        echo: 0.3, echo_ms: 140.0, echo_feedback: 0.3, reverb: 0.5, reverb_size: 0.9, reverb_damp: 0.4,
    }),
    // ------------------------------------------------------------------ fun
    preset!("woozy", "Woozy", "The room is spinning", Fun, "\u{E9FA}", 100, {
        vibrato: 1.2, vibrato_hz: 2.2, tremolo: 0.15, tremolo_hz: 1.1, drift: 1.0,
    }),
    preset!("slow-mo", "Slow-mo", "Nooooooooo…", Fun, "\u{E2B2}", 101, {
        pitch: -12.0, formant: -12.0, reverb: 0.3, reverb_size: 0.7, bass_db: 2.0,
    }),
    preset!("choir", "Choir", "Three of you at once", Fun, "\u{E4D6}", 102, {
        harmony: [(4.0, 0.55), (-5.0, 0.55)],
        chorus: 0.3, chorus_ms: 15.0, chorus_depth_ms: 3.0, chorus_hz: 0.5, reverb: 0.35, reverb_size: 0.8,
    }),
    preset!("echo", "Echo echo", "Shouting across a canyon", Fun, "\u{E7AE}", 103, {
        echo: 0.5, echo_ms: 420.0, echo_feedback: 0.5, reverb: 0.15, reverb_size: 0.7,
    }),
    preset!("squeaky-toy", "Squeaky toy", "Highest it goes", Fun, "\u{E436}", 104, {
        pitch: 12.0, formant: 9.0, bass_db: -6.0, chorus: 0.2, chorus_ms: 6.0, chorus_depth_ms: 1.0,
    }),
    preset!("octaver", "Octaver", "You, plus a bass player's shadow", Fun, "\u{EA08}", 105, {
        harmony: [(-12.0, 0.8), (0.0, 0.0)], bass_db: 2.0,
    }),
    preset!("duet", "Duet", "Singing along an octave up", Fun, "\u{E33E}", 106, {
        harmony: [(12.0, 0.6), (0.0, 0.0)],
    }),
    preset!("small-crowd", "Small crowd", "Everyone talking at once is you", Fun, "\u{E68C}", 107, {
        harmony: [(-0.35, 0.7), (0.4, 0.7)],
        chorus: 0.4, chorus_ms: 22.0, chorus_depth_ms: 5.0, chorus_hz: 0.4,
        echo: 0.15, echo_ms: 90.0, echo_feedback: 0.2,
    }),
    preset!("yodel", "Yodeller", "Odl-ay-ee-oo, whether you like it or not", Fun, "\u{E6DC}", 108, {
        intonation: 2.6, crack: 0.5, reverb: 0.3, reverb_size: 0.9, echo: 0.2, echo_ms: 380.0,
    }),
    preset!("wobble-board", "Wobble board", "Speaking from a trampoline", Fun, "\u{EA9E}", 109, {
        vibrato: 2.0, vibrato_hz: 4.0, tremolo: 0.25, tremolo_hz: 4.0,
    }),
    preset!(CUSTOM, "Custom", "Build your own with the sliders", Fun, "\u{E434}", 200, {}),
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
    /// Semitones added to the voice's size (formants), -12..=12: up is smaller, down is bigger.
    pub size: i32,
}

impl Default for Tweak {
    fn default() -> Self {
        Self { pitch: 0, effects: 100, size: 0 }
    }
}

/// The Custom voice's sliders: pitch in semitones, everything else 0..=100.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomVoice {
    pub pitch: i32,
    /// Semitones: up is a smaller speaker, down a bigger one.
    pub size: i32,
    pub autotune: i32,
    pub lag: i32,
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
    pub fn sliders(&mut self) -> [(&'static str, &mut i32, i32, i32); 14] {
        [
            ("Pitch", &mut self.pitch, -12, 12),
            ("Size", &mut self.size, -12, 12),
            ("Auto-tune", &mut self.autotune, 0, 100),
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
            ("Lag", &mut self.lag, 0, 100),
        ]
    }

    pub fn params(&self, id: u16) -> VoiceParams {
        let f = |v: i32| v.clamp(0, 100) as f32 / 100.0;
        let (monster, alien, wobble, radio, retro) =
            (f(self.monster), f(self.alien), f(self.wobble), f(self.radio), f(self.retro));
        let mut p = VoiceParams { id, pitch: self.pitch.clamp(-12, 12) as f32, ..VoiceParams::CLEAN };
        p.formant = self.size.clamp(-12, 12) as f32;
        // a little snaps to every semitone; more leaves fewer notes to land on, so bigger jumps
        p.scale = match self.autotune {
            i32::MIN..=0 => scale::OFF,
            1..=40 => scale::CHROMATIC,
            41..=75 => scale::MAJOR,
            _ => scale::PENTATONIC,
        };
        p.glitch = f(self.lag);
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
        p.formant = (p.formant + t.size.clamp(-12, 12) as f32).clamp(-14.0, 14.0);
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
        assert!(PRESETS.len() >= 90);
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
        s.set_tweak("demon", Tweak { pitch: 3, effects: 50, size: -2 });
        let p = s.params();
        assert!((p.pitch - (base.pitch + 3.0)).abs() < 1e-6);
        assert!((p.formant - (base.formant - 2.0)).abs() < 1e-6);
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
        assert_eq!(c.sliders().len(), 14);
        c.autotune = 90;
        c.size = 4;
        c.lag = 50;
        let p = c.params(200);
        assert!(p.scale == scale::PENTATONIC && (p.formant - 4.0).abs() < 1e-6 && (p.glitch - 0.5).abs() < 1e-6);
    }
}
