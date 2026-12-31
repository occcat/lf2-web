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
import {createInterface} from 'node:readline';
import {fileURLToPath} from 'node:url';
import {WebSocket} from 'ws';
import {open} from '../tools/qa_runtime.cjs';
import {PROTOCOL} from './rooms.mjs';
import {listen} from './server.mjs';

const here = path => fileURLToPath(new URL(path, import.meta.url));
const program = process.env.LF2_DESKTOP_BIN ||
  here('../target/desktop/lf2-desktop' + (process.platform === 'win32' ? '.exe' : ''));
const assets = process.env.LF2_DIST_DIR || here('../dist');
assert.ok(existsSync(program), 'Missing ' + program + '; run: python tools/build_engine.py --desktop');
// The relay runs the match this much faster than a player would see it. A frame still waits for
// the buttons of both sides.
const SPEED = 4;
const state = m => JSON.parse(m.UTF8ToString(m._lf2_web_get_state_json()));
const hash = m => m._lf2_web_online_hash() >>> 0;

// The page's side of a room: a WebSocket, as in the browser.
function page(server) {
  const link = new WebSocket('ws://127.0.0.1:' + server.port + '/ws');
  const queue = [], events = new EventEmitter();
  let closed = false;
  link.on('message', data => { queue.push(JSON.parse(data)); events.emit('wake'); });
  const stop = () => { closed = true; events.emit('wake'); };
  link.on('close', stop).on('error', stop);
  const beat = setInterval(() => link.readyState === 1 && link.send('{"type":"ping","time":0}'), 2000);
  return {
    ready: once(link, 'open', {signal: AbortSignal.timeout(8000)}),
    close() { clearInterval(beat); link.terminate(); },
    send: data => link.send(JSON.stringify(data)),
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

// The desktop program without a window. It says in lines of JSON which room it sits in and how
// its match ended.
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
    assert.deepEqual(room.players[1], {name: 'Desktop', team: 4, fighter: fighters[3], ready: true, connected: true});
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

// The desktop program opens the room, the page joins as the web page does, and both run a
// part of a match.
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
    assert.deepEqual(await web.get('found'), {type: 'found', edition, code});
    web.send({v: PROTOCOL, type: 'join', code, edition, build, name: '网页', fighter: fighters[1]});
    await web.get('seat');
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

// A room for another edition, or for another program or other game data, has no seat for it.
async function refused(edition) {
  const server = await listen({port: 0, tcpPort: 0, udpPort: 0});
  const web = page(server);
  const natives = [];
  try {
    await web.ready;
    const other = edition === 'ntsd' ? 'vanilla' : 'ntsd';
    const config = {mode: 0, map: 0, difficulty: 1, delay: 3, bots: []};
    for (const [room, told] of [
      [{edition, build: 'f'.repeat(64)}, 'Other edition, program version or game data.'],
      [{edition: other, build: 'f'.repeat(64)}, 'The room plays edition ' + other + ', this is ' + edition + '.'],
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
    assert.ok(!natives.at(-1).log().includes('program version'), 'the edition is named first');
    console.log(JSON.stringify({edition, refused: natives.length}));
  } finally {
    natives.forEach(native => native.kill());
    web.close();
    await server.close();
  }
}

const editions = process.argv.slice(2);
for (const edition of editions.length ? editions : ['vanilla', 'ver1', 'ver2', 'ver3', 'ntsd']) {
  await pageHosts(edition);
  await desktopHosts(edition);
}
await refused(editions[0] || 'vanilla');
