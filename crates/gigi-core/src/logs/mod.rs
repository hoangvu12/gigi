//! Log following + parsing.
//!
//! [`tailer`] follows `ShooterGame.log` event-driven (notify / ReadDirectoryChangesW),
//! tracking a byte offset and handling rotation. [`parser`] ports every regex
//! Overwolf runs on each appended line into [`parser::Raw`] items.

pub mod parser;
pub mod tailer;
