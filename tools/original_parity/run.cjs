#!/usr/bin/env node
// Plays scenes in the original battle loop built by build.py and records every object each tick.
//
//     node tools/original_parity/run.cjs <original.wasm> <dir> <edition>...
//
// Reads <edition>.image (written by the Rust example `original_parity export`) and <edition>.scenes,
// writes <edition>.trace: per tick a u16 object count, a u16 random-draw counter and 96 bytes for
// each object. All of these hold game content and stay out of the repository.
'use strict';
const fs = require('fs'), path = require('path');

const FILE = 0x25360, FRAMES = 0x7a4, FRAME = 0x178;
const FIELDS = { catching: 0x8c, caught_by: 0x90, hold: 0x94, hp: 0x2fc, mp: 0x308 };

function load(wasm, imagePath) {
  const x = new WebAssembly.Instance(wasm, {}).exports;
  const image = fs.readFileSync(imagePath);
  if (image.toString('latin1', 0, 4) !== 'LF2I') throw new Error(`${imagePath}: not a data image`);
  const count = image.readUInt32LE(4), [width, z0, z1] = [8, 12, 16].map(o => image.readInt32LE(o));
  let heap = (x.__heap_base.value + 63) & ~63;
  const need = heap + image.length + (1 << 20) - x.memory.buffer.byteLength;
  if (need > 0) x.memory.grow(Math.ceil(need / 65536));
  const bytes = new Uint8Array(x.memory.buffer), view = new DataView(x.memory.buffer);
  bytes.set(image.subarray(20, 3020), x.random_table());
  let at = 3020;
  const files = new Map();
  for (let n = 0; n < count; n++) {
    const pool = image.readUInt32LE(at); at += 4;
    const base = heap, size = FILE + pool;
    bytes.set(image.subarray(at, at + size), base);
    at += size; heap = (heap + size + 15) & ~15;
    for (let f = 0; f < 400; f++) {
      const frame = base + FRAMES + f * FRAME;
      for (const [length, pointer] of [[0x128, 0x130], [0x12c, 0x134]])
        if (view.getInt32(frame + length, true)) view.setInt32(frame + pointer, view.getInt32(frame + pointer, true) + base + FILE, true);
    }
    x.add_file(base);
    const id = view.getInt32(base + 0x6f4, true);
    if (!files.has(id)) files.set(id, base);
  }
  if (at !== image.length) throw new Error(`${imagePath}: ${image.length - at} bytes left over`);
  const fresh = bytes.slice(x.globals_begin(), x.globals_begin() + x.globals_size());
  return { x, bytes, view, files, fresh, buffer: heap, bounds: [width, z0, z1] };
}

// Fills the random table as the game does before a battle (0x00422ac0), from a given seed.
function reseed(bytes, table, seed) {
  for (let n = 0; n < 3000; n++) {
    seed = (Math.imul(seed, 214013) + 2531011) >>> 0;
    bytes[table + n] = (seed >>> 16 & 0x7fff) % 0xff + 1;
  }
}

function play(game, line, write) {
  const { x, bytes, view, files, fresh, buffer, bounds } = game;
  const [name, ticks, spawns, pokes, keys] = line.split('\t');
  const list = s => (s ? s.split(';').map(e => e.split(',')) : []);
  bytes.set(fresh, x.globals_begin());
  x.reset(...bounds);
  for (const [slot, id, ...rest] of list(spawns).map(s => s.map(Number))) {
    if (!files.has(id)) throw new Error(`${name}: no object ${id}`);
    x.spawn(slot, files.get(id), ...rest);
  }
  for (const [slot, field, value] of list(pokes)) {
    if (field === 'seed') reseed(bytes, x.random_table(), +value);
    else view.setInt32(x.object(+slot) + FIELDS[field], +value, true);
  }
  const held = new Map(), presses = list(keys).map(k => k.map(Number));
  for (let t = 1; t <= +ticks; t++) {
    for (const [tick, slot, mask] of presses) if (tick === t) held.set(slot, mask);
    for (let slot = 0; slot < 8; slot++) x.keys(slot, held.get(slot) || 0);
    x.tick();
    const size = x.snapshot(buffer + 4);
    view.setUint16(buffer, size / 96, true); view.setUint16(buffer + 2, x.random_count(), true);
    write(Buffer.from(bytes.slice(buffer, buffer + 4 + size)));
  }
}

