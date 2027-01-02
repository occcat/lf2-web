// The web page in a real browser and the desktop programs of other computers in one room, through a relay that all of
// them can reach. See docs/testing.md for how to run it. Local game files required on every computer.
//
//   node relay/qa-rooms.mjs seat --name win --relay HOST --tcp PORT --udp PORT --control CODE --program FILE --assets DIR
//   node relay/qa-rooms.mjs seat --name page --relay HOST --web PORT --tcp PORT --control CODE --page URL
//   node relay/qa-rooms.mjs lead --relay HOST --web PORT --tcp PORT --udp PORT --page URL [--lockstep] [game ...]
//
// `lead` runs where the browser is. It prints the number that the others need as CODE, then plays the games with them.
// A seat with a page instead of a program needs a browser too, on another computer than the first one.
import assert from 'node:assert/strict';
import {spawn, spawnSync} from 'node:child_process';
import {EventEmitter, once} from 'node:events';
import {readdirSync, statSync} from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import path from 'node:path';
import {createInterface} from 'node:readline';
import {setTimeout as pause} from 'node:timers/promises';
import {fileURLToPath} from 'node:url';
import {parseArgs} from 'node:util';
import {addressTowards, openDetour} from './detour.mjs';
import {openLink} from './link.mjs';
import {onlyHas} from './one-edition.mjs';
import {PROTOCOL} from './rooms.mjs';

const {values: args, positionals} = parseArgs({allowPositionals: true, options: {
  relay: {type: 'string'}, web: {type: 'string', default: '18766'}, tcp: {type: 'string', default: '18767'},
  udp: {type: 'string', default: '18768'}, name: {type: 'string'}, control: {type: 'string'},
  program: {type: 'string'}, assets: {type: 'string'}, page: {type: 'string', default: 'http://127.0.0.1:18765/'},
  bare: {type: 'string', default: '18769'}, lockstep: {type: 'boolean', default: false}, space: {type: 'string', default: 'lf2 rooms on several computers'},
}});
const [role, ...wanted] = positionals;
const editions = ['vanilla', 'ver1', 'ver2', 'ver3', 'ntsd'];
const SPAN = 100000; // How far the page moves the numbers of fighters for each guest, like GUEST_ID_SPAN.
const say = data => console.log(JSON.stringify(data));
const fail = why => { throw new Error(why); };

// Things that arrive in their own time, to be taken out of order.
function inbox() {
  const items = [], events = new EventEmitter().setMaxListeners(0);
  let closed;
  return {
    put(item) { items.push(item); events.emit('wake'); },
    close(why) { closed ??= why; events.emit('wake'); },
    closed: () => closed,
    async take(test, what, seconds) {
      const signal = AbortSignal.timeout(seconds * 1000);
      for (;;) {
        const i = items.findIndex(test);
        if (i >= 0) return items.splice(i, 1)[0];
        if (closed) fail(closed + ' before ' + what);
        await once(events, 'wake', {signal}).catch(() => fail('timed out waiting for ' + what));
      }
    },
  };
}

// The computers talk to each other in a room of their own. As a rollback match it passes on whatever they send, and
// nobody has to let connections in.
async function control(name, code, others) {
  const link = openLink('tcp', args.relay, Number(args.tcp)), news = inbox(), mail = inbox();
  link.on('close', () => { news.close('the relay closed the line'); mail.close('the relay closed the line'); });
  link.on('message', m => {
    if (m.type === 'dgram') {
      for (const data of m.data) {
        const item = JSON.parse(Buffer.from(data, 'base64'));
        if (item.id !== undefined) mail.put({...item, from: m.from});
      }
    } else if (m.type === 'error' || m.type === 'ended') news.close(m.error ?? m.reason), mail.close(m.error ?? m.reason);
    else if (m.type !== 'pong') news.put(m);
    // Whoever comes in makes all the others unready.
    if (m.type === 'room' && m.phase === 'lobby' && !m.players[m.slot].ready) link.send({type: 'ready', ready: true});
  });
  await once(link, 'open');
  const ping = setInterval(() => link.send({type: 'ping', time: 0}), 2000);
  link.on('close', () => clearInterval(ping));
  const config = {mode: 0, map: 0, difficulty: 1, delay: 3, bots: [], rollback: true};
  link.send({v: PROTOCOL, type: code ? 'join' : 'create', code, config, name, fighter: 1, rb: 255,
    edition: 'vanilla', build: '0'.repeat(64)});
  const seat = await news.take(m => m.type === 'seat', 'a seat', 20);
  if (!code) say({control: seat.code, relay: seat.rev});
  let players;
  if (!code) {
    ({players} = await news.take(m => m.type === 'room' && m.players.length === others + 1 && m.players.every(p => p.ready),
      'the others', 1800));
    link.send({type: 'start'});
  }
  const {game, epoch, slot} = await news.take(m => m.type === 'prepare', 'the start', 1800);
  link.send({type: 'check', game, epoch, frame: 0, hash: 0});
  await news.take(m => m.type === 'go', 'the go', 60);
  const send = (to, item) => {
    const data = Buffer.from(JSON.stringify(item)).toString('base64');
    assert.ok(data.length <= 400, 'too long: ' + JSON.stringify(item));
    link.send({type: 'dgram', game, epoch, out: [[to, data]]});
  };
  const quiet = setInterval(() => send(slot ? 0 : 1, {}), 5000);
  link.on('close', () => clearInterval(quiet));
  return {mail, send, players: players?.map(p => p.name), close: () => link.close()};
}

// What a player presses whom nobody sees: walks about, mostly to the right where the enemies of a stage are, and hits.
// W, S, A, D, J, K and L are the bits from 128 down to 2.
// The host stays away from jump and defend, which begin another round when they are pressed at the score board.
function pressed(frame, host) {
  const walk = frame % 94 < 58 ? 16 : frame % 94 >= 62 && frame % 94 < 88 ? 32 : 0;
  const side = frame % 150 < 30 ? 128 : frame % 150 < 60 ? 64 : 0;
  const hit = frame % 9 === 0 ? 8 : 0;
  return walk | side | hit | (host ? 0 : frame % 71 === 0 ? 4 : frame % 113 === 0 ? 2 : 0);
}

