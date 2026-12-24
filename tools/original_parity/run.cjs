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

const [wasmPath, dir, ...editions] = process.argv.slice(2);
if (!editions.length) { console.error('usage: run.cjs <original.wasm> <dir> <edition>...'); process.exit(2); }
const wasm = new WebAssembly.Module(fs.readFileSync(wasmPath));
for (const edition of editions) {
  const at = ext => path.join(dir, `${edition}.${ext}`);
  const game = load(wasm, at('image'));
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
  const entered = record('stage-trace', phases, (line, write) => enterPhase(game, heroes, line, write));
  const scenes = fs.existsSync(at('scenes')) ? record('trace', read('scenes'), (line, write) => play(game, line, write)) : 0;
  console.log(`${edition}: ${game.files.size} objects, ${entered} phases, ${scenes} scenes`);
}
