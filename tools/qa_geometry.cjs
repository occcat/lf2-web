// Usage: node tools/qa_geometry.cjs matrix.json vanilla first.jsonl extra.jsonl
const fs = require('node:fs');
const readline = require('node:readline');
const {once} = require('node:events');
const {finished} = require('node:stream/promises');
const {open} = require('./qa_runtime.cjs');
const {simulate, examine} = require('./qa_skills.cjs');

const REPEATS = 5;
const MAX_PLACEMENTS = 35;

function reachedTarget(c, run) {
  if (run.error || run.lost || run.invalid !== -1 || run.flags.includes('input')) return false;
  if (!c.keys.length) return true;
  if (c.target_alternatives) return run.frames.some(frame => c.target_alternatives[frame]);
  return run.entries.includes(c.expected.on_command?.target_frame ?? c.target_frame);
}

async function groupFirstPass(cases, lines) {
  const grouped = new Map();
  for await (const line of lines) {
    if (!line) continue;
    const run = JSON.parse(line);
    const c = cases[run.index];
    if (!c) throw new Error('Unknown case index in first pass: ' + run.index);
    if (!reachedTarget(c, run)) continue;
    if (!grouped.has(run.index)) grouped.set(run.index, {damage: false, holds: new Map()});
    const group = grouped.get(run.index);
    if (run.damage > 0) {
      group.damage = true;
      continue;
    }
    if (!group.holds.has(run.held)) {
      group.holds.set(run.held, {
        repeats: new Set(), distances: new Set(), frames: new Set(), spawned: new Set(),
      });
    }
    const hold = group.holds.get(run.held);
    hold.repeats.add(run.repeat);
    hold.distances.add(run.distance);
    for (const frame of [...run.frames, ...run.entries]) hold.frames.add(frame);
    for (const id of run.spawned) hold.spawned.add(id);
  }
  return grouped;
}

function directDamage(box) {
  // Mod script signals use remote or zero-area ITRs that cannot contact a
  // normal fighter. Weapons, healing, reflections and status use other checks.
  if (Math.abs(box.x ?? 0) >= 10000 || Math.abs(box.y ?? 0) >= 10000) return false;
  return box.injury > 0 && box.w > 0 && box.h > 0 &&
    ((box.kind === 0 && box.effect !== 4) || box.kind === 9 || box.kind === 16);
}

function projectileCanDamage(plan, key, spawned, visited = new Set()) {
  if (visited.has(key)) return false;
  visited.add(key);
  const profile = plan.projectile_expectations[key];
  if (!profile) return false;
  return profile.hitboxes.some(directDamage) || profile.spawns.some(spawn =>
    spawned.has(spawn.oid) && projectileCanDamage(plan, spawn.projectile_profile, spawned, visited));
}

function elapsedBefore(timing, frames) {
  let elapsed = 0;
  for (const [frame, wait] of timing) {
    if (frames.has(frame)) return elapsed;
    elapsed += wait;
  }
  return 0;
}

function damageEvidence(plan, c, hold) {
  const expectations = c.target_alternatives
    ? Object.entries(c.target_alternatives).filter(([frame]) => hold.frames.has(Number(frame))).map(([, e]) => e)
    : [c.expected];
  const hitboxes = expectations.flatMap(e => e.hitboxes.filter(directDamage));
  const projectiles = expectations.flatMap(e => e.spawns.filter(spawn =>
    hold.frames.has(spawn.frame) && hold.spawned.has(spawn.oid) &&
    projectileCanDamage(plan, spawn.projectile_profile, hold.spawned)));
  const grabs = expectations.flatMap(e => e.damage.filter(d => hold.frames.has(d.frame) &&
    (d.mechanism === 'injury' || d.mechanism === 'throwinjury')));
  if (!hitboxes.length && !projectiles.length && !grabs.length) return null;
  return {
    hitFrames: [...new Set(hitboxes.map(box => box.frame))],
    projectileProfiles: [...new Set(projectiles.map(spawn => spawn.projectile_profile))],
    grabFrames: [...new Set(grabs.map(grab => grab.frame))],
    projectileDelay: projectiles.reduce((delay, spawn) => {
      const profile = plan.projectile_expectations[spawn.projectile_profile];
      if (!profile.motion?.some(m => m.dvy < 0)) return delay;
      const hits = new Set(profile.hitboxes.filter(directDamage).map(box => box.frame));
      if (hits.size === 0) return delay;
      const source = expectations.find(e => e.spawns.includes(spawn));
      const beforeSpawn = elapsedBefore(source.timing, new Set([spawn.frame]));
      return Math.max(delay, beforeSpawn + elapsedBefore(profile.timing, hits));
    }, 0),
    // The matrix has local coordinates, not frame origins. This estimate only
    // prioritizes probes; real collision geometry still decides the outcome.
    horizontalHint: projectiles.length ? projectiles.reduce((offset, spawn) => {
      const candidate = Math.round((spawn.x - 40) / 10) * 10;
      return Math.abs(candidate) > Math.abs(offset) ? candidate : offset;
    }, 0) : 0,
  };
}