const ENTRY = 0xe0;
const BIRTH = [0x10, 0x14, 0x18, 0x30c, 0x314, 0x310, 0x354, 0x304, 0x74];

/** Brings on a phase of a stage: the slot of each entry, the state, the rest of each object. */
function enterPhase(game, heroes, line, write) {
  const { x, bytes, view, fresh, buffer } = game;
  const [, bound, difficulty, random, arena, ticks, entries] = line.split('\t');
  const ints = s => s.split(',').map(Number);
  bytes.set(fresh, x.globals_begin());
  x.reset(...ints(arena));
  const bag = x.phase(+bound, +difficulty, ...ints(random));
  heroes.forEach((id, i) => view.setInt32(bag + 4 * i, id, true));
  const put = values => {
    const out = Buffer.alloc(4 * values.length);
    values.forEach((v, i) => out.writeInt32LE(v, 4 * i));
    write(out);
  };
  put(entries.split(';').filter(Boolean).map(entry => {
    bytes.fill(0, buffer, buffer + ENTRY);
    ints(entry).forEach((v, i) => view.setInt32(buffer + 0xac + 4 * i, v, true));
    return x.enter(buffer);
  }));
  const state = () => {
    const size = x.snapshot(buffer + 4);
    view.setUint16(buffer, size / 96, true); view.setUint16(buffer + 2, x.random_count(), true);
    write(Buffer.from(bytes.slice(buffer, buffer + 4 + size)));
    return size / 96;
  };
  const count = state();
  for (let i = 0; i < count; i++) {
    const object = x.object(view.getUint16(buffer + 4 + 96 * i, true));
    put(BIRTH.map(at => view.getInt32(object + at, true)));
  }
  for (let t = 0; t < +ticks; t++) { x.tick(); state(); }
}

/** Writes the stages into the data block, where the original's loader leaves them. */
function loadStages(game, lines) {
  const { x, bytes, view } = game;
  const stageAt = stage => x.data() + stage * 0x149b08 + 0x7d0;
  for (let stage = 0; stage < 60; stage++) view.setInt32(stageAt(stage), -1, true);
  for (const line of lines) {
    const [, stage, phase, bound, next, music, entries] = line.split('\t');
    view.setInt32(stageAt(+stage), +phase + 1, true);
    const at = stageAt(+stage) + phase * 0x34c0;
    bytes.fill(0, at + 8, at + 0x34c4);
    view.setInt32(at + 8, +bound, true);
    bytes[at + 12] = +music;
    view.setInt32(at + 0x34c0, +next, true);
    for (let e = 0; e < 60; e++) view.setInt32(at + 0x40 + e * ENTRY + 0xac, -1, true);
    entries.split(';').filter(Boolean).forEach((entry, e) => {
      const values = entry.split(',').map(Number), record = at + 0x40 + e * ENTRY;
      values.slice(0, 9).forEach((v, i) => view.setInt32(record + 0xac + 4 * i, v, true));
      view.setFloat64(record + 0xd0, values[9], true);
      view.setInt32(record + 0xd8, values[10], true);
    });
  }
}

const integers = values => Buffer.from(Int32Array.from(values).buffer);

