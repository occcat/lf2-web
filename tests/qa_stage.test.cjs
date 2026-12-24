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
