// The desktop program and the engine of the web page in one room, through the real relay.
// Local game files required. Run after `python tools/build_engine.py --release --qa --desktop`
// and `npm ci --prefix relay`:
//   node relay/qa-desktop.mjs [edition ...]
// LF2_DESKTOP_BIN names another program than target/desktop/lf2-desktop, LF2_DIST_DIR other game
// files than dist/, as in a worktree.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {EventEmitter, once} from 'node:events';
import {existsSync} from 'node:fs';
import net from 'node:net';
import {createInterface} from 'node:readline';
import {fileURLToPath} from 'node:url';
import {WebSocket} from 'ws';
import {open, openPage} from '../tools/qa_runtime.cjs';
import {openLink} from './link.mjs';
import {onlyHas} from './one-edition.mjs';
import {PROTOCOL} from './rooms.mjs';
import {listen} from './server.mjs';

const here = file => fileURLToPath(new URL(file, import.meta.url));
const program = process.env.LF2_DESKTOP_BIN ||
  here('../target/desktop/lf2-desktop' + (process.platform === 'win32' ? '.exe' : ''));
const assets = process.env.LF2_DIST_DIR || here('../dist');
assert.ok(existsSync(program), 'Missing ' + program + '; run: python tools/build_engine.py --desktop');
// The relay runs the match this much faster than a player would see it. A frame still waits for
// the buttons of both sides.
const SPEED = 4;
const state = m => JSON.parse(m.UTF8ToString(m._lf2_web_get_state_json()));
const hash = m => m._lf2_web_online_hash() >>> 0;

// The page's side of a room: a WebSocket, as in the browser, or the line of another program. `take` gets every message
// first, and says whether it was for it.
function page(server, kind = 'ws', take = () => false) {
  const web = kind === 'ws';
  const link = web ? new WebSocket('ws://127.0.0.1:' + server.port + '/ws')
    : openLink(kind, '127.0.0.1', {tcp: server.tcpPort, udp: server.udpPort}[kind]);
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
  const send = data => link.send(web ? JSON.stringify(data) : data);
  let beat;
  return {
    ready: once(link, 'open', {signal: AbortSignal.timeout(8000)})
      .then(() => { beat = setInterval(() => closed || send({type: 'ping', time: 0}), 2000); }),
    close() { clearInterval(beat); web ? link.terminate() : link.close(); },
    send,
    // The next message of one of `types`. What the room says in between is kept in `room`.
    async get(...types) {
      const signal = AbortSignal.timeout(20000);
      for (;;) {
        const msg = queue.shift();
        if (msg && types.includes(msg.type)) return msg;
        if (msg?.type === 'room') this.room = msg;
        else if (msg && msg.type !== 'pong')
          assert.fail('expected ' + types + ', received ' + (msg.error || msg.reason || msg.type));
        if (msg) continue;
        assert.ok(!closed, 'the relay closed the line before ' + types);
        await once(events, 'wake', {signal}).catch(() => assert.fail('timed out waiting for ' + types));
      }
    },
    // How the match ended. Frames that were on the way before the relay knew are skipped.
    async ended() {
      for (;;) {
        const msg = await this.get('ended', 'frame');
        if (msg.type === 'ended') return msg;
      }
    },
    // Waits until the room is as `test` wants it.
    async until(test) {
      while (!this.room || !test(this.room)) this.room = await this.get('room');
      return this.room;
    },
  };
}

// Stands between the desktop program and the relay, to break its line. `cut` closes the line, and closes every new one
// for `ms` milliseconds. With `silent` it stays open on both ends, but nothing gets through any more, nor through a new
// one for so long: neither end knows until it has waited in vain.
async function weakLine(port) {
  const sockets = new Set(), pairs = new Set();
  let refused = false, quiet = Promise.resolve();
  const keep = socket => { sockets.add(socket.on('error', () => {}).on('close', () => sockets.delete(socket))); };
  const server = net.createServer(async near => {
    keep(near);
    await quiet;
    if (refused || near.destroyed) return void near.destroy();
    const far = net.connect(port, '127.0.0.1'), pair = {ends: [near, far], silent: false};
    keep(far);
    pairs.add(pair);
    for (const [from, to] of [[near, far], [far, near]]) {
      from.setNoDelay().on('data', data => pair.silent || to.write(data));
      from.on('close', () => { pairs.delete(pair); if (!pair.silent) to.destroy(); });
    }
  });
  await once(server.listen(0, '127.0.0.1'), 'listening');
  return {
    tcpPort: server.address().port,
    cut(ms) {
      refused = true;
      setTimeout(() => { refused = false; }, ms);
      for (const {ends} of pairs) ends.forEach(end => end.destroy());
    },
    silent(ms) {
      quiet = new Promise(done => setTimeout(done, ms));
      for (const pair of pairs) pair.silent = true;
    },
    close() { server.close(); sockets.forEach(socket => socket.destroy()); },
  };
}

