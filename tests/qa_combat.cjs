// Requires locally mounted assets and tools/build_qa.py (never exported to the Web).
const assert = require('node:assert/strict');
const { open } = require('../tools/qa_runtime.cjs');

async function main() {
  const { Module: m } = await open('ntsd');
  const state = () => JSON.parse(m.ccall('lf2_web_get_state_json', 'string', [], []));
  const ticks = n => m._qa_ticks(n);
  const duel = (p1, p2 = 11, seat = 1, depth = 0) => {
    m._qa_duel(p1, p2, seat, depth);
    ticks(5);
  };
  const tap = keys => {
    for (const key of keys) m._lf2_web_send_vk(key.charCodeAt(0), 1);
    ticks(1);
    for (const key of keys) m._lf2_web_send_vk(key.charCodeAt(0), 0);
  };
  const clones = () => state().spawnedSample.filter(o => o.id === 33 && o.hp > 0);
  for (const [keys, total, caster] of [['LSK', 6, 0], ['LWJ', 1, 0], [null, 6, 1]]) {
    if (caster === 0) {
      duel(2);
      tap(keys);
    } else {
      duel(11, 2, 3);
      m._qa_p2_multi_clone();
    }
    ticks(45);
    const first = clones();
    assert.equal(first.length, total);
    for (const o of first) assert.equal(m._qa_master(o.slot), caster);
    ticks(105);
    const survivors = clones();
    assert.deepEqual(survivors.map(o => o.slot), first.map(o => o.slot));
    assert.ok(survivors.some((o, i) => o.x !== first[i].x));
    assert.ok(state().fighters[1 - caster].hp < 500);
    m._qa_set_hp(caster, 0);
    ticks(3);
    assert.equal(clones().length, 0, 'clones must still fall when their master is defeated');
  }
  console.log('NTSD clone survival, combat and master KO passed');

  assert.deepEqual(Array.from({ length: 8 }, (_, i) => m._qa_sheet_start(435, i)),
    [0, 36, 37, 38, 62, 63, 64, 65]);
  for (const depth of [0, 40]) {
    duel(9, 11, 1, depth);
    tap('LDK');
    const frames = new Set();
    for (let i = 0; i < 85; i++) {
      for (const o of state().spawnedSample) if (o.id === 435) frames.add(o.frame);
      ticks(1);
    }
    assert.ok(frames.has(116) && frames.has(110));
    for (const f of [111, 112, 129, 132, 135]) assert.equal(frames.has(f), depth === 0);
    assert.equal(state().fighters[1].hp < 500, depth === 0);
  }
  for (const early of [false, true]) {
    duel(9);
    tap('LSK');
    assert.equal(state().fighters[0].frame, 293);
    ticks(3);
    if (early) tap('L');
    ticks(3);
    assert.equal(state().fighters[0].frame === 293, !early);
    ticks(83);
    assert.equal(state().fighters[0].frame, 301);
    assert.ok(state().spawnedSample.some(o => o.id === 205 && o.frame >= 80 && o.frame <= 88));
    assert.ok(state().fighters[1].hp < 500);
    tap('J');
    ticks(12);
    assert.notEqual(state().fighters[0].frame, 301);
  }
  console.log('NTSD genjutsu hit/miss, Amaterasu auto/early cast and recovery passed');
}

main().catch(err => { console.error(err); process.exitCode = 1; });
