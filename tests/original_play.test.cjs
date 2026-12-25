const assert = require('node:assert/strict');
const test = require('node:test');
const { fighter } = require('../tools/original_parity/bot.cjs');
const { compare, game } = require('../tools/original_parity/play.cjs');

const RIGHT = 8, ATTACK = 16, JUMP = 32, DEFEND = 64;
const me = { slot: 0, id: 1, type: 0, team: 1, x: 100, y: 0, z: 400, frame: 0, left: 0, state: 0, hp: 500, mp: 500, held: 0 };
const foe = { ...me, slot: 20, id: 30, team: 5, x: 500 };
const state = (objects, rest = {}) => ({ tick: 0, stage: 0, phase: 0, exit: 0, round: 0, draws: 0, objects, ...rest });

test('the bot strikes in reach, throws whoever it holds and leaves by the exit', () => {
  assert.equal(fighter()(state([me, { ...foe, x: 150 }])), ATTACK);
  assert.equal(fighter()(state([{ ...me, state: 9 }, foe])), ATTACK | RIGHT);
  assert.equal(fighter()(state([{ ...me, state: 9 }, foe], { tick: 57 })), JUMP);
  assert.equal(fighter()(state([me], { exit: 1 })), RIGHT);
});

test('the bot uses its special move from afar only when told to', () => {
  assert.equal(fighter({ special: true })(state([me, foe])), DEFEND);
  assert.equal(fighter()(state([me, foe])), RIGHT);
  assert.equal(fighter()(state([{ ...me, x: 200 }, foe])), 0, 'waits near the left edge');
});

test('the bot ignores enemies that fell and goes by what it saw a few ticks ago', () => {
  const bot = fighter({ delay: 2 });
  const near = { ...foe, x: 150 };
  assert.equal(bot(state([me, near])), ATTACK);
  assert.equal(bot(state([me, { ...near, hp: 0 }])), ATTACK);
  assert.notEqual(bot(state([me, { ...near, hp: 0 }])), ATTACK);
});

/** A side whose state after each tick is given by a function. */
function side(at) {
  let tick = 0;
  return { start: async () => { tick = 0; return at(0); }, step: async () => at(++tick) };
}

test('compare reports the first tick that differs and leaves debris out', async () => {
  const original = side(tick => ({ ...state([{ ...foe, x: 500 - tick }, { ...foe, slot: 60, id: 999, x: tick }], { draws: tick }), decisions: ['a/3'] }));
  const same = side(tick => state([{ ...foe, x: 500 - tick }], { draws: tick }));
  assert.equal(await compare(original, same, {}, () => 0, 20), null);
  const late = side(tick => state([{ ...foe, x: 500 - Math.min(tick, 6) }], { draws: Math.min(tick, 6) }));
  const found = await compare(original, late, {}, () => 0, 20);
  assert.deepEqual([found.tick, found.draws, found.decisions], [7, [0, 1], ['a/3']]);
  assert.equal(found.only.original[0], '20 30@493,0,400 f0 right hp500 mp500');
});

test('a game that does not move on is stuck, and pauses are measured', async () => {
  const held = side(tick => state([me, { ...foe, y: tick < 50 ? -80 : 0, state: 12 }], { tick }));
  const result = await game(held, {}, () => 0, 100);
  assert.deepEqual([result.end, result.tick, result.still, result.hanging], ['stuck', 101, 100, 49]);
  const over = side(tick => state([me], { tick, stage: tick > 9 ? 1 : 0 }));
  assert.equal((await game(over, {}, () => 0, 100)).end, 'next stage');
});