/** A match in stage mode before its first tick, with nobody in it, and what `line` says about it. */
function beginWalk(game, heroes, line) {
  const { x, bytes, view, fresh } = game;
  const [, stage, difficulty, players, random, arena, life, fighters, others, limit] = line.split('\t');
  const lists = s => s.split(';').filter(Boolean).map(e => e.split(',').map(Number));
  const int = (slot, at) => view.getInt32(x.object(slot) + at, true);
  const set = (slot, at, v) => view.setInt32(x.object(slot) + at, v, true);
  const isFighter = slot => view.getInt32(int(slot, 0x368) + 0x6f8, true) === 0;
  const isEnemy = slot => x.exists(slot, -1) && isFighter(slot) && int(slot, 0x364) === 5;
  bytes.set(fresh, x.globals_begin());
  const [width, ...depth] = arena.split(',').map(Number);
  x.reset(width, ...depth);
  x.begin_stage(+stage, +difficulty, +players, ...random.split(',').map(Number));
  heroes.forEach((id, i) => view.setInt32(x.heroes() + 4 * i, id, true));
  return { int, set, isEnemy, width, depth, fighters: lists(fighters), others: lists(others), life: +life, limit: +limit };
}

const HELD = [0x30c, 0x314, 0x310, 0x304, 0x3fc, 0x400];

/**
 * Goes from a stage to the end of its chapter. Nobody fights: `flow.rs` lists what happens instead,
 * and does the same to the port.
 */
function playStages(game, heroes, line, write) {
  const { x, bytes, view, files, buffer } = game;
  const { int, set, isEnemy, width, depth, fighters, others, life, limit } = beginWalk(game, heroes, line);
  const place = (slot, v) => { set(slot, 0x10, v); view.setFloat64(x.object(slot) + 0x58, v, true); };
  for (const [slot, id, frame] of fighters) {
    x.spawn(slot, files.get(id), 200, 0, depth[0], frame, 0, 1);
    set(slot, 0x308, 100);
  }
  for (const [slot, id, clone, held] of others) {
    x.spawn(slot, files.get(id), 300, 0, depth[0], 0, 0, 1);
    set(slot, 0x2f4, clone); set(slot, 0x98, held);
  }
  const age = new Int32Array(400), state = () => new Int32Array(x.memory.buffer, x.stage_state(), 12);
  const put = values => write(integers(values));
  let last = Buffer.alloc(0), since = 0, before = '';
  for (let t = 1; t <= limit; t++) {
    const bound = state()[9];
    for (let slot = 20; slot < 400; slot++) {
      const enemy = isEnemy(slot);
      age[slot] = enemy ? age[slot] + 1 : 0;
      if (!enemy || age[slot] < life + slot * 7 % 5) continue;
      const join = int(slot, 0x314);
      if (join > 0) {
        set(slot, 0x364, 1); set(slot, 0x314, 0); set(slot, 0x30c, int(slot, 0x310));
        for (const at of [0x2fc, 0x300, 0x304]) set(slot, at, join);
      } else x.exists(slot, 0);
    }
    for (const [slot, , , speed, hurt] of fighters) {
      if (t % 5 === 0) {
        set(slot, 0x2fc, Math.max(0, int(slot, 0x2fc) - hurt));
        set(slot, 0x300, Math.max(0, int(slot, 0x300) - Math.trunc(hurt / 3)));
      }
      const at = int(slot, 0x10) + (int(slot, 0x2fc) > 0 ? speed : 0);
      place(slot, Math.min(at, bound > 0 ? bound : width));
    }
    const [ended, counter] = [state()[6], state()[11]];
    if (ended > 0) x.set_round(ended === 3 || counter + 1 >= 144 ? 3 : 1, counter + 1);

    const notes = x.tick_stage(), now = state(), count = view.getInt32(notes, true);
    put([1, ...now, count]);
    write(Buffer.from(bytes.slice(notes + 4, notes + 4 + 16 * count)));
    const size = x.snapshot(buffer + 4);
    view.setUint16(buffer, size / 96, true); view.setUint16(buffer + 2, x.random_count(), true);
    let objects = Buffer.from(bytes.slice(buffer, buffer + 4 + size));
    for (let i = 0; i < size / 96; i++) {
      const slot = view.getUint16(buffer + 4 + 96 * i, true);
      objects = Buffer.concat([objects, integers(HELD.map(at => int(slot, at)))]);
    }
    put([objects.equals(last) ? 0 : 1]);
    if (!objects.equals(last)) write(objects);
    last = objects;
    const place_ = `${now[0]}:${now[1]}:${now[6]}`;
    since = place_ === before ? since + 1 : 0;
    before = place_;
    if (now[11] === 350 || since > 1000) break;
  }
  put([0]);
}

