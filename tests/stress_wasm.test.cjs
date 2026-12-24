'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const {brawlInput, COLUMNS} = require('../tools/stress_wasm.cjs');

test('both runners write the same columns', () => {
  const source = fs.readFileSync(path.join(__dirname, '../crates/lf2-stress/src/frames.rs'), 'utf8');
  const list = source.match(/pub const COLUMNS: \[&str; \d+\] = \[([^\]]*)\]/)[1];
  assert.deepEqual(COLUMNS, [...list.matchAll(/"(\w+)"/g)].map(match => match[1]));
});

test('both runners press the same buttons', () => {
  // The unit test in crates/lf2-stress/src/drive.rs expects the same values.
  const ticks = [0, 7, 8, 16, 599];
  assert.deepEqual(ticks.map(tick => brawlInput(1, tick)), [56, 56, 18, 202, 160]);
  assert.deepEqual(ticks.map(tick => brawlInput(0xFFFFFFFF, tick)), [6, 6, 44, 244, 158]);
});
