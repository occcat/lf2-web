const assert = require('node:assert/strict');
const test = require('node:test');
const {candidates, groupFirstPass, placements, replay} = require('../tools/qa_geometry.cjs');

const hit = {frame: 30, kind: 0, injury: 15, w: 20, h: 30};
const plan = {
  projectile_expectations: {
    '100:0': {hitboxes: [], spawns: [{oid: 200, projectile_profile: '200:0'}]},
    '200:0': {hitboxes: [hit], spawns: []},
  },
};

function move(expected) {
  return {
    case_id: 'example', target_frame: 30, keys: ['attack'], setup: {grounded: true},
    expected: {hitboxes: [], spawns: [], damage: [], ...expected},
  };
}

function firstPass(index, changes = {}, repeats = 5) {
  return [33, 62, 115, 25, 175].slice(0, repeats).map((distance, repeat) => JSON.stringify({
    index, repeat, held: 1, distance, damage: 0, invalid: -1, lost: 0,
    entries: [30], frames: [30], spawned: [], flags: ['no-damage'], ...changes,
  }));
}

test('requires a full valid zero-damage first pass and a damaging interaction', async () => {
  const cases = [
    move({hitboxes: [hit]}),
    move({hitboxes: [hit]}),
    move({hitboxes: [hit]}),
    move({hitboxes: [
      {...hit, kind: 5}, {...hit, kind: 8}, {...hit, effect: 4}, {...hit, w: 0},
      {...hit, y: -9848643544945},
    ]}),
    move({hitboxes: [hit]}),
  ];
  const lines = [
    ...firstPass(0),
    ...firstPass(1, {}, 4),
    ...firstPass(2),
    ...firstPass(2, {held: 42, damage: 15}),
    ...firstPass(3),
    ...firstPass(4, {flags: ['input']}),
  ];
  const grouped = await groupFirstPass(cases, lines);
  assert.deepEqual([...candidates(plan, cases, grouped)].map(c => c.index), [0]);
});

test('uses observed projectile ancestry to propose a longer placement', async () => {
  const c = move({spawns: [{frame: 30, oid: 100, x: 850, projectile_profile: '100:0'}]});
  const cases = [c, c];
  const grouped = await groupFirstPass(cases, [
    ...firstPass(0, {spawned: [100]}),
    ...firstPass(1, {spawned: [100, 200]}),
  ]);
  const [item, ...others] = [...candidates(plan, cases, grouped)];
  assert.equal(item.index, 1);
  assert.equal(others.length, 0);
  const probes = placements(c, item.hold, item.evidence);
  assert.ok(probes.length <= 35);
  assert.equal(probes[0].distance, 810);
  assert.equal(probes[0].playerX, 64);
  assert.ok(probes.some(p => p.targetZ === -44));
  assert.ok(probes.some(p => p.targetY === -300));
  assert.ok(probes.every(p => p.targetY !== 0 || p.targetZ !== 0 || p.playerY !== 0 ||
    !item.hold.distances.has(p.distance)));
});

test('uses the observed attack alternative of a basic case', async () => {
  const c = move({});
  c.target_alternatives = {
    40: {hitboxes: [{...hit, frame: 40}], spawns: [], damage: []},
    41: {hitboxes: [{...hit, frame: 41, kind: 5}], spawns: [], damage: []},
  };
  const cases = [c, c];
  const grouped = await groupFirstPass(cases, [
    ...firstPass(0, {entries: [], frames: [40]}),
    ...firstPass(1, {entries: [], frames: [41]}),
  ]);
  const [item, ...others] = [...candidates(plan, cases, grouped)];
  assert.equal(item.index, 0);
  assert.deepEqual(item.evidence.hitFrames, [40]);
  assert.equal(others.length, 0);
});

test('retains falling-target probes within the trial budget for a delayed projectile', async () => {
  const delayedPlan = {projectile_expectations: {
    '100:1': {
      hitboxes: [{...hit, frame: 4}], spawns: [],
      timing: [[1, 12], [2, 9], [4, 2]], motion: [{frame: 1, dvy: -5}],
    },
  }};
  const c = move({
    timing: [[29, 10], [30, 2]],
    spawns: [{frame: 30, oid: 100, x: 40, projectile_profile: '100:1'}],
  });
  const grouped = await groupFirstPass([c], firstPass(0, {spawned: [100]}));
  const [item] = [...candidates(delayedPlan, [c], grouped)];
  assert.equal(item.evidence.projectileDelay, 31);
  const probes = placements(c, item.hold, item.evidence);
  assert.ok(probes.length <= 35);
  assert.ok(probes.some(p => p.targetY < -1000));
});

test('runs five seeds at the first placement where the requested move deals damage', async () => {
  const c = move({hitboxes: [hit]});
  const grouped = await groupFirstPass([c], firstPass(0));
  const [item] = [...candidates(plan, [c], grouped)];
  const records = [];
  const result = await replay(plan, {}, item, async line => records.push(line),
    (_module, _case, _repeat, _held, distance, {targetY}) => ({
      damage: targetY === -30 && distance === 25 ? 15 : 0,
      invalid: -1, lost: 0, frames: [30], entries: [30],
    }),
    () => []);
  const matched = records.filter(record => record.matched);
  assert.equal(result.hits, 5);
  assert.equal(result.runs, records.length);
  assert.deepEqual(matched.map(record => record.repeat), [0, 1, 2, 3, 4]);
  assert.ok(matched.every(record => record.distance === 25 && record.targetY === -30));
});
