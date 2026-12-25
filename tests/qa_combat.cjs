// Requires locally mounted assets and tools/build_engine.py --qa (never exported to the Web).
const assert = require('node:assert/strict');
const { open } = require('../tools/qa_runtime.cjs');

async function testRematch(edition) {
  const { Module: m } = await open(edition);
  const state = () => JSON.parse(m.UTF8ToString(m._lf2_web_get_state_json()));
  const key = n => {
    m._lf2_web_send_vk(111 + n, 1);
    m._lf2_web_send_vk(111 + n, 0);
    m._qa_ticks(5);
  };
  const lineup = s => s.fighters.slice(0, s.stageMode ? 1 : 2).map(o => [o.id, o.team, o.owner]);
  const retry = (victim, delay, pause = false) => {
    const before = state();
    assert.equal(before.canRematch, false);
    m._qa_set_hp(before.fighters[victim].slot, 0);
    m._qa_ticks(delay);
    assert.equal(state().canRematch, true);
    if (pause) {
      key(1);
      assert.equal(state().paused, true);
    }
    key(7);
    const after = state();
    assert.ok(after.inBattle && !after.roundEnding && !after.canRematch && !after.paused);
    assert.ok(after.battleElapsed < 6 && !after.fastForward);
    assert.deepEqual(lineup(after), lineup(before));
    assert.equal(after.activeBgId, before.activeBgId);
    assert.equal(after.stageMode, before.stageMode);
    if (before.stageMode) {
      assert.equal(after.stageId, before.stageId);
      assert.equal(after.stagePhase, 0);
    }
    for (const f of after.fighters.slice(0, after.stageMode ? 1 : 2)) {
      assert.equal(f.hp, 500);
      const start = after.stageMode ? 500 : 200;
      assert.ok(f.mp >= start && f.mp <= start + 10, `mana ${f.mp}`);
    }
  };
  m._qa_duel(2, 11, 3, 0);
  m._qa_ticks(15);
  for (const f of state().fighters) m._qa_set_hp(f.slot, 100);
  key(7);
  assert.ok(state().battleElapsed >= 15);
  for (const f of state().fighters.slice(0, 2)) assert.deepEqual([f.hp, f.mp], [500, 500]);
  retry(1, 160, true);
  retry(0, 5);
  m._qa_duel(-1, -1, 1, 0);
  retry(0, 160);
  retry(1, 160);
  key(3);
  m._qa_set_hp(0, 0);
  m._qa_ticks(160);
  key(7);
  assert.ok(state().functionLocked && state().roundEnding && !state().canRematch);

  for (const stage of [0, 1, 5]) {
    m._lf2_web_quick_stage(2, stage);
    m._qa_ticks(5);
    assert.equal(state().stageId, stage * 10);
    retry(0, 160);
  }
  console.log(edition, 'in-round recovery, local rematches, random roster, lock and stages passed');
}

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
  // A keyboard chord may span three updates or coalesce either pair of keys.
  function entersMove(keys, delays, target) {
    for (let tick = 0; tick < 24; tick++) {
      for (let i = 0; i < keys.length; i++) {
        if (delays[i] === tick) m._lf2_web_send_vk(keys.charCodeAt(i), 1);
        if (delays.at(-1) + 4 === tick) m._lf2_web_send_vk(keys.charCodeAt(i), 0);
      }
      ticks(1);
      if (state().fighters[0].frame === target) {
        for (const key of keys) m._lf2_web_send_vk(key.charCodeAt(0), 0);
        return true;
      }
    }
    return false;
  }
  for (const [id, keys, target] of [[9, 'LDK', 260], [9, 'LSK', 293], [2, 'LSK', 271]]) {
    for (let a = 0; a <= 4; a++) {
      for (let b = 0; b <= 4; b++) {
        duel(id);
        assert.ok(entersMove(keys, [0, a, a + b], target), [id, keys, a, b].join('/'));
      }
    }
    duel(id);
    assert.ok(!entersMove('L' + keys[1] + 'WK', [0, 0, 1, 3], target));
    duel(id);
    assert.ok(!entersMove('LW' + keys.slice(1), [0, 0, 0, 2], target));
  }
  console.log('NTSD 75 chord timings and 6 conflicting input sequences passed');
  const clones = () => state().spawnedSample.filter(o => o.id === 33 && o.hp > 0);
  // The single clone of LWJ is no case for this: it leaves by itself, as in the original.
  for (const [keys, total, caster] of [['LSK', 6, 0], [null, 6, 1]]) {
    if (caster === 0) {
      duel(2);
      tap(keys);
    } else {
      duel(11, 2, 3);
      m._qa_p2_multi_clone();
    }
    ticks(45);
    const casterSlot = state().fighters[caster].slot;
    const first = clones();
    assert.equal(first.length, total);
    for (const o of first) assert.equal(m._qa_master(o.slot), casterSlot);
    ticks(105);
    const survivors = clones();
    assert.deepEqual(survivors.map(o => o.slot), first.map(o => o.slot));
    assert.ok(survivors.some((o, i) => o.x !== first[i].x));
    assert.ok(state().fighters[1 - caster].hp < 500);
    m._qa_set_hp(casterSlot, 0);
    ticks(3);
    assert.deepEqual(clones().map(o => o.slot), survivors.map(o => o.slot),
      'clones fight on after their master is defeated');
  }
  console.log('NTSD clone survival, combat and outliving the master passed');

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
    // They are born on 116 and leave it in the same tick.
    assert.ok(frames.has(117) && frames.has(110));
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
  for (const edition of ['vanilla', 'ver1', 'ver2', 'ver3', 'ntsd']) await testRematch(edition);
}

main().catch(err => { console.error(err); process.exitCode = 1; });
