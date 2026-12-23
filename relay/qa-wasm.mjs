// Local game files required. Run after tools/build_engine.py --qa and npm ci --prefix relay.
// node relay/qa-wasm.mjs [--long]
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {EventEmitter, once} from 'node:events';
import {existsSync, readFileSync} from 'node:fs';
import {WebSocket} from 'ws';
import {open} from '../tools/qa_runtime.cjs';
import {openLink} from './link.mjs';
import {PROTOCOL} from './rooms.mjs';
import {listen} from './server.mjs';

const transports = ['ws', 'http', 'tcp', 'udp'];
const fighters = [11, 7, 8, 5];
const targetWasm = new URL('../target/qa/qa.wasm', import.meta.url);
const legacyWasm = new URL('../build_wasm_obj/qa.wasm', import.meta.url);
const binary = readFileSync(existsSync(targetWasm) ? targetWasm : legacyWasm);
const state = m => JSON.parse(m.UTF8ToString(m._lf2_web_get_state_json()));
const hash = m => m._lf2_web_online_hash() >>> 0;

function connect(server, kind) {
  const web = kind === 'ws';
  const port = {ws: server.port, http: server.port, tcp: server.tcpPort, udp: server.udpPort}[kind];
  const link = web ? new WebSocket('ws://127.0.0.1:' + port + '/ws') : openLink(kind, '127.0.0.1', port);
  const queue = [], events = new EventEmitter();
  let closed = false;
  link.on('message', data => {
    queue.push(web ? JSON.parse(data) : data);
    events.emit('wake');
  });
  const stop = () => { closed = true; events.emit('wake'); };
  link.on('close', stop).on('error', stop);
  return {
    ready: once(link, 'open', {signal: AbortSignal.timeout(8000)}),
    close: () => web ? link.terminate() : link.close(),
    send: data => link.send(web ? JSON.stringify(data) : data),
    async get(type) {
      const signal = AbortSignal.timeout(5000);
      for (;;) {
        const msg = queue.shift();
        if (msg?.type === type) return msg;
        // Room broadcasts can arrive between any two expected protocol messages.
        if (msg?.type === 'room') continue;
        if (msg) assert.fail(kind + ' expected ' + type + ', received ' + (msg.error || msg.reason || msg.type));
        assert.ok(!closed, kind + ' closed before ' + type);
        await once(events, 'wake', {signal}).catch(() => assert.fail(kind + ' timed out waiting for ' + type));
      }
    },
  };
}

// Enter via each client's own P1 keyboard, then consume the same mask as the UI.
function keysFor(m, slot, frame) {
  const direction = [16, 32, 64, 128][slot];
  const cycle = (frame + slot * 3) % 41;
  const keys = frame <= 10 ? direction : cycle < 12 ? direction : cycle === 20 ? 8 : cycle === 30 ? 4 : 0;
  for (const [i, key] of [...'WSADJKL'].entries())
    m._lf2_web_send_vk(key.charCodeAt(0), keys & (128 >> i) ? 1 : 0);
  assert.equal(m._lf2_web_online_input(), keys);
  return keys;
}

