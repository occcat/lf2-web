'use strict';
// What the page tells the game about gamepads, see web/gamepads.js. The browser and the game are made up.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const SOURCE = fs.readFileSync(path.resolve(__dirname, '../web/gamepads.js'), 'utf8');
const ATTACK = 2, BACK = 8, START = 9, RIGHT = 15;

// A gamepad as a browser lists it. `hold` says which buttons are down from now on.
function gamepad(index, axes = [0, 0]) {
  return {
    index, id: `Pad ${index}`, connected: true, axes, buttons: Array.from({length: 17}, () => ({pressed: false})),
    hold(...buttons) { this.buttons.forEach((button, i) => { button.pressed = buttons.includes(i); }); },
    push(x, y = 0) { this.axes = [x, y]; },
  };
}

// `frame()` is one picture and returns what the game has heard during it.
function page(list, {engine = {}, browser = {getGamepads: () => list}} = {}) {
  const state = {covered: null, away: false, heard: [], told: [], uses: 0, key: 0};
  const note = name => (...values) => { state.heard.push([name, ...values].join(' ')); };
  engine = {
    _lf2_web_pad_connect: note('connect'), _lf2_web_pad_disconnect: note('disconnect'), _lf2_web_pad_stick: note('stick'),
    _lf2_web_pad_button(index, button, down) { note(down ? 'press' : 'release')(index, button); return down ? state.key : 0; },
    ...engine,
  };
  const context = vm.createContext({window: {}, navigator: browser});
  vm.runInContext(SOURCE, context);
  context.window.installGamepads({
    engine, listens: () => !state.covered && !state.away, dialog: () => state.covered, used() { state.uses++; },
    pressed: key => state.told.push(key), plugged: here => state.told.push(here ? 'plugged' : 'unplugged'),
  });
  state.open = () => { state.covered = {close() { state.covered = null; state.told.push('closed'); }}; };
  state.frame = () => { state.heard = []; engine.readDevices(); return state.heard; };
  return state;
}

test('buttons go down and up once, and a stick goes along until it is back in the middle', () => {
  const pad = gamepad(0), {frame, told} = page([pad]);
  assert.deepEqual(frame(), []);
  pad.hold(ATTACK);
  assert.deepEqual(frame(), ['connect 0', 'press 0 2']);
  assert.deepEqual(frame(), []);
  pad.push(-0.5, 0.25);
  assert.deepEqual(frame(), ['stick 0 -0.5 0.25']);
  pad.hold();
  assert.deepEqual(frame(), ['release 0 2', 'stick 0 -0.5 0.25']);
  pad.push(0.02, -0.01); // Where a stick is that nobody touches.
  assert.deepEqual(frame(), ['stick 0 0 0']);
  pad.push(0.01, -0.02);
  assert.deepEqual(frame(), []);
  pad.hold(16); // The game does not know it.
  assert.deepEqual(frame(), []);
  assert.deepEqual(told, ['plugged']);
});

test('sound may start with any button', () => {
  const pad = gamepad(0), state = page([pad]);
  for (const buttons of [[ATTACK], [ATTACK], [ATTACK, 0], []]) { pad.hold(...buttons); state.frame(); }
  assert.equal(state.uses, 2);
});

test('a direction is told about all the time, because a room lets go of everything now and then', () => {
  const pad = gamepad(0), {frame} = page([pad]);
  pad.hold(RIGHT, ATTACK);
  assert.deepEqual(frame(), ['connect 0', 'press 0 2', 'press 0 15']);
  assert.deepEqual(frame(), ['press 0 15']);
  pad.hold();
  assert.deepEqual(frame(), ['release 0 2', 'release 0 15']);
});

