#!/usr/bin/env node
// Plays whole stages, with computer players, in the original's battle loop and in the port.
//
//     node tools/original_parity/play.cjs compare <dir> <edition> <stage> <characters> <seeds> [options]
//     node tools/original_parity/play.cjs survey <dir> <edition> <stage> <characters> <seeds> [options]
//
// `compare` gives both the same keys and shows the first tick that differs. `survey` lets a bot play
// one side many times and tells how far it comes and what holds it up. Characters and seeds are
// written like 3, 1,51, 1-8 or 1-2,4. Options:
//
//     --ticks <n>        length of `compare` (3000), or when `survey` calls a phase stuck (6000)
//     --side <name>      original or port (`survey`, port by default)
//     --phase <n>        begins in this phase, from 0; `survey` then stops when it is over
//     --difficulty <n>   1 is normal, as in the menu
//     --with <ids>       more players, who do nothing
//     --bot <options>    JSON for `fighter` in bot.cjs, or idle
//
// <dir> holds original-computers.wasm (build.py --computers) and the files of `original_parity
// export`. The port is target/release/examples/stage_player, or PORT_PLAYER.
'use strict';
const fs = require('fs'), path = require('path');
const { spawn } = require('child_process');
const { load, loadStages } = require('./run.cjs');
const bots = require('./bot.cjs');

const FIELDS = ['slot', 'id', 'type', 'team', 'x', 'y', 'z', 'frame', 'left', 'state', 'hp', 'mp', 'held'];
const DEBRIS = 999; // pieces and sparks: the port draws them from random numbers of their own
const FIRST = { x: 75, z: 70 }; // where the first player stands, z from the upper edge
const RANDOM = [1234, 3000]; // lengths of the two counters behind the random numbers

const view = ([tick, stage, phase, exit, cleared, round, bound, draws, objects]) => ({
  tick, stage, phase, exit, cleared, round, bound, draws,
  objects: objects.map(o => Object.fromEntries(FIELDS.map((name, i) => [name, o[i]]))),
});

/** The port: a program that answers every line with the state. */
class Port {
  constructor(edition, program = process.env.PORT_PLAYER) {
    this.edition = edition;
    const root = path.join(__dirname, '../..');
    const built = path.join(root, 'target/release/examples', process.platform === 'win32' ? 'stage_player.exe' : 'stage_player');
    this.child = spawn(program || built, [], { stdio: ['pipe', 'pipe', 'inherit'], env: { LF2_DIST_DIR: path.join(root, 'dist'), ...process.env } });
    this.waiting = []; this.text = '';
    this.child.on('error', error => this.fail(error));
    this.child.on('exit', code => this.fail(new Error(`the port ended (${code})`)));
    this.child.stdin.on('error', () => {});
    this.child.stdout.setEncoding('latin1').on('data', data => {
      const lines = (this.text + data).split('\n');
      this.text = lines.pop();
      for (const line of lines) this.waiting.shift().resolve(view(JSON.parse(line)));
    });
  }
  fail(error) {
    this.failed ??= error;
    for (const { reject } of this.waiting.splice(0)) reject(error);
  }
  ask(line) {
    // Nobody answers any more. A promise that is never settled would end this program without a word.
    if (this.failed) return Promise.reject(this.failed);
    return new Promise((resolve, reject) => { this.waiting.push({ resolve, reject }); this.child.stdin.write(`${line}\n`); });
  }
  start({ stage, character, seed, difficulty = 1, phase, others = [] }) {
    return this.ask(['start', this.edition, stage, character, seed, difficulty, phase ?? '-', ...others].join(' '));
  }
  step(keys) { return this.ask(keys); }
  close() { this.child.stdin.end(); }
}

