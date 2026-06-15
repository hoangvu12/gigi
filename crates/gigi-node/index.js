'use strict';

// JS-idiomatic surface over the native `Gigi` class.
//
// The native side pushes every event to one registered dispatcher (a JSON
// string). Here we parse it once and fan out to:
//   (a) EventEmitter-style `.on(type, cb)` / `.on('event', cb)` listeners, and
//   (b) any active `for await (… of gigi.events())` async iterators.
//
// `binding.js` + `binding.<triple>.node` are produced by `npm run build`
// (@napi-rs/cli). See README for the build step.

const { EventEmitter } = require('events');

// eslint-disable-next-line import/no-unresolved
const { Gigi: GigiNative } = require('./binding.js');

const ALL = Symbol('all');

class Gigi {
  constructor(options = {}) {
    this._native = new GigiNative(options);
    this._emitter = new EventEmitter();
    this._emitter.setMaxListeners(0);
    this._started = false;

    // Single dispatcher: native -> here. Parse once, fan out.
    this._native.registerDispatcher((json) => {
      let ev;
      try {
        ev = JSON.parse(json);
      } catch {
        return;
      }
      // `.on('<type>', cb)` receives the event's `data` payload.
      this._emitter.emit(ev.type, ev.data ?? {});
      // `.on('event', cb)` and async iterators receive the whole `{type, data}`.
      this._emitter.emit(ALL, ev);
    });
  }

  /** Begin tailing the log. Idempotent. */
  start() {
    if (this._started) return;
    this._native.start();
    this._started = true;
  }

  /** Stop tailing. */
  stop() {
    if (!this._started) return;
    this._native.stop();
    this._started = false;
  }

  /**
   * Subscribe to an event type (e.g. 'match_start', 'round_phase', 'kill'),
   * or 'event' for every event as `{ type, data }`.
   */
  on(type, listener) {
    if (type === 'event') this._emitter.on(ALL, listener);
    else this._emitter.on(type, listener);
    return this;
  }

  /** Remove a listener registered with `on`. */
  off(type, listener) {
    if (type === 'event') this._emitter.off(ALL, listener);
    else this._emitter.off(type, listener);
    return this;
  }

  /** Current state snapshot as a plain object. */
  snapshot() {
    return JSON.parse(this._native.snapshotJson());
  }

  /**
   * Async iterator over every event: `for await (const ev of gigi.events())`.
   * Each `ev` is `{ type, data }`. Buffers events that arrive between awaits.
   */
  events() {
    const queue = [];
    let resolveNext = null;

    const onEvent = (ev) => {
      if (resolveNext) {
        const r = resolveNext;
        resolveNext = null;
        r({ value: ev, done: false });
      } else {
        queue.push(ev);
      }
    };
    this._emitter.on(ALL, onEvent);

    const cleanup = () => this._emitter.off(ALL, onEvent);

    return {
      [Symbol.asyncIterator]() {
        return this;
      },
      next() {
        if (queue.length) {
          return Promise.resolve({ value: queue.shift(), done: false });
        }
        return new Promise((resolve) => {
          resolveNext = resolve;
        });
      },
      return() {
        cleanup();
        return Promise.resolve({ value: undefined, done: true });
      },
    };
  }
}

module.exports = { Gigi };
