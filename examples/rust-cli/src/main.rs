//! gigi CLI example — print the live event stream as one JSON object per line.
//!
//! Usage:
//!   gigi-cli                          # live-tail the default ShooterGame.log
//!   gigi-cli --from-start             # also replay existing history, then follow
//!   gigi-cli --file <path>            # use a specific log file
//!   gigi-cli --replay --file <path>   # read a file start→end once and exit
//!   gigi-cli --roster-probe           # one-shot local-API roster probe (Phase 2)
//!   gigi-cli --ocr                    # enable the OCR vision layer (Phase 3)*
//!   gigi-cli --ocr-bench              # benchmark Windows.Media.Ocr ms/ROI*
//!     * requires building with `--features ocr`
//!
//! Stop a live session with Ctrl-C.

#[cfg(feature = "ocr")]
mod bench;

use std::time::Duration;

use gigi_core::logs::parser::{self, Raw};
use gigi_core::{Engine, EngineConfig};

#[tokio::main]
async fn main() {
    let mut config = EngineConfig::default();
    let mut replay = false;
    let mut roster_probe = false;
    let mut ocr_bench = false;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--from-start" => config.from_start = true,
            "--replay" => {
                replay = true;
                config.from_start = true;
                config.watch = false;
            }
            "--roster-probe" => roster_probe = true,
            "--ocr" => {
                config.ocr = true;
                if cfg!(not(feature = "ocr")) {
                    eprintln!(
                        "gigi: --ocr given but this binary was built without the `ocr` feature; \
                         rebuild with `cargo run -p rust-cli --features ocr -- --ocr`. Continuing without OCR."
                    );
                }
            }
            "--ocr-bench" => ocr_bench = true,
            "--ocr-score" => {
                // Debug: run the full score compose+OCR on two raw ROI dumps.
                #[cfg(feature = "ocr")]
                {
                    let a = args.next();
                    let e = args.next();
                    if let (Some(a), Some(e)) = (a, e) {
                        ocr_score_test(&a, &e);
                    } else {
                        eprintln!("gigi: --ocr-score needs <allies.bin> <enemies.bin>");
                    }
                }
                #[cfg(not(feature = "ocr"))]
                {
                    let _ = (args.next(), args.next());
                    eprintln!("gigi: --ocr-score requires the `ocr` feature");
                }
                return;
            }
            "--ocr-dir" => {
                // Debug: OCR every *_health.bin in a dir (3x-upscale like the
                // worker) and print "name<TAB>text" so a teacher can auto-label.
                #[cfg(feature = "ocr")]
                {
                    if let Some(dir) = args.next() {
                        ocr_dir(&dir);
                    } else {
                        eprintln!("gigi: --ocr-dir needs a directory path");
                    }
                }
                #[cfg(not(feature = "ocr"))]
                {
                    let _ = args.next();
                    eprintln!("gigi: --ocr-dir requires the `ocr` feature");
                }
                return;
            }
            "--ocr-img" => {
                // Debug: OCR a raw dump file (u32 LE width, u32 LE height, BGRA bytes).
                #[cfg(feature = "ocr")]
                {
                    if let Some(path) = args.next() {
                        ocr_img(&path);
                    } else {
                        eprintln!("gigi: --ocr-img needs a file path");
                    }
                }
                #[cfg(not(feature = "ocr"))]
                {
                    let _ = args.next();
                    eprintln!("gigi: --ocr-img requires the `ocr` feature");
                }
                return;
            }
            "--file" => {
                if let Some(p) = args.next() {
                    config.log_path = p.into();
                }
            }
            "-h" | "--help" => {
                eprintln!(
                    "gigi-cli [--from-start] [--replay] [--roster-probe] [--ocr] [--ocr-bench] [--file <path>]\n\
                     Prints each GameEvent as JSON. Ctrl-C to stop."
                );
                return;
            }
            other => eprintln!("ignoring unknown arg: {other}"),
        }
    }

    if ocr_bench {
        #[cfg(feature = "ocr")]
        {
            bench::run();
        }
        #[cfg(not(feature = "ocr"))]
        {
            eprintln!("gigi: --ocr-bench requires building with the `ocr` feature: \
                       `cargo run -p rust-cli --features ocr -- --ocr-bench`");
        }
        return;
    }

    if roster_probe {
        run_roster_probe(&config.log_path).await;
        return;
    }

    eprintln!("gigi: tailing {}", config.log_path.display());
    eprintln!(
        "gigi: replay={replay} from_start={} watch={} ocr={}",
        config.from_start, config.watch, config.ocr
    );

    let engine = Engine::new(config);
    let mut rx = engine.subscribe();
    if let Err(e) = engine.start() {
        eprintln!("gigi: failed to start: {e}");
        std::process::exit(1);
    }

    let mut count: u64 = 0;
    if replay {
        // Drain until the stream goes quiet (no event for a short window).
        loop {
            match tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
                Ok(Ok(ev)) => {
                    print_event(&ev);
                    count += 1;
                }
                Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(n))) => {
                    eprintln!("gigi: lagged, dropped {n} events");
                }
                Ok(Err(_)) => break, // channel closed
                Err(_) => break,     // idle timeout -> replay done
            }
        }
        eprintln!("gigi: replay complete, {count} events");
    } else {
        loop {
            tokio::select! {
                r = rx.recv() => match r {
                    Ok(ev) => { print_event(&ev); count += 1; }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        eprintln!("gigi: lagged, dropped {n} events");
                    }
                    Err(_) => break,
                },
                _ = tokio::signal::ctrl_c() => {
                    eprintln!("\ngigi: stopping ({count} events)");
                    break;
                }
            }
        }
    }

    engine.stop();
}