// The desktop program without a window. It says in lines of JSON which room it sits in and how
// its match ended. Of two `--assets` the last one counts.
function desktop(server, edition, ...room) {
  const child = spawn(program, ['--headless', '--no-audio', '--assets', assets, '--edition', edition,
    '--room-relay', '127.0.0.1:' + server.tcpPort, '--room-name', 'Desktop', '--room-ready', ...room],
    {stdio: ['ignore', 'pipe', 'pipe']});
  const lines = [], events = new EventEmitter();
  let log = '', exit;
  createInterface({input: child.stdout}).on('line', line => { lines.push(line); events.emit('wake'); });
  child.stderr.setEncoding('utf8').on('data', text => { log += text; });
  child.on('exit', code => { exit = code; events.emit('wake'); });
  return {
    log: () => log,
    kill: () => child.kill(),
    // The next thing it says about its room.
    async said() {
      const signal = AbortSignal.timeout(60000);
      for (;;) {
        const line = lines.shift();
        if (line?.startsWith('{"room"')) return JSON.parse(line);
        if (line !== undefined) continue;
        assert.equal(exit, undefined, 'the desktop program ended early:\n' + log);
        await once(events, 'wake', {signal}).catch(() => assert.fail('the desktop program says nothing:\n' + log));
      }
    },
    async exited() {
      const signal = AbortSignal.timeout(20000);
      while (exit === undefined) await once(events, 'wake', {signal}).catch(() => assert.fail('still running:\n' + log));
      return exit;
    },
  };
}

// The first player walks about and hits, through the keys of the page.
function keysFor(m, frame) {
  const cycle = frame % 47;
  const keys = cycle < 10 ? 16 : cycle < 14 ? 8 : cycle < 24 ? 32 : cycle === 30 ? 4 : cycle === 36 ? 8 : 0;
  for (const [i, key] of [...'WSADJKL'].entries())
    m._lf2_web_send_vk(key.charCodeAt(0), keys & (128 >> i) ? 1 : 0);
  assert.equal(m._lf2_web_online_input(), keys);
  return keys;
}

// Plays the page's side until the match is decided, or for `frames` frames. Returns the last
// frame, the state there and the result.
async function play(web, m, slot, frames = Infinity) {
  const prep = await web.get('prepare');
  const game = {game: prep.game, epoch: prep.epoch};
  const {mode, map, difficulty, delay} = prep.config;
  assert.equal(prep.slot, slot);
  assert.equal(prep.rollback, undefined, 'the page cannot do that');
  assert.equal(m._lf2_web_online_begin(mode, map, difficulty, prep.seed, slot,
    ...prep.slots, ...Array(8 - prep.slots.length).fill(0)), 1);
  web.send({...game, type: 'check', frame: 0, hash: hash(m)});
  // Both sides have the same world, or the relay would not let the match go on.
  await web.get('go');
  let next = 1;
  for (let frame = 1; ; ++frame) {
    for (; next < frame + delay; ++next) web.send({...game, type: 'input', frame: next, keys: keysFor(m, next)});
    const msg = await web.get('frame');
    assert.equal(msg.frame, frame);
    const result = m._lf2_web_online_step(frame, ...msg.keys, ...Array(4 - msg.keys.length).fill(0));
    assert.ok(result, 'the engine of the page stopped at frame ' + frame);
    if (result === 2) {
      const vote = {frame, hash: hash(m), result: state(m).onlineResult};
      web.send({...game, type: 'finish', ...vote});
      return vote;
    }
    if (frame % 60 === 0) web.send({...game, type: 'check', frame, hash: hash(m)});
    if (frame >= frames && frame % 60 === 0) {
      // Call it off. The relay does not wait for the check of the desktop side, so what that has compared is looked at
      // when it says how the match ended.
      const last = {frame, hash: hash(m)};
      web.send({...game, type: 'input', frame: next, keys: 0});
      await web.get('frame');
      web.send({...game, type: 'abort'});
      return last;
    }
    assert.ok(frame < 20000, 'nobody won in 20000 frames');
  }
}

