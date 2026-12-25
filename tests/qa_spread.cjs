// Usage: node tests/qa_spread.cjs matrix.json
'use strict';
const fs = require('node:fs');
const assert = require('node:assert/strict');
const {open} = require('../tools/qa_runtime.cjs');
const {simulate} = require('../tools/qa_skills.cjs');

async function check(edition, plan) {
  const {Module} = await open(edition, true);
  if (edition === 'vanilla') {
    // The sandbox steps the random stream by (23 * seed) % 127.
    // Exercise all its offsets for each original summon and copy route.
    for (const route of ['direct','copy','recopy']) {
      for (const source of [0, 5, 9, 110]) {
        const bats = plan.cases.filter(c => (c.route.mechanism || c.route.kind) === route &&
          c.character_id === 38 && c.source_frame === source && c.command === 'Uj');
        assert.deepEqual(bats.map(c => c.facing).sort(), ['left','right']);
        compare(Module, 'vanilla bats ' + route + ' F' + source, bats, 225, {seeds: 127});
      }
    }
    return;
  }
  const ninja = edition === 'ntsd';
  const cases = plan.cases.filter(c => c.route.kind === 'direct' &&
    (ninja ? c.character_id === 23 && c.source_frame === 0 && c.command === 'Da'
      : c.character_id === 5 && c.source_frame === 363 && c.command === 'a'));
  assert.deepEqual(cases.map(c => c.facing).sort(), ['left','right']);
  for (const c of cases) assert.ok(c.expected.spawns.some(s => s.dvx === 0 && s.count > 1));
  // Without a speed of its own a fan opens the same way on both sides, as in the original, so the two
  // directions may do different damage.
  compare(Module, edition, cases, ninja ? 462 : 150, {mirrored: false});
  if (ninja) return;
  for (const route of ['direct','copy','recopy']) {
    const bats = plan.cases.filter(c => (c.route.mechanism || c.route.kind) === route &&
      c.character_id === 56 && c.source_frame === 280 && c.command === 'j');
    assert.deepEqual(bats.map(c => c.facing).sort(), ['left','right']);
    compare(Module, edition + ' bats ' + route, bats, 225);
  }
}

function compare(Module, edition, cases, spawned, {seeds = 5, mirrored = true} = {}) {
  const hits = cases.map(() => 0);
  const distances = [25, 33, 62, 90, 115, 175, 210];
  for (const distance of distances) {
    for (let seed = 0; seed < seeds; ++seed) {
      const damage = cases.map(c => {
        const result = simulate(Module, c, seed, 1, distance);
        assert.equal(result.error, undefined);
        assert.ok(result.entries.includes(c.target_frame));
        assert.ok(result.spawned.includes(spawned));
        return result.damage;
      });
      if (mirrored) assert.equal(damage[0], damage[1], JSON.stringify({edition, seed, distance, damage}));
      damage.forEach((amount, side) => { if (amount) ++hits[side]; });
    }
  }
  assert.ok(hits.every(Boolean), 'Neither direction may miss every trial: ' + hits);
  console.log(edition, distances.length * seeds, (mirrored ? 'mirrored ' : '') + 'spawn pairs checked, hits:', hits.join(' and '));
}

async function main() {
  const matrix = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
  for (const ed of ['vanilla','ver1','ver2','ver3','ntsd']) await check(ed, matrix[ed]);
}
main().catch(error => { console.error(error); process.exitCode = 1; });