const WHOLE_TICKS = 700;

/**
 * Whole ticks in stage mode, without computer players: `whole.rs` lists what happens in them. The
 * compiled original can run into memory that is not its own. It is of no use then, and this returns false.
 */
function playWhole(game, heroes, line, write) {
  const { x, bytes, view, files, buffer } = game;
  const { int, set, isEnemy, depth, ...walk } = beginWalk(game, heroes, line);
  const players = walk.fighters.filter(([slot]) => slot < 8);
  for (const [slot, id] of players) {
    x.spawn(slot, files.get(id), 200, 0, depth[0] + 20, 0, 0, 1);
    set(slot, 0x308, 100);
  }
  for (let t = 1; t <= WHOLE_TICKS; t++) {
    for (let slot = 20; t % 90 === 80 && slot < 400; slot++) {
      if (isEnemy(slot)) for (const at of [0x2fc, 0x300]) set(slot, at, 0);
    }
    for (const [slot, , , speed] of players) {
      const at = view.getFloat64(x.object(slot) + 0x58, true) + speed;
      view.setFloat64(x.object(slot) + 0x58, at, true); set(slot, 0x10, Math.trunc(at));
    }
    try {
      x.tick();
    } catch (error) {
      if (!(error instanceof WebAssembly.RuntimeError)) throw error;
      write(integers([-1]));
      return false;
    }
    const state = new Int32Array(x.memory.buffer, x.stage_state(), 12);
    write(integers([1, state[0], state[1], state[9], state[10]]));
    const size = x.snapshot(buffer + 4);
    view.setUint16(buffer, size / 96, true); view.setUint16(buffer + 2, x.random_count(), true);
    write(Buffer.from(bytes.slice(buffer, buffer + 4 + size)));
  }
  write(integers([0]));
  return true;
}

function main() {
  const [wasmPath, dir, ...editions] = process.argv.slice(2);
  if (!editions.length) { console.error('usage: run.cjs <original.wasm> <dir> <edition>...'); process.exit(2); }
  const wasm = new WebAssembly.Module(fs.readFileSync(wasmPath));
  for (const edition of editions) {
    const at = ext => path.join(dir, `${edition}.${ext}`);
    const record = (to, lines, play) => {
      const out = fs.openSync(at(to), 'w');
      let chunks = [], size = 0;
      const flush = () => { fs.writeSync(out, Buffer.concat(chunks)); chunks = []; size = 0; };
      for (const line of lines) play(line, b => { chunks.push(b); size += b.length; if (size > 1 << 24) flush(); });
      flush(); fs.closeSync(out);
      return lines.length;
    };
    const read = from => fs.readFileSync(at(from), 'utf8').split('\n').filter(Boolean);
    const [bag, ...phases] = read('stages');
    const heroes = bag.split('\t').slice(1).map(Number);
    const start = () => {
      const game = load(wasm, at('image'));
      loadStages(game, read('flow').filter(line => line.startsWith('stage\t')));
      return game;
    };
    let game = start();
    const walks = read('flow').filter(line => line.startsWith('walk'));
    const walked = record('flow-trace', walks, (line, write) => playStages(game, heroes, line, write));
    record('whole-trace', walks, (line, write) => { if (!playWhole(game, heroes, line, write)) game = start(); });
    const entered = record('stage-trace', phases, (line, write) => enterPhase(game, heroes, line, write));
    const scenes = fs.existsSync(at('scenes')) ? record('trace', read('scenes'), (line, write) => play(game, line, write)) : 0;
    console.log(`${edition}: ${game.files.size} objects, ${entered} phases, ${walked} chapters, ${scenes} scenes`);
  }
}

module.exports = { load, loadStages };
if (require.main === module) main();