// The page opens a room with computers in it, the desktop program joins, and they fight it out.
async function pageHosts(edition) {
  const server = await listen({port: 0, tcpPort: 0, udpPort: 0, now: () => Date.now() * SPEED});
  const {Module: m} = await open(edition);
  const build = m.UTF8ToString(m._lf2_web_online_build());
  const {fighters, maps} = JSON.parse(m.UTF8ToString(m._lf2_web_online_options()));
  const web = page(server);
  let native;
  try {
    await web.ready;
    // Two computers on a side of their own decide the match, whatever the players do.
    const config = {mode: 0, map: maps[0].id, difficulty: -1, delay: 3,
      bots: [{fighter: fighters[1], team: 3}, {fighter: fighters[2], team: 3}]};
    web.send({v: PROTOCOL, type: 'create', edition, build, name: '网页', fighter: fighters[0], config});
    const {code} = await web.get('seat');

    // It takes the fighter and the team that its command line names, then gets ready.
    native = desktop(server, edition, '--room-join', code, '--room-fighter', String(fighters[3]), '--room-team', '4');
    assert.deepEqual(await native.said(), {room: code, seated: true});
    const room = await web.until(r => r.players.length === 2 && r.players[1].ready);
    const {rb, id, share, rtc, ...seat} = room.players[1];
    assert.deepEqual(seat, {name: 'Desktop', team: 4, fighter: fighters[3], ready: true, connected: true});
    assert.ok(rb > 0, 'it can do rollback, but the page has not asked for it');
    assert.equal(rtc, 1);
    web.send({type: 'ready', ready: true});
    await web.until(r => r.players.every(p => p.ready));
    web.send({type: 'start'});

    const last = await play(web, m, 0);
    const ended = await web.ended();
    assert.equal(ended.reason, '对局结束', 'the two sides disagree: ' + ended.reason);
    assert.equal(ended.result, last.result);
    const over = await native.said();
    assert.deepEqual({room: over.room, frame: over.frame, hash: over.hash, result: over.result},
      {room: code, ...last});
    assert.equal(await native.exited(), 0);
    console.log(JSON.stringify({edition, host: 'page', frames: last.frame, checkpoints: Math.floor(last.frame / 60),
      result: last.result, hash: last.hash}));
  } finally {
    native?.kill();
    web.close();
    m._lf2_web_online_end();
    await server.close();
  }
}

// The desktop program opens the room, the page joins as the web page did before it had rollback, and both run a part of
// a match in lockstep.
async function desktopHosts(edition) {
  const server = await listen({port: 0, tcpPort: 0, udpPort: 0, now: () => Date.now() * SPEED});
  const {Module: m} = await open(edition);
  const build = m.UTF8ToString(m._lf2_web_online_build());
  const {fighters} = JSON.parse(m.UTF8ToString(m._lf2_web_online_options()));
  const native = desktop(server, edition, '--room-create');
  const web = page(server);
  try {
    const {room: code} = await native.said();
    assert.match(code, /^\d{6}$/);
    await web.ready;
    web.send({v: PROTOCOL, type: 'lookup', code});
    const {share, ...found} = await web.get('found');
    assert.deepEqual(found, {type: 'found', edition, code, build});
    web.send({v: PROTOCOL, type: 'join', code, edition, build, name: '网页', fighter: fighters[1]});
    await web.get('seat');
    const {config, players} = await web.until(r => r.players.length === 2);
    assert.deepEqual([config.rollback, players[0].rb > 0, players[1].rb], [true, true, undefined]);
    web.send({type: 'ready', ready: true});

    // The host starts by itself once everybody is ready.
    const last = await play(web, m, 1, 240);
    const ended = await web.ended();
    assert.equal(ended.reason, '本局已取消，回到准备区');
    const over = await native.said();
    assert.equal(over.result, null);
    assert.ok(over.frame >= last.frame, 'the desktop side ran ' + over.frame + ' frames');
    assert.equal(over.hash, last.hash, 'what it last compared is the same state');
    assert.equal(await native.exited(), 0);
    console.log(JSON.stringify({edition, host: 'desktop', frames: last.frame, checkpoints: last.frame / 60, hash: last.hash}));
  } finally {
    native.kill();
    web.close();
    m._lf2_web_online_end();
    await server.close();
  }
}

