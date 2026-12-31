// Usage: node tests/qa_rollback.cjs [edition ...] [--bench], after tools/build_engine.py --release --qa.
// Four pages play rollback matches of a room through Module.rollback of web/lf2_loader.js, without a relay: `Relay`
// below does what it does with the messages, and shows in which order a page calls the functions. Needs game files.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { performance } = require('node:perf_hooks');
const vm = require('node:vm');
const { mount } = require('../tools/qa_runtime.cjs');

const ROOT = path.resolve(__dirname, '..');
const LOADER = new vm.Script(fs.readFileSync(path.join(ROOT, 'web/lf2_loader.js'), 'utf8'), { filename: 'web/lf2_loader.js' });
const EDITIONS = ['vanilla', 'ver1', 'ver2', 'ver3', 'ntsd'];
const FRAME_MS = 33;
const DGRAM_LIMIT = 4096;
const [UP, DOWN, LEFT, RIGHT, ATTACK, JUMP, DEFEND] = [128, 64, 32, 16, 8, 4, 2];
const fighter = (id, team, computer = false) => id | team << 16 | Number(computer) << 24;

const state = m => JSON.parse(m.UTF8ToString(m._lf2_web_get_state_json()));

// The engine behind the loader of the page, with the data of an edition and nothing to draw on.
async function openPage(edition) {
  const element = () => null;
  const sandbox = {
    console, TextEncoder, TextDecoder, WebAssembly, performance, addEventListener() {},
    document: { currentScript: { src: 'http://127.0.0.1/lf2_kate.js' }, getElementById: element, addEventListener() {} },
    Module: { noInitialRun: true, wasmBinary: fs.readFileSync(path.join(ROOT, 'target/qa/qa.wasm')) },
  };
  sandbox.window = sandbox;
  LOADER.runInNewContext(sandbox);
  const Module = await sandbox.Module.ready;
  mount(Module, process.env.LF2_DIST_DIR || path.join(ROOT, 'dist'), edition, /\.(dat|txt)$/i);
  assert.ok(Module._qa_init(EDITIONS.indexOf(edition)), 'no game data for ' + edition);
  return Module;
}

function press(m, keys) {
  for (const [i, key] of [...'WSADJKL'].entries()) m._lf2_web_send_vk(key.charCodeAt(0), keys & 128 >> i ? 1 : 0);
}

// Passes the messages on after `latency` to `latency + jitter` frames, or loses them. The same every time.
class Relay {
  constructor({ latency = 0, jitter = 0, loss = 0 } = {}) {
    Object.assign(this, { latency, jitter, loss, frame: 0, random: 0x2545f491, wire: [], largest: 0 });
  }

  below(end) {
    this.random ^= this.random << 13;
    this.random ^= this.random >>> 17;
    this.random ^= this.random << 5;
    return (this.random >>> 0) % end;
  }

  // What the page in seat `from` sends: {type: 'dgram', out: [[seat, base64], ...]}
  send(from, text) {
    this.largest = Math.max(this.largest, text.length);
    assert.ok(text.length <= DGRAM_LIMIT);
    const { type, out } = JSON.parse(text);
    assert.equal(type, 'dgram');
    assert.ok(out.length <= 16);
    for (const to of new Set(out.map(([seat]) => seat))) {
      if (this.below(100) < this.loss) continue;
      const data = out.filter(([seat]) => seat === to).map(([, datagram]) => datagram);
      this.wire.push({ due: this.frame + 1 + this.latency + this.below(this.jitter + 1), to, text: JSON.stringify({ type, from, data }) });
    }
  }

  // The messages that reach the page in seat `to` now.
  receive(to) {
    const arrived = this.wire.filter(message => message.to === to && message.due <= this.frame);
    this.wire = this.wire.filter(message => !arrived.includes(message));
    return arrived.map(message => JSON.parse(message.text));
  }
}

