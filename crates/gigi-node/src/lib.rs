//! napi-rs binding for gigi.
//!
//! Exposes a single native `Gigi` class. Every [`gigi_core::GameEvent`] is
//! serialized to JSON once and pushed to one registered JS dispatcher via a
//! `ThreadsafeFunction` (NonBlocking + bounded queue, so a slow consumer can
//! never stall the Rust tailer thread — Performance Principle 5). The richer
//! JS-idiomatic surface (`on()` EventEmitter + `events()` async iterator) is
//! built on top of this dispatcher in `index.js`.

use std::sync::{Arc, Mutex};

use napi::bindgen_prelude::*;
use napi::threadsafe_function::{
    ErrorStrategy, ThreadSafeCallContext, ThreadsafeFunction, ThreadsafeFunctionCallMode,
};
use napi_derive::napi;
use tokio::sync::broadcast::error::RecvError;

use gigi_core::{Engine, EngineConfig};

/// Options accepted by the `Gigi` constructor.
#[napi(object)]
#[derive(Default)]
pub struct GigiOptions {
    /// Enable the OCR vision layer (Phase 3) for precise live score + health.
    /// Only takes effect when the native addon was built with the `ocr` Cargo
    /// feature; otherwise it's accepted and ignored. Captures the screen at ~2 fps.
    pub ocr: Option<bool>,
    /// Override the log path. Defaults to `%LocalAppData%\VALORANT\…\ShooterGame.log`.
    pub log_path: Option<String>,
    /// Replay existing log history before following live (default false).
    pub from_start: Option<bool>,
    /// Enable the local client API roster poller (default true).
    pub local_api: Option<bool>,
}

type Tsfn = ThreadsafeFunction<String, ErrorStrategy::Fatal>;

#[napi]
pub struct Gigi {
    engine: Arc<Engine>,
    dispatcher: Arc<Mutex<Option<Tsfn>>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

#[napi]
impl Gigi {
    #[napi(constructor)]
    pub fn new(options: Option<GigiOptions>) -> Self {
        let opts = options.unwrap_or_default();
        let mut config = EngineConfig::default();
        if let Some(p) = opts.log_path {
            config.log_path = p.into();
        }
        if let Some(fs) = opts.from_start {
            config.from_start = fs;
        }
        if let Some(la) = opts.local_api {
            config.local_api = la;
        }
        if let Some(ocr) = opts.ocr {
            config.ocr = ocr;
        }
        Gigi {
            engine: Arc::new(Engine::new(config)),
            dispatcher: Arc::new(Mutex::new(None)),
            task: Mutex::new(None),
        }
    }

    /// Register the single internal dispatcher. `index.js` calls this once and
    /// fans out to `on()` listeners / `events()` iterators in JS. The callback
    /// receives one JSON string per event.
    #[napi(ts_args_type = "callback: (eventJson: string) => void")]
    pub fn register_dispatcher(&self, callback: JsFunction) -> Result<()> {
        let tsfn: Tsfn =
            callback.create_threadsafe_function(1024, |ctx: ThreadSafeCallContext<String>| {
                ctx.env.create_string(ctx.value.as_str()).map(|v| vec![v])
            })?;
        *self.dispatcher.lock().unwrap() = Some(tsfn);
        Ok(())
    }

    /// Begin tailing the log and forwarding events. Idempotent.
    #[napi]
    pub fn start(&self) -> Result<()> {
        self.engine
            .start()
            .map_err(|e| Error::from_reason(format!("failed to start engine: {e}")))?;

        let mut rx = self.engine.subscribe();
        let dispatcher = self.dispatcher.clone();
        let handle = napi::tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        if let Ok(json) = serde_json::to_string(&ev) {
                            if let Some(tsfn) = dispatcher.lock().unwrap().as_ref() {
                                tsfn.call(json, ThreadsafeFunctionCallMode::NonBlocking);
                            }
                        }
                    }
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => break,
                }
            }
        });
        *self.task.lock().unwrap() = Some(handle);
        Ok(())
    }

    /// Stop tailing and tear down the forwarding task.
    #[napi]
    pub fn stop(&self) {
        self.engine.stop();
        if let Some(h) = self.task.lock().unwrap().take() {
            h.abort();
        }
    }

    /// Current state as a JSON string (parsed into an object in `index.js`).
    #[napi]
    pub fn snapshot_json(&self) -> Result<String> {
        serde_json::to_string(&self.engine.snapshot())
            .map_err(|e| Error::from_reason(format!("snapshot serialize: {e}")))
    }
}
