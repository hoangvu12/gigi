'use strict';

// Basic gigi consumer. Build the binding first:
//   cd ../../crates/gigi-node && npm install && npm run build
// then run:  node index.js   (optionally: node index.js --from-start)

const { Gigi } = require('../../crates/gigi-node');

const fromStart = process.argv.includes('--from-start');
const gigi = new Gigi({ ocr: false, fromStart });

// (a) EventEmitter-style
gigi.on('match_start', (e) => console.log('▶ match start', e.pseudo_match_id));
gigi.on('round_phase', (e) => console.log(`  round ${e.round}: ${e.phase}`));
gigi.on('agent', (e) => console.log('  agent:', e.agent));
gigi.on('map', (e) => console.log('  map:', e.map));
gigi.on('kill', (e) => console.log('  kill', e.headshot ? '(headshot)' : ''));
gigi.on('death', () => console.log('  death'));
gigi.on('match_end', (e) => console.log('■ match end', e.outcome ?? ''));

// (b) or async iterator — log everything as JSON
(async () => {
  for await (const ev of gigi.events()) {
    console.log('event:', JSON.stringify(ev));
  }
})();

gigi.start();
console.log('gigi started. snapshot:', gigi.snapshot());

process.on('SIGINT', () => {
  gigi.stop();
  console.log('\ngigi stopped.');
  process.exit(0);
});
