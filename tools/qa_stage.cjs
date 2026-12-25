'use strict';

const assert = require('node:assert/strict');

// Bosses and hidden fighters with armor, strong area attacks, or both.
const candidates = {
  vanilla: [52, 51, 50],
  ver1: [51, 54, 38, 60],
  ver2: [52, 54, 51, 38],
  ver3: [52, 54, 51, 38],
  ntsd: [50, 9, 38, 52],
};

const defaults = {
  edition: 'vanilla',
  starts: [0],
  seeds: [1, 2, 3],
  budget: 250000,
  difficulty: 1,
  assisted: false,
  cpu: true,
  waveGoal: 100,
  audit: false,
  stall: 0,
};

function readOptions(args) {
  const options = { ...defaults };
  for (let i = 0; i < args.length; ++i) {
    const option = args[i];
    if (option === '--assisted') {
      options.assisted = true;
      continue;
    }
    if (option === '--keyboard') {
      options.cpu = false;
      continue;
    }
    if (option === '--audit') {
      options.audit = true;
      continue;
    }
    if (option === '--require-clear') {
      options.requireClear = true;
      continue;
    }
    const value = args[++i];
    assert(value !== undefined, `Missing value for ${option}`);
    switch (option) {
      case '--edition':
        assert(Object.hasOwn(candidates, value), `Unknown edition ${value}`);
        options.edition = value;
        break;
      case '--fighters':
        options.fighters = parseList(value);
        break;
      case '--allies':
        options.allies = parseList(value);
        assert(options.allies.length <= 3, `At most three computers: ${value}`);
        break;
      case '--start':
        options.starts = parseList(value);
        break;
      case '--seeds':
        options.seeds = parseList(value);
        break;
      case '--budget':
        options.budget = parseInteger(value, 1);
        break;
      case '--difficulty':
        options.difficulty = parseInteger(value, -1, 2);
        break;
      case '--wave-goal':
        options.waveGoal = parseInteger(value);
        break;
      case '--stall':
        options.stall = parseInteger(value, 1);
        break;
      case '--stop-after':
        options.stopAfter = parseInteger(value, 1);
        break;
      default:
        throw new Error(`Unknown option ${option}`);
    }
  }
  return options;
}

function parseInteger(value, min = 0, max = Number.MAX_SAFE_INTEGER) {
  assert(/^-?\d+$/.test(value), `Expected integer, received ${value}`);
  const parsed = Number(value);
  assert(Number.isSafeInteger(parsed) && parsed >= min && parsed <= max, `Out of range: ${value}`);
  return parsed;
}

function parseList(value) {
  return value.split(',').map(item => parseInteger(item));
}

function stageDefinitions(Module) {
  const sections = {};
  for (let stage = 0; stage < 60; ++stage) {
    const phases = Module._lf2_qa_stage_phase_count(stage);
    if (phases > 0) sections[stage] = phases;
  }
  return sections;
}

