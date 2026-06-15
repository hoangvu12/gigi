//! Event-driven log follower (Performance Principle 1).
//!
//! Watches the log directory with `notify` (ReadDirectoryChangesW on Windows),
//! tracks a byte offset, and reads **only appended bytes** on each change — it
//! never re-scans the file. Rotation is handled: if the file shrinks (truncated
//! or replaced by a fresh `ShooterGame.log`), the offset resets to 0.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;

use notify::{RecursiveMode, Watcher};

use super::parser::Raw;
use crate::engine::{EngineConfig, Processor};

/// Run the tailer until `stop` is set. Blocks the calling thread.
pub fn run(config: EngineConfig, mut processor: Processor, stop: Arc<AtomicBool>) {
    let path = config.log_path.clone();

    // Per-run state.
    let mut offset: u64 = 0;
    let mut pending = String::new();
    let mut raw_buf: Vec<Raw> = Vec::new();

    // Initial offset: from 0 to replay, else from current end (appended-only).
    if let Ok(meta) = std::fs::metadata(&path) {
        offset = if config.from_start { 0 } else { meta.len() };
    }

    // Catch up immediately (emits history when from_start, else a no-op).
    read_appended(&path, &mut offset, &mut pending, &mut processor, &mut raw_buf);

    if !config.watch {
        // Replay mode: flush any trailing unterminated line and return.
        if !pending.is_empty() {
            let line = std::mem::take(&mut pending);
            processor.process_line(line.trim_end_matches('\r'), &mut raw_buf);
        }
        return;
    }

    // Watch the directory (not the file) so rotation/recreate is observed.
    let (fs_tx, fs_rx) = channel();
    let mut watcher = match notify::recommended_watcher(move |res| {
        let _ = fs_tx.send(res);
    }) {
        Ok(w) => w,
        Err(_) => return,
    };
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    if watcher.watch(dir, RecursiveMode::NonRecursive).is_err() {
        return;
    }

    while !stop.load(Ordering::Relaxed) {
        match fs_rx.recv_timeout(Duration::from_millis(300)) {
            Ok(Ok(event)) => {
                // Only react to events touching our file (or unscoped events).
                let relevant = event.paths.is_empty()
                    || event.paths.iter().any(|p| p == &path);
                if relevant {
                    read_appended(&path, &mut offset, &mut pending, &mut processor, &mut raw_buf);
                }
            }
            Ok(Err(_)) => {} // watcher error event; ignore and keep going
            Err(RecvTimeoutError::Timeout) => {} // wake to re-check `stop`
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

/// Read newly-appended bytes and feed complete lines to the processor.
///
/// Splits on `\n` into `&str` slices of one freshly-read chunk (no per-line
/// `String` alloc); the trailing partial line is carried in `pending`.
fn read_appended(
    path: &Path,
    offset: &mut u64,
    pending: &mut String,
    processor: &mut Processor,
    raw_buf: &mut Vec<Raw>,
) {
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(_) => return,
    };
    let len = match file.metadata() {
        Ok(m) => m.len(),
        Err(_) => return,
    };

    // Rotation / truncation: the file got smaller than where we were reading.
    if len < *offset {
        *offset = 0;
        pending.clear();
    }
    if len == *offset {
        return; // nothing new
    }

    if file.seek(SeekFrom::Start(*offset)).is_err() {
        return;
    }
    let mut buf = Vec::with_capacity((len - *offset) as usize);
    let n = match file.read_to_end(&mut buf) {
        Ok(n) => n,
        Err(_) => return,
    };
    *offset += n as u64;

    let text = String::from_utf8_lossy(&buf);

    // chunk = leftover partial line + freshly read text.
    let mut chunk = std::mem::take(pending);
    chunk.push_str(&text);

    let bytes = chunk.as_bytes();
    let mut line_start = 0usize;
    for i in 0..bytes.len() {
        if bytes[i] == b'\n' {
            let mut end = i;
            if end > line_start && bytes[end - 1] == b'\r' {
                end -= 1;
            }
            processor.process_line(&chunk[line_start..end], raw_buf);
            line_start = i + 1;
        }
    }
    // Carry the trailing partial line (if any) for next time.
    *pending = chunk[line_start..].to_string();
}
