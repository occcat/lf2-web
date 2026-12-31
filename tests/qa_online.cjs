// Usage: node tests/qa_online.cjs [edition] [ticks], after tools/build_engine.py --qa. All five editions by default.
// Each client has its own WASM heap, FS and globals.
const assert = require('node:assert/strict');
const { open } = require('../tools/qa_runtime.cjs');

const state = m => JSON.parse(m.UTF8ToString(m._lf2_web_get_state_json()));
const options = m => JSON.parse(m.UTF8ToString(m._lf2_web_online_options()));
const hash = m => m._lf2_web_online_hash() >>> 0;
const player = (id, team = 1, ai = false) => id | team << 16 | Number(ai) << 24;
const begin = (m, game, slot, seed) => m._lf2_web_online_begin(
  game.mode, game.map, 1, seed, slot, ...game.slots, ...Array(8 - game.slots.length).fill(0));

const games = [
  { name: 'duel', mode: 0, map: 2, slots: [player(7), player(11, 2)] },
  { name: 'teams', mode: 0, map: 99, slots: [
    player(11), player(7, 2), player(5), player(8, 2),
    player(2, 1, true), player(1, 2, true), player(6, 1, true), player(4, 2, true),
  ] },
  { name: 'stage', mode: 1, map: 0, slots: [player(7), player(11), player(5, 1, true)] },
  { name: 'survival', mode: 2, map: 50, slots: [player(11), player(7), player(8), player(5)] },
];

// Long presses, one-tick taps, direction changes, attacks and D > A combinations.
function actions(game, frame) {
  return Array.from({ length: 4 }, (_, p) => {
    if (!game.slots[p] || game.slots[p] >> 24 & 1) return 0;
    const tick = frame + 7 * p;
    const toward = game.mode || !(p % 2) ? 16 : 32;
    const move = tick % 164 < 110 ? toward : 48 ^ toward;
    switch (tick % 65) {
      case 0: return 2;
      case 1: return toward;
      case 2: return 8;
    }
    const depth = tick % 86 < 14 ? 64 : tick % 86 >= 71 ? 128 : 0;
    const action = tick % 9 === 0 ? 8 : tick % 43 === 0 ? 4 : 0;
    return move | depth | action;
  });
}

function checkControls(a, b) {
  const duel = games[0];
  assert.equal(begin(a, duel, 0, 7), 1);
  assert.equal(begin(b, duel, 1, 7), 1);
  const initial = hash(a);
  assert.equal(initial, hash(b));
  assert.equal(state(a).onlineFrame, 0);
  assert.equal(state(a).battleElapsed, 0);
  const start = state(a).fighters.map(f => f.x);

  // Local input is sampled once per outgoing frame. The network can stall
  // without losing taps, applying local commands or skipping a frame.
  const tap = vk => { a._lf2_web_send_vk(vk, 1); a._lf2_web_send_vk(vk, 0); };
  tap(74); // J (attack)
  a._qa_ticks(100);
  assert.equal(hash(a), initial);
  assert.equal(a._lf2_web_online_input(), 8);
  assert.equal(a._lf2_web_online_input(), 0);
  a._lf2_web_send_vk(68, 1); // held D (right)
  assert.equal(a._lf2_web_online_input(), 16);
  assert.equal(a._lf2_web_online_input(), 16);
  a._lf2_web_online_clear_input();
  assert.equal(a._lf2_web_online_input(), 0);
  b._lf2_web_send_vk(90, 1); // other client uses arrows + ZXC
  assert.equal(b._lf2_web_online_input(), 8);
  b._lf2_web_online_clear_input();
  tap(27);
  const [volume, other] = [a, b].map(m => state(m).masterVol);
  for (let vk = 112; vk <= 122; vk++) tap(vk);
  assert.equal(state(a).masterVol, volume - 5, 'F11 turns this client down');
  assert.equal(state(b).masterVol, other);
  tap(123);
  assert.equal(state(a).masterVol, volume);
  assert.equal(a._lf2_web_online_input(), 0);
  a._lf2_web_quick_stage(11, 0);
  a._lf2_web_quick_vs(8, 11, 2);
  a._lf2_web_unlock_lf2net();
  a._lf2_web_set_edition_index(99);
  a._lf2_web_set_p1_preset(1);
  a._lf2_web_refill_mp();
  assert.equal(a._lf2_web_reload_edition(), 0);
  assert.equal(a._lf2_web_trigger_p1_frame(220, 1), 0);
  assert.equal(a._lf2_web_online_step(2, 0, 0, 0, 0), 0);
  assert.equal(a._lf2_web_online_step(1, 1, 0, 0, 0), 0);
  assert.equal(a._lf2_web_online_step(1, 0, 0, 8, 0), 0);
  assert.equal(begin(a, { ...duel, map: 9999 }, 0, 8), 0);
  assert.equal(begin(a, { ...duel, slots: [player(65535), player(1, 2)] }, 0, 8), 0);
  assert.equal(begin(a, { ...duel, slots: [player(1), player(2)] }, 0, 8), 0);
  assert.equal(begin(a, duel, 3, 8), 0);
  assert.equal(hash(a), initial);
  assert.equal(state(a).p1Preset, 0);
  assert.equal(state(a).functionUnlocked, false);
  assert.equal(state(a).canRematch, false);
  for (let i = 1; i <= 10; ++i) {
    assert.equal(a._lf2_web_online_step(i, 16, 32, 0, 0), 1);
    assert.equal(b._lf2_web_online_step(i, 16, 32, 0, 0), 1);
    assert.equal(hash(a), hash(b));
    assert.equal(a._lf2_web_online_step(i, 0, 0, 0, 0), 0);
  }
  const [left, right] = state(a).fighters.map(f => f.x);
  assert.ok(left > start[0] && right < start[1], 'the first walks right and the second one left');
  a._lf2_web_online_step(11, 16, 32, 0, 0);
  b._lf2_web_online_step(11, 32, 16, 0, 0);
  assert.notEqual(hash(a), hash(b), 'a changed input must be detected');
  assert.equal(begin(b, duel, 1, 7), 1);
  assert.equal(hash(b), initial);
  b._lf2_web_online_catchup(1);
  for (let i = 1; i <= 11; i++) assert.equal(b._lf2_web_online_step(i, 16, 32, 0, 0), 1);
  b._lf2_web_online_catchup(0);
  assert.equal(hash(b), hash(a), 'replaying accepted frames must restore the same state');
}

