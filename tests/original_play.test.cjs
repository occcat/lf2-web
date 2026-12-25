const assert = require('node:assert/strict');
const test = require('node:test');
const { fighter } = require('../tools/original_parity/bot.cjs');
const { Port, compare, game, numbers, parse } = require('../tools/original_parity/play.cjs');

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
  assert.deepEqual([found.tick, found.apart], [7, { tick: 7, draws: [0, 1], decisions: ['a/3'] }]);
  assert.equal(found.only.original[0], '20 30@493,0,400 on foot right hp500 mp500');
});

test('compare tells where one side first drew more random numbers', async () => {
  const other = side(tick => state([{ ...foe, hp: tick < 9 ? 500 : 480 }], { draws: tick < 3 ? 0 : 2 }));
  const original = side(tick => ({ ...state([foe], { draws: tick < 3 ? 0 : 1 }), decisions: [`tick ${tick}`] }));
  const found = await compare(original, other, {}, () => 0, 20);
  assert.deepEqual([found.tick, found.apart], [9, { tick: 3, draws: [2, 1], decisions: ['tick 3'] }]);
});

test('compare does not mind when a fighter goes from walking to standing', async () => {
  const walks = tick => ({ ...me, state: 1, frame: 5 + tick % 4 }), stands = { ...me, state: 0, frame: 0 };
  const player = until => side(tick => state([tick < until ? walks(tick) : stands]));
  assert.equal(await compare(player(4), player(7), {}, () => 0, 20), null);
  const strikes = side(tick => state([tick < 4 ? walks(tick) : { ...me, state: 3, frame: 60 }]));
  assert.equal((await compare(strikes, player(7), {}, () => 0, 20)).tick, 4);
  const crate = tick => ({ ...foe, type: 6, state: 0, frame: tick });
  assert.equal((await compare(side(tick => state([crate(tick)])), side(() => state([crate(0)])), {}, () => 0, 20)).tick, 1);
});

test('characters and seeds are lists and ranges, and a mistake is an error', () => {
  assert.deepEqual(['3', '1,51', '1-4', '1-2,4'].map(numbers), [[3], [1, 51], [1, 2, 3, 4], [1, 2, 4]]);
  for (const text of ['', '1,', '1-', '4-1', '1 2', 'one', '-1']) assert.throws(() => numbers(text), /no list of numbers/, text);
  assert.deepEqual(parse(['compare', '--ticks', '9', '1,2']), { values: ['compare', '1,2'], options: { ticks: '9' } });
  assert.throws(() => parse(['--tick', '9']), /--tick is no option/);
  assert.throws(() => parse(['--bot']), /--bot is no option, or lacks its value/);
});

test('a port that is gone fails every question', async () => {
  const port = new Port('ver3', 'there-is-no-such-program');
  await assert.rejects(port.start({}), /ENOENT/);
  await assert.rejects(port.step(0), /ENOENT/);
});

test('a game that does not move on is stuck, and pauses are measured', async () => {
  const held = side(tick => state([me, { ...foe, y: tick < 50 ? -80 : 0, state: 12 }], { tick }));
  const result = await game(held, {}, () => 0, 100);
  assert.deepEqual([result.end, result.tick, result.still, result.hanging], ['stuck', 101, 100, 49]);
  const over = side(tick => state([me], { tick, stage: tick > 9 ? 1 : 0 }));
  assert.equal((await game(over, {}, () => 0, 100)).end, 'next stage');
});
