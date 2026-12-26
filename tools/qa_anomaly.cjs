// Usage: node tools/qa_anomaly.cjs matrix.json vanilla output.jsonl [--characters 1,2] [--seeds 1] [--settle 300] [--every 1] [--verify 20]
// Replays each sandbox move with the engine auditor on, then lets the arena settle so leftovers show up.
'use strict';

const fs = require('node:fs');
const {once} = require('node:events');
const {finished} = require('node:stream/promises');
const {simulate} = require('./qa_skills.cjs');

const DISTANCE = 62;
const FINDINGS = ['missing', 'unmapped', 'parked', 'frozen', 'looping', 'values', 'residue'];

function readOptions(args) {
  const [matrix, edition, output, ...rest] = args;
  if (!output) throw new Error('Usage: node tools/qa_anomaly.cjs matrix.json edition output.jsonl [options]');
  const options = {matrix, edition, output, characters: null, seeds: [1], settle: 300, every: 1, verify: 0};
  for (let i = 0; i < rest.length; i += 2) {
    const [name, value] = [rest[i], rest[i + 1]];
    if (!/^\d+(,\d+)*$/.test(value ?? '')) throw new Error(`Expected integers after ${name}`);
    const numbers = value.split(',').map(Number);
    if (name === '--characters') options.characters = new Set(numbers);
    else if (name === '--seeds') options.seeds = numbers;
    else if (name === '--settle') [options.settle] = numbers;
    else if (name === '--every') [options.every] = numbers;
    else if (name === '--verify') [options.verify] = numbers;
    else throw new Error('Unknown option ' + name);
  }
  if (options.every < 1) throw new Error('--every must be positive');
  return options;
}

// Mirrored and copied routes run the same frames, so one facing of each distinct move is enough here.
function select(plan, characters, every = 1) {
  const seen = new Set();
  const chosen = [];
  for (const [index, c] of [...plan.cases, ...(plan.basic_cases || [])].entries()) {
    if (characters && !characters.has(c.character_id)) continue;
    const kind = c.route.mechanism || c.route.kind;
    if (c.facing !== 'right' || kind === 'copy' || kind === 'recopy') continue;
    const key = [c.character_id, kind, c.source_frame, c.keys.join('+'), c.target_frame,
      c.setup.state, c.setup.grabbed].join(':');
    if (seen.has(key)) continue;
    seen.add(key);
    chosen.push({index, c});
  }
  return chosen.filter((_, i) => i % every === 0);
}

function holds(c) {
  return c.expected.sustained.length || c.expected.end === 'loop' ? [1, 42] : [1];
}

// Residue that is still flying or fading is normal; only keep what the settling period did not clear.
function interesting(report) {
  return FINDINGS.some(name => report[name]?.length) || report.saturatedTicks > 0;
}

function audit(Module, c, seed, held, settle) {
  Module._qa_audit_begin();
  const result = simulate(Module, c, seed, held, DISTANCE);
  if (result.error) return {result, report: null};
  Module._qa_ticks(settle);
  return {result, report: JSON.parse(Module.UTF8ToString(Module._qa_audit_report()))};
}

async function run() {
  const options = readOptions(process.argv.slice(2));
  const plan = JSON.parse(fs.readFileSync(options.matrix, 'utf8'))[options.edition];
  if (!plan) throw new Error('Unknown edition ' + options.edition);
  const {open} = require('./qa_runtime.cjs');
  let {Module} = await open(options.edition, true);
  const stream = fs.createWriteStream(options.output, {flags: 'wx'});
  const write = async row => {
    if (!stream.write(JSON.stringify(row) + '\n')) await once(stream, 'drain');
  };
  const totals = new Map();
  let runs = 0;
  const started = Date.now();
  for (const {index, c} of select(plan, options.characters, options.every)) {
    const id = c.character_id;
    if (!totals.has(id)) totals.set(id, {cases: 0, runs: 0, flagged: 0, errors: 0, traps: 0, peak: 0,
      verified: 0, diverged: 0});
    const total = totals.get(id);
    total.cases++;
    for (const held of holds(c)) {
      for (const seed of options.seeds) {
        const row = {edition: options.edition, character: id, index, case_id: c.case_id, seed, held};
        total.runs++;
        try {
          const attempt = () => audit(Module, c, seed, held, options.settle);
          const first = attempt();
          const {result, report} = first;
          if (options.verify && runs++ % options.verify === 0) {
            // The second run starts from whatever the first one left behind, so it also catches leaked state.
            const again = attempt();
            total.verified++;
            if (JSON.stringify(first) !== JSON.stringify(again)) {
              total.diverged++;
              await write({...row, diverged: [first, again]});
            }
          }
          if (!report) {
            total.errors++;
            await write({...row, error: result.error});
            continue;
          }
          total.peak = Math.max(total.peak, report.peak);
          const flagged = interesting(report);
          if (flagged) total.flagged++;
          if (flagged || result.invalid !== -1 || result.lost) {
            await write({...row, invalid: result.invalid, lost: result.lost, report});
          }
        } catch (error) {
          // A trap leaves the instance unusable, so record it and continue on a fresh one.
          total.traps++;
          await write({...row, trap: String(error.message || error)});
          ({Module} = await open(options.edition, true));
        }
      }
    }
  }
  await write({edition: options.edition, summary: Object.fromEntries(totals), settle: options.settle,
    seeds: options.seeds});
  stream.end();
  await finished(stream);
  const sum = field => [...totals.values()].reduce((all, t) => all + t[field], 0);
  console.log(JSON.stringify({edition: options.edition, characters: totals.size, cases: sum('cases'),
    runs: sum('runs'), flagged: sum('flagged'), traps: sum('traps'),
    verified: sum('verified'), diverged: sum('diverged'), ms: Date.now() - started}));
}

module.exports = {interesting, readOptions, select};
if (require.main === module) run().catch(error => { console.error(error); process.exitCode = 1; });