// Both can play with rollback, and do so until somebody has won. The page is on a line of `kind`, on which everything
// takes `trip` milliseconds there and back. `trouble` names what happens to the line of the desktop program two seconds
// after the start, and for how many milliseconds, see `weakLine`. Then it comes back, and the match goes on.
async function apart(edition, kind, host, trip, trouble) {
  const server = await listen({port: 0, tcpPort: 0, udpPort: 0});
  const line = trouble ? await weakLine(server.tcpPort) : server;
  const {Module: m} = await openPage(edition);
  m._lf2_web_set_master_volume(0);
  const engine = m.rollback, slot = host === 'page' ? 0 : 1, build = m.UTF8ToString(m._lf2_web_online_build());
  const {fighters, maps} = JSON.parse(m.UTF8ToString(m._lf2_web_online_options()));
  const hello = {v: PROTOCOL, edition, build, rb: engine.rules(), name: '网页', fighter: fighters[1]};
  const late = act => setTimeout(act, trip / 2);
  let ended, game, turn, told, native, clock, breaks, sent = 0, received = 0;
  // Whether the desktop program was there, each time the relay told of the room during the match.
  const there = [];
  const web = page(server, kind, msg => {
    if (msg.type === 'room' && msg.phase === 'playing') there.push(msg.players[1 - slot].connected);
    // The relay says so again for the desktop program, which leaves as soon as it has heard it.
    if (msg.type === 'ended') late(() => { ended ??= msg; });
    else if (msg.type === 'dgram') late(() => {
      received += msg.data.length;
      for (const data of msg.data) assert.ok(engine.receive(msg.from, Buffer.from(data, 'base64')), 'refused by the page');
    });
    else return false;
    return true;
  });
  try {
    await web.ready;
    // The computers are on the side of the page, so that the match does not take long.
    const bots = [{fighter: fighters[2], team: 2}, {fighter: fighters[3], team: 2}];
    let code;
    if (host === 'page') {
      const config = {mode: 0, map: maps[0].id, difficulty: -1, delay: 3, auto: true, hp: 500, bots, rollback: true};
      web.send({...hello, type: 'create', config});
      ({code} = await web.get('seat'));
      native = desktop(line, edition, '--room-join', code, '--room-team', '4');
      assert.deepEqual(await native.said(), {room: code, seated: true});
    } else {
      native = desktop(line, edition, '--room-create', '--room-team', '4');
      ({room: code} = await native.said());
      web.send({...hello, type: 'join', code});
      await web.get('seat');
    }
    const room = await web.until(r => r.players.length === 2 && r.players[1 - slot].ready && r.players[1 - slot].team === 4);
    assert.deepEqual([room.config.rollback, ...room.players.map(p => p.rb)], [true, hello.rb, hello.rb]);
    web.send({type: 'ready', ready: true});
    if (host === 'page') {
      await web.until(r => r.players.every(p => p.ready));
      web.send({type: 'start'});
    }

    const prep = await web.get('prepare');
    assert.deepEqual([prep.rollback, prep.slot], [hello.rb, slot]);
    game = {game: prep.game, epoch: prep.epoch};
    const {mode, map, difficulty, hp} = prep.config;
    assert.ok(engine.beginRoom({mode, map, difficulty, hp, seed: prep.seed, slot, slots: prep.slots}));
    web.send({...game, type: 'check', frame: 0, hash: engine.startHash()});
    await web.get('go');
    engine.start();
    if (trouble) breaks = setTimeout(() => line[trouble[0]](trouble[1]), 2000);

    // The longest match takes about a minute. One that is stuck does not get any further.
    const until = performance.now() + 180000;
    const drive = () => {
      const now = performance.now();
      if (turn !== Math.floor(now / 130)) {
        // The player of the page walks up to the other one and hits. Once that one has fallen, this leaves the score board.
        turn = Math.floor(now / 130);
        const all = state(m).fighters, me = all.find(f => f.slot === slot), goal = all.find(f => f.slot === 1 - slot);
        const chase = goal?.hp > 0 && me?.hp > 0, dx = chase ? goal.x - me.x : 0, dz = chase ? goal.z - me.z : 0;
        // Now and then it hits on the way too, or a stone can hold it up for good. With a direction the blow throws what
        // is in its hands. Swung again and again from the same spot, a weapon may never reach the other one.
        const hit = turn % 2 && (Math.abs(dx) < 90 || turn % 8 === 1) ? 8 : 0;
        const keys = !chase ? hit : (dx > 0 ? 16 : 32) | (hit || (Math.abs(dz) < 10 ? 0 : dz > 0 ? 64 : 128));
        for (const [i, key] of [...'WSADJKL'].entries()) m._lf2_web_send_vk(key.charCodeAt(0), keys & (128 >> i) ? 1 : 0);
      }
      engine.advance(now);
      const out = engine.takeDatagrams().map(({to, data}) => [to, Buffer.from(data).toString('base64')]);
      while (out.length) {
        const message = {...game, type: 'dgram', out: out.splice(0, 12)};
        late(() => ended || web.send(message));
        sent++;
      }
      const {tick, desyncFrame, stalledTicks} = engine.stats(), where = `at frame ${tick} after ${stalledTicks} waits`;
      assert.notEqual(engine.phase(), 'desync', 'out of step since frame ' + desyncFrame);
      assert.ok(now < until, 'nobody has won ' + where + ': ' + state(m).fighters.map(f => f.team + ':' + f.hp));
      if (engine.phase() === 'over' && !told) {
        told = {...engine.outcome()};
        web.send({...game, type: 'finish', ...told});
      }
    };
    await new Promise((done, fail) => {
      clock = setInterval(() => {
        try { ended ? done() : drive(); } catch (err) { fail(err); }
      }, 4);
    });
    assert.ok(told, ended.reason);
    assert.deepEqual([ended.reason, ended.result], ['对局结束', told.result]);
    const over = await native.said();
    assert.deepEqual({room: over.room, frame: over.frame, hash: over.hash, result: over.result}, {room: code, ...told});
    assert.equal(await native.exited(), 0);
    const theirs = JSON.parse(native.log().match(/^\[lf2-desktop\] rollback (\{.*\})$/m)[1]), ours = engine.stats();
    assert.ok(theirs.totalRollbacks > 0, 'the desktop side had nothing to correct');
    const seats = native.log().match(/^\[lf2-desktop\] seated in room/mg).length;
    assert.equal(seats, trouble ? 2 : 1, native.log());
    // A line that has fallen silent still counts as open when the new one comes, so nobody was missing.
    assert.deepEqual(there, trouble?.[0] === 'cut' ? [true, false, true] : trouble ? [true, true] : [true]);
    console.log(JSON.stringify({edition, rollback: kind, host, trip, ...(trouble && {[trouble[0]]: trouble[1]}),
      frames: told.frame, result: told.result, hash: told.hash,
      again: [theirs, ours].map(s => +(s.totalResimFrames / told.frame).toFixed(2)), waited: [theirs, ours].map(s => s.stalledTicks),
      sent, received}));
  } finally {
    clearInterval(clock);
    clearTimeout(breaks);
    native?.kill();
    web.close();
    if (trouble) line.close();
    engine.end();
    await server.close();
  }
}