// Stands between a desktop program and the relay. The program only talks TCP and has no keys without a window, so this
// takes its messages to the relay by `via`, presses the keys, and gives the room that it opens the rules of the game.
// What the program asks for by HTTP, which are the files of others, goes through as it is.
// `without` is an ability that the program has and does not tell the relay about, like an older one.
// `lost` is when the line breaks, in seconds after the start of the match, and for how many milliseconds. If it is
// `silent`, both ends still take it for open, and nothing gets through any more. `cut` does the same to the direct ways of
// the program and leaves the line alone: in the `match` after five seconds, or while `files` come, after some megabytes.
// Nobody here answers when the program asks for its own address, so others only find it in the same network.
async function between({via, rules, lockstep, without, lost, cut}, {checked, back, seen}) {
  const lines = new Set(), detour = cut && openDetour({address: await addressTowards(args.relay), most: cut === 'files' ? 4e6 : Infinity});
  let lostAt, until = 0, broken = !lost, players = [], trips;
  const lose = () => {
    lostAt = Date.now();
    until = lostAt + lost.ms;
    for (const line of lines) lost.silent ? line.mute = true : line.link.close();
  };
  const server = net.createServer(async socket => {
    if (Date.now() < until) return void socket.destroy();
    const first = await once(socket, 'readable').then(() => socket.read(), () => null);
    if (!first) return void socket.destroy();
    socket.unshift(first);
    if (first[0] !== 0x7b) {
      const far = net.connect(Number(args.tcp), args.relay);
      for (const [from, to] of [[socket, far], [far, socket]]) from.on('error', () => {}).on('close', () => to.destroy()).pipe(to);
      return;
    }
    const link = openLink(via, args.relay, Number(args[via])), early = [], line = {link, mute: false};
    lines.add(line);
    link.on('open', () => early.splice(0).forEach(m => link.send(m)));
    link.on('message', m => {
      if (line.mute) return;
      if (m.type === 'go' && !broken) broken = setTimeout(lose, lost.at * 1000);
      if (m.type === 'go' && cut === 'match') setTimeout(detour.cut, 5000);
      if (m.type === 'seat' && lostAt) back(Date.now() - lostAt);
      if (m.type === 'room') ({players} = m);
      if (m.type === 'prepare') seen({able: players.map(({rtc}) => Number(!!rtc))});
      if (m.type === 'pong' && m.rtts) trips = m.rtts;
      const write = m => socket.write(JSON.stringify(m) + '\n');
      if (m.type === 'signal' && detour) detour.pass(m, false, write);
      else write(m);
    });
    link.on('close', () => { lines.delete(line); socket.destroy(); });
    const hangUp = () => line.mute || link.close();
    socket.on('close', hangUp).on('error', hangUp);
    let host = false;
    createInterface({input: socket}).on('line', text => {
      if (line.mute) return;
      const m = JSON.parse(text);
      if (m.type === 'create') {
        host = true;
        Object.assign(m.config, rules);
        if (lockstep) delete m.config.rollback;
      }
      delete m[without];
      if (m.type === 'input') m.keys |= pressed(m.frame, host);
      if (m.type === 'check' || m.type === 'finish') checked(m);
      if (m.type === 'signal' && detour) detour.pass(m, true, link.send);
      else link.send ? link.send(m) : early.push(m);
    }).on('error', () => {}); // The program may reset the line when it exits, and readline reports that once more.
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  return {address: '127.0.0.1:' + server.address().port, close: () => {
    if (lost) clearTimeout(broken);
    if (trips) seen({trips});
    detour?.close();
    server.close();
    lines.forEach(line => line.link.close());
  }};
}

// How often rollback has corrected something, and how many frames it has played again for that.
const corrected = ({totalRollbacks, totalResimFrames}) => [totalRollbacks, totalResimFrames];

const rounded = ms => ms === null ? null : Math.round(ms);

// How many bytes the files in `folder` have.
const sizeOf = folder => readdirSync(folder, {recursive: true}).map(name => statSync(path.join(folder, name)))
  .reduce((sum, file) => sum + (file.isFile() ? file.size : 0), 0);

// Plays one game with the desktop program of this computer and tells `lead` what the program says about it. With `bare`
// the program has the files of that edition only, and gets the others from the room. With `stay` somebody else may still
// need files after the match, so it comes back and sits there until `lead` stops it. If there is no page to keep the room
// (`apart`), it opens another one for that. One that `waits` is told by `lead` where to come back for the rest of its
// files. The `direct` ways can be turned 'off'.
async function join({id, edition, guests, code, fighter, home, team, via, rules, lockstep, without, lost, cut, direct, bare, stay, apart,
  waits}, tell) {
  // Whatever comes in, nothing but these goes to the program.
  assert.ok([edition, ...guests ?? [], home ?? edition, bare ?? edition].every(e => editions.includes(e)));
  assert.ok(code === undefined || /^\d{6}$/.test(code));
  assert.ok(Number.isInteger(fighter) && Number.isInteger(team) && [undefined, 'tcp', 'udp', 'http'].includes(via));
  const checks = [], place = bare && onlyHas(args.assets, bare), began = performance.now();
  const middle = via && await between({via, rules, lockstep, without, lost, cut},
    {checked: m => checks.push([m.frame, m.hash]), back: away => tell({id, away}), seen: notes => tell({id, ...notes})});
  let child, stopped = false, room = code, last = '', whole, stranger, move;
  let straight = null; // How many bytes of files came directly, in all visits. Older programs do not tell.
  const moved = new Promise(done => { move = done; });
  // `hear` gets every line that the program says about its room, and `read` those of its log.
  const run = (relay, more, hear = () => {}, read = () => {}) => {
    let before = 0;
    child = spawn(args.program, ['--headless', '--no-audio', ...(place ? place.args : ['--assets', args.assets]),
      ...(direct === 'off' && canBeOff() ? ['--no-direct'] : []),
      '--edition', bare ?? edition, '--room-relay', relay, '--room-name', args.name,
      '--room-fighter', `${home ?? edition}:${fighter}`, '--room-team', String(team), ...more],
      {stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true});
    createInterface({input: child.stdout}).on('line', line => line.startsWith('{"room"') && hear(JSON.parse(line)));
    createInterface({input: child.stderr}).on('line', line => {
      say({id, log: line});
      if (/ got [\d.]+ MB of files in /.test(line)) whole ??= Math.round((performance.now() - began) / 1000);
      const ways = JSON.parse(line.match(/\] ways (\{.*\})$/)?.[1] ?? '{}');
      for (const {seat, open, via, trip, direct, relay} of ways.seats ?? []) {
        tell({id, way: [seat, open.slice(0, 6).map(rounded), via, rounded(trip), ...direct, ...relay]});
      }
      if (ways.for === 'files') {
        const {took, gave, open, via, trip} = ways;
        straight += took[0] - before; // It counts from the beginning of this visit.
        [before] = took;
        tell({id, near: [open.slice(0, 6).map(rounded), via, rounded(trip)], gave});
      }
      read(line);
      last = line;
    });
    return once(child, 'close').then(([exit]) => exit);
  };
  const there = args.relay + ':' + args.tcp;
  // After a match with files from others: gets the rest of them in another visit to the room, and sees in a third one that
  // nothing has to come any more.
  const useTaken = async () => {
    const visit = async (done, seconds) => {
      for (const until = Date.now() + 60000; ;) {
        let asked = false;
        const began = Date.now(), end = began + seconds * 1000;
        const exit = run(there, ['--room-join', room], undefined, line => { asked ||= / MB are still to come/.test(line); });
        exit.then(() => { child.gone = true; });
        while (!done(began) && Date.now() < end && !child.gone && !stopped) await pause(200);
        // The relay keeps the seat of a program that was killed for a while, and there may not be another one.
        if (child.gone && /The room is full/.test(last) && Date.now() < until) {
          await pause(3000);
          continue;
        }
        assert.ok(!child.gone, 'the program ended early: ' + last);
        child.kill();
        await exit;
        return asked;
      }
    };
    let visits = 1;
    if (waits) room = await moved;
    if (whole === undefined) {
      visits++;
      await visit(() => whole !== undefined, 600);
    }
    assert.ok(whole !== undefined, 'the files have not all come');
    const bytes = sizeOf(place.borrowed);
    assert.ok(!await visit(began => Date.now() > began + 8000, 20), 'it has asked for files again');
    return {took: [whole, bytes, visits, straight, sizeOf(place.borrowed)]};
  };
  const create = [...(guests ? ['--guests', guests.join()] : []), '--room-create'];
  run(middle?.address ?? there, ['--room-ready', ...(code ? ['--room-join', code] : create)], said => {
    room = said.room;
    tell({id, ...said});
  }, line => {
    const build = line.match(/room build ([0-9a-f]{64})/)?.[1];
    if (build) tell({id, build});
    const stats = line.match(/\] rollback (\{.*\})$/)?.[1];
    if (stats) tell({id, corrected: corrected(JSON.parse(stats)), waited: [JSON.parse(stats).stalledTicks]});
    const late = line.match(/\] it began without (.*)$/)?.[1];
    if (late) tell({id, lacking: late.split(', ').slice(0, 4)});
    if (/ nobody in this room can be /.test(line)) stranger = line;
  }).then(async exit => {
    middle?.close();
    try {
      assert.ok(!stranger, stranger);
      if (place && !exit && !stopped) tell({id, ...await useTaken()});
    } catch (error) {
      [exit, last] = [1, error.message];
    }
    tell({id, exit, checks: checks.length, last: last.replace(/[^\x20-\x7e]/g, '?').slice(0, 120)});
    if (stay && !stopped) await run(there, apart ? create : ['--room-join', room], ({room}) => tell({id, again: room}));
    place?.remove();
  }).catch(error => say({id, error: error.message}));
  return {kill: () => { stopped = true; child.kill(); }, move};
}

// Whether the program knows how to do without the direct way. Before it did, there was none.
let help;
const canBeOff = () => {
  help ??= spawnSync(args.program, ['--help'], {encoding: 'utf8', windowsHide: true, timeout: 20000}).stdout ?? '';
  return help.includes('--no-direct');
};

async function seat() {
  const line = await control(args.name, args.control);
  say({ready: args.name, platform: process.platform, arch: process.arch, ...(args.program && {canBeOff: canBeOff()})});
  const running = new Map();
  try {
    if (!args.program) await browse(openPage, args.page);
    for (;;) {
      const {from, ...order} = await line.mail.take(m => m.from === 0, 'the next game', 7200);
      if (order.stop) running.get(order.id)?.kill();
      else if (order.room) running.get(order.id)?.move(order.room);
      else running.set(order.id, await (args.program ? join : visit)(order, item => line.send(0, item)));
    }
  } catch (error) {
    say({over: error.message});
  } finally {
    running.forEach(child => child.kill());
    line.close();
    thin?.close();
    if (!args.program) await browse((page, data, task) => task.finish({keep: []})).catch(() => {});
  }
}

// The site at `--page`, but with the lists of one edition only. It has its own port and with that its own storage in the
// browser, where nothing of the others is.
let thin;
async function bareSite(edition) {
  const {href, host} = new URL(args.page);
  if (!thin) {
    thin = http.createServer((req, res) => {
      const [, asked = thin.edition] = req.url.match(/^\/(?:manifests|guests)\/(\w+)\.json/) ?? [];
      if (asked !== thin.edition) return void res.writeHead(404).end();
      http.request(new URL(req.url, href), {method: req.method, headers: {...req.headers, host}}, from => {
        res.writeHead(from.statusCode, from.headers);
        from.pipe(res);
      }).on('error', () => res.destroy()).end();
    }).listen(Number(args.bare), '127.0.0.1');
    await once(thin, 'listening');
  }
  thin.edition = edition;
  return `http://127.0.0.1:${args.bare}/`;
}
// Opens that one without anything that others have given before.
async function openBare(edition) {
  const site = await bareSite(edition);
  await browse(openPage, site);
  await browse(forget);
  await browse(openPage, site);
}
// After a match with files from others: waits for the rest of them, and sees what they are good for. That is another visit
// to the room without a transfer, and a versus match without a relay, but no stage.
async function useTaken(seat) {
  while (!await browse(allHere));
  const took = await browse(taken), ways = await browse(passed);
  await browse(leave);
  await browse(enter, seat);
  while (!await browse(allHere));
  const more = (await browse(taken))[1];
  await browse(leave);
  await browse(openPage, `http://127.0.0.1:${args.bare}/?ed=${seat.edition}${seat.guests ? '&guest=' + seat.guests : ''}`);
  return {took: [...took, more], ...ways, local: await browse(alone)};
}

// Plays one game with the page of this computer, as somebody who joins the room, and tells `lead` about it.
function visit(order, tell) {
  const {id, edition, guests, code, count, fighter, home, bare, late, rules} = order;
  const seat = {name: args.name, edition, guests, code, late, direct: order.direct, server: `ws://${args.relay}:${args.web}/ws`};
  let stopped = false;
  (async () => {
    if (bare) await openBare(bare);
    await browse(plan, order);
    const room = await browse(enter, {...seat, bare});
    if (late) {
      tell({id, seated: true});
      await browse(follow, {guests, bare, rules});
    }
    tell({id, build: await browse(page => page.evaluate(() => Module.UTF8ToString(Module._lf2_web_online_build())))});
    await browse(choose, {seat: {fighter, home}, span: SPAN});
    if (order.dropped) await browse(gone);
    tell({id, room: room.code, seated: true});
    await browse(everybodyHere, count);
    await browse(ready);
    if (order.reload) {
      // It leaves the match, and comes back to the room by itself.
      tell({id, frame: null, back: await browse(reloaded)});
      await browse(openPage, args.page);
      await browse(leave);
      return tell({id, exit: 0});
    }
    const page = await theEnd(() => stopped);
    tell({id, ...votes(page)});
    tell({id, corrected: page.corrected, away: page.away, still: page.still});
    for (const way of page.ways) tell({id, way});
    tell({id, shown: page.shown.slice(0, 8)});
    if (page.lacking.length) tell({id, lacking: page.lacking.slice(0, 8)});
    if (bare) {
      tell({id, ...await useTaken(seat)});
      await browse(openPage, args.page);
    } else {
      while (order.stay && !stopped) await pause(500); // Somebody may still need files.
      tell({id, ...await browse(passed)});
      await browse(leave);
    }
    tell({id, exit: 0, checks: page.checks});
  })().catch(async error => {
    say({id, error: error.message});
    if (!stopped) tell({id, exit: 1, last: error.message.replace(/[^\x20-\x7e]/g, '?').slice(0, 120)});
    await browse(leave).catch(() => browse(openPage, args.page)).catch(error => say({error: error.message}));
  });
  return {kill: () => { stopped = true; }};
}

