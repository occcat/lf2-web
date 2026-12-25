const assert = require('node:assert/strict');
const test = require('node:test');
const {fight} = require('../tools/page_match_scenes.cjs');
const {keyProblems} = require('../tools/page_seat_scenes.cjs');

// The keys of two players by their Win32 codes: up, down, left, right, attack, jump, defend.
const playerKeys = [[87, 83, 65, 68, 74, 75, 76], [73, 80, 77, 78, 66, 86, 67]];
const person = (owner, x, more) => ({slot: owner, owner, team: 1, hp: 500, mp: 0, x, y: 0, z: 400, facing: 0, id: 1, ...more});
const computer = (slot, x, more) => person(slot, x, {owner: 8 + slot, team: 2, ...more});

// Runs a fight in a match that is written down here instead of in the engine. `later` changes it before every tick.
async function play(match, seats, options, later = () => {}) {
  const state = {
    scene: 4, roundEnding: false, stageMode: false, humanPlayers: seats.map(slot => ({slot})), opponents: [], spawnedSample: [], cameraX: 0,
    playerKeys, ...match,
  };
  const typed = new Set(), down = new Set();
  let ticks = 0;
  Object.assign(globalThis, {
    document: {getElementById: () => ({dispatchEvent: ({type, code}) => {
      typed.add(code);
      down[type === 'keydown' ? 'add' : 'delete'](code);
    }})},
    KeyboardEvent: class { constructor(type, init) { Object.assign(this, {type}, init); } },
    window: {__lf2KateWeb: {getState: () => structuredClone(state)}, __play: () => later(state, ++ticks, down)},
  });
  try {
    const page = {state: async () => state, run: async (code, ...args) => code(...args)};
    return {typed, down, ...await fight(page, {objects: [], object: () => null}, seats, {limit: 50, ...options})};
  } finally {
    for (const name of ['document', 'KeyboardEvent', 'window']) delete globalThis[name];
  }
}

test('everybody fights with their own keys, and no key stays down', async () => {
  const fighters = [person(0, 100), person(1, 900, {team: 2, facing: 1}), computer(2, 150), computer(3, 850, {team: 1})];
  const both = await play({fighters}, [0, 1]);
  assert.ok(both.typed.has('KeyJ') && both.typed.has('KeyB'));
  assert.deepEqual([...both.down], []);

  const one = await play({fighters}, [0]);
  assert.ok(one.typed.has('KeyJ'));
  assert.ok(!one.typed.has('KeyB'));

  const idle = await play({fighters}, [0, 1], {attacking: [1]});
  assert.ok(!idle.typed.has('KeyJ') && idle.typed.has('KeyB'));
});

test('the dead press nothing, and the fight ends with the match', async () => {
  const end = await play({fighters: [person(0, 100, {hp: 0}), computer(1, 150)]}, [0], {}, (state, ticks) => { state.roundEnding = ticks === 7; });
  assert.deepEqual([...end.typed], []);
  assert.deepEqual([end.ticks, end.over, end.alive], [7, true, [2]]);
});

test('people in a stage leave each other alone and walk out on the right', async () => {
  const fighters = [person(0, 100), person(1, 130, {team: 2})];
  let right = false;
  const alone = await play({fighters, stageMode: true}, [0, 1], {}, (state, ticks, down) => {
    right ||= down.has('KeyD') && down.has('KeyN');
    for (const fighter of state.fighters) fighter.x += 5;
  });
  assert.ok(right);
  assert.ok(!alone.typed.has('KeyJ') && !alone.typed.has('KeyB'));
});

test('an enemy that only has a bar is found, and the next stage stops the fight', async () => {
  const match = {fighters: [person(0, 100)], stageMode: true, stageId: 0, opponents: [{slot: 60, x: 126, y: 301}], spawnedSample: [{slot: 60, id: 30, x: 150, y: 0}]};
  const end = await play(match, [0], {until: 'stageId'}, (state, ticks) => { state.stageId = ticks < 20 ? 0 : 1; });
  assert.ok(end.typed.has('KeyJ'));
  assert.deepEqual([end.ticks, end.over], [20, false]);
});

test('more soldiers than were chosen are reported', async () => {
  const army = onField => ({fighters: [person(0, 100)], armies: [{units: [{id: 30, onField, cap: 3}]}]});
  assert.deepEqual((await play(army(3), [0])).armies, []);
  assert.deepEqual((await play(army(4), [0])).armies, ['army 1 has 4 of 30, not 3']);
});

test('a battle goes on while the last soldier is on the way', async () => {
  const army = (alive, reserve, drinks = 0) => ({units: [{id: 30, onField: alive, alive, cap: 3, reserve}, ...Array(8).fill({id: 31, onField: 0, alive: 0, cap: 0, reserve: 0}),
    {id: 122, onField: drinks, alive: drinks, cap: 3, reserve: drinks}]});
  const match = {fighters: [person(0, 100), computer(1, 150, {hp: 0})], armies: [army(0, 0), army(0, 1, 2)], roundEnding: true};
  const end = await play(match, [0], {}, (state, ticks) => { state.armies[1] = ticks < 9 ? army(1, 0, 2) : army(0, 0, 2); });
  assert.deepEqual([end.ticks, end.over, end.alive], [9, true, [1]]);
});

// Nobody sits here.
const others = [[69, 70, 71, 72, 79, 81, 82], [84, 85, 88, 89, 90, 49, 50]];

// Two people turn left and right and strike. `steers` says whom the keys of a player reach, and nobody moves who lies on the ground.
async function tryKeys(steers, frames = [0, 0]) {
  const fighters = frames.map((frame, i) => person(i, 100, {id: i + 1, frame}));
  const send = async (method, {type, windowsVirtualKeyCode: code}) => {
    const player = playerKeys.findIndex(keys => keys.includes(code)), one = fighters[steers[player]];
    if (type !== 'rawKeyDown' || !one || one.frame === 230) return;
    const key = playerKeys[player].indexOf(code);
    if (key === 4) one.frame = 60;
    else one.facing = Number(key === 2);
  };
  const state = async () => structuredClone({playerKeys: [...playerKeys, ...others], humanPlayers: [{slot: 0}, {slot: 1}], fighters});
  return keyProblems({send, state}, {0: 1, 1: 2}, async () => {});
}

test('keys that reach nobody or somebody else are reported, but not those of a player who is hit all the time', async () => {
  assert.deepEqual(await tryKeys([0, 1]), []);
  assert.deepEqual(await tryKeys([0]), ['the keys of player 2 move nobody instead of 2']);
  assert.deepEqual(await tryKeys([0, 1], [0, 230]), []);
  assert.deepEqual(await tryKeys([0, 0], [0, 230]), ['the keys of player 2 move 1 instead of 2']);
});
