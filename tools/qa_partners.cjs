// Usage: node tools/qa_partners.cjs matrix.json output.jsonl
// NTSD marks puppets, clones and a held target with body boxes far off the screen, which an ordinary
// standing target does not have. Every match starts from the opening and is driven by keys alone, so
// whatever is found here can happen in the game.
'use strict';

const fs = require('node:fs');
const {open} = require('./qa_runtime.cjs');

const ACTIONS = ['up', 'down', 'left', 'right', 'attack', 'jump', 'defend'];
const REPEATS = 5;
const [LEE, SASORI, NARUTO, SAKURA] = [7, 51, 2, 1];
const PUPPET = 213;
const CLONE = 33;
// A clone only has the body box the roll looks for in one frame, so the roll has to meet that moment.
const CLONE_DELAYS = 60;

class Match {
  constructor(Module, player, target, facing, wait) {
    this.Module = Module;
    Module._qa_duel(player, target, 1, 0);
    this.held = [new Set(), new Set()];
    this.facing = facing;
    this.now = this.read();
    this.hurt = new Map();
    this.puppet = new Set();
    this.keys = this.now.playerKeys;
    this.tick(5 + wait);
  }

  read() {
    return JSON.parse(this.Module.UTF8ToString(this.Module._lf2_web_get_state_json()));
  }

  // Fighters with their seat first, then everything else.
  objects() {
    return [...this.now.fighters, ...this.now.spawnedSample];
  }

  lost(slot) {
    return this.hurt.get(slot) ?? 0;
  }

  find(id) {
    return this.objects().find(o => o.id === id && o.slot > 1);
  }

  hold(player, ...names) {
    for (const [i, name] of ACTIONS.entries()) {
      const down = names.includes(name);
      if (down === this.held[player].has(name)) continue;
      this.Module._lf2_web_send_vk(this.keys[player][i], Number(down));
      if (down) this.held[player].add(name);
      else this.held[player].delete(name);
    }
  }

  tick(count = 1) {
    for (let i = 0; i < count; ++i) {
      const before = new Map(this.objects().map(o => [o.slot, o]));
      this.Module._qa_ticks(1);
      this.now = this.read();
      for (const o of this.objects()) {
        const last = before.get(o.slot);
        if (last?.id === o.id && o.hp < last.hp) this.hurt.set(o.slot, this.lost(o.slot) + last.hp - o.hp);
        if (o.id === PUPPET) this.puppet.add(o.frame);
      }
    }
  }

  until(done, limit, what) {
    for (let i = 0; !done(); ++i) {
      if (i >= limit) throw new Error('Never happened: ' + what);
      this.tick();
    }
  }

  tap(player, ...names) {
    for (const name of names) {
      this.hold(player, name);
      this.tick();
    }
    this.hold(player);
  }

  // Walks up to the target, past it for a move to the left, and faces it.
  approach(distance) {
    const [ahead, back] = this.facing === 'left' ? ['left', 'right'] : ['right', 'left'];
    const goal = () => this.now.fighters[1].x + (this.facing === 'left' ? distance : -distance);
    const way = this.now.fighters[0].x < goal() ? 'right' : 'left';
    this.hold(0, way);
    this.until(() => (this.now.fighters[0].x < goal()) !== (way === 'right'), 300, 'the way to the target');
    this.hold(0);
    this.rest();
    if (way === back) {
      this.hold(0, ahead);
      this.tick(2);
      this.hold(0);
      this.rest();
    }
  }

  rest() {
    this.until(() => this.now.fighters[0].frame < 4, 200, 'standing still');
  }

  become(id) {
    if (this.now.fighters[0].id === id) return;
    this.tap(0, 'defend', 'up', 'jump');
    this.until(() => this.now.fighters[0].id === id && this.now.fighters[0].frame < 4, 400, 'form ' + id);
    // Turning into somebody takes most of the mana.
    this.until(() => this.now.fighters[0].mp >= 500, 6000, 'full mana');
  }
}

function start(Module, c, target, repeat) {
  const match = new Match(Module, c.route.source_id ?? c.character_id, target, c.facing, 7 * repeat);
  match.become(c.character_id);
  return match;
}

// Lifts the target above the screen in between and has to bring it back down for the last blows.
function throwDown(Module, c, repeat, acts) {
  const match = start(Module, c, SAKURA, repeat);
  match.approach(115);
  if (acts) match.tap(0, 'defend', 'down', 'attack');
  match.tick(200);
  return {observed: match.lost(1), landed: match.now.fighters[1].y === 0};
}

