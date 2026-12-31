// The web page in a real browser and the desktop programs of other computers in one room, through a relay that all of
// them can reach. See docs/testing.md for how to run it. Local game files required on every computer.
//
//   node relay/qa-rooms.mjs seat --name win --relay HOST --tcp PORT --udp PORT --control CODE --program FILE --assets DIR
//   node relay/qa-rooms.mjs lead --relay HOST --web PORT --tcp PORT --udp PORT --page URL [--lockstep] [game ...]
//
// `lead` runs where the browser is. It prints the number that the others need as CODE, then plays the games with them.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {EventEmitter, once} from 'node:events';
import net from 'node:net';
import {createInterface} from 'node:readline';
import {fileURLToPath} from 'node:url';
import {parseArgs} from 'node:util';
import {openLink} from './link.mjs';
import {PROTOCOL} from './rooms.mjs';

const {values: args, positionals} = parseArgs({allowPositionals: true, options: {
  relay: {type: 'string'}, web: {type: 'string', default: '18766'}, tcp: {type: 'string', default: '18767'},
  udp: {type: 'string', default: '18768'}, name: {type: 'string'}, control: {type: 'string'},
  program: {type: 'string'}, assets: {type: 'string'}, page: {type: 'string', default: 'http://127.0.0.1:18765/'},
  lockstep: {type: 'boolean', default: false},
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
async function between({via, rules, lockstep}, checked) {
  const server = net.createServer(socket => {
    const link = openLink(via, args.relay, Number(args[via])), early = [];
    link.on('open', () => early.splice(0).forEach(m => link.send(m)));
    link.on('message', m => socket.write(JSON.stringify(m) + '\n'));
    link.on('close', () => socket.destroy());
    socket.on('close', link.close).on('error', link.close);
    let host = false;
    createInterface({input: socket}).on('line', line => {
      const m = JSON.parse(line);
      if (m.type === 'create') {
        host = true;
        Object.assign(m.config, rules);
        if (lockstep) delete m.config.rollback;
      }
      if (m.type === 'input') m.keys |= pressed(m.frame, host);
      if (m.type === 'check' || m.type === 'finish') checked(m);
      link.send ? link.send(m) : early.push(m);
    }).on('error', () => {}); // The program may reset the line when it exits, and readline reports that once more.
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  return {address: '127.0.0.1:' + server.address().port, close: () => server.close()};
}

// Plays one game with the desktop program of this computer and tells `lead` what the program says about it.
async function join({id, edition, guests, code, fighter, home, team, via, rules, lockstep}, tell) {
  // Whatever comes in, nothing but these goes to the program.
  assert.ok([edition, ...guests ?? [], home ?? edition].every(e => editions.includes(e)));
  assert.ok(code === undefined || /^\d{6}$/.test(code));
  assert.ok(Number.isInteger(fighter) && Number.isInteger(team) && [undefined, 'tcp', 'udp', 'http'].includes(via));
  const checks = [];
  const middle = via && await between({via, rules, lockstep}, m => checks.push([m.frame, m.hash]));
  const child = spawn(args.program, ['--headless', '--no-audio', '--assets', args.assets, '--edition', edition,
    '--room-relay', middle?.address ?? args.relay + ':' + args.tcp, '--room-name', args.name, '--room-ready',
    '--room-fighter', home ? `${home}:${fighter}` : String(fighter), '--room-team', String(team),
    ...(guests ? ['--guests', guests.join()] : []),
    ...(code ? ['--room-join', code] : ['--room-create'])], {stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true});
  let last = '';
  createInterface({input: child.stdout}).on('line', line => {
    if (line.startsWith('{"room"')) tell({id, ...JSON.parse(line)});
  });
  createInterface({input: child.stderr}).on('line', line => {
    say({id, log: line});
    const build = line.match(/room build ([0-9a-f]{64})/)?.[1];
    if (build) tell({id, build});
    last = line;
  });
  child.on('close', exit => {
    middle?.close();
    tell({id, exit, checks: checks.length, last: last.replace(/[^\x20-\x7e]/g, '?').slice(0, 120)});
  });
  return child;
}

async function seat() {
  const line = await control(args.name, args.control);
  say({ready: args.name, platform: process.platform, arch: process.arch});
  const running = new Map();
  try {
    for (;;) {
      const {from, ...order} = await line.mail.take(m => m.from === 0, 'the next game', 7200);
      if (order.stop) running.get(order.id)?.kill();
      else running.set(order.id, await join(order, item => line.send(0, item)));
    }
  } catch (error) {
    say({over: error.message});
  } finally {
    running.forEach(child => child.kill());
    line.close();
  }
}

// Everything below runs where the browser is. The functions that take a `page` are sent to ego-browser as text.
const SPACE = 'lf2 rooms on several computers';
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
    const qa = window.qa = {errors: []};
    window.WebSocket = class extends WebSocket {
      constructor(address) {
        super(address);
        this.addEventListener('message', ({data}) => {
          const m = JSON.parse(data);
          if (m.type === 'prepare') Object.assign(qa, {prepare: m, checks: [], pressed: 0, finish: null, ended: null});
          else if (m.type === 'error') qa.errors.push(m.error);
          else if (m.type === 'room') qa.room = m;
          else if (m.type === 'ended') qa.ended ??= m; // Another one follows when a desktop program leaves after the match.
        });
      }
      send(text) {
        const m = JSON.parse(text);
        if (m.type === 'check') qa.checks.push([m.frame, m.hash]);
        if (m.type === 'finish') qa.finish = m;
        if (m.type === 'input' && m.keys) qa.pressed++;
        super.send(text);
      }
    };
    const held = new Set();
    let beat = 0, plan = {};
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
      // Of the enemies of a stage, only the bar above the head is known. So it goes up and down to meet them.
      const sweep = beat % 96 < 48 ? 15 : -15;
      const foes = [...s.fighters.filter(f => f.team !== me.team), ...s.opponents
        .filter(o => !s.fighters.some(f => f.slot === o.slot)).map(o => ({hp: o.hp, x: o.x + s.cameraX + 20, z: me.z + sweep}))]
        .filter(f => f.hp > 0);
      const far = f => Math.abs(f.x - me.x) + 3 * Math.abs(f.z - me.z);
      const foe = foes.sort((a, b) => far(a) - far(b))[0];
      if (!foe) return {hit: true}; // The attack key also ends the match.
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
      const {x = 0, z = 0, right, down, hit} = plan;
      key('KeyD', at < x && right);
      key('KeyA', at < x && !right);
      key('KeyS', at < z && down);
      key('KeyW', at < z && !down);
      key('KeyJ', !!hit && at >= Math.max(x, z) && at % 4 < 2);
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

// Takes a seat with the panel of the page, in a new room if there is no `code`. Returns the number of the room.
const enter = async (page, {name, edition, guests, code, server}) => {
  if (!await page.evaluate(() => document.getElementById('onlineModal').open)) await page.click('#onlineToggle');
  await page.waitForSelector('#netCreate');
  await page.evaluate(() => { document.querySelector('#netMain details').open = true; });
  await page.fill('#netName', name);
  await page.fill('#netServer', server);
  if (code) await page.fill('#netCode', code);
  else {
    await page.selectOption('#net-edition', edition);
    if (await page.evaluate(() => document.getElementById('netGuests').checked) !== !!guests) await page.click('#netGuests');
  }
  await page.click(code ? '#netJoin' : '#netCreate');
  await page.waitForSelector('.invite strong', {timeout: 60000});
  return page.evaluate(() => window.qa.room);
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
    for (const key of ['mode', 'map', 'difficulty']) await page.selectOption('#net-' + key, String(rules[key]));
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

const everybodyHere = (page, count) => page.waitForFunction(count => window.qa.room.players.length === count, count,
  {timeout: 60000});
const ready = async page => {
  await page.click('#netReady');
  await page.waitForFunction(() => window.qa.room.players[window.qa.room.slot].ready || window.qa.room.phase !== 'lobby',
    undefined, {timeout: 120000});
};
const start = async page => {
  await page.waitForSelector('#netStart:not([disabled])', {timeout: 60000});
  await page.click('#netStart');
};
const outcome = page => page.evaluate(() => {
  const {ended, finish, checks, pressed, prepare, errors, room} = window.qa;
  const {onlineFrame, fighters} = window.__lf2KateWeb.getState();
  return {ended, finish, checks: checks?.length, pressed, delay: prepare?.config.delay, rollback: !!prepare?.rollback, errors,
    phase: room?.phase, at: onlineFrame, hp: fighters.map(f => f.hp), hidden: document.hidden};
});
const leave = async page => {
  if (!await page.evaluate(() => document.getElementById('onlineModal').open)) await page.click('#onlineToggle');
  if (await page.evaluate(() => !!document.getElementById('netLeave'))) await page.click('#netLeave');
  await page.waitForSelector('#netCreate', {timeout: 20000});
  await page.evaluate(() => Object.assign(window.qa, {ended: null, finish: null, prepare: null, checks: [], errors: []}));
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
  {edition: 'ver2', players: ['win', 'web', 'mac'], mode: 1, bots: 0},
  {edition: 'ver2', players: ['mac', 'win', 'web'], mode: 2, bots: 0},
  {edition: 'ntsd', players: ['web', 'win', 'mac'], mode: 0, bots: 3},
  {edition: 'ntsd', players: ['win', 'web', 'mac'], mode: 1, bots: 0},
  {edition: 'ntsd', players: ['mac', 'web', 'win'], mode: 2, bots: 0},
].map(game => ({guests: [game.edition === 'ntsd' ? 'ver3' : 'ntsd'], stage: 0, ...game})));
const castOf = ({edition, guests = []}) => [edition, ...guests].join('+');
for (const [n, game] of games.entries()) {
  const {players, mode, via} = game;
  Object.assign(game, {n, name: [castOf(game), players.join('+'), ['versus', 'stage', 'survival'][mode] ?? 'plain',
    ...(via ? [players.map(p => via[p]).join('+')] : [])].join('/')});
}

const some = (list, k) => list[k % list.length];
// The fighter for a seat, the way the relay names it. With guests, every other seat gets one of them.
function pick({n, guests}, {fighters}, seat, k) {
  if (!guests) return {fighter: some(fighters, k)};
  const number = some(fighters.filter(id => id >= SPAN === (n + seat) % 2 > 0), k);
  return {fighter: number % SPAN, ...(number >= SPAN && {home: guests[Math.floor(number / SPAN) - 1]})};
}

function rulesOf(game, known) {
  const {n, mode, bots, players, stage} = game, {maps, stages} = known;
  if (mode === undefined) return;
  // Behind the last stage comes the ending, so that a match which is not lost does not go on for an hour.
  return {mode, map: mode === 2 ? 50 : mode ? stage ?? stages.at(-1) : some(maps, n), difficulty: -1,
    bots: Array.from({length: bots}, (_, i) =>
      ({...pick(game, known, players.length + i, 7 * n + 3 * i + 5), team: mode ? 1 : i % 4 + 1}))};
}

async function play(game, line, known) {
  const {n, edition, guests, players, mode, via = {}} = game, others = players.filter(p => p !== 'web');
  const here = known[castOf(game)], rules = rulesOf(game, here);
  const {lockstep} = args;
  // Somebody has to give the rules to a desktop program that opens the room. And a stage may never end while a player
  // stands still where no enemy comes.
  for (const player of others) if (mode || player === players[0] && (rules || lockstep)) via[player] ??= 'tcp';
  const seatOf = player => pick(game, here, players.indexOf(player), n + 11 * players.indexOf(player));
  const from = player => m => m.id === n && m.from === line.players.indexOf(player);
  const hears = (player, test, what, seconds) => line.mail.take(m => from(player)(m) && (test(m) || m.exit !== undefined),
    `${player}: ${what}`, seconds).then(m => test(m) ? m : fail(`${player} ended before ${what}: ${m.last}`));
  const sit = async (player, code) => {
    // Those who only stand there are in one team, as nobody would win if they were the last ones. The page is in another.
    const team = mode === undefined ? 1 : players.indexOf(player) + 1;
    line.send(line.players.indexOf(player), {id: n, edition, code, ...seatOf(player), team,
      via: via[player], ...(!code && {guests, rules, lockstep})});
    // Those who join start without guests, and load the game again once the room has told them.
    for (const {build} of code && guests ? [known[edition], here] : [here]) {
      const told = await hears(player, m => m.build, 'its build', 60);
      assert.equal(told.build, build, player + ' has another build than the page');
    }
    return (await hears(player, m => m.seated, 'a seat', 60)).room;
  };
  const came = async (code, rules) => {
    const room = await browse(enter, {name: 'web', edition, guests, code, server: via.web
      ? `ws://127.0.0.1:${bridges[via.web]}/ws` : `ws://${args.relay}:${args.web}/ws`});
    assert.deepEqual(room.guests, guests, 'the guests of the room');
    await browse(choose, {rules, lockstep, seat: seatOf('web'), span: SPAN});
    return room.code;
  };
  const began = Date.now(), web = players.includes('web');
  const code = players[0] === 'web' ? await came(undefined, rules) : await sit(players[0]);
  // A desktop program that is the host starts as soon as all who are there are ready, so the page has to be there first.
  if (web && players[0] !== 'web') await came(code);
  for (const player of others) if (player !== players[0]) await sit(player, code);
  if (web) {
    await browse(everybodyHere, players.length);
    await browse(ready);
    if (players[0] === 'web') await browse(start);
  }
  const ends = Promise.all(others.map(async player => {
    const {frame, hash, result, reason} = await hears(player, m => m.frame !== undefined, 'the end of the match', 1200);
    const {exit, checks} = await line.mail.take(m => from(player)(m) && m.exit !== undefined, player + ' to exit', 60);
    assert.equal(exit, 0, player + ' failed');
    return {player, frame, hash, result, checks, reason};
  }));
  let page;
  if (web) {
    let failed;
    ends.catch(error => { failed = error; });
    do {
      await browse(page => page.waitForFunction(() => window.qa.ended, undefined, {timeout: 10000}).catch(() => {}));
      page = await browse(outcome);
      if (failed && !page.ended) throw failed;
    } while (!page.ended);
    assert.equal(page.ended.reason, '对局结束', 'the page was told: ' + page.ended.reason);
  }
  const votes = await ends;
  if (web) votes.unshift({player: 'web', ...page.finish});
  const [{frame, hash, result}] = votes;
  assert.ok(Number.isInteger(result), 'nobody won: ' + votes[0].reason);
  for (const vote of votes) assert.deepEqual([vote.frame, vote.hash, vote.result], [frame, hash, result], vote.player);
  assert.ok(!page || !lockstep || !page.rollback, 'the match was not in lockstep');
  // In lockstep the relay has compared everybody at the start and every 60 frames since, or the match would not have gone on.
  assert.ok(!page || page.rollback || page.checks === Math.floor((frame - 1) / 60) + 1, 'the page has left out a comparison');
  say({game: game.name, frame, hash, result, checks: Math.floor((frame - 1) / 60), seconds: Math.round((Date.now() - began) / 1000),
    ...(page && {rollback: page.rollback, delay: page.delay, pressed: page.pressed})});
}

const bridges = {};
async function lead() {
  const chosen = games.filter(({name}) => !wanted.length || wanted.some(part => ('/' + name).includes(part)));
  assert.ok(chosen.length, 'no such game; there are\n' + games.map(({name}) => name).join('\n'));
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
    line = await control('web', undefined, new Set(chosen.flatMap(game => game.players).filter(p => p !== 'web')).size);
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
          say({game: game.name, error: error.message});
          for (const player of game.players) if (player !== 'web') line.send(line.players.indexOf(player), {id: game.n, stop: true});
        }
        if (game.players.includes('web')) await browse(leave).catch(error => say({error: error.message}));
      }
    };
    const web = game => game.players.includes('web');
    await Promise.all([lane(chosen.filter(web)), lane(chosen.filter(game => !web(game)))]);
    say({played: chosen.length - left, failures, ...(left && {left, why: line.mail.closed()})});
  } finally {
    line?.close();
    children.forEach(child => child.kill());
    await browse((page, data, task) => task.finish({keep: []})).catch(() => {});
  }
  process.exitCode = failures || left ? 1 : 0;
}

if (role === 'seat' && args.name && args.control && args.program && args.assets && args.relay) await seat();
else if (role === 'lead' && args.relay) await lead();
else fail('See the first lines of ' + fileURLToPath(import.meta.url));