function run(Module, character, seed, options, sections) {
  const { start, allies } = options;
  if (allies) Module._lf2_qa_stage_allies(...[0, 1, 2].map(i => allies[i] ?? -1));
  const startResult = Module._lf2_qa_stage_start(
    character.id, start, options.difficulty, seed, +options.assisted, +options.cpu,
    start === 50 ? options.waveGoal : 0,
  );
  if (startResult === -1) return unplayable(character, seed, options);
  assert.equal(startResult, 1, `Failed to start section ${start} with ${character.name} (${character.id})`);

  if (options.audit) Module._qa_audit_begin();
  const events = [];
  const completed = [];
  const boards = [];
  const started = performance.now();
  let snapshot = { ticks: 0, status: 'running' };
  while (snapshot.ticks < options.budget && snapshot.status === 'running') {
    const budget = Math.min(1000, options.budget - snapshot.ticks);
    const ptr = Module._lf2_qa_stage_advance(budget, options.stopAfter ?? 0);
    snapshot = JSON.parse(Module.UTF8ToString(ptr));
    if (allies) boards.push(...snapshot.boards);
    for (const event of snapshot.events) {
      events.push(event);
      if (event.fromStage !== event.stage) {
        completed.push(event.fromStage);
        process.stderr.write(`${options.edition} ${character.name} #${seed} cleared ${event.fromStage} @${event.tick}\n`);
      }
    }
    // A phase that never ends would only burn the rest of the budget.
    if (options.stall && snapshot.status === 'running' && snapshot.phaseTicks >= options.stall) snapshot.status = 'stalled';
  }
  delete snapshot.events;
  if (snapshot.status === 'running') snapshot.status = 'tick-budget';
  if (snapshot.status === 'cleared') completed.push(snapshot.stage);
  const missing = Object.keys(sections).map(Number)
    .filter(stage => stage !== 50 && stage >= start && !completed.includes(stage));
  return {
    edition: options.edition,
    character: { id: character.id, name: character.name, nameZh: character.nameZh },
    seed, start, assisted: options.assisted, difficulty: options.difficulty, ...(allies && { allies }),
    ...snapshot, completed, missing, ...(allies && { boards }), events, ms: Math.round(performance.now() - started),
    ...(options.audit && { audit: JSON.parse(Module.UTF8ToString(Module._qa_audit_report())) }),
  };
}

function unplayed(character, seed, options, status, error) {
  return {
    edition: options.edition,
    character: { id: character.id, name: character.name, nameZh: character.nameZh },
    seed, start: options.start, assisted: options.assisted, difficulty: options.difficulty,
    ...(options.allies && { allies: options.allies }), status, error, ticks: 0, completed: [], missing: [], events: [],
  };
}

// The engine leaves templates and summons out of the character menu.
const unplayable = (character, seed, options) =>
  unplayed(character, seed, options, 'not-selectable', 'Not in the character menu');

// One broken match must not hide the results of the others in the same batch.
const failure = (character, seed, options, error) => unplayed(
  character, seed, options, error instanceof assert.AssertionError ? 'start-failed' : 'trap', String(error?.message ?? error));

async function main() {
  const options = readOptions(process.argv.slice(2));
  const { open } = require('./qa_runtime.cjs');
  let { Module, manifest } = await open(options.edition);
  const sections = stageDefinitions(Module);
  for (const start of options.starts) {
    assert(Object.hasOwn(sections, start) || start === 50, `Missing section ${start}`);
  }
  console.log(JSON.stringify({ edition: options.edition, sections, options }));
  for (const id of options.fighters ?? candidates[options.edition]) {
    const character = manifest.characters.find(person => person.id === id);
    assert(character, `Unknown character ${id} in ${options.edition}`);
    for (const start of options.starts) {
      for (const seed of options.seeds) {
        let result;
        try {
          result = run(Module, character, seed, { ...options, start }, sections);
        } catch (error) {
          result = failure(character, seed, { ...options, start }, error);
          console.log(JSON.stringify(result));
          console.error(error);
          process.exitCode = 1;
          // A trap leaves the instance unusable.
          ({ Module } = await open(options.edition));
          continue;
        }
        console.log(JSON.stringify(result));
        if (result.status === 'not-selectable') {
          if (options.requireClear) process.exitCode = 1;
          process.stderr.write(`${options.edition} ${character.name} (${character.id}) is not in the character menu\n`);
          continue;
        }
        process.stderr.write(
          `${options.edition} ${character.name} #${seed} from ${start}: ${result.status} at ${result.stage}:${result.phase}, ` +
          `HP ${result.hp}, ${result.ticks} ticks, ${result.ms} ms\n`,
        );
        const goalReached = ['wave-goal', 'section-goal', 'finale'].includes(result.status) ||
          (result.status === 'cleared' && result.missing.length === 0);
        if (options.requireClear && !goalReached) process.exitCode = 1;
      }
    }
  }
}

module.exports = {readOptions, run};
if (require.main === module) main().catch(error => { console.error(error); process.exitCode = 1; });