// Everything below runs where a browser is. The functions that take a `page` are sent to ego-browser as text.
const SPACE = args.space;
let label;
async function browse(work, data = null) {
  const child = spawn('ego-browser', ['nodejs'], {stdio: ['pipe', 'pipe', 'pipe']});
  let out = '';
  child.stdout.setEncoding('utf8').on('data', text => { out += text; });
  child.stderr.setEncoding('utf8').on('data', text => { out += text; });
  child.stdin.end(`const known = (await listTaskSpaces()).some(s => s.name === ${JSON.stringify(SPACE)});
    const task = await (known ? useTaskSpace : createTaskSpace)(${JSON.stringify(SPACE)});
    const page = ${label ? `task.page(${JSON.stringify(label)})` : 'await task.newPage()'};
    const result = await (${work})(page, ${JSON.stringify(data)}, task);
    console.log('@@' + JSON.stringify({label: page.label, result: result ?? null}));`);
  await once(child, 'close');
  const answer = out.match(/^@@(.*)$/m)?.[1] ?? fail('the browser: ' + out.replace(/^\[.*\n/gm, '').slice(0, 600));
  const {label: name, result} = JSON.parse(answer);
  label = name;
  return result;
}

// Opens the page and notes what it and the relay say to each other. While a match is on, keys are pressed on the picture
// like those of a player: towards the nearest opponent, and the attack key.
const openPage = (page, url) => (async () => {
  await page.goto(url);
  await page.waitForFunction(() => window.__lf2KateWeb?.isReady(), undefined, {timeout: 60000});
  return page.evaluate(() => {
    // `files` tells how many bytes of files have come from others, in how many answers, and how many bytes of that came
    // directly. `gave` is what this page has given to others, directly and by the relay. `ways` has the direct connections
    // of the match, `near` those for files, and `relay` what has come from each seat by the relay and has gone there.
    const qa = window.qa = {errors: [], plan: {}, until: 0, ways: [], near: [], relay: {}, trips: [], files: [0, 0, 0], gave: [0, 0]};
    const now = () => performance.now();
    const get = window.fetch;
    window.fetch = async (...request) => {
      const res = await get(...request);
      if (/\/files\/give$/.test(res.url) && res.ok) qa.gave[1] += new Blob([request[1].body]).size;
      if (/\/files\/want$/.test(res.url) && res.ok) {
        qa.files[0] += Number(res.headers.get('Content-Length'));
        qa.files[1]++;
      }
      return res;
    };
    // Counts a datagram and its bytes.
    const passed = (seat, at, data) => {
      const counts = qa.relay[seat] ??= [0, 0, 0, 0];
      counts[at]++;
      counts[at + 1] += Math.floor(data.replace(/=+$/, '').length * 3 / 4);
    };
    // A page describes a connection to whom it is for, so this tells where each of them leads. The description comes in
    // several texts, see web/direct.js. Those about files have one more letter in front.
    let described = '';
    const leads = ({game, to, data}) => {
      const text = game === undefined ? data.slice(1) : data;
      described += text.slice(1);
      if (text[0] !== '0') return;
      const {sdp} = JSON.parse(atob(described.replace(/-/g, '+').replace(/_/g, '/')));
      described = '';
      const way = sdp && [...qa.ways, ...qa.near].find(({peer}) => peer.localDescription?.sdp === sdp);
      if (way) way.to = to;
    };
    window.WebSocket = class extends WebSocket {
      constructor(address) {
        super(now() < qa.until ? 'ws://127.0.0.1:9' : address); // Nobody answers there.
        qa.line = this;
        this.addEventListener('message', event => {
          if (this.mute) return event.stopImmediatePropagation();
          const m = JSON.parse(event.data);
          if (m.type === 'prepare') {
            Object.assign(qa, {prepare: m, checks: [], pressed: 0, finish: null, ended: null, corrected: null, ways: [], relay: {},
              trips: [], rtts: null, away: null, shown: [], seen: null, began: 0, notice: null, still: [0, 0]});
          } else if (m.type === 'error') qa.errors.push(m.error);
          else if (m.type === 'room') qa.room = m;
          else if (m.type === 'pong') {
            qa.trips.push(Math.round(now() - m.time));
            qa.rtts = m.rtts;
          } else if (m.type === 'dgram') for (const data of m.data) passed(m.from, 0, data);
          else if (m.type === 'seat' && qa.lostAt) [qa.away, qa.lostAt] = [Math.round(now() - qa.lostAt), 0];
          else if (m.type === 'ended' && !qa.ended) { // Another one follows when a desktop program leaves after the match.
            qa.ended = {...m, after: qa.began && Math.round((now() - qa.began) / 100) / 10};
            setTimeout(() => { qa.notice = document.getElementById('netNotice').textContent; });
          }
          else if (m.type === 'go' && !qa.began) {
            qa.began = now();
            qa.lacking = lacking(qa.prepare.config);
            trouble();
          }
        });
      }
      send(text) {
        if (this.mute) return;
        const m = JSON.parse(text);
        if (m.type === 'check') qa.checks.push([m.frame, m.hash]);
        if (m.type === 'finish') [qa.finish, qa.corrected] = [m, qa.prepare.rollback ? Module.rollback.stats() : null];
        if (m.type === 'input' && m.keys) qa.pressed++;
        if (m.type === 'dgram') for (const [to, data] of m.out) passed(to, 2, data);
        if (m.type === 'signal') leads(m);
        super.send(text);
      }
      close() {
        if (!this.mute) super.close();
      }
    };
    // The direct connections to others, see web/direct.js. Once they are `apart`, new ones do not find a way either.
    window.RTCPeerConnection = class extends RTCPeerConnection {
      constructor(options) {
        super(qa.apart ? {iceServers: [], iceTransportPolicy: 'relay'} : options);
        this.way = {peer: this, made: now(), open: null, via: null, trips: [], counts: [0, 0, 0, 0]};
      }
      createDataChannel(...options) {
        const {way} = this, channel = super.createDataChannel(...options), send = channel.send, files = options[0] === 'files';
        qa[files ? 'near' : 'ways'].push(way);
        channel.addEventListener('open', () => {
          way.open ??= Math.round(now() - way.made);
          measure(way);
        });
        // Of files only the content counts, which comes in pieces behind a number.
        const count = (at, data) => {
          const size = typeof data === 'string' ? 0 : data.byteLength - (files ? 4 : 0);
          way.counts[at]++;
          way.counts[at + 1] += size;
          if (!files) return;
          if (at) qa.gave[0] += size;
          else if (size) for (const i of [0, 2]) qa.files[i] += size;
          else if (/"length"/.test(data)) qa.files[1]++;
          if (qa.plan.near !== 'broken' || way.counts[1] + way.counts[3] < 4e6) return;
          qa.apart = true;
          setTimeout(() => this.close());
        };
        channel.addEventListener('message', ({data}) => count(0, data));
        channel.send = data => {
          send.call(channel, data);
          count(2, data);
        };
        return channel;
      }
    };
    // What kind of address the other side has, and how long it takes there and back. The first packets may have gone elsewhere.
    const measure = async way => {
      const stats = await way.peer.getStats(), transport = [...stats.values()].find(({type}) => type === 'transport');
      const pair = stats.get(transport?.selectedCandidatePairId);
      if (!pair) return;
      way.via = stats.get(pair.remoteCandidateId)?.candidateType ?? null;
      if (pair.currentRoundTripTime) way.trips.push(Math.round(pair.currentRoundTripTime * 1000));
    };
    setInterval(() => [...qa.ways, ...qa.near].filter(({peer}) => peer.connectionState === 'connected').forEach(measure), 1000);
    // What is not here of the enemies in this chapter of a stage, or in a survival game. Music can be late.
    const lacking = ({mode, map}) => {
      const isHere = path => { try { return !!Module.FS.readFile(path); } catch { return false; } };
      const groups = mode ? Module.battleAssets([], -1, map, 0).groups : [];
      return groups.filter(({kind, stage}) => kind === 'wave' && Math.floor(stage / 10) === Math.floor(map / 10))
        .flatMap(({paths}) => paths).filter(path => !window.isMusic(path) && !isHere(path));
    };
    // What is planned to happen to this page after the start of the match, see `games`.
    const trouble = () => {
      const {lost, direct, reload} = qa.plan, after = (seconds, work) => setTimeout(() => qa.ended || work(), seconds * 1000);
      if (lost) after(lost.at, () => {
        qa.lostAt = now();
        qa.until = qa.lostAt + lost.ms;
        lost.silent ? qa.line.mute = true : qa.line.close();
      });
      if (reload) after(reload, () => location.reload());
      if (direct === undefined) return;
      const toggle = document.getElementById('onlineToggle');
      const look = () => {
        toggle.click();
        qa.seen = (qa.seen ?? []).concat([0, 1, 2, 3].map(i => document.getElementById('netWay' + i)?.textContent).filter(Boolean).join());
        document.getElementById('netBack').click();
      };
      after(3, look);
      if (direct === 'silent') after(9, look);
      if (direct !== 'broken') return;
      after(5, () => {
        qa.apart = true;
        for (const {peer} of qa.ways) peer.close();
      });
      after(9, look);
    };
    // Whatever the button of the room has said during the match, without the seconds that are left. And how often the
    // match has stood still for more than a tenth of a second, and for how long altogether.
    let last = {};
    setInterval(() => {
      if (!qa.began || qa.ended) return void (last = {});
      const text = document.querySelector('#onlineToggle span').textContent.replace(/ · .*/, '');
      if (qa.shown.at(-1) !== text) qa.shown.push(text);
      const frame = window.__lf2KateWeb.getState().onlineFrame, time = now();
      if (frame !== last.frame) last = {frame, time};
      else if (time - last.time > 100) {
        if (!last.told) qa.still[0]++;
        qa.still[1] += time - (last.told ?? last.time);
        last.told = time;
      }
    }, 50);
    const held = new Set();
    let beat = 0, plan = {}, calm = {};
    // Like a real one, a key that is held repeats itself. The page forgets all keys when its window loses the focus.
    const key = (code, down) => {
      const repeat = held.has(code) === down;
      if (repeat && !(down && beat % 3 === 0)) return;
      held[down ? 'add' : 'delete'](code);
      document.getElementById('canvas').dispatchEvent(new KeyboardEvent(down ? 'keydown' : 'keyup', {code, repeat, bubbles: true}));
    };
    // What to do for the next half second: `x` and `z` count the beats to walk before it hits. The picture is a little
    // late, so correcting the way at every beat would lead past the opponent again and again.
    const think = () => {
      const s = window.__lf2KateWeb.getState();
      const me = s?.inBattle && s.fighters.find(f => f.slot === s.localSlot);
      if (!me) return {};
      if (me.hp <= 0) return {hit: true}; // The attack key also closes the score board.
      // Of the enemies of a stage, only the bar above the head is known. So it goes up and down to meet them.
      const sweep = beat % 96 < 48 ? 15 : -15;
      const foes = [...s.fighters.filter(f => f.team !== me.team), ...s.opponents
        .filter(o => !s.fighters.some(f => f.slot === o.slot)).map(o => ({hp: o.hp, x: o.x + s.cameraX + 20, z: me.z + sweep}))]
        .filter(f => f.hp > 0);
      const far = f => Math.abs(f.x - me.x) + 3 * Math.abs(f.z - me.z);
      const foe = foes.sort((a, b) => far(a) - far(b))[0];
      // In a stage, the next ones come after everybody has gone on to the right. Or the last one is out of sight, on the left.
      if (!foe) return s.stageMode ? {x: 9, right: beat % 900 < 600, hit: true} : {hit: true};
      // Some hide where the steps below never hit them. When nobody has lost health for long, it jumps about.
      const health = foes.reduce((sum, f) => sum + f.hp, 0), chance = Math.random;
      if (health < calm.health || calm.health === undefined || foes.length !== calm.count) calm = {health, count: foes.length, since: beat};
      if (beat - calm.since > 300 && chance() < .4) {
        return {x: 3 + 9 * chance(), right: chance() < .5, z: 6 * chance(), down: chance() < .5, jump: true, hit: true};
      }
      const x = foe.x - me.x, z = foe.z - me.z, away = Math.abs(x);
      const luck = .5 + Math.random(); // Without it, the same few steps to and fro can go on for ever.
      const steps = {z: Math.abs(z) < 8 ? 0 : luck * Math.abs(z) / 4, down: z > 0, hit: away < 80 && Math.abs(z) < 20};
      // In the same place, which happens at the edge of the map, it steps aside first.
      if (away < 12) return {...steps, x: 4 * luck, right: me.x < s.activeBgWidth / 2, hit: false};
      return {...steps, x: away > 55 ? luck * (away - 35) / 10 : x > 0 === !me.facing ? 0 : 2, right: x > 0};
    };
    setInterval(() => {
      const at = beat++ % 12;
      if (!at) plan = think();
      const {x = 0, z = 0, right, down, hit, jump} = plan;
      key('KeyD', at < x && right);
      key('KeyA', at < x && !right);
      key('KeyS', at < z && down);
      key('KeyW', at < z && !down);
      key('KeyK', !!jump && at < 2);
      key('KeyJ', !!hit && at >= (jump ? 5 : Math.max(x, z)) && at % 4 < 2);
    }, 40);
    return {browser: navigator.userAgent, hidden: document.hidden};
  });
})();

// What there is to choose from in an edition, and what the page has to say to get into a room with others.
const about = (page, cast) => page.evaluate(async ({edition, guests = []}) => {
  await window.__lf2KateWeb.switchEdition(edition, guests);
  const {fighters, maps, stages} = JSON.parse(Module.UTF8ToString(Module._lf2_web_online_options()));
  return {fighters, maps: maps.map(m => m.id), stages, build: Module.UTF8ToString(Module._lf2_web_online_build())};
}, cast);

const plan = (page, {lost, direct, reload, near}) => page.evaluate(plan => {
  Object.assign(window.qa, {plan, apart: false, near: [], gave: [0, 0]});
}, {lost, direct, reload, near});

// For a page that gets files from others: removes what it has, and waits for what is still missing.
const forget = async page => {
  await page.evaluate(() => {
    localStorage.removeItem('lf2_net_fetch');
    document.getElementById('btnClearAssets').click();
  });
  await page.waitForFunction(() => /^已清空|没有保存/.test(document.getElementById('toast').textContent), undefined, {timeout: 20000});
};
const allHere = page => page.waitForFunction(() => window.__lf2KateWeb.isReady() && !window.__lf2KateWeb.getLoading().borrowed.files,
  undefined, {timeout: 10000}).then(() => true, () => false);
// How long it took, in seconds, and the bytes and answers, and the bytes that came directly.
const taken = page => page.evaluate(() => [Math.round((performance.now() - window.qa.asked) / 1000), ...window.qa.files]);
// The last direct way for files that it had, and how much it has given to others.
const passed = page => page.evaluate(() => {
  const {near, gave} = window.qa, {via = null, trips = []} = near.findLast(({open}) => open !== null) ?? {};
  return {near: near.length ? [near.slice(0, 6).map(({open}) => open), via, trips.length ? Math.min(...trips) : null] : [], gave};
});
// What the page can do with such an edition by itself: whether it starts a stage, and a versus match.
const alone = page => page.evaluate(async () => {
  const {borrowed} = window.__lf2KateWeb.getState();
  const stage = Module._lf2_web_quick_stage(1, 0);
  const {fighters: [id]} = JSON.parse(Module.UTF8ToString(Module._lf2_web_online_options()));
  Module._lf2_web_quick_vs(id, id, 2);
  for (let i = 0; i < 80 && !window.__lf2KateWeb.getState().inBattle; i++) await new Promise(done => setTimeout(done, 100));
  return [borrowed, stage, window.__lf2KateWeb.getState().inBattle];
});

// Takes a seat with the panel of the page, in a new room if there is no `code`. Returns the room. A page with a `bare`
// site is asked before it gets the files, and has the seat for itself once the data are here. One that `keeps` its files
// gives the others none.
const enter = async (page, {name, edition, guests, code, server, direct, bare, late, keeps}) => {
  if (!await page.evaluate(() => document.getElementById('onlineModal').open)) await page.click('#onlineToggle');
  await page.waitForSelector('#netCreate');
  await page.evaluate(() => { document.querySelector('#netMain details').open = true; });
  for (const [name, on] of [['netDirect', direct !== 'off'], ['netShare', !keeps]]) {
    if (await page.evaluate(name => document.getElementById(name).checked, name) !== on) await page.click('#' + name);
  }
  await page.fill('#netName', name);
  await page.fill('#netServer', server);
  if (code) await page.fill('#netCode', code);
  else {
    await page.selectOption('#net-edition', edition);
    if (await page.evaluate(() => document.getElementById('netGuests').checked) !== (!!guests && !late)) await page.click('#netGuests');
  }
  await page.click(code ? '#netJoin' : '#netCreate');
  if (bare && !late) {
    await page.waitForSelector('#netFetch', {timeout: 30000});
    await page.evaluate(() => { window.qa.asked = performance.now(); });
    await page.click('#netFetch');
  }
  await page.waitForSelector('.invite strong', {timeout: 60000});
  await page.waitForFunction(() => !window.qa.room.players[window.qa.room.slot].stale, undefined, {timeout: 120000});
  return page.evaluate(() => window.qa.room);
};

// The host lets the guests in when everybody is there already, thinks better of it, and lets them in again. The others may
// still be busy with the first time. A host with a `bare` site is asked as well.
const invite = async (page, bare) => {
  for (const along of ['1', '0', '1']) {
    await page.waitForSelector('#net-guests:not([disabled])', {timeout: 60000});
    await page.selectOption('#net-guests', along);
    if (bare && !await page.evaluate(() => window.qa.asked)) {
      await page.waitForSelector('#netFetch', {timeout: 30000});
      await page.evaluate(() => { window.qa.asked = performance.now(); });
      await page.click('#netFetch');
    }
    await page.waitForFunction(along => document.getElementById('net-guests')?.value === along, along, {timeout: 60000});
  }
};
// Somebody else goes along with that, and waits for the rules that the host chooses next. Nobody stays ready when they change.
const follow = async (page, {guests, bare, rules = {}}) => {
  const done = ({guests, rules}) => {
    const {guests: here = [], players, slot, config} = window.qa.room;
    return here.join() === guests.join() && !players[slot].stale && !!document.getElementById('netReady') &&
      Object.entries(rules).every(([key, value]) => JSON.stringify(config[key]) === JSON.stringify(value));
  };
  if (bare) {
    await page.waitForSelector('#netFetch', {timeout: 120000});
    await page.evaluate(() => { window.qa.asked = performance.now(); });
    // The host may have changed it again at this moment. Then there is another button, or none for now.
    while (!await page.evaluate(() => !!localStorage.getItem('lf2_net_fetch'))) {
      await page.evaluate(() => document.getElementById('netFetch')?.click());
      await new Promise(done => setTimeout(done, 200));
    }
  }
  await page.waitForFunction(done, {guests, rules}, {timeout: 120000});
};

// What the host and every player choose in the room.
const choose = async (page, {rules, seat, lockstep, span}) => {
  const same = expected => page.waitForFunction(({rules, seat, lockstep}) => {
    const {config, players, slot} = window.qa.room, {fighter, home} = players[slot];
    return fighter === seat.fighter && home === seat.home && !(lockstep && config.rollback) &&
      Object.entries(rules).every(([key, value]) => JSON.stringify(config[key]) === JSON.stringify(value));
  }, expected, {timeout: 20000});
  const {slot, players: {length}, guests = []} = await page.evaluate(() => window.qa.room);
  const listed = ({fighter, home}) => String(fighter + span * (guests.indexOf(home) + 1));
  if (rules) {
    for (const key of ['mode', 'map', 'difficulty', ...(rules.mode ? [] : ['hp'])]) await page.selectOption('#net-' + key, String(rules[key]));
    if (lockstep && !rules.mode) await page.selectOption('#net-sync', '0');
    for (const [i, bot] of rules.bots.entries()) {
      await page.click('#netBot');
      await page.selectOption('#net-fighter-' + (length + i), listed(bot));
      if (!rules.mode) await page.selectOption('#net-team-' + (length + i), String(bot.team));
    }
  }
  await page.selectOption('#net-fighter-' + slot, listed(seat));
  await same({rules: rules ?? {}, seat, lockstep: lockstep && rules?.mode === 0});
};

// The host sends the guests away after all when everybody has one of the `seats` that they should choose. Whoever had a
// guest has a fighter of the edition then, and that goes for computers as well.
const sendAway = async (page, seats) => {
  const chosen = seats => window.qa.room.players.every(({fighter, home}, i) => fighter === seats[i].fighter && home === seats[i].home);
  await page.waitForFunction(chosen, seats, {timeout: 120000});
  await page.selectOption('#net-guests', '0');
};
const gone = async page => {
  await page.waitForFunction(() => {
    const {guests = [], players, slot} = window.qa.room;
    return !guests.length && !players[slot].stale && !!document.getElementById('netReady');
  }, undefined, {timeout: 120000});
  const wrong = await page.evaluate(() => {
    const {fighters} = JSON.parse(Module.UTF8ToString(Module._lf2_web_online_options())), {players, config} = window.qa.room;
    return [...players, ...config.bots].filter(({fighter, home}) => home || !fighters.includes(fighter));
  });
  if (wrong.length) throw new Error('still with a guest: ' + JSON.stringify(wrong));
};

const everybodyHere = (page, count) => page.waitForFunction(count => window.qa.room.players.length === count, count,
  {timeout: 180000});
const ready = async page => {
  // The page is also told that it is over when somebody leaves the room before the match.
  await page.evaluate(() => { window.qa.ended = null; });
  await page.click('#netReady');
  await page.waitForFunction(() => window.qa.room.players[window.qa.room.slot].ready || window.qa.room.phase !== 'lobby',
    undefined, {timeout: 120000});
};
const start = async (page, seconds) => {
  await page.waitForSelector('#netStart:not([disabled])', {timeout: seconds * 1000});
  await page.click('#netStart');
};
const outcome = page => page.evaluate(() => {
  const {ended, finish, checks, pressed, prepare, errors, room, corrected, away, shown, ways, relay, trips, rtts, seen, notice, still,
    lacking} = window.qa;
  // For each other seat: how long it took to open each direct connection in milliseconds, by what kind of address it goes,
  // and how long that takes there and back. Then the datagrams that came directly and their bytes, those that went that
  // way, and the same four numbers for the relay.
  const middle = numbers => numbers.sort((a, b) => a - b)[numbers.length >> 1] ?? null;
  const seats = [...new Set([...Object.keys(relay).map(Number), ...ways.map(({to}) => to).filter(Number.isInteger)])].sort();
  const some = seat => ways.filter(({to}) => to === seat);
  const {onlineFrame, fighters} = window.__lf2KateWeb.getState();
  return {ended, finish, checks: checks?.length, pressed, delay: prepare?.config.delay, rollback: !!prepare?.rollback, errors,
    phase: room?.phase, at: onlineFrame, hp: fighters.map(f => f.hp), hidden: document.hidden, corrected, away, shown, seen,
    ways: seats.map(seat => [seat, some(seat).slice(0, 6).map(({open}) => open), some(seat).findLast(({via}) => via)?.via ?? null,
      middle(some(seat).flatMap(({trips}) => trips)), ...[0, 1, 2, 3].map(i => some(seat).reduce((sum, {counts}) => sum + counts[i], 0)),
      ...relay[seat] ?? [0, 0, 0, 0]]), trip: middle(trips), trips: rtts, notice, still: still?.map(Math.round), lacking};
});
// Waits until the match has ended, or until there is no point in it.
async function theEnd(stopped) {
  for (;;) {
    await browse(page => page.waitForFunction(() => window.qa.ended, undefined, {timeout: 10000}).catch(() => {}));
    const page = await browse(outcome);
    if (page.ended) return {...page, corrected: page.corrected && corrected(page.corrected)};
    if (stopped()) fail('the match was stopped');
  }
}
// Waits until the page has loaded itself again, and tells what it shows then.
const reloaded = async page => {
  await page.waitForFunction(() => !window.qa && window.__lf2KateWeb?.isReady() && document.getElementById('netReady'),
    undefined, {timeout: 90000});
  return page.evaluate(() => [document.querySelector('#onlineToggle span').textContent, document.getElementById('netReady').textContent,
    document.getElementById('netNotice').textContent]);
};
const votes = ({ended, finish}) => ({frame: finish?.frame ?? null, hash: finish?.hash, result: ended.result ?? null, reason: ended.reason});
const leave = async page => {
  if (!await page.evaluate(() => document.getElementById('onlineModal').open)) await page.click('#onlineToggle');
  if (await page.evaluate(() => !!document.getElementById('netLeave'))) await page.click('#netLeave');
  await page.waitForSelector('#netCreate', {timeout: 20000});
  await page.evaluate(() => {
    for (const name of ['netDirect', 'netShare']) {
      const box = document.getElementById(name);
      if (!box.checked) box.click(); // The browser remembers it.
    }
    Object.assign(window.qa, {ended: null, finish: null, prepare: null, checks: [], errors: []});
  });
};

// The games. `players` sit in this order, so the first is the host. `web` is the page, the others are the names that
// `seat` was given. A page chooses the rules in its panel. For a desktop program that opens the room, `via` is needed to
// give it other rules than its own: a versus match without computers.
const games = [];
for (const [i, edition] of editions.entries()) {
  const all = ['web', 'win', 'mac'];
  games.push(
    {edition, players: all, mode: 0, bots: 5}, {edition, players: ['win', 'web', 'mac']}, {edition, players: ['mac', 'web', 'win']},
    // In the last stage of ver2 the allies are more than a hundred, and it neither ends nor is lost.
    ...(edition === 'ver2' ? [] : [{edition, players: all, mode: 1, bots: i % 2}]), {edition, players: all, mode: 2, bots: 0},
    // Two and two, with the three modes in turn.
    {edition, players: [['web', 'win'], ['web', 'mac'], ['win', 'web'], ['mac', 'web'], ['web', 'win']][i], mode: i % 3, bots: i % 3 ? 1 : 3},
    {edition, players: ['win', 'mac'], mode: i % 3, bots: i % 3 ? 0 : 3, via: {win: 'tcp', mac: 'udp'}},
    {edition, players: ['mac', 'win'], mode: (i + 1) % 3, bots: (i + 1) % 3 ? 0 : 3, via: {mac: 'tcp', win: 'udp'}},
    {edition, players: all, mode: 0, bots: 3, via: {web: i % 2 ? 'udp' : 'http', win: i % 2 ? 'tcp' : 'udp', mac: i % 2 ? 'udp' : 'tcp'}},
  );
}
// The fighters of two editions in one match, for every pair that the page offers. Only whoever opens the room starts with
// the guests. The others hear of them there. The stage is 1-1, because 3-1 and the last one of ver3 only go on when
// somebody happens to jump up and hit an enemy who cannot be seen.
games.push(...[
  {edition: 'ver3', players: ['web', 'win', 'mac'], mode: 0, bots: 3},
  {edition: 'ver3', players: ['web', 'win', 'mac'], mode: 1, bots: 1},
  {edition: 'ver3', players: ['win', 'web', 'mac']},
  {edition: 'ver3', players: ['mac', 'win', 'web'], mode: 1, bots: 1},
  {edition: 'ver3', players: ['win', 'mac', 'web'], mode: 2, bots: 0},
  {edition: 'ver1', players: ['mac', 'web', 'win'], mode: 1, bots: 0},
  {edition: 'ver1', players: ['web', 'mac', 'win'], mode: 2, bots: 1},
  {edition: 'ver1', players: ['win', 'web'], mode: 0, bots: 2},
  {edition: 'ver2', players: ['win', 'web', 'mac'], mode: 1, bots: 0},
  {edition: 'ver2', players: ['mac', 'win', 'web'], mode: 2, bots: 0},
  {edition: 'ver2', players: ['win', 'mac'], mode: 0, bots: 2},
  {edition: 'ntsd', players: ['web', 'win', 'mac'], mode: 0, bots: 3},
  {edition: 'ntsd', players: ['win', 'web', 'mac'], mode: 1, bots: 0},
  {edition: 'ntsd', players: ['mac', 'web', 'win'], mode: 2, bots: 0},
].map(game => ({guests: [game.edition === 'ntsd' ? 'ver3' : 'ntsd'], stage: 0, ...game})));
// Matches with rollback in which something goes wrong. `what` is the last part of the name. `lost` tells for each player
// when the line breaks, in seconds after the start, and for how many milliseconds, see `between`. `without` is a player
// whose client does not tell an ability, and `reload` one whose page is loaded again. `direct` says that everybody who can
// is expected to find the direct way, or that a page has 'broken' it after a while, or that it falls 'silent', see
// `between`, or that it is turned 'off'. `off` is a single player who has turned it off. `reason` is what the others are
// told when the match is not decided. The health gives time for all that. `quits` tells who leaves the room before the
// match, and after how many seconds there. `dropped` says that the host sends the guests away again once everybody has
// chosen, and `steady` that a versus match is in lockstep.
const LOST = '有玩家断线，本局已结束', LEFT = '玩家已离开，重新准备后可开局', OFF = '本局已取消，回到准备区', AWAY = {at: 4, ms: 4000};
const ENGLISH = { // As the desktop program tells them.
  [LOST]: 'A player lost the connection. The match is over.', [LEFT]: 'A player left. Get ready for the next match.',
  [OFF]: 'The match was called off.',
};
games.push(...[
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'win'], lost: {web: AWAY}, what: 'web-away'},
  {edition: 'ver1', players: ['mac', 'web'], lost: {web: AWAY}, what: 'web-away'},
  {edition: 'vanilla', players: ['web', 'win'], lost: {win: AWAY}, what: 'win-away'},
  {edition: 'ntsd', guests: ['ver3'], players: ['win', 'mac', 'web'], lost: {win: AWAY}, what: 'win-away'},
  {edition: 'ver2', players: ['web', 'mac'], lost: {mac: AWAY}, what: 'mac-away'},
  {edition: 'ver2', guests: ['ntsd'], players: ['mac', 'win'], lost: {mac: AWAY}, what: 'mac-away'},
  {edition: 'ver3', players: ['web', 'win', 'mac'], lost: {web: {at: 4, ms: 6000}}, what: 'web-away'},
  {edition: 'ver1', guests: ['ntsd'], players: ['win', 'web', 'mac'], lost: {mac: {at: 4, ms: 6000}}, what: 'mac-away'},
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'mac'], lost: {web: AWAY, mac: {at: 13, ms: 4000}}, what: 'both-away'},
  {edition: 'ntsd', players: ['win', 'web'], lost: {win: AWAY, web: {at: 13, ms: 4000}}, what: 'both-away'},
  {edition: 'vanilla', players: ['web', 'win', 'mac'], lost: {win: {at: 4, ms: 12000, silent: true}}, what: 'win-silent'},
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'mac', 'win'], lost: {web: {at: 4, ms: 12000, silent: true}}, what: 'web-silent'},
  // These end early.
  {edition: 'ver2', guests: ['ntsd'], players: ['web', 'win', 'mac'], lost: {win: {at: 4, ms: 70000}}, reason: LEFT, what: 'win-gone'},
  {edition: 'ver1', players: ['web', 'win', 'mac'], lost: {mac: AWAY}, without: {mac: 'hold'}, reason: LOST, what: 'mac-without-hold'},
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'mac', 'page'], reload: 'page', reason: OFF, what: 'page-reload'},
  // Without the ability to play with rollback, everybody goes back to lockstep.
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'win', 'mac'], without: {mac: 'rb'}, what: 'mac-without-rb'},
  // Two pages.
  {edition: 'vanilla', players: ['web', 'page'], direct: 'on', what: 'direct'},
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'page', 'mac'], direct: 'on', what: 'direct'},
  {edition: 'ntsd', guests: ['ver3'], players: ['mac', 'page', 'web'], direct: 'on', what: 'direct'},
  {edition: 'ver1', guests: ['ntsd'], players: ['web', 'mac', 'page'], direct: 'broken', what: 'direct-broken'},
  {edition: 'ver2', guests: ['ntsd'], players: ['web', 'page'], direct: 'off', what: 'direct-off'},
  {edition: 'ver3', players: ['web', 'page', 'mac'], direct: 'on', lost: {page: {at: 5, ms: 6000}}, what: 'direct-page-away'},
  {edition: 'ver1', guests: ['ntsd'], players: ['web', 'page'], direct: 'on', lost: {page: {at: 5, ms: 6000}}, what: 'direct-page-away'},
  // Who only has the edition in `bare` gets the files from somebody else in the room, here from the other page. The
  // direct way for that can be `near: 'broken'` or 'silent' after some megabytes. Who `keeps` its files gives none.
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'page'], direct: 'off', bare: {page: 'ver1'}, what: 'page-takes-by-relay'},
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'page'], near: 'broken', bare: {page: 'ver1'}, what: 'page-takes-half-by-relay'},
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'page', 'mac'], bare: {page: 'ver3'}, what: 'page-takes-guests'},
  {edition: 'ntsd', players: ['mac', 'page', 'web'], direct: 'off', bare: {web: 'vanilla'}, what: 'web-takes-by-relay'},
  {edition: 'ver1', guests: ['ntsd'], players: ['win', 'page', 'web'], bare: {web: 'ver2'}, what: 'web-takes'},
  // The guests only come when everybody is in the room.
  {edition: 'ntsd', guests: ['ver3'], players: ['web', 'page'], late: true, what: 'late-guests'},
  {edition: 'ver1', guests: ['ntsd'], players: ['web', 'page'], late: true, bare: {page: 'ver1'}, what: 'page-takes-late-guests'},
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'page'], late: true, bare: {web: 'ver3'}, what: 'web-takes-late-guests'},
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'page'], late: true, steady: true, bare: {web: 'ver3'}, what: 'web-takes-late-guests-in-lockstep'},
  {edition: 'ver2', guests: ['ntsd'], players: ['web', 'page'], late: true, dropped: true, what: 'late-guests-dropped'},
  // Two have the files, and one of them leaves before everything has come.
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'mac', 'page'], direct: 'off', quits: {mac: 20}, bare: {page: 'ver1'}, what: 'page-takes-mac-quits'},
  // The whole chapter has to be there, or all waves.
  {edition: 'ver1', players: ['web', 'page'], mode: 1, bots: 0, bare: {page: 'vanilla'}, what: 'page-takes-chapter'},
  {edition: 'ver2', players: ['web', 'page'], mode: 2, bots: 0, bare: {page: 'vanilla'}, what: 'page-takes-waves'},
  // A desktop program gets them from the page, and the other way round.
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'mac'], bare: {mac: 'ver1'}, what: 'mac-takes'},
  {edition: 'ntsd', guests: ['ver3'], players: ['web', 'win'], bare: {win: 'ntsd'}, what: 'win-takes-guests'},
  {edition: 'ver1', players: ['web', 'mac'], mode: 1, bots: 0, bare: {mac: 'vanilla'}, what: 'mac-takes-chapter'},
  {edition: 'ver2', players: ['web', 'win'], mode: 2, bots: 0, bare: {win: 'vanilla'}, what: 'win-takes-waves'},
  {edition: 'ver3', guests: ['ntsd'], players: ['mac', 'web'], bare: {web: 'ver2'}, what: 'web-takes'},
  {edition: 'vanilla', players: ['win', 'web'], bare: {web: 'ntsd'}, what: 'web-takes'},
  {edition: 'ntsd', guests: ['ver3'], players: ['web', 'mac', 'win'], late: true, what: 'late-guests'},
  {edition: 'ver1', guests: ['ntsd'], players: ['web', 'win'], late: true, bare: {win: 'ver1'}, what: 'win-takes-late-guests'},
  {edition: 'ver1', players: ['mac', 'win'], bare: {win: 'vanilla'}, what: 'win-takes'},
  {edition: 'ver3', guests: ['ntsd'], players: ['win', 'mac'], bare: {mac: 'ver1'}, what: 'mac-takes'},
  // Everybody else at once from the only one who has them.
  {edition: 'vanilla', players: ['web', 'mac', 'win', 'extra'], bare: {mac: 'ver1', win: 'ver1', extra: 'ver1'}, what: 'three-take'},
  {edition: 'ver3', players: ['web', 'mac', 'win', 'extra'], bare: {mac: 'ver1', win: 'ver1', extra: 'ntsd'}, what: 'three-take'},
  // Desktop programs find the direct way to a page, and to each other. Whoever opens the room only does so in the same
  // network, see `between`. `extra` is on the computer of `mac`, and `older` is a program from before it could.
  {edition: 'vanilla', players: ['web', 'mac'], direct: 'on', what: 'direct'},
  {edition: 'ver1', guests: ['ntsd'], players: ['mac', 'web'], direct: 'on', what: 'direct'},
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'win'], direct: 'on', what: 'direct'},
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'win'], direct: 'off', what: 'direct-off'},
  {edition: 'ntsd', guests: ['ver3'], players: ['web', 'mac', 'win'], direct: 'on', what: 'direct'},
  {edition: 'ver2', players: ['mac', 'extra'], direct: 'on', what: 'direct'},
  {edition: 'ver2', players: ['mac', 'extra'], direct: 'off', what: 'direct-off'},
  {edition: 'vanilla', players: ['web', 'mac', 'win'], direct: 'on', off: 'mac', what: 'direct-without-mac'},
  {edition: 'ver1', players: ['web', 'mac', 'older'], direct: 'on', what: 'direct-with-older'},
  {edition: 'ver3', players: ['web', 'mac'], direct: 'broken', what: 'direct-broken'},
  {edition: 'ver2', guests: ['ntsd'], players: ['web', 'mac'], direct: 'silent', what: 'direct-silent'},
  {edition: 'ver1', guests: ['ntsd'], players: ['mac', 'extra'], direct: 'silent', what: 'direct-silent'},
  {edition: 'ver3', players: ['web', 'mac'], direct: 'on', lost: {mac: {at: 5, ms: 6000}}, what: 'direct-mac-away'},
  {edition: 'vanilla', players: ['web', 'mac'], direct: 'on', lost: {web: {at: 5, ms: 6000}}, what: 'direct-web-away'},
  // The same for files.
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'mac'], direct: 'off', bare: {mac: 'ver1'}, what: 'mac-takes-by-relay'},
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'mac'], near: 'broken', bare: {mac: 'ver1'}, what: 'mac-takes-half-by-relay'},
  {edition: 'ver1', guests: ['ntsd'], players: ['mac', 'web'], near: 'silent', bare: {web: 'ver2'}, what: 'web-takes-half-by-relay'},
  {edition: 'ver3', guests: ['ntsd'], players: ['mac', 'extra'], near: 'silent', bare: {extra: 'ver1'}, what: 'extra-takes-half-by-relay'},
  {edition: 'ver1', players: ['mac', 'extra'], bare: {extra: 'vanilla'}, what: 'extra-takes'},
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'win', 'mac'], keeps: 'web', bare: {mac: 'ver1'}, what: 'mac-takes-from-win'},
  {edition: 'ver1', players: ['web', 'mac', 'win'], keeps: 'web', bare: {win: 'vanilla'}, what: 'win-takes-from-mac'},
  {edition: 'ver3', guests: ['ntsd'], players: ['web', 'older', 'mac'], keeps: 'web', bare: {mac: 'ver1'}, what: 'mac-takes-from-older'},
  {edition: 'ver1', players: ['web', 'mac', 'older'], keeps: 'web', bare: {older: 'vanilla'}, what: 'older-takes-from-mac'},
].map(game => ({mode: 0, bots: 2, stage: 0, hp: 1000, ...game})));
const castOf = ({edition, guests = []}) => [edition, ...guests].join('+');
for (const [n, game] of games.entries()) {
  const {players, mode, via, what} = game;
  Object.assign(game, {n, name: [castOf(game), players.join('+'), ['versus', 'stage', 'survival'][mode] ?? 'plain',
    ...(via ? [players.map(p => via[p]).join('+')] : []), ...(what ? [what] : [])].join('/')});
}