// 1. `prepare` of the relay names the match. Every page sets it up and answers with the hash of frame 0. After `go` all
// of them start.
function begin(pages, config) {
  const hashes = pages.map((m, slot) => {
    assert.equal(m.rollback.rules(), 1);
    assert.equal(m.rollback.beginRoom({ ...config, slot }), true);
    assert.equal(m.rollback.phase(), 'ready');
    return m.rollback.startHash();
  });
  assert.notEqual(hashes[0], 0);
  assert.ok(hashes.every(hash => hash === hashes[0]), 'they begin differently: ' + hashes);
  for (const m of pages) {
    assert.equal(m.rollback.start(), true);
    assert.equal(m.rollback.phase(), 'running');
  }
}

// 2. For every picture, or when a timer or a message wakes a hidden page up. Returns how long the engine took.
function play(m, slot, relay, nowMs) {
  for (const { from, data } of relay.receive(slot))
    for (const datagram of data) assert.equal(m.rollback.receive(from, Buffer.from(datagram, 'base64')), true);
  const before = performance.now();
  assert.equal(m.rollback.advance(nowMs), true);
  const took = performance.now() - before;
  const out = m.rollback.takeDatagrams().map(({ to, data }) => [to, Buffer.from(data).toString('base64')]);
  for (let i = 0; i < out.length; i += 16) relay.send(slot, JSON.stringify({ type: 'dgram', out: out.slice(i, i + 16) }));
  return took;
}

// Goes after the nearest enemy that is still standing. Leaves the score board if it is the host.
function fight(m, slot, frame) {
  const { fighters, roundEnding } = state(m);
  const me = fighters.find(f => f.slot === slot);
  const distance = f => Math.abs(f.x - me.x) + 3 * Math.abs(f.z - me.z);
  const [enemy] = fighters.filter(f => f.hp > 0 && f.team !== me?.team).sort((a, b) => distance(a) - distance(b));
  if (!me || !enemy) return roundEnding && slot === 0 && frame % 40 < 3 ? ATTACK : 0;
  const [dx, dz] = [enemy.x - me.x, enemy.z - me.z];
  let keys = 0;
  if (Math.abs(dz) > 6) keys |= dz < 0 ? UP : DOWN;
  if (Math.abs(dx) > 40 || frame % 16 < 2) keys |= dx < 0 ? LEFT : RIGHT;
  if (Math.abs(dx) < 80 && Math.abs(dz) < 14 && frame % (5 + slot) < 2) keys |= ATTACK;
  if (frame % 97 === 7 * slot) keys |= JUMP;
  if (frame % 61 === 5 * slot) keys |= DEFEND;
  return keys;
}

// Plays a match to its end and compares it with the same inputs in lockstep.
async function playMatch(edition) {
  const pages = await Promise.all([0, 1, 2, 3].map(() => openPage(edition)));
  const config = {
    mode: 0, map: 99, difficulty: 1, hp: 500, seed: 77,
    slots: [fighter(11, 1), fighter(7, 2), fighter(8, 1), fighter(5, 2), fighter(1, 1, true), fighter(6, 2, true), 0, 0],
  };
  begin(pages, config);
  const relay = new Relay({ latency: 2, jitter: 3, loss: 15 });
  const inputs = [], tapped = [0, 0, 0, 0];
  let finished = 0;
  for (let nowMs = 1000; finished < pages.length; nowMs += FRAME_MS) {
    assert.ok(++relay.frame < 20000, 'no result after ten minutes');
    finished = 0;
    for (const [slot, m] of pages.entries()) {
      const { tick } = m.rollback.stats();
      const keys = fight(m, slot, relay.frame);
      press(m, keys);
      tapped[slot] |= keys;
      play(m, slot, relay, nowMs);
      // Pages that drift apart run a little faster or slower, so this can be no frame or two. What was tapped before
      // counts for the first one.
      for (let ran = tick + 1; ran <= m.rollback.stats().tick; ran++) {
        (inputs[ran] ??= [0, 0, 0, 0])[slot] = keys | tapped[slot];
        tapped[slot] = 0;
      }
      // 3. The page sends `finish` with the outcome once, and goes on until the relay ends the match: the others may
      // still need its last inputs.
      assert.notEqual(m.rollback.phase(), 'desync', JSON.stringify(m.rollback.stats()));
      finished += Number(m.rollback.phase() === 'over');
    }
  }
  const outcomes = pages.map(m => ({ ...m.rollback.outcome() }));
  const stats = pages.map(m => m.rollback.stats());
  for (const outcome of outcomes) assert.deepEqual(outcome, outcomes[0]);
  const ends = pages.map(m => state(m).fighters);
  // 4. After `ended`. The outcome stays.
  for (const [i, m] of pages.entries()) {
    m.rollback.end();
    assert.equal(m.rollback.phase(), 'none');
    assert.deepEqual({ ...m.rollback.outcome() }, outcomes[i]);
    assert.deepEqual(m.rollback.takeDatagrams().length, 0);
  }

  const [lockstep] = pages;
  assert.equal(lockstep._lf2_web_online_start_hp(config.hp), 1);
  assert.equal(lockstep._lf2_web_online_begin(config.mode, config.map, config.difficulty, config.seed, 0, ...config.slots), 1);
  const { frame, result } = outcomes[0];
  for (let i = 1; i <= frame; i++) assert.equal(lockstep._lf2_web_online_step(i, ...inputs[i]), i === frame ? 2 : 1, 'frame ' + i);
  const end = state(lockstep);
  assert.equal(end.onlineResult, result);
  for (const fighters of ends) assert.deepEqual(fighters, end.fighters);
  lockstep._lf2_web_online_end();

  const [{ totalRollbacks, totalResimFrames }] = stats;
  assert.ok(totalRollbacks > 50, 'hardly ever went back');
  console.log(`${edition}: frame ${frame}, result ${result}, ${totalRollbacks} rollbacks of ${(totalResimFrames / totalRollbacks).toFixed(1)} frames, largest message ${relay.largest} bytes`);
}