// Each client puts health bars over the fighters of the other side that are on the screen. A match opens at the left
// end of the map, and the fighters stand anywhere in the middle half of it, so the view has to get to them first.
function checkSides(a, b) {
  for (let seed = 1; seed <= 5; ++seed) {
    assert.equal(begin(a, games[0], 0, seed), 1);
    assert.equal(begin(b, games[0], 1, seed), 1);
    const seen = [[], []];
    for (let i = 1; i <= 60; ++i) {
      for (const [slot, m] of [a, b].entries()) {
        assert.equal(m._lf2_web_online_step(i, 0, 0, 0, 0), 1);
        seen[slot].push(...state(m).opponents.map(o => o.slot));
      }
    }
    assert.deepEqual(seen.map(slots => [...new Set(slots)]), [[1], [0]], 'seed ' + seed);
  }
}

function checkSlots(a, b) {
  const game = games[1];
  assert.equal(begin(a, game, 2, 42), 1);
  assert.equal(begin(b, game, 3, 42), 1);
  assert.equal(state(a).localSlot, 2);
  assert.equal(state(b).localSlot, 3);
  const before = state(a).fighters;
  const input = [0, 0, 32, 32];
  for (let i = 1; i <= 5; ++i) {
    assert.equal(a._lf2_web_online_step(i, ...input), 1);
    assert.equal(b._lf2_web_online_step(i, ...input), 1);
    assert.equal(hash(a), hash(b));
  }
  const after = state(b).fighters;
  assert.ok(after[2].x < before[2].x && after[3].x < before[3].x);
  for (const game of games.filter(g => g.mode === 1)) {
    for (const map of [10, 20, 30, 40]) {
      assert.equal(begin(a, { ...game, map }, 0, 42), 1);
      assert.equal(state(a).stageId, map);
    }
  }
}

// The frames of an uneven network, played as they arrive by one client and evenly by the other one. Both see the same
// states, and the second one sees each of them for about as long as the others.
function checkPace(a, b) {
  const game = games[0], hashes = [], played = [];
  assert.equal(begin(a, game, 0, 9), 1);
  assert.equal(begin(b, game, 1, 9), 1);
  b._lf2_web_online_pace(1);
  const play = now => {
    for (let result; (result = b._lf2_web_online_play(now)); ) {
      assert.equal(result, 1);
      assert.equal(hash(b), hashes[played.length], 'frame ' + (played.length + 1));
      played.push(now);
    }
  };
  let now = 0, arrivals = [];
  for (let frame = 1; frame <= 600; ++frame) {
    const input = actions(game, frame);
    assert.equal(a._lf2_web_online_step(frame, ...input), 1);
    hashes.push(hash(a));
    const arrival = Math.max(now, 33 * frame + frame * 7919 % 50);
    for (; now + 4 < arrival; now += 4) play(now + 4);
    now = arrival;
    arrivals.push(now);
    assert.equal(b._lf2_web_online_receive(now, frame, ...input), 1);
    assert.equal(b._lf2_web_online_receive(now, frame, ...input), 0);
    play(now);
  }
  b._lf2_web_online_pace(0);
  play(now);
  assert.equal(played.length, 600);
  const longest = times => Math.max(...times.slice(61, -3).map((time, i) => time - times[i + 60]));
  assert.ok(longest(arrivals) > 50 && longest(played) < 40, `${longest(arrivals)} and ${longest(played)} ms`);
}