const isPage = player => player === 'web' || player === 'page';
const some = (list, k) => list[k % list.length];
// The fighter for a seat, the way the relay names it. With guests, every other seat gets one of them.
function pick({n, guests}, {fighters}, seat, k) {
  if (!guests) return {fighter: some(fighters, k)};
  const number = some(fighters.filter(id => id >= SPAN === (n + seat) % 2 > 0), k);
  return {fighter: number % SPAN, ...(number >= SPAN && {home: guests[Math.floor(number / SPAN) - 1]})};
}

function rulesOf(game, known) {
  const {n, mode, bots, players, stage, hp = 500} = game, {maps, stages} = known;
  if (mode === undefined) return;
  // Behind the last stage comes the ending, so that a match which is not lost does not go on for an hour.
  return {mode, map: mode === 2 ? 50 : mode ? stage ?? stages.at(-1) : some(maps, n), difficulty: -1, hp: mode ? 500 : hp,
    bots: Array.from({length: bots}, (_, i) =>
      ({...pick(game, known, players.length + i, 7 * n + 3 * i + 5), team: mode ? 1 : i % 4 + 1}))};
}

async function play(game, line, known) {
  const {n, edition, guests, players, mode, via = {}, lost = {}, without = {}, bare = {}, direct, off, near, reload, late,
    quits = {}, dropped, keeps, reason = '对局结束'} = game;
  const others = players.filter(p => p !== 'web'), here = known[castOf(game)], rules = rulesOf(game, here);
  const lockstep = args.lockstep || !!game.steady;
  // Somebody has to give the rules to a desktop program that opens the room, and to break its line or its direct ways. And
  // a stage may never end while a player stands still where no enemy comes.
  const silent = direct === 'silent' ? 'match' : near === 'silent' && 'files', cutter = silent && others.find(player => !isPage(player));
  for (const player of others) {
    if (mode || lost[player] || without[player] || player === cutter || player === players[0] && (rules || lockstep)) via[player] ??= 'tcp';
  }
  // Whoever needs files gets them from the others, who are in the room until the last one has them.
  const needy = new Set(Object.keys(bare));
  const release = player => needy.delete(player) && !needy.size && others.filter(other => !bare[other]).forEach(other =>
    line.send(line.players.indexOf(other), {id: n, stop: true}));
  // With nobody but desktop programs, the room ends with the match.
  const apart = needy.size > 0 && !players.includes('web');
  assert.ok(!apart || !bare[players[0]], 'only the host can open another room');
  // A desktop program only chooses among the fighters that are there when it comes.
  const seatOf = player => {
    const seat = players.indexOf(player), k = n + 11 * seat;
    return late && !isPage(player) ? pick({n}, known[edition], seat, k) : pick(game, here, seat, k);
  };
  // Whoever still needs files comes back after the match, and has to wait for the one who gives them.
  const giver = apart ? players[0] : keeps && others.find(player => !bare[player]);
  const from = player => m => m.id === n && m.from === line.players.indexOf(player);
  const hears = (player, test, what, seconds) => line.mail.take(m => from(player)(m) && (test(m) || m.exit !== undefined),
    `${player}: ${what}`, seconds).then(m => test(m) ? m : fail(`${player} ended before ${what}: ${m.last}`));
  const seated = []; // In this order, which is not always that of `players`.
  const sit = async (player, code) => {
    seated.push(player);
    // Those who only stand there are in one team, as nobody would win if they were the last ones. The page is in another.
    const team = mode === undefined ? 1 : players.indexOf(player) + 1, stay = needy.size > 0 && !bare[player] || undefined;
    // A message has little room. What is undefined takes none, unlike what is false.
    line.send(line.players.indexOf(player), {id: n, edition, code, ...seatOf(player), lost: lost[player],
      direct: off === player ? 'off' : direct, ...(player === 'page'
      ? {count: players.length - Object.keys(quits).length, near, reload: reload === player ? 6 : undefined,
        ...((bare.page || late) && {bare: bare.page, guests}), stay, late, dropped, rules}
      : {team, via: via[player], without: without[player], bare: bare[player], stay, apart: apart || undefined, waits: giver && true,
        ...(player === cutter && {cut: silent}), ...(!code && {guests, rules, lockstep})})});
    if (late) return hears(player, m => m.seated, 'a seat', 60);
    // Desktop programs that join start without guests, and load the game again once the room has told them. So do those
    // that have only got another edition.
    for (const {build} of code && (guests || bare[player]) && player !== 'page' ? [known[bare[player] ?? edition], here] : [here]) {
      const told = await hears(player, m => m.build, 'its build', bare[player] ? 240 : 60);
      assert.equal(told.build, build, player + ' has another build than the page');
    }
    return (await hears(player, m => m.seated, 'a seat', 60)).room;
  };
  const seat = {name: 'web', edition, guests, late, keeps: keeps === 'web', direct: off === 'web' ? 'off' : direct, server: via.web
    ? `ws://127.0.0.1:${bridges[via.web]}/ws` : `ws://${args.relay}:${args.web}/ws`};
  const came = async (code, rules) => {
    seated.push('web');
    if (bare.web) await openBare(bare.web);
    await browse(plan, {lost: lost.web, direct, near});
    const room = await browse(enter, {...seat, code, bare: bare.web});
    assert.deepEqual(room.guests, late ? undefined : guests, 'the guests of the room');
    if (late) return room.code;
    await browse(choose, {rules, lockstep, seat: seatOf('web'), span: SPAN});
    return room.code;
  };
  const web = players.includes('web'), decided = reason === '对局结束';
  let able; // Who can find a direct way, by seat and by what the relay says.
  const began = Date.now(), code = players[0] === 'web' ? await came(undefined, rules) : await sit(players[0]);
  // A desktop program that is the host starts as soon as all who are there are ready, so the pages have to be there first.
  // They wait for the others before they are ready.
  // A page that gets its files there needs the one that has them.
  const coming = others.filter(player => player !== players[0]);
  if (bare.web && coming.length) await sit(coming.shift(), code);
  if (web && players[0] !== 'web') await came(code);
  for (const player of coming) await sit(player, code);
  if (web) {
    await browse(everybodyHere, players.length);
    if (late) {
      await browse(invite, bare.web);
      await browse(choose, {rules, lockstep, seat: seatOf('web'), span: SPAN});
      if (dropped) {
        await browse(sendAway, players.map(seatOf));
        await browse(gone);
      }
    }
    for (const [player, seconds] of Object.entries(quits)) {
      await pause(seconds * 1000);
      line.send(line.players.indexOf(player), {id: n, stop: true});
      others.splice(others.indexOf(player), 1);
      await browse(everybodyHere, 1 + others.length);
    }
    able = await browse(page => page.evaluate(() => window.qa.room.players.map(({rtc}) => Number(!!rtc))));
    await browse(ready);
    // Nobody is ready before all that this match needs has come, and several may be waiting for that.
    if (players[0] === 'web') await browse(start, needy.size ? 300 : 60);
  }
  const before = Math.round((Date.now() - began) / 1000);
  // Whoever is to blame that the match has not been decided need not know why.
  const blamed = player => !decided && (lost[player] || reload === player);
  const ends = Promise.all(others.map(async player => {
    if (blamed(player) && reload !== player) return {player};
    const said = await hears(player, m => m.frame !== undefined, 'the end of the match', 1200);
    const notes = {ways: []}, left = m => from(player)(m) &&
      ['corrected', 'waited', 'away', 'way', 'near', 'gave', 'able', 'trips', 'shown', 'took', 'lacking'].some(key => key in m);
    const {exit, checks} = await line.mail.take(m => from(player)(m) && m.exit !== undefined, player + ' to exit', Object.keys(bare).length ? 900 : 60);
    assert.equal(exit, 0, player + ' failed');
    release(player);
    if (player === giver) {
      const {again} = await line.mail.take(m => from(player)(m) && m.again, player + ' to be in a room again', 60);
      for (const other of Object.keys(bare)) line.send(line.players.indexOf(other), {id: n, room: again});
    }
    for (;;) {
      const more = await line.mail.take(left, 'more', 0).catch(() => null);
      if (!more) break;
      if (more.way) notes.ways.push(more.way);
      else Object.assign(notes, more);
    }
    return {player, ...said, checks, ...notes};
  }));
  let page;
  if (web) {
    let failed;
    ends.catch(error => { failed = error; });
    page = await theEnd(() => { if (failed) throw failed; });
    assert.equal(page.ended.reason, reason, 'the page was told: ' + page.ended.reason);
    assert.equal(page.phase, 'lobby', 'the page is not back in the room');
    if (bare.web) {
      try { Object.assign(page, await useTaken({...seat, code})); } finally { release('web'); }
    }
  }
  const all = await ends;
  if (web) all.unshift({player: 'web', ...votes(page), corrected: page.corrected, away: page.away, ways: page.ways, trips: page.trips,
    ...(page.near ? {near: page.near, gave: page.gave} : await browse(passed)), shown: page.shown, still: page.still, took: page.took,
    local: page.local, lacking: page.lacking});
  for (const player of others.filter(blamed)) line.send(line.players.indexOf(player), {id: n, stop: true});
  const by = key => Object.fromEntries(all.filter(one => Array.isArray(one[key]) ? one[key].some(Boolean) : one[key] > 0)
    .map(one => [one.player, one[key]]));
  // Somebody who has left before the match had a seat of their own until then.
  const seats = seated.filter(player => !quits[player]);
  able ??= all.find(one => one.able)?.able;
  for (const one of all) {
    one.ways = Object.fromEntries((one.ways ?? []).map(([seat, open, via, trip, ...counts]) =>
      [seats[seat], {open, via, trip, direct: counts.slice(0, 4), relay: counts.slice(4)}]));
  }
  const trips = all.find(one => one.trips)?.trips;
  const told = game.told = {seconds: Math.round((Date.now() - began) / 1000), before, after: page?.ended.after, seen: page?.seen,
    ...Object.fromEntries(['corrected', 'still', 'waited', 'away', 'shown', 'near', 'took', 'gave'].map(key => [key, by(key)])),
    ...(trips && {trips: Object.fromEntries(trips.map((trip, i) => [seats[i], trip]))}),
    ways: Object.fromEntries(all.filter(({ways}) => Object.keys(ways).length).map(one => [one.player, one.ways]))};
  const seen = all.filter(one => isPage(one.player));
  if (!decided) {
    // The relay tells the seat of a page that was loaded again, in the words of any cancelled match. The others show
    // who it was: the desktop program by the number of the seat, a page by the name in the room.
    const english = reload ? /^Player \d left the match\. The match is over\.$/ : new RegExp(`^${ENGLISH[reason].replace(/\./g, '\\.')}$`);
    for (const {player, reason: said} of all) {
      if (!blamed(player)) assert.ok(said === reason || english.test(said), player + ' was told: ' + said);
    }
    if (reload) assert.match(page.notice, /^\S.* 离开了对局，本局已结束$/u, 'what the page shows');
    else assert.equal(page.notice, reason, 'what the page shows');
    say({game: game.name, reason, ...told, back: all.find(one => one.back)?.back});
    return;
  }
  const [{frame, hash, result}] = all;
  assert.ok(Number.isInteger(result), 'nobody won: ' + all[0].reason);
  for (const one of all) assert.deepEqual([one.frame, one.hash, one.result], [frame, hash, result], one.player);
  assert.ok(!page || !lockstep || !page.rollback, 'the match was not in lockstep');
  if (Object.values(without).includes('rb')) assert.ok(!page.rollback, 'the match was with rollback');
  else if (game.what && !mode && !lockstep) assert.ok(all.every(one => one.corrected), 'the match was not with rollback');
  // In lockstep the relay has compared everybody at the start and every 60 frames since, or the match would not have gone on.
  assert.ok(!page || page.rollback || page.checks === Math.floor((frame - 1) / 60) + 1, 'the page has left out a comparison');
  for (const [player, {ms, silent}] of Object.entries(lost)) {
    assert.ok(all.find(one => one.player === player).away >= ms, player + ' has not come back');
    // The pages say who is missing. Nobody is as long as the relay takes a silent line for open.
    for (const one of seen) {
      const text = one.player === player ? '重连中' : `P${seats.indexOf(player) + 1} 掉线`;
      if (one.player === player || !silent) assert.ok(one.shown.includes(text), `${one.player} does not say ${text}: ` + one.shown);
    }
  }
  for (const player of Object.keys(quits)) {
    const [, bytes] = all.find(one => one.took).took, [, gave] = all[0].gave;
    assert.ok(gave > 1e6 && gave < bytes - 1e6, `the page has given ${gave} bytes of ${bytes}, so what about ${player}?`);
  }
  // In these games it is clear who can find a direct way. In the others that depends on the programs.
  const strict = direct || off || near || players.includes('older');
  const isAble = player => !!able?.[seats.indexOf(player)];
  for (const player of strict ? seats : []) {
    assert.equal(isAble(player), direct !== 'off' && player !== off && player !== 'older', player + ' can find a direct way');
  }
  for (const player of Object.keys(bare)) {
    const {took: [, bytes, , straight, more], local, lacking} = all.find(one => one.player === player);
    assert.ok(!lacking?.length, `${player} has begun without ` + lacking);
    assert.ok(bytes > 1e6, `${player} has only got ${bytes} bytes`);
    assert.equal(more, bytes, player + ' has got files again');
    // Only one who has the files and can find the way gives them directly.
    const close = isAble(player) && seats.some(other => isAble(other) && !bare[other] && other !== keeps);
    // A program that is stopped before everything is here does not say what has come until then. Who gave it does.
    const given = all.reduce((sum, {gave}) => sum + (gave?.[0] ?? 0), 0);
    const got = straight !== null && Object.keys(bare).length === 1 ? Math.max(straight, given) : straight;
    const ways = !close ? got === 0 : near ? got > 3e6 && bytes - got > 1e6 : got > 1e6;
    if (got !== null || strict && isAble(player)) assert.ok(ways, `${player} has got ${got} of ${bytes} bytes directly`);
    if (!isPage(player)) continue; // Nobody can ask it to play by itself without a window.
    const mine = bare[player] === edition;
    assert.deepEqual(local, [!mine, Number(mine), true], player + ' by itself: borrowed, a stage, a versus match');
  }
  if (direct) {
    const linked = (one, other) => isAble(one) && isAble(other);
    for (const {player, ways, still, waited} of all) {
      for (const other of seats) {
        if (other === player || !isAble(player) && !Object.keys(ways).length) continue; // An older program does not tell.
        const {open = [], direct: [got] = [0]} = ways[other] ?? {};
        if (!linked(player, other)) assert.deepEqual(open, [], `${player} has tried the direct way to ${other}`);
        else assert.ok(open.some(ms => ms !== null) && got > 0, `${player} has not found the direct way to ${other}`);
      }
      // With a direct way to everybody, the match does not need the relay to go on.
      if (direct !== 'on' || !seats.every(other => other === player || linked(player, other))) continue;
      assert.ok(!(still?.[1] >= 2000) && !(waited?.[0] >= 60), `${player} stood still: ` + (still ?? waited));
    }
    if (web) {
      // A page that has turned it off itself does not say anything about that.
      const [first, second] = page.seen;
      const way = broken => isAble('web') ? seats.filter(other => other !== 'web').map(other => linked('web', other) && !broken ? '直连' : '中继').join() : '';
      assert.equal(first, way(false), 'the way of each seat');
      if (['broken', 'silent'].includes(direct)) assert.equal(second, way(true), 'the way of each seat without the direct one');
    }
  }
  say({game: game.name, frame, hash, result, checks: Math.floor((frame - 1) / 60), ...told,
    ...(page && {rollback: page.rollback, ...(!page.rollback && {delay: page.delay, pressed: page.pressed})})});
}