// A room for another edition, or for another program or other game data, has no seat for it.
async function refused(edition) {
  const server = await listen({port: 0, tcpPort: 0, udpPort: 0});
  const web = page(server);
  const natives = [];
  try {
    await web.ready;
    const other = edition === 'ntsd' ? 'vanilla' : 'ntsd', rules = 'f'.repeat(64);
    const config = {mode: 0, map: 0, difficulty: 1, delay: 3, bots: []};
    for (const [room, told] of [
      [{edition, build: rules}, 'This room runs another version of the game.'],
      // It has the files of the other edition as well, so that is not what keeps it out.
      [{edition: other, build: rules}, 'This room runs another version of the game.'],
    ]) {
      web.send({v: PROTOCOL, type: 'create', ...room, name: '网页', fighter: 1, config});
      const {code} = await web.get('seat');
      const native = desktop(server, edition, '--room-join', code);
      natives.push(native);
      assert.notEqual(await native.exited(), 0);
      assert.ok(native.log().includes(told), native.log());
      web.send({type: 'leave'});
      await web.get('left');
    }
    console.log(JSON.stringify({edition, refused: natives.length}));
  } finally {
    natives.forEach(native => native.kill());
    web.close();
    await server.close();
  }
}

// Somebody joins who has another edition only. Everything that the room plays comes from a third player, who has it. The
// match begins as soon as its own files are there, and the others come meanwhile. It goes on until somebody has won, or
// in a stage for `frames` frames. The next time only the rest has to come, and after that nothing.
async function lent(edition, mode = 0, frames = Infinity) {
  const mine = edition === 'vanilla' ? 'ver1' : 'vanilla', place = onlyHas(assets, mine);
  // Fast enough not to wait for long, and slow enough for something to be left when the match begins. What the limits do
  // is for qa-files and the tests of the relay.
  const server = await listen({port: 0, tcpPort: 0, udpPort: 0, files: {rate: 3e6, playing: 3e6, total: 1e9}});
  const {Module: m} = await open(edition);
  const build = m.UTF8ToString(m._lf2_web_online_build());
  const {fighters, maps, stages} = JSON.parse(m.UTF8ToString(m._lf2_web_online_options()));
  let over = false;
  // Once the match is over, the relay says so again for everybody who leaves.
  const web = page(server, 'ws', msg => over && msg.type === 'ended'), natives = [];
  const join = async (...args) => {
    // Straight from one to the other, everything would be there at once.
    const native = desktop(server, mine, '--room-join', web.code, '--no-direct', ...args);
    natives.push(native);
    assert.deepEqual(await native.said(), {room: web.code, seated: true});
    return native;
  };
  // When it had the game data, when its match began and when it had everything, as places in what it says.
  const steps = native => ['got the game data', 'room match started', ' MB of files in '].map(text => native.log().indexOf(text));
  const size = native => +native.log().match(/^\[lf2-desktop\] got ([\d.]+) MB of files/m)[1];
  const isReady = count => r => r.players.length === count && r.players.every((p, slot) => !slot || p.ready && !p.stale);
  try {
    await web.ready;
    const config = {mode, map: mode ? stages[0] : maps[0].id, difficulty: -1, delay: 3,
      bots: mode ? [] : [{fighter: fighters[1], team: 3}, {fighter: fighters[2], team: 3}]};
    web.send({v: PROTOCOL, type: 'create', edition, build, name: '网页', fighter: fighters[0], config, files: 1});
    ({code: web.code} = await web.get('seat'));
    const giver = await join();
    await web.until(r => r.players[1]?.share?.includes(edition));
    const begin = performance.now(), since = () => +((performance.now() - begin) / 1000).toFixed(1);
    const taker = await join(...place.args, '--room-fighter', edition + ':' + fighters[3]);
    await web.until(r => r.players[2] && !r.players[2].stale);
    const seated = since();
    await web.until(isReady(3));
    const ready = since();
    assert.equal(web.room.players[2].fighter, fighters[3]);
    web.send({type: 'ready', ready: true});
    await web.until(r => r.players.every(p => p.ready));
    web.send({type: 'start'});
    const last = await play(web, m, 0, frames);
    const ended = await web.ended();
    over = true;
    for (const native of [giver, taker]) {
      const {frame, hash, result} = await native.said();
      if (mode) assert.deepEqual({hash, result}, {hash: last.hash, result: null});
      else assert.deepEqual({frame, hash, result}, last);
      assert.equal(await native.exited(), 0);
    }
    assert.equal(ended.reason, mode ? '本局已取消，回到准备区' : '对局结束');
    const [data, start, all] = steps(taker);
    assert.ok(data >= 0 && data < start, taker.log());
    assert.doesNotMatch(taker.log(), /began without/);
    assert.ok(all < 0 || all > start, 'nothing was left when the match began:\n' + taker.log());
    await web.until(r => r.players.length === 1);

    // What did not come in time does so now.
    let rest = taker;
    if (all < 0) {
      const giver = await join();
      await web.until(r => r.players[1]?.share?.includes(edition));
      rest = await join(...place.args);
      await web.until(r => r.players[2]?.share?.length === 2);
      for (const native of [giver, rest]) native.kill();
      await web.until(r => r.players.length === 1);
    }
    // There is nobody left who could give anything, and nobody has to.
    const again = await join(...place.args);
    await web.until(isReady(2));
    assert.deepEqual(steps(again), [-1, -1, -1]);
    await web.until(r => r.players[1].share?.length === 2);
    assert.deepEqual(web.room.players[1].share, [mine, edition]);
    console.log(JSON.stringify({edition, lent: mode ? 'stage' : 'versus', seated, ready,
      megabytes: size(rest), during: all >= 0, frames: last.frame, hash: last.hash}));
  } catch (err) {
    natives.forEach(native => console.error(native.log()));
    throw err;
  } finally {
    natives.forEach(native => native.kill());
    web.close();
    m._lf2_web_online_end();
    await server.close();
    place.remove();
  }
}

