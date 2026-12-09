//! Everything that touches sound: decoding files, levelling them, mixing and the device streams.

pub mod decode;
pub mod encode;
pub mod engine;
pub mod limiter;
pub mod loudness;
pub mod mic;
pub mod mixer;
pub mod voice;

/// Everything is mixed at 48 kHz stereo.
pub const SR: u32 = 48_000;