/** The original, in this process. */
class Original {
  constructor(edition, dir) {
    const read = name => fs.readFileSync(path.join(dir, `${edition}.${name}`), 'utf8').split('\n').filter(Boolean);
    const wasm = new WebAssembly.Module(fs.readFileSync(path.join(dir, 'original-computers.wasm')));
    this.game = load(wasm, path.join(dir, `${edition}.image`));
    this.heroes = read('stages')[0].split('\t').slice(1).map(Number);
    const flow = read('flow');
    loadStages(this.game, flow.filter(line => line.startsWith('stage\t')));
    this.arenas = new Map(flow.filter(line => line.startsWith('walk')).map(line => line.split('\t'))
      .map(columns => [+columns[1], columns[5].split(',').map(Number)]));
  }
  async start({ stage, character, seed, difficulty = 1, phase, others = [], first }) {
    const { x, bytes, view: memory, files, fresh } = this.game;
    const [width, upper, lower] = this.arenas.get(Math.floor(stage / 10) * 10);
    bytes.set(fresh, x.globals_begin());
    x.reset(width, upper, lower);
    x.begin_stage(stage, difficulty, 1, seed * 83 % RANDOM[0], seed * 211 % RANDOM[1]);
    x.play_stage();
    if (phase !== undefined) x.set_phase(phase - 1);
    this.heroes.forEach((id, i) => memory.setInt32(x.heroes() + 4 * i, id, true));
    const enter = (slot, id, at, z, left) => {
      if (!files.has(id)) throw new Error(`no character ${id}`);
      x.spawn(slot, files.get(id), at, 0, z, 0, left, 1);
      memory.setInt32(x.object(slot) + 8, 75, true); // blinks, as at the start of a stage
    };
    enter(0, character, first?.x ?? FIRST.x, first?.z ?? upper + FIRST.z, first?.left ?? 0);
    others.forEach((id, i) => enter(i + 1, id, 75 + 10 * i, 410 + 20 * i, 0));
    this.tick = 0;
    return this.show();
  }
  async step(keys) {
    this.game.x.keys(0, keys);
    this.game.x.tick();
    this.tick++;
    return this.show();
  }
  show() {
    const { x, view: memory } = this.game, objects = [];
    for (let slot = 0; slot < 400; slot++) {
      if (!x.exists(slot, -1)) continue;
      const o = x.object(slot), int = at => memory.getInt32(o + at, true);
      const file = int(0x368), frame = int(0x70);
      const values = [slot, memory.getInt32(file + 0x6f4, true), memory.getInt32(file + 0x6f8, true), int(0x364),
        int(0x10), int(0x14), int(0x18), frame, memory.getUint8(o + 0x80), memory.getInt32(file + frame * 0x178 + 0x7ac, true),
        int(0x2fc), int(0x308), int(0x98)];
      objects.push(Object.fromEntries(FIELDS.map((name, i) => [name, values[i]])));
    }
    const s = new Int32Array(x.memory.buffer, x.stage_state(), 12);
    return { tick: this.tick, stage: s[0], phase: s[1], exit: s[3], cleared: s[6], round: s[11], bound: s[9], draws: x.random_count(), objects, decisions: this.decisions() };
  }
  /** Place in the original's code and range of each random number drawn in the last tick. */
  decisions() {
    const { x } = this.game, count = x.draws(), log = new Int32Array(x.memory.buffer, x.draw_log(), 2 * count);
    return Array.from({ length: count }, (_, i) => `${log[2 * i].toString(16)}/${log[2 * i + 1]}`);
  }
  close() {}
}

/**
 * What `compare` looks at. A slot from 50 on only says when something else was free. Standing and
 * walking count as one pose: whoever stops walking stands a few ticks later in the port, which is
 * intended (docs/original-parity.md), and from then on is at another point of the standing frames.
 */
const pose = o => (o.type === 0 && (o.state === 0 || o.state === 1) ? 'on foot' : `f${o.frame}`);
const describe = state => state.objects.filter(o => o.id !== DEBRIS).map(o =>
  `${o.slot < 50 ? o.slot : '-'} ${o.id}@${o.x},${o.y},${o.z} ${pose(o)} ${o.left ? 'left' : 'right'} hp${o.hp} mp${o.mp}`);

async function compare(original, port, options, bot, ticks) {
  let ours = await port.start(options);
  let theirs = await original.start({ ...options, first: ours.objects[0] });
  let apart = null; // the first tick in which one side drew more random numbers, often the cause of what shows later
  for (let tick = 1; tick <= ticks; tick++) {
    const keys = bot(ours), drawn = [ours.draws, theirs.draws];
    ours = await port.step(keys);
    theirs = await original.step(keys);
    const draws = [ours.draws, theirs.draws].map((n, i) => (n - drawn[i] + RANDOM[1]) % RANDOM[1]);
    if (draws[0] !== draws[1]) apart ??= { tick, draws, decisions: theirs.decisions };
    const [a, b] = [describe(ours), describe(theirs)];
    const only = { port: a.filter(line => !b.includes(line)), original: b.filter(line => !a.includes(line)) };
    if (!only.port.length && !only.original.length && ours.phase === theirs.phase && ours.stage === theirs.stage) continue;
    return { tick, keys, only, phase: [ours.phase, theirs.phase], apart };
  }
  return null;
}

/** Plays until the stage is over, everybody fell or nothing moves on. */
async function game(side, options, bot, stuck) {
  let now = await side.start(options), since = 0, still = 0, stands = '';
  const first = { stage: now.stage, phase: now.phase };
  const hanging = new Map(), result = { end: '', still: 0, hanging: 0 };
  let phase = now.phase;
  for (;;) {
    now = await side.step(bot(now));
    // How long the player cannot do anything, and how long somebody hangs in the air.
    const me = now.objects.find(o => o.slot === 0);
    const place = me && me.hp > 0 ? [me.x, me.y, me.z, me.frame].join() : '';
    still = place && place === stands ? still + 1 : 0;
    stands = place;
    result.still = Math.max(result.still, still);
    for (const o of now.objects.filter(o => o.type === 0)) {
      const ticks = o.y < -40 && o.state === 12 ? (hanging.get(o.slot) || 0) + 1 : 0;
      hanging.set(o.slot, ticks);
      result.hanging = Math.max(result.hanging, ticks);
    }
    if (now.phase !== phase) { phase = now.phase; since = now.tick; }
    if (now.stage !== first.stage) result.end = 'next stage';
    else if (options.phase !== undefined && now.phase > options.phase) result.end = 'won';
    else if (now.round > 60) result.end = me && me.hp > 0 ? 'finished' : 'fell';
    else if (now.tick - since > stuck) result.end = 'stuck';
    if (result.end) return { ...result, phase, tick: now.tick, foes: now.objects.filter(o => o.type === 0 && o.team === 5) };
  }
}

