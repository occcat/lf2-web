// Additional five-repeat checks for hit consistency, support moves and missing data.
const fs = require('node:fs');
const {once} = require('node:events');
const {finished} = require('node:stream/promises');
const readline = require('node:readline');
const {open} = require('./qa_runtime.cjs');
const {simulate, examine} = require('./qa_skills.cjs');

function missingCase(plan, edge) {
  const direct = plan.characters.find(c => c.id === edge.character_id).direct;
  return {...edge, route: {kind: direct ? 'direct' : 'helper'}, setup: {},
    expected: {timing: [], motion: []}};
}

function needsAlly(plan, c) {
  return c.expected.spawns.some(s => plan.projectile_expectations[s.projectile_profile]
    ?.hitboxes?.some(h => h.kind === 8 && h.injury > 0));
}

async function run() {
  const [file, edition, first, output] = process.argv.slice(2);
  const plan = JSON.parse(fs.readFileSync(file, 'utf8'))[edition];
  const cases = [...plan.cases, ...plan.basic_cases];
  const {Module} = await open(edition, true);
  const lines = readline.createInterface({input: fs.createReadStream(first), crlfDelay: Infinity});
  const hits = new Map();
  for await (const line of lines) {
    const r = JSON.parse(line);
    if (!r.damage || r.flags.length) continue;
    const key = r.index + ':' + r.held;
    if (!hits.has(key)) hits.set(key, {count: 0, index: r.index, held: r.held, distance: r.distance});
    hits.get(key).count++;
  }
  const stream = fs.createWriteStream(output, {flags: 'wx'});
  const totals = {edition};
  async function record(check, index, repeat, distance, held, observed, r) {
    totals[check] ??= {runs: 0, confirmed: 0};
    totals[check].runs++;
    if (observed) totals[check].confirmed++;
    const line = JSON.stringify({check, index, repeat, distance, held, observed, ...r});
    if (!stream.write(line + '\n')) await once(stream, 'drain');
  }
  for (const {index, held, distance, count} of hits.values()) {
    if (count === 5) continue;
    const c = cases[index];
    for (let repeat = 0; repeat < 5; ++repeat) {
      const r = simulate(Module, c, repeat, held, distance);
      const flags = examine(plan, c, r);
      await record('fixed', index, repeat, distance, held, r.damage > 0 && !flags.length, {...r, flags});
    }
  }
  for (const [index, c] of cases.entries()) {
    if (!needsAlly(plan, c)) continue;
    for (let repeat = 0; repeat < 5; ++repeat) {
      const r = simulate(Module, c, repeat, 1, 62, {friendly: true});
      const control = simulate(Module, {...c, keys: []}, repeat, 1, 62, {friendly: true});
      const observed = !r.error && !r.lost && r.invalid === -1 &&
        (r.allyHp > control.allyHp || r.hp > control.hp || !!r.healing);
      await record('ally', index, repeat, 62, 1, observed,
        {...r, baselineAllyHp: control.allyHp, baselineHp: control.hp});
    }
  }
  for (const [index, edge] of plan.invalid_edges.entries()) {
    if (edge.repaired) continue;
    const c = missingCase(plan, edge);
    for (let repeat = 0; repeat < 5; ++repeat) {
      const r = simulate(Module, c, repeat, 1, 62);
      const safe = !r.error && !r.lost && r.invalid === -1 && !r.entries.includes(c.target_frame);
      await record('reject', index, repeat, 62, 1, safe, r);
    }
  }
  stream.end();
  await finished(stream);
  console.log(JSON.stringify(totals));
}

run().catch(error => { console.error(error); process.exitCode = 1; });