// Two desktop programs on this computer, one of which has nothing of what the room plays. It gets all of that straight
// from the other, or by the relay if either of them is not `direct`. A page without an engine keeps the match from
// starting.
async function straight(edition, ...direct) {
  const mine = edition === 'vanilla' ? 'ver1' : 'vanilla', place = onlyHas(assets, mine);
  const server = await listen({port: 0, tcpPort: 0, udpPort: 0, files: {rate: 3e6, playing: 3e6, total: 1e9}});
  const may = is => is ? [] : ['--no-direct'];
  const web = page(server), giver = desktop(server, edition, '--room-create', ...may(direct[0]));
  let taker;
  try {
    const {room: code} = await giver.said();
    await web.ready;
    web.send({v: PROTOCOL, type: 'lookup', code});
    const {build} = await web.get('found');
    web.send({v: PROTOCOL, type: 'join', code, edition, build, name: '网页', fighter: 1});
    await web.get('seat');
    await web.until(r => r.players[0].share?.includes(edition));
    const begin = performance.now();
    taker = desktop(server, mine, '--room-join', code, ...place.args, ...may(direct[1]));
    await web.until(r => r.players[2]?.share?.includes(edition));
    const seconds = +((performance.now() - begin) / 1000).toFixed(1);
    assert.deepEqual(web.room.players.map(p => p.rtc), [direct[0] ? 1 : undefined, undefined, direct[1] ? 1 : undefined]);

    // What both of them say about it. The line closes once nothing more is needed.
    const ways = async native => {
      const until = performance.now() + 20000;
      for (;;) {
        const told = native.log().match(/^\[lf2-desktop\] ways (\{"for":"files".*\})$/m)?.[1];
        if (told) return JSON.parse(told);
        assert.ok(performance.now() < until, 'nothing about the files:\n' + native.log());
        await new Promise(done => setTimeout(done, 50));
      }
    };
    const {took, open, via, trip} = await ways(taker);
    assert.ok(took[0] + took[1] > 5e6, String(took));
    if (direct.every(Boolean)) {
      assert.deepEqual([took[1], open.length, via], [0, 1, 'host']);
      assert.deepEqual((await ways(giver)).gave, took);
    } else assert.deepEqual([took[0], open, via, trip], [0, [], null, null]);
    console.log(JSON.stringify({edition, straight: direct, seconds, took, open, trip}));
  } catch (err) {
    for (const native of [giver, taker]) console.error(native?.log());
    throw err;
  } finally {
    for (const native of [giver, taker]) native?.kill();
    web.close();
    await server.close();
    place.remove();
  }
}

const editions = process.argv.slice(2);
if (!editions.length) editions.push('vanilla', 'ver1', 'ver2', 'ver3', 'ntsd');
for (const edition of editions) {
  await straight(edition, true, true);
  await lent(edition);
  await lent(edition, 1, 240);
  await pageHosts(edition);
  await desktopHosts(edition);
  // These run in real time, most of which passes in waiting.
  await Promise.all([apart(edition, 'tcp', 'page', 60), apart(edition, 'udp', 'desktop', 120)]);
}
// The line has nothing to do with the edition.
await Promise.all([apart(editions[0], 'ws', 'page', 60, ['cut', 3000]), apart(editions[0], 'ws', 'desktop', 60, ['silent', 12000])]);
await straight(editions[0], true, false);
await straight(editions[0], false, true);
await refused(editions[0]);
