const assert = require('node:assert/strict');
const test = require('node:test');
const {interesting, readOptions, select} = require('../tools/qa_anomaly.cjs');

function move(changes = {}) {
  return {
    character_id: 1, facing: 'right', route: {kind: 'direct'}, source_frame: 0, target_frame: 60,
    keys: ['attack'], setup: {state: 'standing', grabbed: 0}, ...changes,
  };
}

test('keeps one facing of each distinct move and drops copied routes', () => {
  const plan = {
    cases: [
      move(), move({facing: 'left'}), move(),
      move({route: {kind: 'transform', mechanism: 'copy'}}),
      move({route: {kind: 'transform', mechanism: 'state'}}),
      move({character_id: 2}),
    ],
    basic_cases: [move({target_frame: 65})],
  };
  assert.deepEqual(select(plan, null).map(({index}) => index), [0, 4, 5, 6]);
  assert.deepEqual(select(plan, new Set([2])).map(({index}) => index), [5]);
  assert.deepEqual(select(plan, null, 2).map(({index}) => index), [0, 5]);
});

test('reads options and rejects malformed values', () => {
  const options = readOptions(['m', 'ntsd', 'o', '--characters', '1,2', '--seeds', '3,4', '--verify', '5']);
  assert.deepEqual([...options.characters], [1, 2]);
  assert.deepEqual([options.seeds, options.verify, options.settle], [[3, 4], 5, 300]);
  assert.throws(() => readOptions(['m', 'ntsd']), /Usage/);
  assert.throws(() => readOptions(['m', 'ntsd', 'o', '--seeds', 'x']), /Expected integers/);
  assert.throws(() => readOptions(['m', 'ntsd', 'o', '--what', '1']), /Unknown option/);
  assert.throws(() => readOptions(['m', 'ntsd', 'o', '--every', '0']), /positive/);
});

test('only reports with findings or a full pool are written', () => {
  const clean = {missing: [], unmapped: [], parked: [], frozen: [], looping: [], values: [], residue: [], saturatedTicks: 0};
  assert.equal(interesting(clean), false);
  assert.equal(interesting({...clean, missing: [{id: 1}]}), true);
  assert.equal(interesting({...clean, residue: [{id: 1}]}), true);
  assert.equal(interesting({...clean, saturatedTicks: 3}), true);
});
