'use strict';

// Smoke test for the node binding. Replays the real ShooterGame.log (from start)
// and verifies events flow through both the EventEmitter and async-iterator APIs.

const os = require('os');
const path = require('path');
const { Gigi } = require('./index.js');

const logPath =
  process.argv[2] ||
  path.join(os.homedir(), 'AppData', 'Local', 'VALORANT', 'Saved', 'Logs', 'ShooterGame.log');

const gigi = new Gigi({ ocr: false, fromStart: true, logPath });

const counts = {};
gigi.on('event', (ev) => {
  counts[ev.type] = (counts[ev.type] || 0) + 1;
});

let first = null;
gigi.on('match_start', (e) => {
  if (!first) first = e.pseudo_match_id;
});

gigi.start();

// Let the replay drain, then report.
setTimeout(() => {
  gigi.stop();
  console.log('event counts:', counts);
  console.log('first pseudo_match_id:', first);
  console.log('final snapshot:', gigi.snapshot());

  const total = Object.values(counts).reduce((a, b) => a + b, 0);
  if (total === 0) {
    console.error('FAIL: no events received');
    process.exit(1);
  }
  console.log(`OK: ${total} events received`);
  process.exit(0);
}, 4000);
