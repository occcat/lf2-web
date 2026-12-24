'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');
const {PagePlayer, summarize} = require('../tools/stress_page.cjs');

const LOADING = 3, BATTLE = 4;

// An engine that shows the Loading screen for two frames and redraws every other one.
function fakePage() {
  const keys = [];
  const page = {pictures: 0, drawn: 0, times: []};
  let scene = LOADING;
  page.frame = now => {
    page.times.push(now);
    if (page.drawn++ % 2 === 0) page.pictures++;
    if (page.drawn === 3) scene = BATTLE;
  };
  const Module = {
    _lf2_web_set_edition_index() {}, _lf2_web_reload_edition() {}, _lf2_web_set_p1_preset() {}, _qa_set_hp() {},
    _lf2_web_send_vk: (vk, down) => keys.push(String.fromCharCode(vk) + down),
  };
  const player = {
    Module, index: 0, keys,
    enter: () => 'stage', // What the QA export answers while the match waits behind the Loading screen.
    state: () => ({inBattle: scene === BATTLE, scene}),
    buttons: (_, tick) => (tick < 1 ? 0x18 : 0x08), // Right and attack, then only attack.
  };
  return {page, player};
}

test('a stage is entered through the Loading screen and then played for its ticks', () => {
  const {page, player} = fakePage();
  const {log, rows} = new PagePlayer(player, page, 60, () => 0).run(7, {kind: 'stage', ticks: 2, action: {seed: 1}});
  assert.equal(log.status, 'completed');
  assert.equal(log.case, 7);
  const flags = Array.from({length: log.rows}, (_, i) => rows[i * 3 + 2]);
  assert.deepEqual(flags, [1, 1, 1, 0, 0, 0, 0]); // Three waiting frames, then two ticks at two frames each.
  assert.deepEqual(player.keys, ['D1', 'J1', 'D0']);
  assert.ok(page.times.every((time, i) => i === 0 || time > page.times[i - 1]));
});

test('a case the engine refuses is reported, not played', () => {
  const {page, player} = fakePage();
  player.enter = () => 'source';
  const {log} = new PagePlayer(player, page, 60).run(0, {kind: 'skill', ticks: 2, action: {args: [], held: 1}});
  assert.equal(log.status, 'rejected: source');
  assert.equal(page.drawn, 0);
});

test('the summary separates waiting from fighting and counts missed refreshes', t => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'lf2-page-'));
  t.after(() => fs.rmSync(directory, {recursive: true}));
  // At 50 Hz a refresh lasts 20 ms; 50 ms of work takes three of them.
  const rows = Float32Array.from([50000, 1, 1, 2000, 1, 0, 50000, 1, 0, 1000, 0, 0]);
  fs.writeFileSync(path.join(directory, '0.f32'), new Uint8Array(rows.buffer));
  fs.writeFileSync(path.join(directory, '0.jsonl'), JSON.stringify({case: 0, enter_us: 4000, rows: 4}) + '\n');
  assert.deepEqual(summarize(directory, 50), {
    cases: 1, frames: 3, busy_per_second: 530, pictures_per_second: 20, frame_p50: 2, frame_p99: 50, frame_max: 50,
    missed_refreshes: 2, wait_p50: 64, wait_max: 64, wait_freeze_max: 50,
  });
});
