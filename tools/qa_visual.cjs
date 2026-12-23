// Usage: node tools/qa_visual.cjs scratch-build matrix.json edition output [selection.json]
const fs = require('node:fs');
const path = require('node:path');
const {simulate, examine} = require('./qa_skills.cjs');

function resolveQaSkills(build) {
  const primary = path.resolve(build, 'target/qa/qa_skills.cjs');
  if (fs.existsSync(primary)) return primary;
  const legacy = path.resolve(build, 'build_wasm_obj/qa_skills.cjs');
  if (fs.existsSync(legacy)) return legacy;
  throw new Error(`Missing visual QA runner (${primary}); run: python tools/build_engine.py --qa`);
}

async function open(build, edition) {
  const index = ['vanilla', 'ver1', 'ver2', 'ver3', 'ntsd'].indexOf(edition);
  if (index < 0) throw new Error('Unknown edition: ' + edition);
  const factory = require(resolveQaSkills(build));
  const dist = path.resolve(build, 'dist');
  const manifest = JSON.parse(fs.readFileSync(path.join(dist, 'manifests', edition + '.json')));
  const Module = await factory();
  globalThis.window ??= {};
  for (const [name, {url}] of Object.entries(manifest.files)) {
    if (!/\.(dat|txt|bmp)$/i.test(name)) continue;
    if (!/^cas\/[a-f0-9]+\.(dat|txt|bmp)$/i.test(url) || name.split('/').includes('..')) {
      throw new Error('Unexpected manifest entry: ' + name);
    }
    Module.FS.mkdirTree('/' + path.posix.dirname(name));
    Module.FS.writeFile('/' + name, fs.readFileSync(path.join(dist, url)));
  }
  if (!Module._qa_init(index)) throw new Error('Failed to load game data: ' + edition);
  return Module;
}

function select(cases) {
  const chosen = new Map();
  for (const [index, c] of cases.entries()) {
    const route = c.route;
    const category = route.mechanism || route.kind;
    const key = [c.character_id, category, route.source_id, route.partner_id, route.trigger_frame, c.facing].join(',');
    const attack = c.expected.hitboxes.some(h => h.injury > 0 && h.kind === 0);
    const fromStanding = c.source_frame < 4;
    const score = Number(attack) * 4 + Number(c.expected.spawns.length > 0) * 4 +
      Number(fromStanding) * 10 + Number(c.expected.end !== 'missing') * 5;
    if ((chosen.get(key)?.score ?? -1) < score) chosen.set(key, {index, score});
  }
  return [...chosen.values()].map(({index}) => ({index})).sort((a, b) => a.index - b.index);
}

function landmarks(c) {
  const {damage, spawns, frames} = c.expected;
  return [...new Set([
    c.target_frame,
    ...damage.slice(0, 2).map(d => d.frame),
    ...spawns.slice(0, 2).map(s => s.frame),
    frames[Math.floor(frames.length / 2)],
    frames.at(-1),
  ].filter(Number.isInteger))];
}

function capture(Module, plan, entries, output) {
  const names = new Map(plan.characters.map(c => [c.id, c.name]));
  const cases = [...plan.cases, ...(plan.basic_cases || [])];
  fs.mkdirSync(output);
  const results = [];
  for (const [sequence, entry] of entries.entries()) {
    const {index, opts = {}, seed = 0} = entry;
    const c = cases[index];
    if (!c) throw new Error('Unknown case index: ' + index);
    const held = entry.held ?? (c.expected.sustained.length || c.expected.end === 'loop' ? 42 : 1);
    const distance = entry.distance ?? 62;
    const frames = entry.frames ?? landmarks(c);
    if (!Array.isArray(frames) || frames.some(frame => !Number.isInteger(frame) || frame < 0)) {
      throw new Error('Invalid animation frames for case ' + index);
    }
    const smoothing = entry.smoothing ?? true;
    Module.ccall('lf2_web_set_sprite_smoothing', null, ['number'], [Number(smoothing)]);
    Module.ccall('qa_visual_select', null, ['string'], [frames.join(',')]);
    const result = simulate(Module, c, seed, held, distance, opts);
    const shots = JSON.parse(Module.ccall('qa_visual_result', 'string', [], []));
    for (const [number, shot] of shots.entries()) {
      const name = [String(sequence).padStart(3, '0'), index, number, shot.phase].join('-') + '.bmp';
      fs.writeFileSync(path.join(output, name), Module.FS.readFile(shot.path), {flag: 'wx'});
      shot.path = name;
    }
    results.push({index, case_id: c.case_id, character: names.get(c.character_id), facing: c.facing,
      move: c.skill ?? c.command, route: c.route, held, distance, seed, opts, smoothing, frames, shots,
      flags: examine(plan, c, result), result});
  }
  return results;
}

async function run() {
  const [build, matrix, edition, output, selection] = process.argv.slice(2);
  if (!output) throw new Error(
    'Usage: node tools/qa_visual.cjs scratch-build matrix.json edition output [selection.json]');
  const plan = JSON.parse(fs.readFileSync(matrix, 'utf8'))[edition];
  if (!plan) throw new Error('Unknown edition: ' + edition);
  const cases = [...plan.cases, ...(plan.basic_cases || [])];
  const entries = selection ? JSON.parse(fs.readFileSync(selection, 'utf8')) : select(cases);
  const Module = await open(build, edition);
  const results = capture(Module, plan, entries, output);
  fs.writeFileSync(path.join(output, 'index.json'), JSON.stringify({edition, samples: results}, null, 2));
  console.log(JSON.stringify({edition, samples: results.length,
    shots: results.reduce((total, r) => total + r.shots.length, 0)}));
}

async function worker() {
  const [build, matrix, edition] = process.argv.slice(3);
  const plan = JSON.parse(fs.readFileSync(matrix, 'utf8'))[edition];
  const Module = await open(build, edition);
  const lines = require('node:readline').createInterface({input: process.stdin, crlfDelay: Infinity});
  for await (const line of lines) {
    const {entries, output} = JSON.parse(line);
    const samples = capture(Module, plan, entries, output);
    process.stdout.write('QA_VISUAL ' + JSON.stringify(samples) + '\n');
  }
}

if (require.main === module) {
  const task = process.argv[2] === '--worker' ? worker : run;
  task().catch(error => { console.error(error); process.exitCode = 1; });
}