function checkGame(a, b, game, ticks) {
  let rounds = 0, frame = 0, ended = 0, maxObjects = 0, wave = 0;
  for (let tick = 0; tick < ticks; ++tick) {
    if (!frame) {
      const seed = (0xf0a51b2d + rounds++) >>> 0;
      assert.equal(begin(a, game, 0, seed), 1);
      assert.equal(begin(b, game, 1, seed), 1);
      assert.equal(hash(a), hash(b), game.name + ' at frame zero');
      const s = state(a);
      assert.equal(s.onlineFrame, 0);
      assert.equal(s.fighters.length, game.slots.length);
      assert.equal(s.humanPlayers.length, game.slots.filter(slot => !(slot >> 24 & 1)).length);
      if (game.mode) {
        assert.equal(s.stageId, game.map);
      } else {
        assert.equal(s.activeBgId, game.map);
      }
      if (game.mode === 2) assert.equal(s.survivalWave, 1);
      b._lf2_web_online_catchup(1);
    }
    if (frame === 150) b._lf2_web_online_catchup(0);
    const input = actions(game, ++frame);
    const result = a._lf2_web_online_step(frame, ...input);
    assert.ok(result === 1 || result === 2);
    assert.equal(b._lf2_web_online_step(frame, ...input), result);
    assert.equal(hash(a), hash(b), game.name + ' round ' + rounds + ' frame ' + frame);
    if (frame % 60 === 1 || result === 2) {
      const s = state(a);
      assert.equal(s.onlineFrame, frame);
      assert.equal(s.onlineResult !== 0, result === 2);
      if (game.mode && frame === 1) assert.ok(s.activeObjects > s.fighters.length, 'a stage sends its units in at once');
      maxObjects = Math.max(maxObjects, s.activeObjects);
      wave = Math.max(wave, s.survivalWave);
      if (result === 2) {
        assert.equal(state(b).onlineResult, s.onlineResult);
        assert.equal(a._lf2_web_online_step(frame + 1, 0, 0, 0, 0), 0);
        ++ended;
        frame = 0;
      }
    }
  }
  return { mode: game.name, ticks, rounds, ended, maxObjects, wave };
}

async function check(edition, ticks) {
  const { Module: a } = await open(edition);
  const { Module: b } = await open(edition);
  assert.notEqual(a, b);
  const catalog = options(a);
  assert.deepEqual(catalog, options(b));
  assert.ok(catalog.fighters.includes(7) && catalog.fighters.includes(11));
  assert.ok(catalog.maps.some(map => map.id === 2));
  for (const stage of [0, 10, 20, 30, 40]) assert.ok(catalog.stages.includes(stage));
  // Deliberately give the two clients different histories, keys and audio settings.
  b._lf2_web_set_p1_preset(1);
  b._lf2_web_set_master_volume(0);
  b._lf2_web_quick_stage(7, 120);
  b._qa_ticks(100);
  checkControls(a, b);
  checkSides(a, b);
  checkSlots(a, b);
  checkPace(a, b);
  for (const game of games) console.log(JSON.stringify({ edition, ...checkGame(a, b, game, ticks) }));
  for (const m of [a, b]) {
    m._lf2_web_online_end();
    assert.equal(hash(m), 0);
    assert.equal(state(m).scene, 0);
    assert.equal(state(m).online, false);
    assert.equal(state(m).p1Preset, m === a ? 0 : 1);
    m._lf2_web_quick_vs(11, 7, 2);
    m._qa_ticks(10);
    assert.ok(state(m).inBattle && state(m).battleElapsed > 0);
    assert.equal(state(m).humanPlayers.length, 1);
  }
}

async function main() {
  const editions = process.argv[2] ? [process.argv[2]] : ['vanilla', 'ver1', 'ver2', 'ver3', 'ntsd'];
  const ticks = Number(process.argv[3] || 10000);
  assert.ok(Number.isSafeInteger(ticks) && ticks > 0);
  for (const edition of editions) {
    await check(edition, ticks).catch(cause => { throw new Error(edition + ' failed', { cause }); });
  }
}

main().catch(error => { console.error(error); process.exitCode = 1; });