/// Debug helper: load a raw dump (`u32 w, u32 h, BGRA…`).
#[cfg(feature = "ocr")]
fn load_dump(path: &str) -> Option<(u32, u32, Vec<u8>)> {
    let bytes = std::fs::read(path).ok()?;
    let w = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    let h = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    Some((w, h, bytes[8..].to_vec()))
}

/// Debug helper: run the full score compose + upscale + OCR + parse pipeline on
/// two raw ROI dumps, mirroring the vision worker's `ocr_score`.
#[cfg(feature = "ocr")]
fn ocr_score_test(allies: &str, enemies: &str) {
    use gigi_core::vision::roi::compose_score;
    use gigi_core::vision::score_from_composite;
    let (aw, ah, ab) = match load_dump(allies) {
        Some(x) => x,
        None => {
            eprintln!("gigi: read {allies} failed");
            return;
        }
    };
    let (ew, eh, eb) = match load_dump(enemies) {
        Some(x) => x,
        None => {
            eprintln!("gigi: read {enemies} failed");
            return;
        }
    };
    let (comp, cw, ch) = compose_score(&ab, aw, ah, &eb, ew, eh, 230);
    let ocr = match gigi_core::vision::ocr::Ocr::new() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("gigi: OCR engine unavailable: {e:?}");
            return;
        }
    };
    println!("parsed = {:?}", score_from_composite(&ocr, &comp, cw, ch));
}

/// Debug helper: OCR every `*_health.bin` in a directory using the worker's
/// health path (3× nearest upscale → recognize) and print `name<TAB>text`.
#[cfg(feature = "ocr")]
fn ocr_dir(dir: &str) {
    use gigi_core::vision::roi::upscale_bgra;
    let ocr = match gigi_core::vision::ocr::Ocr::new() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("gigi: OCR engine unavailable: {e:?}");
            return;
        }
    };
    let mut paths: Vec<_> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.ends_with("_health.bin"))
                    .unwrap_or(false)
            })
            .collect(),
        Err(e) => {
            eprintln!("gigi: read_dir {dir} failed: {e}");
            return;
        }
    };
    paths.sort();
    for p in paths {
        let Some((w, h, bytes)) = load_dump(p.to_str().unwrap()) else {
            continue;
        };
        let up = upscale_bgra(&bytes, w, h, 3);
        let text = ocr.recognize_bgra(&up, w * 3, h * 3).unwrap_or_default();
        let name = p.file_name().unwrap().to_str().unwrap();
        println!("{name}\t{text}");
    }
}

