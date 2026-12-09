//! Mixes playing sounds into one output stream.
//!
//! Each output stream (the virtual mic and the headphones) owns a `Mixer`. The UI and hotkey
//! threads talk to it through a lock-free command queue, so the audio callback never waits on a
//! lock and never frees a sound's memory itself: finished sounds go back through a second queue
//! and are dropped by whoever sends the next command.

use std::sync::{Arc, Mutex};

/// A decoded sound: interleaved stereo at 48 kHz.
pub type SoundData = Arc<[f32]>;

/// The editor's preview voice. It plays in the headphones only.
pub const PREVIEW_KEY: u64 = 0;

/// More voices than this at once and the oldest stops.
pub const MAX_VOICES: usize = 64;

pub enum Command {
    /// Starts a sound; a sound that is already playing under the same key restarts.
    Play {
        key: u64,
        data: SoundData,
        gain: f32,
    },
    Stop(u64),
    StopAll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceInfo {
    pub key: u64,
    /// Frames already played.
    pub pos: usize,
    /// Frames in the sound.
    pub len: usize,
}

/// What a mixer is playing, published after every callback for the UI to read.
#[derive(Default)]
pub struct Status {
    voices: Mutex<Vec<VoiceInfo>>,
}

impl Status {
    pub fn snapshot(&self) -> Vec<VoiceInfo> {
        self.voices.lock().map(|v| v.clone()).unwrap_or_default()
    }

    pub fn position(&self, key: u64) -> Option<usize> {
        let voices = self.voices.lock().ok()?;
        voices.iter().find(|v| v.key == key && v.pos < v.len).map(|v| v.pos)
    }

    pub fn clear(&self) {
        if let Ok(mut v) = self.voices.lock() {
            v.clear();
        }
    }
}

struct Voice {
    key: u64,
    data: SoundData,
    gain: f32,
    pos: usize,
}

pub struct Mixer {
    commands: rtrb::Consumer<Command>,
    trash: rtrb::Producer<SoundData>,
    voices: Vec<Voice>,
    status: Arc<Status>,
}

impl Mixer {
    pub fn new(commands: rtrb::Consumer<Command>, trash: rtrb::Producer<SoundData>, status: Arc<Status>) -> Self {
        if let Ok(mut v) = status.voices.lock() {
            v.clear();
            v.reserve(MAX_VOICES);
        }
        Self { commands, trash, voices: Vec::with_capacity(MAX_VOICES), status }
    }

    fn discard(&mut self, voice: Voice) {
        // If the queue is somehow full, the sound is freed here instead; still correct, just slower.
        let _ = self.trash.push(voice.data);
    }

    fn apply_commands(&mut self) {
        while let Ok(cmd) = self.commands.pop() {
            match cmd {
                Command::Play { key, data, gain } => {
                    if let Some(i) = self.voices.iter().position(|v| v.key == key) {
                        let old = self.voices.remove(i);
                        self.discard(old);
                    }
                    if self.voices.len() >= MAX_VOICES {
                        let oldest = self.voices.remove(0);
                        self.discard(oldest);
                    }
                    self.voices.push(Voice { key, data, gain, pos: 0 });
                }
                Command::Stop(key) => {
                    while let Some(i) = self.voices.iter().position(|v| v.key == key) {
                        let v = self.voices.remove(i);
                        self.discard(v);
                    }
                }
                Command::StopAll => {
                    while let Some(v) = self.voices.pop() {
                        self.discard(v);
                    }
                }
            }
        }
    }

