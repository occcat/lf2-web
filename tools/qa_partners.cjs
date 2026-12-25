// NTSD uses off-screen body boxes to distinguish a puppet or a clone from an ordinary target.
const fs = require('node:fs');
const {open} = require('./qa_runtime.cjs');
const {simulate, examine} = require('./qa_skills.cjs');

function setup(c) {
  if (c.character_id === 7 && c.source_frame === 102 && c.target_frame === 280) {
    // The original does 100. Its last two blows miss, because it lifts the target off the screen.
    // The port leaves the target where it is on purpose.
    return {kind: 'paired-grab', targetId: 1, targetFrame: 130, damage: 195, original: 100};
  }
  if (c.character_id === 51 && [31, 46].includes(c.target_frame)) {
    return {kind: 'puppet', targetId: 213, targetFrame: c.target_frame === 31 ? 4 : 9, damage: 20};
  }
  if (c.character_id === 51 && c.target_frame === 102) {
    return {kind: 'clone', targetId: 33, targetFrame: 0, damage: 1};
  }
}

async function run() {
  const [file, output] = process.argv.slice(2);
  const {ntsd: plan} = JSON.parse(fs.readFileSync(file, 'utf8'));
  const {Module} = await open('ntsd', true);
  const rows = [];
  for (const [index, entry] of [...plan.cases, ...plan.basic_cases].entries()) {
    const fixture = setup(entry);
    if (!fixture) continue;
    const c = fixture.kind === 'paired-grab'
      ? {...entry, setup: {...entry.setup, grabbed: 1}} : entry;
    for (let repeat = 0; repeat < 5; ++repeat) {
      const result = simulate(Module, c, repeat, 1, 35, fixture);
      const control = simulate(Module, {...c, keys: []}, repeat, 1, 35, fixture);
      const flags = examine(plan, c, result).filter(flag => flag !== 'no-damage');
      const observed = fixture.kind === 'puppet' ? result.auxiliaryDamage : result.damage;
      const baseline = fixture.kind === 'puppet' ? control.auxiliaryDamage : control.damage;
      const confirmed = !flags.length && observed === fixture.damage && baseline === 0 &&
        !control.lost && control.invalid === -1 && (fixture.kind !== 'paired-grab' || result.caught);
      rows.push({index, case_id: c.case_id, repeat, fixture, observed, baseline,
        confirmed: Boolean(confirmed), flags, ...result});
    }
  }
  fs.writeFileSync(output, rows.map(r => JSON.stringify(r) + '\n').join(''), {flag: 'wx'});
  const failed = rows.filter(r => !r.confirmed);
  const known = rows.filter(r => r.confirmed && r.fixture.original != null).length;
  console.log(JSON.stringify({runs: rows.length, failed: failed.length, known}));
  if (!rows.length || failed.length) process.exitCode = 1;
}

run().catch(error => { console.error(error); process.exitCode = 1; });
