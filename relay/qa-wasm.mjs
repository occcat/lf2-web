// Local game files required. Run after tools/build_engine.py --qa and npm ci --prefix relay.
// node relay/qa-wasm.mjs [--long | --rollback [edition ...]]
import assert from 'node:assert/strict';
import {EventEmitter, once} from 'node:events';
import {WebSocket} from 'ws';
import {open, openPage} from '../tools/qa_runtime.cjs';
import {openLink} from './link.mjs';
import {openLine} from './qa-line.mjs';
import {PROTOCOL} from './rooms.mjs';
import {listen} from './server.mjs';

const transports = ['ws', 'http', 'tcp', 'udp'];
const fighters = [11, 7, 8, 5];
const state = m => JSON.parse(m.UTF8ToString(m._lf2_web_get_state_json()));
const hash = m => m._lf2_web_online_hash() >>> 0;

// `take` gets every message first, and says whether it was for it. The others wait for get().
function connect(server, kind, {url, take = () => false} = {}) {
  const web = kind === 'ws';
  const port = {ws: server.port, http: server.port, tcp: server.tcpPort, udp: server.udpPort}[kind];
  const link = web ? new WebSocket(url ?? 'ws://127.0.0.1:' + port + '/ws') : openLink(kind, '127.0.0.1', port);
  const queue = [], events = new EventEmitter();
  let closed = false;
  link.on('message', data => {
    const msg = web ? JSON.parse(data) : data;
    if (take(msg)) return;
    queue.push(msg);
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
    const {Module} = await open(edition);
    // What the page sends: the engine sums itself and its game data up.
    const digest = Module.UTF8ToString(Module._lf2_web_online_build());
    assert.match(digest, /^[a-f0-9]{64}$/);
    build ??= digest;
    assert.equal(digest, build);
    assert.ok(!engines.includes(Module));
    Module._lf2_web_set_master_volume(0);
    // The page gives every player a seed of their own. Only that of the room may count.
    Module._lf2_web_set_random_seed(slot + 1);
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
      // The relay fills in the rules that a client leaves out.
      assert.deepEqual(p, {type: 'prepare', ...game, slot, frame, seed, config: {...config, auto: false, hp: 500}, slots});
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

// A rollback match, played until somebody has won. `kinds` has one entry for each player. Those on `line` reach the
// relay over a bad line with these properties, the others directly.
async function apart(edition, kinds, bots, bad) {
  // The time of the engines passes so much faster, and the line is as much shorter. The relay allows each player 120
  // messages in a second of ours, so it cannot be much more.
  const SPEED = 3;
  const server = await listen({port: 0, tcpPort: 0, udpPort: 0});
  const {trip, jitter, ...lost} = bad;
  const line = await openLine({to: 'ws://127.0.0.1:' + server.port + '/ws', trip: trip / SPEED, jitter: jitter / SPEED, ...lost});
  const now = () => performance.now() * SPEED;
  const players = [];
  const config = {mode: 0, map: 2, difficulty: 1, delay: 3, auto: true, hp: 500, bots, rollback: true};
  let clock;
  try {
    let code;
    for (const [slot, kind] of kinds.entries()) {
      const {Module} = await openPage(edition);
      Module._lf2_web_set_master_volume(0);
      Module._lf2_web_set_random_seed(slot + 1);
      const player = {Module, engine: Module.rollback, sent: 0};
      const take = msg => {
        if (msg.type === 'dgram')
          for (const data of msg.data) assert.ok(player.engine.receive(msg.from, Buffer.from(data, 'base64')), 'refused by ' + kind);
        else if (msg.type === 'ended') player.ended = msg;
        else return msg.type === 'pong';
        return true;
      };
      const client = player.client = connect(server, kind === 'line' ? 'ws' : kind, {url: kind === 'line' ? line.url : undefined, take});
      players.push(player);
      await client.ready;
      const rb = player.engine.rules();
      assert.ok(rb > 0, 'the engine has no rollback for rooms');
      client.send({v: PROTOCOL, edition, build: Module.UTF8ToString(Module._lf2_web_online_build()), rb, name: kind + slot,
        fighter: fighters[slot], type: slot ? 'join' : 'create', code, config});
      const seat = await client.get('seat');
      assert.ok(seat.rev >= 3);
      code ??= seat.code;
    }
    players.forEach(({client}) => client.send({type: 'ready', ready: true}));
    let room;
    do room = await players[0].client.get('room');
    while (room.players.length !== kinds.length || !room.players.every(p => p.ready));
    players[0].client.send({type: 'start'});
    await Promise.all(players.map(async (player, slot) => {
      const {client, engine} = player, prep = await client.get('prepare');
      assert.equal(prep.rollback, engine.rules());
      const {mode, map, difficulty, hp} = prep.config;
      player.game = {game: prep.game, epoch: prep.epoch};
      assert.ok(engine.beginRoom({mode, map, difficulty, hp, seed: prep.seed, slot, slots: prep.slots}));
      client.send({...player.game, type: 'check', frame: 0, hash: engine.startHash()});
      await client.get('go');
      engine.start();
    }));

    // Everybody walks up to the nearest opponent and hits, by what is on the own screen, and looks again a few times a
    // second. The fallen do nothing: with a jump, the host would have everybody stand up again after the match.
    const drive = (player, slot) => {
      const {Module, engine, client, game} = player, turn = Math.floor(now() / 130);
      if (turn !== player.turn) {
        player.turn = turn;
        const {fighters} = state(Module), me = fighters.find(f => f.slot === slot);
        const far = f => Math.abs(f.x - me.x) + 2 * Math.abs(f.z - me.z);
        const [goal] = me?.hp > 0 ? fighters.filter(f => f.team !== me.team && f.hp > 0)
          .sort((a, b) => far(a) - far(b)) : [];
        const beside = goal && Math.abs(goal.x - me.x) < 60, level = goal && Math.abs(goal.z - me.z) < 10;
        const keys = !goal ? 0 : (level ? 0 : goal.z > me.z ? 64 : 128) |
          (beside && level && turn % 2 ? 8 : goal.x > me.x ? 16 : 32) | (turn % 23 === 0 ? 4 : 0);
        for (const [i, key] of [...'WSADJKL'].entries()) Module._lf2_web_send_vk(key.charCodeAt(0), keys & (128 >> i) ? 1 : 0);
      }
      engine.advance(now());
      const out = engine.takeDatagrams().map(({to, data}) => [to, Buffer.from(data).toString('base64')]);
      while (out.length) {
        client.send({...game, type: 'dgram', out: out.splice(0, 12)});
        player.sent++;
      }
      const stats = engine.phase() === 'desync' ? engine.stats() : null;
      assert.equal(stats, null, `player ${slot + 1} is out of step at frame ${stats?.desyncFrame}`);
      if (engine.phase() === 'over' && !player.told) client.send({...game, type: 'finish', ...player.told = {...engine.outcome()}});
    };
    const started = performance.now();
    await new Promise((done, fail) => {
      clock = setInterval(() => {
        try {
          for (const [slot, player] of players.entries()) if (!player.ended) drive(player, slot);
          if (players.every(player => player.ended)) done();
          assert.ok(performance.now() - started < 90000, 'nobody has won: ' + players.map(({Module, engine}) => {
            const {tick, confirmedTick, stalledTicks} = engine.stats();
            const health = state(Module).fighters.map(f => f.team + ':' + f.hp);
            return `frame ${tick}, sure of ${confirmedTick}, waited ${stalledTicks}, health ${health}`;
          }).join('; '));
        } catch (err) { fail(err); }
      }, 4);
    });
    const seconds = (performance.now() - started) / 1000;
    const {told} = players[0], {result} = players[0].ended;
    assert.ok(told, players[0].ended.reason);
    for (const [slot, player] of players.entries()) {
      assert.deepEqual(player.told, told, `player ${slot + 1} has another result`);
      assert.equal(player.ended.result, told.result);
    }
    const stats = players.map(({engine}) => engine.stats());
    if (trip) assert.ok(stats.every(({totalRollbacks}) => totalRollbacks > 0), 'nothing had to be corrected');
    console.log(JSON.stringify({edition, players: kinds.join(), bots: bots.length, ...bad, frames: told.frame, result,
      again: stats.map(s => +(s.totalResimFrames / told.frame).toFixed(2)), waited: stats.map(s => s.stalledTicks),
      messages: players.map(({sent}) => +(sent / seconds / SPEED).toFixed(1))}));
  } finally {
    clearInterval(clock);
    players.forEach(({client, engine}) => { client.close(); engine?.end(); });
    await line.close();
    await server.close();
  }
}

if (process.argv.includes('--rollback')) {
  const bot = team => ({fighter: 1, team});
  const matches = [
    ['vanilla', ['line', 'line'], [], {trip: 70, jitter: 20}],
    ['ver1', ['line', 'line', 'udp'], [bot(4)], {trip: 150, jitter: 40}],
    ['ntsd', ['line', 'http', 'tcp', 'udp'], [bot(1), bot(2)], {trip: 100, jitter: 60, loss: 2, drop: 5}],
    ['ver2', ['line', 'line'], [bot(1), bot(2)], {trip: 0, jitter: 0}],
    ['ver3', ['line', 'line', 'line', 'line'], [], {trip: 70, jitter: 120, drop: 10}],
  ].filter(([edition]) => !process.argv[3] || process.argv.includes(edition, 3));
  // Two at a time. Each takes as long as the match, and four engines keep a processor busy.
  await Promise.all([0, 1].map(async first => {
    for (let i = first; i < matches.length; i += 2) await apart(...matches[i]);
  }));
} else if (process.argv.includes('--long')) {
  await match('vanilla', 0, 3, true);
} else {
  for (const args of [['vanilla', 0, 0], ['ver1', 1, 1], ['ver2', 2, 2], ['ver3', 0, 3], ['ntsd', 1, 3]])
    await match(...args);
}