// How long the first of four pages takes for a frame without a rollback, and for one that also goes back 4 or 8 frames.
async function measure(edition) {
  const pages = await Promise.all([0, 1, 2, 3].map(() => openPage(edition)));
  const config = {
    mode: 0, map: 99, difficulty: 1, hp: 5000, seed: 77,
    slots: [fighter(11, 1), fighter(7, 2), fighter(8, 1), fighter(5, 2),
      fighter(1, 1, true), fighter(6, 2, true), fighter(4, 1, true), fighter(2, 2, true)],
  };
  for (const depth of [0, 4, 8]) {
    begin(pages, config);
    const relay = new Relay({ latency: Math.max(0, depth - 1) });
    const times = [];
    let nowMs = 1000 * (depth + 1) * 100;
    for (relay.frame = 1; relay.frame <= 1500; relay.frame++, nowMs += FRAME_MS + 1) {
      for (const [slot, m] of pages.entries()) {
        // Without a rollback everybody has to be predictable. Otherwise the others change their keys in every frame.
        const keys = depth && slot ? [RIGHT, LEFT, UP, DOWN, ATTACK, JUMP, DEFEND][(relay.frame * (slot + 2)) % 7] : 0;
        press(m, keys);
        const took = play(m, slot, relay, nowMs);
        // The first frames warm the compiler up.
        if (slot === 0 && relay.frame > 300 && m.rollback.stats().rollbackDepth === depth) times.push(took);
      }
    }
    const objects = state(pages[0]).activeObjects;
    for (const m of pages) m.rollback.end();
    times.sort((a, b) => a - b);
    assert.ok(times.length > 500, `only ${times.length} frames went back ${depth}`);
    const at = share => times[Math.floor(share * (times.length - 1))].toFixed(2);
    console.log(`${edition}: ${depth} frames back: median ${at(0.5)} ms, 95 % ${at(0.95)} ms, 99 % ${at(0.99)} ms, of ${times.length} frames, ${objects} objects at the end`);
  }
}

(async () => {
  const names = process.argv.slice(2).filter(arg => arg !== '--bench');
  for (const name of names) assert.ok(EDITIONS.includes(name), 'unknown edition ' + name);
  const bench = process.argv.includes('--bench');
  for (const edition of names.length ? names : EDITIONS) await (bench ? measure : playMatch)(edition);
})().catch(err => {
  console.error(err);
  process.exitCode = 1;
});
