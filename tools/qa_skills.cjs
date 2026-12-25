// Usage: node tools/qa_skills.cjs matrix.json vanilla output.jsonl
const fs = require('node:fs');
const {open} = require('./qa_runtime.cjs');
const key = { attack: 'J', jump: 'K', defend: 'L', right: 'D', left: 'A', up: 'W', down: 'S' };
const kinds = { direct: 0, state: 1, fusion: 2, copy: 3, recopy: 4, helper: 5 };

function simulate(Module, c, repeat, held, distance, opts = {}) {
  const kind = c.route.mechanism || c.route.kind;
  if (!(kind in kinds) || c.keys.some(k => !(k in key))) throw new Error('Unknown input or form');
  const duration = c.expected.timing.reduce((t, [,wait]) => t + wait, 0);
  const limit = Math.min(360, Math.max(90, held + 40, duration + 52));
  const descending = c.expected.motion[0]?.frame === c.target_frame && c.expected.motion[0].dvy > 0;
  const params = [c.character_id, kinds[kind], c.route.source_id ?? c.character_id,
    c.route.trigger_frame ?? -1, c.route.partner_id ?? -1, c.source_frame,
    Number(c.facing === 'left'), opts.playerY ?? (c.setup.grounded === false || descending ? -55 : 0), c.setup.grabbed || 0,
    opts.targetY ?? 0, opts.targetZ ?? 0, c.setup.can_hit_flag || 0, Number(!!c.setup.moving), Number(!!opts.friendly),
    c.keys.map(k => key[k]).join(''), held, distance, 23 * repeat, limit, opts.playerX ?? 0, opts.targetId ?? 1, opts.targetFrame ?? 0];
  return JSON.parse(Module.ccall('qa_skill', 'string', params.map(v => typeof v), params));
}

// A frame without a wait is over in the tick a key leads to it, so only the one after it is seen.
function passed(expected, result) {
  return expected.timing[0]?.[1] === 1 && expected.frames.length > 1 && expected.frames[1] === result.frames[0];
}

// A move that is this one frame leaves nothing behind that would tell whether the key did it.
function unseen(expected) {
  return expected.timing[0]?.[1] === 1 && expected.frames.length === 1;
}

function examine(plan, c, result) {
  if (result.error) return [result.error];
  const flags = [];
  if (result.lost) flags.push('participant-lost');
  if (result.invalid !== -1) flags.push('invalid-frame');
  let expected = c.expected;
  let first = expected.on_command?.target_frame ?? c.target_frame;
  if (expected.on_command?.kind === 'copy_revert') {
    if (result.final !== 5) flags.push('copy-revert');
    return flags;
  }
  if (c.target_alternatives) {
    const options = Object.keys(c.target_alternatives).map(Number);
    const found = [...result.entries, ...result.frames].find(frame => options.includes(frame)) ??
      options.find(frame => passed(c.target_alternatives[frame], result)) ??
      options.find(frame => unseen(c.target_alternatives[frame]));
    if (found == null) flags.push('input');
    else [first, expected] = [found, c.target_alternatives[found]];
  } else if (c.keys.length && !result.entries.includes(first)) {
    flags.push('input');
  }
  if (expected.on_command?.kind === 'hit_overrides_cpoint') return flags;
  if (c.mechanism === 'hit' && expected.mp > 0 && result.mp < expected.mp % 1000) flags.push('cost');
  if (expected.end === 'invisibility' && !result.invisible) flags.push('invisibility');
  if (expected.end === 'missing') flags.push('broken-chain');
  const observed = new Set([...result.frames, ...result.entries]);
  const active = item => observed.has(item.frame);
  // The first frame is entered by a key or set from outside, and then its own opoint never fires.
  const due = expected.spawns.filter(s => active(s) && s.frame !== first);
  if (due.some(s => !result.spawned.includes(s.oid))) flags.push('spawn');
  if (expected.effects.some(e => active(e) && e.character_id != null && result.final !== e.character_id)) {
    flags.push('transform');
  }
  if (expected.motion.some(m => active(m) && (m.dvx || m.dvy) && Math.abs(m.dvx) !== 550 &&
      Math.abs(m.dvy) !== 550) && !(result.dx || result.dy)) flags.push('motion');
  const damaging = expected.damage.some(active) || expected.spawns.some(s =>
    result.spawned.includes(s.oid) && plan.projectile_expectations[s.projectile_profile]?.damage?.length);
  if (damaging && !result.damage) flags.push('no-damage');
  return flags;
}

async function run() {
  const [file, edition, output] = process.argv.slice(2);
  const plan = JSON.parse(fs.readFileSync(file, 'utf8'))[edition];
  const {Module} = await open(edition, true);
  const stream = fs.createWriteStream(output, {flags: 'wx'});
  const totals = {};
  const start = Date.now();
  let runs = 0;
  const cases = [...plan.cases, ...(plan.basic_cases || [])];
  for (const [index, c] of cases.entries()) {
    const holds = c.expected.sustained.length || c.expected.end === 'loop' ? [1, 42] : [1];
    for (const held of holds) {
      for (const [repeat, distance] of [33, 62, 115, 25, 175].entries()) {
        const result = simulate(Module, c, repeat, held, distance);
        const flags = examine(plan, c, result);
        for (const flag of flags) totals[flag] = (totals[flag] || 0) + 1;
        const line = JSON.stringify({index, repeat, distance, held, flags, ...result});
        if (!stream.write(line + '\n')) await new Promise(resolve => stream.once('drain', resolve));
        runs++;
      }
    }
    if (index % 500 === 0) console.error(edition, index, runs, Date.now() - start, totals);
  }
  stream.end();
  await require('node:stream/promises').finished(stream);
  console.log(JSON.stringify({edition, cases: cases.length, runs, ms: Date.now() - start, totals}));
}

module.exports = {simulate, examine};
if (require.main === module) run().catch(error => { console.error(error); process.exitCode = 1; });