const bridges = {};
async function lead() {
  // The whole name of a game means that one only. Those with a second page or about the direct way need other seats, and
  // those in which files are passed on take long, so they have to be asked for.
  const names = new Set(games.map(({name}) => name));
  const chosen = games.filter(({name, players, bare, late, direct}) => wanted.length
    ? wanted.some(part => names.has(part) ? part === name : ('/' + name).includes(part)) : !players.includes('page') && !bare && !late && !direct);
  assert.ok(chosen.length, 'no such game; there are\n' + games.map(({name}) => name).join('\n'));
  const needed = [...new Set(chosen.flatMap(({players}) => players).filter(player => player !== 'web'))];
  assert.ok(needed.length < 4, 'these games need ' + needed.join(', ') + ', and the room that leads them has three seats; ask for fewer');
  const children = [];
  let line, failures = 0, left = 0;
  try {
    say(await browse(openPage, args.page));
    const known = {};
    for (const game of games) {
      const cast = castOf(game);
      if (known[cast]) continue;
      known[cast] = await browse(about, {edition: game.edition, guests: game.guests});
      say({edition: cast, build: known[cast].build});
    }
    for (const via of ['http', 'tcp', 'udp']) {
      const probe = net.createServer().listen(0, '127.0.0.1');
      await once(probe, 'listening');
      bridges[via] = probe.address().port;
      await once(probe.close(), 'close');
      const port = {http: args.web, tcp: args.tcp, udp: args.udp}[via];
      children.push(spawn(process.execPath, [fileURLToPath(new URL('bridge.mjs', import.meta.url)), via, args.relay, port,
        String(bridges[via])], {stdio: 'ignore'}));
    }
    line = await control('web', undefined, needed.length);
    say({seats: line.players});
    // There is only one page, but the desktop programs can play among themselves meanwhile.
    const lane = async list => {
      for (const game of list) {
        if (line.mail.closed()) {
          left++;
          continue;
        }
        try {
          await play(game, line, known);
        } catch (error) {
          failures++;
          say({game: game.name, error: error.message, ...game.told});
          for (const player of game.players) if (player !== 'web') line.send(line.players.indexOf(player), {id: game.n, stop: true});
        }
        if (game.bare?.web) await browse(openPage, args.page).catch(error => say({error: error.message}));
        if (game.players.includes('web')) await browse(leave).catch(error => say({error: error.message}));
      }
    };
    const web = game => game.players.includes('web');
    await Promise.all([lane(chosen.filter(web)), lane(chosen.filter(game => !web(game)))]);
    say({played: chosen.length - left, failures, ...(left && {left, why: line.mail.closed()})});
    process.exitCode = failures || left ? 1 : 0;
  } finally {
    // Sometimes a connection stays open. Whoever waits for the end of this should not wait forever.
    setTimeout(() => process.exit(process.exitCode ?? 1), 30000).unref();
    line?.close();
    thin?.close();
    children.forEach(child => child.kill());
    await browse((page, data, task) => task.finish({keep: []})).catch(() => {});
  }
}

if (role === 'seat' && args.name && args.control && args.relay && (args.program ? args.assets : args.name === 'page')) await seat();
else if (role === 'lead' && args.relay) await lead();
else fail('See the first lines of ' + fileURLToPath(import.meta.url));