// The attack of the puppeteer hits nothing but the puppet, which then hits the target.
function drivePuppet(Module, c, repeat, acts) {
  const match = start(Module, c, SAKURA, repeat);
  match.approach(80);
  match.tap(0, 'defend', 'up', 'attack');
  match.until(() => match.find(PUPPET), 200, 'the puppet');
  match.rest();
  // An attack with something at hand picks one of two swings. The second one goes on to the first.
  const frame = () => match.now.fighters[0].frame;
  for (let swings = 0; frame() !== c.source_frame; ++swings) {
    if (swings === 20) throw new Error('Never happened: frame ' + c.source_frame);
    // The swing before may have knocked the target down, and nothing hits a target on the ground.
    match.until(() => match.now.fighters[1].frame < 4, 200, 'the target standing');
    match.tap(0, 'attack');
    match.until(() => [242, 243].includes(frame()) || frame() < 4, 60, 'the end of the swing');
  }
  if (acts) match.tap(0, 'attack');
  match.puppet.clear();
  const before = match.lost(1);
  match.tick(60);
  return {observed: match.lost(1) - before, puppet: [...match.puppet]};
}

// The roll of the puppeteer hurts clones but nobody else.
function rollThroughClone(Module, c, repeat, acts, delay) {
  const match = start(Module, c, NARUTO, repeat);
  match.approach(150);
  match.tap(1, 'defend', 'up', 'jump');
  match.until(() => match.find(CLONE), 200, 'the clone');
  match.tick(delay);
  const clone = match.find(CLONE)?.slot;
  const before = match.lost(clone);
  match.hold(0, c.facing);
  match.tick(2);
  match.hold(0);
  match.tick(2);
  match.hold(0, c.facing);
  match.tick();
  // The clone may have knocked the runner over.
  const running = [9, 10, 11].includes(match.now.fighters[0].frame);
  if (acts && running) match.tap(0, 'defend');
  match.hold(0);
  match.tick(4);
  return {observed: match.lost(clone) - before, delay};
}

function firstHit(Module, c, repeat) {
  for (let delay = 0; delay < CLONE_DELAYS; ++delay) {
    const run = rollThroughClone(Module, c, repeat, true, delay);
    if (run.observed) return [run, rollThroughClone(Module, c, repeat, false, delay)];
  }
  return [{observed: 0}, {observed: 0}];
}

function scene(c) {
  const pair = play => (...args) => [play(...args, true), play(...args, false)];
  if (c.character_id === LEE && c.source_frame === 0 && c.target_frame === 255) {
    return {kind: 'grab', damage: 120, play: pair(throwDown)};
  }
  if (c.character_id === SASORI && [31, 46].includes(c.target_frame)) {
    return {kind: 'puppet', damage: c.target_frame === 31 ? 65 : 55, play: pair(drivePuppet)};
  }
  if (c.character_id === SASORI && c.target_frame === 102) return {kind: 'clone', damage: 1, play: firstHit};
}

async function run() {
  const [file, output] = process.argv.slice(2);
  const {ntsd: plan} = JSON.parse(fs.readFileSync(file, 'utf8'));
  const {Module} = await open('ntsd');
  const rows = [];
  for (const [index, c] of [...plan.cases, ...plan.basic_cases].entries()) {
    const {kind, damage, play} = scene(c) ?? {};
    for (let repeat = 0; kind && repeat < REPEATS; ++repeat) {
      const [result, control] = play(Module, c, repeat);
      // A hit point that comes back in the tick of a blow hides one of what it took.
      const matches = result.observed === damage || result.observed === damage - 1;
      const confirmed = matches && result.observed > 0 && control.observed === 0 && result.landed !== false;
      rows.push({index, case_id: c.case_id, repeat, kind, damage, confirmed, result, control});
    }
  }
  fs.writeFileSync(output, rows.map(r => JSON.stringify(r) + '\n').join(''), {flag: 'wx'});
  const failed = rows.filter(r => !r.confirmed);
  console.log(JSON.stringify({runs: rows.length, failed: failed.length}));
  if (!rows.length || failed.length) process.exitCode = 1;
}

run().catch(error => { console.error(error); process.exitCode = 1; });
