// Usage: node tests/qa_rudolf.cjs matrix.json [vanilla|ver1|ver2|ver3]
'use strict';

const assert = require('node:assert/strict');
const fs = require('node:fs');
const {open} = require('../tools/qa_runtime.cjs');
const {simulate} = require('../tools/qa_skills.cjs');

function fighter(Module) {
  const state = JSON.parse(Module.ccall('lf2_web_get_state_json', 'string', [], []));
  return state.fighters.find(f => f.slot === 0);
}

function verifyUnusedCopy(Module) {
  Module._lf2_web_quick_vs(5, 1, 2);
  Module._qa_ticks(8);
  assert.equal(fighter(Module)?.id, 5);
  const combination = ['L', 'K', 'J'].map(key => key.charCodeAt(0));
  for (const key of combination) Module._lf2_web_send_vk(key, 1);
  Module._qa_ticks(1);
  for (const key of combination) Module._lf2_web_send_vk(key, 0);

  for (let tick = 0; tick < 45; ++tick) {
    const player = fighter(Module);
    assert.equal(player?.id, 5, `changed forms before recording a target at tick ${tick}`);
    Module._qa_ticks(1);
  }
}

function verifyRecordedCopy(Module, plan, mode, targetId, sourceFrame, command) {
  const sample = plan.cases.find(c => c.character_id === targetId && c.route.mechanism === mode &&
    c.route.source_id === 5 && c.source_frame === sourceFrame && c.command === command &&
    c.facing === 'right');
  assert(sample, `missing ${mode} case for character ${targetId}`);
  const result = simulate(Module, sample, 0, 1, 35);
  assert.equal(result.error, undefined, `${mode} setup failed`);
  assert.equal(result.invalid, -1);
  assert.equal(result.lost, 0);
  assert.equal(result.final, targetId, `${mode} failed to preserve the recorded character`);
  assert(result.entries.includes(sample.target_frame), `${mode} lost the recorded character's skill`);
}

async function main() {
  const [matrixPath, edition] = process.argv.slice(2);
  const matrix = JSON.parse(fs.readFileSync(matrixPath, 'utf8'));
  for (const name of edition ? [edition] : ['vanilla', 'ver1', 'ver2', 'ver3']) {
    const {Module} = await open(name, true);
    verifyUnusedCopy(Module);
    for (const mode of ['copy', 'recopy']) {
      verifyRecordedCopy(Module, matrix[name], mode, 1, 0, 'Fa');
      verifyRecordedCopy(Module, matrix[name], mode, 0, 121, 'a');
    }
    console.log(`${name}: unused copy, first copy and recopy into characters 0 and 1 passed`);
  }
}

main().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
