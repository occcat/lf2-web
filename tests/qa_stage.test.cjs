const assert = require('node:assert/strict');
const test = require('node:test');
const {readOptions, run} = require('../tools/qa_stage.cjs');

// A module that never leaves the first phase, like a stage whose last enemy cannot be hit.
function stuckModule() {
  let ticks = 0;
  return {
    _lf2_qa_stage_start: () => { ticks = 0; return 1; },
    _lf2_qa_stage_advance: budget => { ticks += budget; return 0; },
    UTF8ToString: () => JSON.stringify({status: 'running', ticks, stage: 0, phase: 0, phaseTicks: ticks, events: []}),
  };
}

const play = args => run(stuckModule(), {id: 1, name: 'N'}, 1, {...readOptions(args), start: 0}, {0: 1});

test('a phase that never ends uses the whole budget by default', () => {
  const result = play(['--budget', '4500']);
  assert.deepEqual([result.status, result.ticks], ['tick-budget', 4500]);
});

test('a character missing from the menu is reported instead of failing', () => {
  const Module = {...stuckModule(), _lf2_qa_stage_start: () => -1};
  const result = run(Module, {id: 99, name: '???'}, 1, {...readOptions([]), start: 0}, {0: 1});
  assert.deepEqual([result.status, result.ticks, result.completed], ['not-selectable', 0, []]);
});

test('--stall gives up on a phase early', () => {
  const result = play(['--budget', '4500', '--stall', '2000']);
  assert.deepEqual([result.status, result.ticks], ['stalled', 2000]);
  assert.throws(() => readOptions(['--stall', '0']), /Out of range/);
});

test('--allies seats computers for every match and gathers the score boards', () => {
  const seated = [];
  let calls = 0;
  const Module = {
    ...stuckModule(),
    _lf2_qa_stage_allies: (...ids) => seated.push(ids),
    UTF8ToString: () => JSON.stringify({
      status: ++calls < 3 ? 'running' : 'defeat', ticks: calls * 1000, stage: 0, phase: 0, phaseTicks: 0,
      events: [], team: [{seat: 0}, {seat: 1}], boards: calls === 3 ? [{tick: 2900}] : [],
    }),
  };
  const options = {...readOptions(['--allies', '7,8']), start: 0};
  const result = run(Module, {id: 1, name: 'N'}, 1, options, {0: 1});
  assert.deepEqual(seated, [[7, 8, -1]]);
  assert.deepEqual([result.status, result.allies, result.boards], ['defeat', [7, 8], [{tick: 2900}]]);
  assert.throws(() => readOptions(['--allies', '1,2,3,4']), /At most three/);
});

test('without --allies a run has nothing to say about a team', () => {
  const result = play(['--budget', '1000']);
  assert.ok(!('allies' in result) && !('boards' in result));
});