function placements(c, hold, evidence) {
  const firstMotion = c.expected.motion?.[0];
  const descending = firstMotion?.frame === c.target_frame && firstMotion.dvy > 0;
  const playerY = c.setup.grounded === false || descending ? -55 : 0;
  const alternateY = playerY === 0 ? -25 : 0;
  const preferred = evidence.horizontalHint || 25;
  const projectile = evidence.projectileProfiles.length > 0;
  const probes = new Map();
  const add = (distance, y = playerY, targetY = 0, targetZ = 0) => {
    // Spawn near the wall behind the attacker to leave room for distant targets.
    const playerX = distance > 350 ? 64 : undefined;
    if (playerX === undefined && y === playerY && targetY === 0 && targetZ === 0 &&
        hold.distances.has(distance)) return;
    const placement = {distance, playerX, playerY: y, targetY, targetZ};
    probes.set([distance, y, targetY, targetZ].join(','), placement);
  };

  // Cover close contact, both sides, and impact points that may lie far ahead.
  for (const distance of [preferred, preferred - 35, preferred + 35, 10, -50, 230, 285, projectile ? 450 : 350]) {
    add(distance);
  }
  if (projectile && evidence.horizontalHint === 0) add(-65);
  if (playerY < 0) {
    // Beginning a jump attack slightly earlier can keep its first ITR active
    // before landing replaces the attack frame.
    add(25, -80);
    add(75, -80);
  }
  // The first pass cannot reach hitboxes above a standing target.
  for (const [targetY, thirdDistance] of [[-30, -65], [-60, 160], [-100, 25], [-160, 25], [-300, 25]]) {
    for (const distance of [preferred, 115, thirdDistance]) add(distance, playerY, targetY);
  }
  for (const distance of [preferred, 25, 62, 115]) add(distance, alternateY);
  for (const targetZ of [-44, 44]) {
    add(preferred, playerY, 0, targetZ);
    add(-65, playerY, 0, targetZ);
  }
  if (projectile) {
    // Travelling projectiles can enter a separate depth lane before activation.
    for (const targetZ of [-75, 75]) add(preferred, playerY, 0, targetZ);
  }
  if (playerY === 0) add(25, -55);
  if (projectile) {
    add(-65, playerY, -400);
    add(preferred, playerY, -400);
  }
  const delayed = [];
  if (evidence.projectileDelay >= 24) {
    // Sample the collision during a long projectile's descent. The test
    // target falls under 1.7 units/tick² from its initial height.
    const distances = evidence.projectileDelay >= 50 ? [-115, 270] : [160, 210];
    for (const elapsed of [evidence.projectileDelay + 7, evidence.projectileDelay + 10]) {
      const targetY = -Math.round((0.85 * elapsed * (elapsed - 1) + 300) / 50) * 50;
      for (const distance of distances) delayed.push({distance, playerY, targetY, targetZ: 0});
    }
  }
  return [...probes.values()].slice(0, MAX_PLACEMENTS - delayed.length).concat(delayed);
}

function* candidates(plan, cases, grouped) {
  for (const [index, group] of grouped) {
    if (group.damage) continue;
    const c = cases[index];
    let best = null;
    let bestScore = -1;
    for (const [held, hold] of group.holds) {
      if (hold.repeats.size !== REPEATS) continue;
      const evidence = damageEvidence(plan, c, hold);
      if (!evidence) continue;
      const score = evidence.hitFrames.filter(frame => hold.frames.has(frame)).length +
        evidence.projectileProfiles.length + evidence.grabFrames.length;
      if (score > bestScore || (score === bestScore && held < best.held)) {
        best = {index, c, held, evidence, hold};
        bestScore = score;
      }
    }
    if (best) yield best;
  }
}

async function replay(plan, Module, item, write, simulateCase = simulate, examineCase = examine) {
  const {index, c, held, evidence, hold} = item;
  let probes = 0;
  let hits = 0;
  let selected = null;
  async function record(repeat, placement) {
    const {distance, ...opts} = placement;
    const result = simulateCase(Module, c, repeat, held, distance, opts);
    const flags = examineCase(plan, c, result);
    const matched = result.damage > 0 && reachedTarget(c, {...result, flags});
    await write({index, case_id: c.case_id, repeat, held, ...placement, evidence, flags, matched, ...result});
    return matched;
  }
  for (const placement of placements(c, hold, evidence)) {
    probes++;
    if (await record(0, placement)) {
      selected = placement;
      hits++;
      break;
    }
  }
  if (selected) {
    for (let repeat = 1; repeat < REPEATS; repeat++) {
      if (await record(repeat, selected)) hits++;
    }
  }
  return {probes, hits, runs: probes + (selected ? REPEATS - 1 : 0)};
}

async function run() {
  const [matrix, edition, first, output] = process.argv.slice(2);
  if (!output) throw new Error('Usage: node tools/qa_geometry.cjs matrix.json edition first.jsonl extra.jsonl');
  const plan = JSON.parse(fs.readFileSync(matrix, 'utf8'))[edition];
  if (!plan) throw new Error('Unknown edition: ' + edition);
  const cases = [...plan.cases, ...(plan.basic_cases || [])];
  const lines = readline.createInterface({input: fs.createReadStream(first), crlfDelay: Infinity});
  const grouped = await groupFirstPass(cases, lines);
  const stream = fs.createWriteStream(output, {flags: 'wx'});
  const done = finished(stream);
  // Observe an early file error while the WASM module is loading.
  done.catch(() => {});
  await once(stream, 'open');
  const start = Date.now();
  const summary = {edition, candidates: 0, matched: 0, confirmed: 0, runs: 0, unverified: 0};
  try {
    const {Module} = await open(edition, true);
    for (const item of candidates(plan, cases, grouped)) {
      const result = await replay(plan, Module, item, async record => {
        if (!stream.write(JSON.stringify(record) + '\n')) await once(stream, 'drain');
      });
      summary.candidates++;
      summary.runs += result.runs;
      if (result.hits > 0) summary.matched++;
      if (result.hits === REPEATS) summary.confirmed++;
      if (result.hits === 0) summary.unverified++;
    }
  } finally {
    stream.end();
    await done;
  }
  console.log(JSON.stringify({...summary, ms: Date.now() - start}));
}

module.exports = {candidates, groupFirstPass, placements, replay};
if (require.main === module) run().catch(error => { console.error(error); process.exitCode = 1; });
