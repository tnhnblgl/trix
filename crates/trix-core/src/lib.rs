//! Trix capture engine.
//!
//! Hardware-accelerated screen capture, H.264/AAC encode, an in-RAM replay
//! ring, and MP4 muxing — with no opinion about what drives it.

pub mod beside;
pub mod blocked;
pub mod capture;
pub mod clipboard;
pub mod config;
pub mod control;
pub mod encode;
pub mod engine;
pub mod export;
pub mod games;
pub mod library;
pub mod probe;
pub mod replay;
pub mod share;
pub mod shot;
pub mod shrink;
pub mod sound;
pub mod stats;
pub mod steam;
pub mod thumb;