/// Debug helper: load a raw `(u32 w, u32 h, BGRA…)` dump and OCR it as-is.
#[cfg(feature = "ocr")]
fn ocr_img(path: &str) {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("gigi: read {path} failed: {e}");
            return;
        }
    };
    let w = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    let h = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    let pixels = &bytes[8..];
    eprintln!("gigi: ocr-img {w}x{h} ({} bytes)", pixels.len());
    let ocr = match gigi_core::vision::ocr::Ocr::new() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("gigi: OCR engine unavailable: {e:?}");
            return;
        }
    };
    match ocr.recognize_bgra(pixels, w, h) {
        Ok(t) => println!("OCR text = {t:?}"),
        Err(e) => eprintln!("gigi: recognize failed: {e:?}"),
    }
}

fn print_event(ev: &gigi_core::GameEvent) {
    match serde_json::to_string(ev) {
        Ok(json) => println!("{json}"),
        Err(e) => eprintln!("gigi: serialize error: {e}"),
    }
}

/// One-shot local-API roster probe: discover region/shard from the log, then hit
/// the live client API and print diagnostics + roster (if currently in a match).
async fn run_roster_probe(log_path: &std::path::Path) {
    let (region, shard) = match scan_region_shard(log_path) {
        Some(rs) => rs,
        None => {
            eprintln!(
                "gigi: couldn't find glz/pd region+shard in {} — launch Valorant once so it logs them.",
                log_path.display()
            );
            return;
        }
    };
    eprintln!("gigi: region={region} shard={shard} (from log)");

    match gigi_core::localapi::poller::probe(region, shard).await {
        Ok(p) => {
            eprintln!("gigi: puuid={}", p.puuid);
            eprintln!("gigi: client_version={}", p.client_version);
            eprintln!("gigi: agents_loaded={}", p.agents_loaded);
            eprintln!(
                "gigi: episode={} act={}",
                p.episode.as_deref().unwrap_or("?"),
                p.act.as_deref().unwrap_or("?")
            );
            match p.score {
                Some((a, e)) => eprintln!("gigi: score (presence) allies={a} enemies={e}"),
                None => eprintln!("gigi: score (presence) — n/a (not in-game)"),
            }
            match p.roster {
                Some(roster) => {
                    eprintln!(
                        "gigi: in {} — {} players:",
                        if p.in_coregame { "core-game" } else { "pregame" },
                        roster.len()
                    );
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&gigi_core::GameEvent::Roster {
                            players: roster
                        })
                        .unwrap()
                    );
                }
                None => eprintln!("gigi: not currently in a match (pipeline OK — auth + region/shard verified)"),
            }
        }
        Err(e) => eprintln!("gigi: probe failed at stage: {e}"),
    }
}

/// Scan a log file for the most recent glz/pd endpoint and return (region, shard).
fn scan_region_shard(log_path: &std::path::Path) -> Option<(String, String)> {
    // Logs aren't guaranteed valid UTF-8 — read bytes and lossy-decode.
    let bytes = std::fs::read(log_path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut region: Option<String> = None;
    let mut shard: Option<String> = None;
    let mut buf: Vec<Raw> = Vec::new();
    for line in text.lines() {
        buf.clear();
        parser::parse(line, &mut buf);
        for raw in &buf {
            match raw {
                Raw::GlzInfo { region: r, shard: s } => {
                    region = Some(r.clone());
                    shard = Some(s.clone());
                }
                Raw::PdShard(s) => shard = Some(s.clone()),
                _ => {}
            }
        }
    }
    Some((region?, shard?))
}