test('the first gamepad that somebody uses comes first, whatever else the browser lists', () => {
  const stuck = gamepad(0, [-1, -1]), one = gamepad(1), two = gamepad(2), {frame} = page([stuck, null, one, two]);
  assert.deepEqual(frame(), []);
  two.push(0.25); // It may only have been knocked.
  assert.deepEqual(frame(), []);
  two.push(0.9);
  assert.deepEqual(frame(), ['connect 2', 'stick 2 0.9 0']);
  two.push(0);
  one.hold(START);
  assert.deepEqual(frame(), ['connect 1', 'press 1 9', 'stick 2 0 0']);
  // A button makes it a gamepad. What its axis says is still not true.
  stuck.hold(ATTACK);
  one.hold();
  assert.deepEqual(frame(), ['connect 0', 'press 0 2', 'release 1 9']);
  assert.deepEqual(frame(), []);
});

test('nothing is down while the page covers the game, or somebody uses another window', () => {
  for (const leave of ['away', 'open']) {
    const pad = gamepad(0), state = page([pad]);
    state.frame();
    pad.hold(ATTACK, RIGHT);
    pad.push(1);
    state.frame();
    if (leave === 'away') state.away = true; else state.open();
    assert.deepEqual(state.frame(), ['release 0 2', 'release 0 15', 'stick 0 0 0']);
    assert.deepEqual(state.frame(), []);
    state.away = false;
    state.covered = null;
    // Somebody who runs goes on running. An attack takes another press.
    assert.deepEqual(state.frame(), ['press 0 15', 'stick 0 1 0']);
    pad.hold(RIGHT);
    state.frame();
    pad.hold(RIGHT, ATTACK);
    assert.deepEqual(state.frame(), ['press 0 2', 'press 0 15', 'stick 0 1 0']);
  }
});

test('Back opens the page of the room and closes it again', () => {
  const pad = gamepad(0), state = page([pad]);
  state.key = 27;
  pad.hold(BACK);
  assert.deepEqual(state.frame(), ['connect 0', 'press 0 8']);
  assert.deepEqual(state.told, ['plugged', 27]);
  state.open(); // What the page does then.
  state.frame();
  state.frame();
  assert.ok(state.covered);
  pad.hold();
  state.frame();
  pad.hold(BACK);
  assert.deepEqual(state.frame(), []);
  assert.deepEqual([state.covered, state.told.at(-1)], [null, 'closed']);
  // Or it would open at once.
  assert.deepEqual(state.frame(), []);
  pad.hold();
  state.frame();
  pad.hold(BACK);
  assert.deepEqual(state.frame(), ['press 0 8']);
});

test('a gamepad that was not used yet cannot close anything', () => {
  const pad = gamepad(0), state = page([pad]);
  state.open();
  pad.hold(BACK);
  state.frame();
  assert.ok(state.covered);
});

test('a gamepad that is pulled out, or replaced, is gone for the game', () => {
  const pad = gamepad(0), list = [pad], state = page(list);
  pad.hold(ATTACK);
  state.frame();
  list[0] = null;
  assert.deepEqual(state.frame(), ['disconnect 0']);
  assert.deepEqual(state.frame(), []);
  list[0] = pad;
  assert.deepEqual(state.frame(), ['connect 0', 'press 0 2']);
  list[0] = {...gamepad(0), id: 'another'};
  assert.deepEqual(state.frame(), ['disconnect 0']);
  list[0].connected = false;
  assert.deepEqual(state.frame(), []);
  assert.deepEqual(state.told, ['plugged', 'unplugged', 'plugged', 'unplugged']);
  // Also while nobody looks.
  const other = gamepad(1), again = page([other]);
  other.hold(ATTACK);
  again.frame();
  again.away = true;
  again.frame();
  other.connected = false;
  assert.deepEqual(again.frame(), ['disconnect 1']);
});

test('without gamepads in the browser or in the game nothing happens', () => {
  const broken = {getGamepads() { throw new Error('not allowed here'); }};
  for (const browser of [{}, broken, {getGamepads: () => [null, null, null, null]}]) assert.deepEqual(page([], {browser}).frame(), []);
  const pad = gamepad(0);
  pad.hold(ATTACK);
  const old = page([pad], {engine: {_lf2_web_pad_button: undefined}});
  assert.deepEqual(old.frame(), []);
});