async function match(edition, mode, lost, long = false) {
  const total = long ? 612 : 72;
  const disconnectAt = long ? 545 : 64;
  const config = {mode, map: [2, 0, 50][mode], difficulty: 1, delay: 4,
    bots: long ? [] : [{fighter: 1, team: 1}]};
  // Only the relay clock changes in the longer run. Network traffic and the
  // simulation still go through the normal commands and frame barriers.
  const server = await listen({port: 0, tcpPort: 0, udpPort: 0, now: long ? () => Date.now() * 2 : Date.now});
  const clients = [], engines = [], history = [];
  const all = type => Promise.all(clients.map(c => c.get(type)));
  let build, game, batches = 0;
  const load = async slot => {
    const {Module, manifest} = await open(edition);
    const digest = createHash('sha256').update(binary).update(JSON.stringify(manifest.files)).digest('hex');
    build ??= digest;
    assert.equal(digest, build);
    assert.ok(!engines.includes(Module));
    Module._lf2_web_set_master_volume(0);
    engines[slot] = Module;
  };
  const same = frame => {
    const expected = hash(engines[0]);
    for (const [i, m] of engines.entries())
      assert.equal(hash(m), expected, edition + ' ' + transports[i] + ' diverged at frame ' + frame);
  };
  const check = frame => {
    same(frame);
    clients.forEach((c, i) => c.send({...game, type: 'check', frame, hash: hash(engines[i])}));
  };

  async function synchronize(frame) {
    const prep = await all('prepare');
    const {seed, slots, game: id, epoch} = prep[0];
    if (game) {
      assert.equal(id, game.game);
      assert.equal(epoch, game.epoch + 1);
    }
    game = {game: id, epoch};
    for (const [slot, p] of prep.entries()) {
      assert.deepEqual(p, {type: 'prepare', ...game, slot, frame, seed, config, slots});
      if (frame && slot !== lost) continue;
      const m = engines[slot];
      assert.equal(m._lf2_web_online_begin(mode, config.map, config.difficulty, seed, slot,
        ...slots, ...Array(8 - slots.length).fill(0)), 1);
      const initial = state(m);
      assert.equal(initial.onlineFrame, 0);
      assert.equal(initial.localSlot, slot);
      assert.deepEqual(initial.humanPlayers.map(p => p.charId), fighters);
      assert.equal(initial.fighters.length, slots.length);
      if (frame) {
        m._lf2_web_online_catchup(1);
        for (let from = 1; from <= frame;) {
          clients[slot].send({...game, type: 'replay', from});
          const replay = await clients[slot].get('history');
          assert.equal(replay.from, from);
          assert.equal(replay.game, id);
          assert.equal(replay.epoch, epoch);
          const data = Buffer.from(replay.data, 'base64');
          assert.ok(data.length && data.length % 4 === 0 && data.length / 4 <= frame - from + 1);
          for (let i = 0; i < data.length; i += 4, ++from) {
            const keys = [...data.subarray(i, i + 4)];
            assert.deepEqual(keys, history[from]);
            assert.equal(m._lf2_web_online_step(from, ...keys), 1);
          }
          ++batches;
        }
        m._lf2_web_online_catchup(0);
        assert.equal(state(m).onlineFrame, frame);
      }
    }
    check(frame);
    for (const go of await all('go')) assert.deepEqual(go, {type: 'go', ...game, frame});
  }

  async function play(first, last) {
    // Do not send past the planned disconnect. All clients should stop on
    // exactly the same frame and the new epoch must rebuild its own input queue.
    const before = state(engines[0]).fighters;
    let next = first;
    for (let frame = first; frame <= last; ++frame) {
      while (next <= Math.min(last, frame + config.delay - 1)) {
        history[next] = engines.map((m, i) => keysFor(m, i, next));
        clients.forEach((c, i) => c.send({...game, type: 'input', frame: next, keys: history[next][i]}));
        ++next;
      }
      const messages = await all('frame').catch(err => {
        throw new Error(edition + ' at frame ' + frame, {cause: err});
      });
      for (const [i, msg] of messages.entries()) {
        assert.deepEqual(msg, {type: 'frame', ...game, frame, keys: history[frame]});
        assert.equal(engines[i]._lf2_web_online_step(frame, ...msg.keys), 1);
      }
      if (frame === 6) {
        const after = state(engines[0]).fighters;
        assert.ok(after[0].x > before[0].x && after[1].x < before[1].x);
        assert.ok(after[2].z > before[2].z && after[3].z < before[3].z);
      }
      if (frame % 60 === 0) check(frame);
      else same(frame);
    }
  }

  try {
    for (let i = 0; i < 4; ++i) await load(i);
    const base = {edition, build, v: PROTOCOL};
    let code;
    for (const [slot, kind] of transports.entries()) {
      const c = connect(server, kind);
      clients.push(c);
      await c.ready;
      c.send({...base, type: slot ? 'join' : 'create', name: kind, fighter: fighters[slot], code, config});
      const seat = await c.get('seat');
      code ??= seat.code;
      assert.equal(seat.code, code);
      c.ticket = seat.ticket;
    }
    clients.forEach(c => c.send({type: 'ready', ready: true}));
    let room;
    do room = await clients[0].get('room');
    while (room.players.length !== 4 || !room.players.every(p => p.ready));
    clients[0].send({type: 'start'});
    await synchronize(0);
    await play(1, disconnectAt);

    const {ticket} = clients[lost];
    clients[lost].close();
    const witness = clients[lost === 0 ? 1 : 0];
    do room = await witness.get('room'); while (room.phase !== 'waiting');
    assert.equal(room.players[lost].connected, false);
    await load(lost);
    const replacement = clients[lost] = connect(server, transports[lost]);
    await replacement.ready;
    replacement.send({...base, type: 'resume', ticket});
    const seat = await replacement.get('seat');
    assert.equal(seat.code, code);
    assert.notEqual(seat.ticket, ticket);
    await synchronize(disconnectAt);
    if (long) assert.ok(batches > 1);
    await play(disconnectAt + 1, total);
    for (const m of engines) assert.equal(state(m).onlineFrame, total);
    clients[0].send({...game, type: 'abort'});
    await all('ended');
    console.log(JSON.stringify({edition, mode, frames: total, checkpoints: Math.floor(total / 60),
      reconnected: transports[lost], replayed: disconnectAt, batches}));
  } finally {
    clients.forEach(c => c.close());
    for (const m of engines) m._lf2_web_online_end();
    await server.close();
  }
}

if (process.argv.includes('--long')) {
  await match('vanilla', 0, 3, true);
} else {
  for (const args of [['vanilla', 0, 0], ['ver1', 1, 1], ['ver2', 2, 2], ['ver3', 0, 3], ['ntsd', 1, 3]])
    await match(...args);
}
