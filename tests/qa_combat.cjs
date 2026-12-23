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
}

main().catch(err => { console.error(err); process.exitCode = 1; });