const OPTIONS = ['ticks', 'side', 'phase', 'difficulty', 'with', 'bot'];

function parse(words) {
  const values = [], options = {};
  for (let i = 0; i < words.length; i++) {
    const name = words[i].startsWith('--') && words[i].slice(2);
    if (name === false) { values.push(words[i]); continue; }
    if (!OPTIONS.includes(name) || i + 1 === words.length) throw new Error(`${words[i]} is no option, or lacks its value`);
    options[name] = words[++i];
  }
  return { values, options };
}

/** `3`, `1,51`, `1-8` or `1-2,4`. Anything else is an error, or a typing mistake would play no game at all and look fine. */
function numbers(text) {
  return text.split(',').flatMap(part => {
    const [, from, to = from] = part.match(/^(\d+)(?:-(\d+))?$/) ?? [];
    if (from === undefined || +to < +from) throw new Error(`${text} is no list of numbers, such as 1,51 or 1-4`);
    return Array.from({ length: to - from + 1 }, (_, i) => +from + i);
  });
}
function number(text) {
  const [value, ...more] = numbers(text);
  if (more.length) throw new Error(`${text} is more than one number`);
  return value;
}

const seconds = ticks => (ticks / 30).toFixed(1);

async function main() {
  const { values: [command, dir, edition, stage, characters, seeds], options } = parse(process.argv.slice(2));
  if (!['compare', 'survey'].includes(command) || seeds === undefined) {
    console.error(fs.readFileSync(__filename, 'utf8').split('\n').filter((line, i) => i < 30 && line.startsWith('//')).map(line => line.replace(/^\/\/ ?/, '')).join('\n'));
    process.exit(2);
  }
  const setup = {
    stage: number(stage), difficulty: number(options.difficulty ?? '1'), others: options.with ? numbers(options.with) : [],
    phase: options.phase === undefined ? undefined : number(options.phase),
  };
  const matches = numbers(characters).flatMap(character => numbers(seeds).map(seed => ({ ...setup, character, seed })));
  const ticks = number(options.ticks ?? (command === 'compare' ? '3000' : '6000'));
  if (!['original', 'port', undefined].includes(options.side)) throw new Error(`--side ${options.side} is neither original nor port`);
  const bot = () => (options.bot === 'idle' ? bots.idle() : bots.fighter(JSON.parse(options.bot ?? '{}')));
  if (command === 'compare') {
    const original = new Original(edition, dir), port = new Port(edition);
    for (const match of matches) {
      const { character, seed } = match, found = await compare(original, port, match, bot(), ticks);
      console.log(`${edition} stage ${stage} character ${character} seed ${seed}: ${found ? `tick ${found.tick} differs` : `the same for ${ticks} ticks`}`);
      if (!found) continue;
      console.log(`  phase ${found.phase.join(' and ')} (port, original), keys ${found.keys}`);
      for (const side of ['port', 'original']) for (const line of found.only[side].slice(0, 6)) console.log(`  ${side.padEnd(8)} ${line}`);
      if (!found.apart) { console.log('  both drew as many random numbers'); continue; }
      const { tick, draws, decisions } = found.apart;
      console.log(`  first drew differently in tick ${tick}: ${draws.join(' and ')} random numbers, the original for ${decisions.join(' ') || 'nothing'}`);
    }
    port.close();
    return;
  }
  const side = options.side === 'original' ? new Original(edition, dir) : new Port(edition), games = [];
  for (const match of matches) {
    const { character, seed } = match, result = await game(side, match, bot(), ticks);
    games.push(result);
    console.log(`character ${character} seed ${seed}: ${result.end} in phase ${result.phase} after ${seconds(result.tick)} s, `
      + `cannot act for ${seconds(result.still)} s, somebody hangs for ${seconds(result.hanging)} s`
      + (result.end === 'stuck' ? `; left: ${result.foes.map(o => `${o.id}@${o.x},${o.y},${o.z} f${o.frame} hp${o.hp}`).join(' ')}` : ''));
  }
  side.close();
  const ends = [...new Set(games.map(g => g.end))].sort().map(end => `${end} ${games.filter(g => g.end === end).length}`);
  const longest = key => seconds(Math.max(...games.map(g => g[key]))), over = key => games.filter(g => g[key] >= 300).length;
  console.log(`${games.length} games: ${ends.join(', ')}. Longest without a move ${longest('still')} s (${over('still')} games of ten seconds and more), in the air ${longest('hanging')} s (${over('hanging')}).`);
}

module.exports = { Original, Port, compare, game, numbers, parse, view };
if (require.main === module) {
  process.exitCode = 1; // unless it gets to the end
  main().then(() => { process.exitCode = 0; }, error => { console.error(error); process.exit(1); });
}
