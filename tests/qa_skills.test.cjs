const assert = require('node:assert/strict');
const test = require('node:test');
const {examine} = require('../tools/qa_skills.cjs');

const move = (first, next, wait) => ({
  frames: [first, next], timing: [[first, wait], [next, 3]], damage: [], spawns: [], effects: [], motion: [],
});
const punch = wait => ({
  keys: ['attack'], target_frame: 60, expected: move(60, 61, wait),
  target_alternatives: {60: move(60, 61, wait), 65: move(65, 66, wait)},
});
const flags = (c, frames) => examine({}, c, {invalid: -1, entries: [], frames, spawned: []});

test('a move whose first frame has no wait shows up with its second one', () => {
  assert.deepEqual(flags(punch(1), [61, 0]), []);
  assert.deepEqual(flags(punch(1), [66, 0]), []);
});

test('a key that does nothing is still reported', () => {
  assert.deepEqual(flags(punch(1), [0, 1]), ['input']);
  assert.deepEqual(flags(punch(1), [0, 61]), ['input'], 'reached later, not by the key');
  assert.deepEqual(flags(punch(4), [61, 0]), ['input'], 'a first frame that lasts has to be seen');
});

test('a move of one frame without a wait cannot be seen, so it is not held against it', () => {
  const guard = {...move(110, 0, 1), frames: [110], timing: [[110, 1]]};
  const c = {...punch(4), target_alternatives: {110: guard}};
  assert.deepEqual(flags(c, [0, 1]), []);
  const seen = {...c, target_alternatives: {110: guard, 65: move(65, 66, 1)}};
  seen.target_alternatives[65].spawns = [{frame: 66, oid: 7}];
  assert.deepEqual(flags(seen, [66, 0]), ['spawn'], 'a move that shows up comes first');
});

test('an object is only due from a frame that the move goes on to', () => {
  const c = punch(1);
  const spawning = frame => {
    c.target_alternatives[60].spawns = [{frame, oid: 7}];
    return c;
  };
  assert.deepEqual(flags(spawning(60), [60, 61, 0]), []);
  assert.deepEqual(flags(spawning(61), [60, 61, 0]), ['spawn']);
  const single = {...punch(1), keys: [], target_alternatives: undefined};
  single.expected.spawns = [{frame: 60, oid: 7}];
  assert.deepEqual(flags(single, [60, 61, 0]), []);
  single.expected.spawns.push({frame: 61, oid: 8});
  assert.deepEqual(flags(single, [60, 61, 0]), ['spawn']);
});