    /// Adds every playing sound into `out` (interleaved stereo) and moves them forward.
    /// Sounds are scaled by their own gain times `scale`, or `preview_scale` for the preview voice.
    pub fn mix(&mut self, out: &mut [f32], scale: f32, preview_scale: f32) {
        self.apply_commands();
        let frames = out.len() / 2;
        let mut i = 0;
        while i < self.voices.len() {
            let v = &mut self.voices[i];
            let len = v.data.len() / 2;
            let end = (v.pos + frames).min(len);
            let g = v.gain * if v.key == PREVIEW_KEY { preview_scale } else { scale };
            if g != 0.0 {
                for (o, s) in out.iter_mut().zip(&v.data[v.pos * 2..end * 2]) {
                    *o += s * g;
                }
            }
            v.pos = end;
            if end >= len {
                let done = self.voices.remove(i);
                self.discard(done);
            } else {
                i += 1;
            }
        }
        if let Ok(mut s) = self.status.voices.try_lock() {
            s.clear();
            s.extend(self.voices.iter().map(|v| VoiceInfo { key: v.key, pos: v.pos, len: v.data.len() / 2 }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixer() -> (Mixer, rtrb::Producer<Command>, rtrb::Consumer<SoundData>, Arc<Status>) {
        let (ctx, crx) = rtrb::RingBuffer::new(64);
        let (ttx, trx) = rtrb::RingBuffer::new(256);
        let status = Arc::new(Status::default());
        (Mixer::new(crx, ttx, status.clone()), ctx, trx, status)
    }

    fn ones(frames: usize) -> SoundData {
        vec![1.0f32; frames * 2].into()
    }

    #[test]
    fn a_sound_plays_to_the_end_and_is_handed_back() {
        let (mut m, mut tx, mut trash, status) = mixer();
        tx.push(Command::Play { key: 7, data: ones(100), gain: 0.5 }).unwrap();
        let mut out = vec![0.0; 2 * 64];
        m.mix(&mut out, 2.0, 1.0);
        assert!(out.iter().all(|&s| (s - 1.0).abs() < 1e-6));
        assert_eq!(status.position(7), Some(64));
        let mut out = vec![0.0; 2 * 64];
        m.mix(&mut out, 2.0, 1.0);
        assert!(out[..72].iter().all(|&s| (s - 1.0).abs() < 1e-6));
        assert!(out[72..].iter().all(|&s| s == 0.0));
        assert_eq!(status.position(7), None);
        assert!(trash.pop().is_ok(), "the finished sound comes back to be freed outside the callback");
    }

    #[test]
    fn pressing_the_same_sound_again_restarts_it() {
        let (mut m, mut tx, _trash, status) = mixer();
        tx.push(Command::Play { key: 1, data: ones(1000), gain: 1.0 }).unwrap();
        m.mix(&mut [0.0; 2 * 300], 1.0, 1.0);
        tx.push(Command::Play { key: 1, data: ones(1000), gain: 1.0 }).unwrap();
        m.mix(&mut [0.0; 2 * 10], 1.0, 1.0);
        assert_eq!(status.snapshot(), vec![VoiceInfo { key: 1, pos: 10, len: 1000 }]);
    }

    #[test]
    fn muted_sounds_still_move_forward_and_preview_has_its_own_gain() {
        let (mut m, mut tx, _trash, status) = mixer();
        tx.push(Command::Play { key: 3, data: ones(500), gain: 1.0 }).unwrap();
        tx.push(Command::Play { key: PREVIEW_KEY, data: ones(500), gain: 0.25 }).unwrap();
        let mut out = vec![0.0; 2 * 100];
        m.mix(&mut out, 0.0, 1.0);
        assert!(out.iter().all(|&s| (s - 0.25).abs() < 1e-6));
        assert_eq!(status.position(3), Some(100));
    }

    #[test]
    fn stop_all_silences_everything() {
        let (mut m, mut tx, _trash, status) = mixer();
        for k in 1..=3 {
            tx.push(Command::Play { key: k, data: ones(1000), gain: 1.0 }).unwrap();
        }
        tx.push(Command::StopAll).unwrap();
        let mut out = vec![0.0; 2 * 32];
        m.mix(&mut out, 1.0, 1.0);
        assert!(out.iter().all(|&s| s == 0.0));
        assert!(status.snapshot().is_empty());
    }
}
