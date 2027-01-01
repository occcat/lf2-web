// The window for online rooms with the real relay, over a line that only delivers when a test says so.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const {pathToFileURL} = require('node:url');
const vm = require('node:vm');

const root = path.join(__dirname, '..');
const source = ['assets.js', 'share.js', 'direct.js', 'online.js'].map(name => fs.readFileSync(path.join(root, 'web', name), 'utf8')).join('\n');
const FIGHTERS = [1, 2, 6, 7];
const DATA = {characters: [], files: {}};
// Fighters of another edition. One has the same number as one of the host's, and the engine moves them all by SPAN.
const GUESTS = [1, 38], SPAN = 100000;
// What the engine says stands for itself and its game data.
const BUILD = '0100aa63e35d0000beef'.padEnd(64, '0');
// A site that has everything, and a relay that passes no files on. What share.js does has its own tests.
const NO_FILES = {
  prepare: async () => {}, reachable: () => false, problem: () => '', trouble: () => '', share: () => [], lacks: async () => [], given: async () => [],
  isComplete: () => true, enter() {}, leave() {}, speed: () => 0,
};
const tick = () => new Promise(done => setImmediate(done));

// As much of a page as the window needs. Its contents come from what the script writes into `netMain`. `loaded` is the
// edition that is on the page with its guests, and which guests it could have. The engine is an `old` one if it does not
// say who they are. `kept` is what the browser remembers.
function pageOf(rooms, data = DATA, build = BUILD, engine = {}, loaded = {}, kept = {}) {
  loaded = {edition: 'vanilla', guests: [], known: {}, switched: [], ...loaded};
  const elements = new Map();
  const clock = {time: 0, now() { return this.time; }}; // The time of the page, in milliseconds.
  const element = (extra = {}) => Object.defineProperties({
    dataset: {}, textContent: '', value: '', classList: {toggle() {}, add() {}, remove() {}},
    querySelector: () => element(), removeAttribute(name) { delete this[name]; }, focus() {}, showModal() { this.open = true; }, close() { this.open = false; },
  }, Object.getOwnPropertyDescriptors(extra));
  const main = element({
    set innerHTML(html) {
      this.html = html;
      for (const id of this.ids ?? []) elements.delete(id);
      this.ids = [];
      this.selects = [];
      this.removes = [...html.matchAll(/data-remove="(\d+)"/g)].map(([, remove]) => element({dataset: {remove}}));
      for (const [, attributes, options] of html.matchAll(/<select ([^>]*)>(.*?)<\/select>/gs)) {
        const id = attributes.match(/id="([^"]+)"/)[1];
        const select = element({id, value: options.match(/value="([^"]*)" selected/)?.[1] ?? options.match(/value="([^"]*)"/)?.[1]});
        elements.set(id, select);
        this.ids.push(id);
        if (!/ disabled$/.test(attributes)) this.selects.push(select);
      }
      for (const [, attributes] of html.matchAll(/<(?:button|input|small|span|b|progress) ([^>]*)>/g)) {
        const id = attributes.match(/id="([^"]+)"/)?.[1];
        if (!id) continue;
        elements.set(id, element({id, value: attributes.match(/value="([^"]*)"/)?.[1] ?? '', disabled: / disabled$/.test(attributes)}));
        this.ids.push(id);
      }
    },
    querySelectorAll(query) { return query === '[data-remove]' ? this.removes : this.selects; },
    querySelector(query) { return query === 'button:active' ? this.held ?? null : assert.fail(query); },
  });
  elements.set('netMain', main);
  for (const id of ['onlineToggle', 'onlineModal', 'netPing', 'netNotice', 'netTitle', 'netClose']) elements.set(id, element());

  const line = {up: [], down: []};
  class WebSocket {
    static OPEN = 1;
    constructor() {
      this.readyState = 1;
      this.peer = {send: message => { if (line.socket === this) line.down.push(JSON.stringify(message)); }};
      this.receive = message => rooms.receive(this.peer, JSON.parse(message));
      line.socket = this;
      setImmediate(() => this.onopen());
    }
    send(message) { line.up.push(message); }
    close() { this.readyState = 3; }
  }
  const listeners = {}, beats = [], redial = [], ways = [], nears = [];
  const window = {addEventListener(name, listener) { listeners[name] = listener; }};
  // The timers of workers, which go on while the page is hidden. The page only gets to know that some time has passed.
  const workers = new Set();
  class Worker {
    constructor(url) { this.source = decodeURIComponent(url.split(',').slice(1).join(',')); workers.add(this); }
    terminate() { workers.delete(this); }
  }
  const files = {slow: false, asked: []}; // What the room has asked for. It is here at once unless the page is slow.
  const context = vm.createContext({
    window, WebSocket, Worker, URL, structuredClone, performance: clock, TextEncoder, JSON, atob, btoa, clearTimeout,
    // `late` is how much more time than usual has passed for the page.
    Date: {now: () => Date.now() + (clock.late ?? 0)},
    setTimeout(work, after) { return after === 1200 ? void redial.push(work) : setTimeout(work, after); },
    setInterval(work, every) { assert.equal(every, 500); beats.push(work); return work; },
    clearInterval(work) { if (beats.includes(work)) beats.splice(beats.indexOf(work), 1); },
    location: {protocol: 'http:', host: ''}, navigator: {},
    sessionStorage: {getItem: key => kept[key] ?? null, setItem(key, value) { kept[key] = value; }},
    localStorage: {getItem: key => kept[key] ?? null, setItem(key, value) { kept[key] = value; }},
    document: {hidden: false, getElementById: id => elements.get(id) ?? null, querySelectorAll: () => [],
      addEventListener(name, listener) { listeners[name] = listener; }},
    Module: {
      _lf2_web_online_play: () => 0, ...engine,
      _lf2_web_online_options: () => 0, _lf2_web_online_build: () => 1,
      UTF8ToString: text => text ? typeof build === 'string' ? build : build(loaded) : JSON.stringify({
        fighters: [FIGHTERS, ...loaded.guests.map((guest, i) => GUESTS.map(id => id + SPAN * (i + 1)))].flat(),
        maps: [{id: 0}, {id: 2}, {id: 5}], stages: [0, 10], ...(loaded.guests.length && !loaded.old && {guests: loaded.guests}),
      }),
    },
  });
  vm.runInContext(source, context);
  // What direct.js does has its own tests. Here a test says to whom there is a way.
  window.openDirect = options => {
    const way = {options, open: [], sent: [], heard: [], again: [], closed: false};
    ways.push(way);
    return {
      isOpen: seat => way.open.includes(seat),
      send(seat, bytes) { if (way.open.includes(seat)) way.sent.push([seat, bytes[0]]); },
      hear(seat, text) { way.heard.push([seat, text]); },
      again(seat) { way.again.push(seat); },
      close() { way.closed = true; },
    };
  };
  window.openNear = options => {
    const way = {options, met: null, open: [], heard: [], again: [], asked: [], closed: false};
    nears.push(way);
    return {
      meet(present, wanted) { way.met = [[...present], [...wanted]]; },
      isOpen: id => way.open.includes(id),
      ask: (id, ...request) => { way.asked.push([id, ...request]); },
      hear(id, text) { way.heard.push([id, text]); },
      again(id) { way.again.push(id); },
      close() { way.closed = true; },
    };
  };
  if (loaded.browser !== 'old') window.RTCPeerConnection = class {};
  const network = window.installOnline({
    game: {getEdition: () => loaded.edition, isReady: () => !loaded.busy, unlockAudio() {}, getState: () => ({scene: 0}),
      getGuests: () => loaded.guests, guestsFor: edition => loaded.known[edition] ?? [],
      guestLabel: edition => loaded.known[edition]?.map(key => key + ' 角色').join(),
      lacksFiles: of => (loaded.lacks ?? []).includes(of),
      getLoading: () => loaded.getLoading?.() ?? null, retryFiles() { loaded.retried = (loaded.retried ?? 0) + 1; },
      async switchEdition(edition, guests) {
        loaded.switched.push([edition, ...guests]);
        Object.assign(loaded, {edition, guests});
        if (!loaded.mounting) return;
        loaded.busy = true;
        await loaded.mounting();
        loaded.busy = false;
      }},
    manifest: () => data, canvas: element(), escapeText: String, beforeOpen() {}, span: SPAN,
    exchange: loaded.exchange ?? NO_FILES,
    gather(ids, map, stage, progress) {
      const arrive = bytes => progress({files: 0, bytes}, {files: 3, bytes: 300});
      const request = {what: [ids.join('+'), map, stage].join(' '), arrive};
      files.asked.push(request);
      if (!files.slow) return Promise.resolve();
      arrive(0);
      return new Promise(done => { request.done = done; });
    },
  });
  const get = id => elements.get(id) ?? assert.fail(`there is no ${id}`);
  const badge = {textContent: ''};
  elements.get('onlineToggle').querySelector = () => badge;
  return {
    get, ways, nears, badge: () => badge.textContent, line, files, clock, context, listeners, workers, loaded, kept, network, beat: () => beats.at(-1)(), notice: () => elements.get('netNotice').textContent,
    // Everything sent so far reaches the relay, or its answers this page. `count` holds the rest back.
    up(count = Infinity) { for (let i = 0; i < count && line.up.length; i++) line.socket.receive(line.up.shift()); },
    down(count = Infinity) { for (let i = 0; i < count && line.down.length; i++) line.socket.onmessage({data: line.down.shift()}); },
    choose(id, value) { const select = get(id); select.value = String(value); select.onchange(); },
    shown: () => Object.fromEntries(main.selects.map(({id, value}) => [id.slice(4), Number(value)])),
    removes: () => main.removes,
    answered: () => elements.has('netCopy') || elements.get('netNotice').dataset.error === 'true',
    inside: () => elements.has('netCopy') || assert.equal(elements.get('netNotice').dataset.error, 'false', elements.get('netNotice').textContent),
    async settle() {
      for (let i = 0; i < 20; i++) { await tick(); this.up(); this.down(); }
    },
    // The line breaks with all that is on it. The relay may not notice, and the page calls again when it is told to.
    cut(noticed = true) {
      line.up.length = line.down.length = 0;
      if (noticed) rooms.detach(line.socket.peer);
      line.socket.onclose();
    },
    call: () => redial.pop()(),
    async redial() { this.call(); await this.settle(); },
  };
}

// A host and a guest in the same room, with nothing on the way. Their engines have what `engines` lists.
const room = (...engines) => roomOf(DATA, engines);
async function roomOf(data, engines, loaded = []) {
  const {Rooms} = await import(pathToFileURL(path.join(root, 'relay/rooms.mjs')));
  const rooms = new Rooms(), [host, guest] = [0, 1].map(i => pageOf(rooms, data, BUILD, engines[i], loaded[i]));
  const enter = async (page, name, button, code) => {
    page.get('onlineToggle').onclick();
    page.get('netName').value = name;
    if (code) page.get('netCode').value = code;
    page.get(button).onclick();
    while (!page.inside()) await page.settle(); // The game data are read and summed up first.
  };
  await enter(host, '房主', 'netCreate');
  const [code, state] = [...rooms.rooms][0];
  await enter(guest, '客人', 'netJoin', code);
  await host.settle();
  const seats = () => state.members.map(({fighter, team, ready}) => [fighter, team, ready]);
  const bots = () => state.config.bots.map(({fighter, team}) => [fighter, team]);
  return {host, guest, state, seats, bots, rooms, code};
}

test('a player changes fighter and team before the relay has answered', async () => {
  const {host, guest, seats} = await room();
  guest.choose('net-fighter-1', 6);
  guest.choose('net-team-1', 3);
  guest.up();
  assert.deepEqual(seats()[1], [6, 3, false]);
  await guest.settle();
  assert.deepEqual([guest.shown()['fighter-1'], guest.shown()['team-1']], [6, 3]);

  // The answer to the first change comes between the other two.
  host.choose('net-team-0', 4);
  host.up();
  host.choose('net-fighter-0', 7);
  host.down();
  assert.deepEqual([host.shown()['fighter-0'], host.shown()['team-0']], [7, 4]);
  host.choose('net-team-0', 2);
  await host.settle();
  assert.deepEqual(seats()[0], [7, 2, false]);
  assert.deepEqual([host.shown()['fighter-0'], host.shown()['team-0']], [7, 2]);
});

test('every click on the computers counts, also on those that are not shown yet or any more', async () => {
  const {host, bots, state} = await room();
  for (let i = 0; i < 9; i++) host.get('netBot').onclick();
  host.up();
  assert.equal(bots().length, 6); // As many as there may be.
  assert.equal(host.notice(), '');
  await host.settle();
  for (let i = 0; i < 6; i++) host.choose(`net-fighter-${i + 2}`, FIGHTERS[i % 4]);
  host.removes()[0].onclick();
  host.removes()[0].onclick(); // The second click on the same one takes nobody else away.
  host.removes()[3].onclick();
  host.choose('net-team-4', 4); // The third, who is the second by now.
  host.choose('net-fighter-2', 7); // The first is gone.
  host.choose('net-difficulty', 0);
  await host.settle();
  assert.deepEqual(bots(), [[2, 2], [6, 4], [1, 2], [2, 2]]);
  assert.equal(state.config.difficulty, 0);
  assert.deepEqual([2, 3, 4, 5].map(i => host.shown()[`fighter-${i}`]), [2, 6, 1, 2]);
});

test('a button that is held down stays where it is until it is let go', async () => {
  const {host, guest, bots} = await room(), panel = host.get('netMain');
  const button = panel.held = host.get('netBot'), later = () => new Promise(done => setTimeout(done, 80));
  guest.choose('net-team-1', 3);
  await guest.settle();
  await host.settle();
  await later();
  assert.equal(host.get('netBot'), button, 'or the click that follows would be lost');
  assert.doesNotMatch(panel.html, /绿队<\/span>/);
  panel.held = null;
  button.onclick();
  await later();
  assert.notEqual(host.get('netBot'), button);
  assert.match(panel.html, /绿队<\/span>/, 'what the guest has changed in the meantime');
  await host.settle();
  assert.equal(bots().length, 1);

  // Nothing holds up the way out of the room.
  panel.held = host.get('netBot');
  host.line.socket.onmessage({data: JSON.stringify({type: 'left'})});
  assert.ok(host.get('netCreate'));
});

test('the rules can be changed one right after the other', async () => {
  const {host, guest, state} = await room();
  host.choose('net-mode', 1);
  host.choose('net-map', 10); // A stage, which is there at once.
  host.choose('net-delay', 5);
  host.choose('net-fighter-0', 2);
  await host.settle();
  await guest.settle();
  assert.deepEqual([state.config.mode, state.config.map, state.config.delay, state.members[0].fighter], [1, 10, 5, 2]);
  assert.deepEqual([guest.shown(), host.shown()], [{'fighter-1': 1}, {mode: 1, map: 10, difficulty: 1, delay: 5, 'fighter-0': 2}]);
});

test('the host of a versus room chooses the health, and a stage has no such choice', async () => {
  const {host, guest, state} = await room();
  assert.equal(host.shown().hp, 500);
  host.choose('net-hp', 2000);
  await host.settle();
  await guest.settle();
  assert.equal(state.config.hp, 2000);
  assert.equal(host.shown().hp, 2000);
  assert.equal('hp' in guest.shown(), false, 'only the host');
  host.choose('net-mode', 1);
  await host.settle();
  assert.equal('hp' in host.shown(), false);
  assert.equal(state.config.hp, 2000, 'kept for the next versus match');
});

test('what others do is shown while a change is on the way, and what the relay turns down is taken back', async () => {
  const {host, guest, state} = await room();
  guest.choose('net-fighter-1', 6);
  host.choose('net-map', 5);
  host.get('netBot').onclick();
  await host.settle();
  guest.down();
  assert.equal(guest.shown()['fighter-1'], 6);
  assert.match(guest.get('netMain').html, /场地 5/);
  assert.match(guest.get('netMain').html, /AI/);
  await guest.settle();
  assert.equal(state.members[1].fighter, 6);

  host.get('netReady').onclick();
  host.choose('net-map', 1000);
  await host.settle();
  assert.equal(state.config.map, 5);
  assert.equal(host.shown().map, 5);
  assert.match(host.notice(), /请检查/);
  host.choose('net-delay', 4);
  await host.settle();
  assert.deepEqual([state.config.map, state.config.delay], [5, 4]);
});

test('the same game data match wherever they come from and however they are packed', async () => {
  const {Rooms} = await import(pathToFileURL(path.join(root, 'relay/rooms.mjs')));
  const [davis, other] = ['0123456789abcdef0123', 'fedcba9876543210fedc'];
  const dataOf = (url, size) => ({characters: [], files: {'data/davis.dat': {url, size}, 'sprite/sys/davis_0.bmp': {url: 'cas/' + size, size}}});
  // The engine reads the game data and says what stands for them. The page passes that on, and nothing of the links.
  const joins = async (mine, theirs, engine = BUILD) => {
    const rooms = new Rooms(), host = pageOf(rooms, mine), guest = pageOf(rooms, theirs, engine);
    for (const [page, button] of [[host, 'netCreate'], [guest, 'netJoin']]) {
      page.get('onlineToggle').onclick();
      if (page === guest) page.get('netCode').value = [...rooms.rooms.keys()][0];
      page.get(button).onclick();
      for (let i = 0; i < 200 && !page.answered(); i++) await page.settle();
    }
    assert.equal([...rooms.rooms.values()][0].build, BUILD);
    return guest.get('netNotice').dataset.error !== 'true';
  };
  const plain = dataOf(`cas/${davis}.dat`, 900);
  assert.equal(await joins(plain, dataOf(`https://files.example/cas/${davis}-01234567.dat.zst?signature=a/b`, 777)), true);
  // Other data, or another engine: the last eight digits stand for the data, the eight before for the engine.
  assert.equal(await joins(plain, dataOf(`cas/${other}.dat`, 900), BUILD.replace('0000beef', '0000feed')), false);
  assert.equal(await joins(plain, plain, BUILD.replace('aa63e35d', 'aa63e35e')), false);
});

test('nobody is ready before the files of all fighters are here', async () => {
  const {host, guest, seats, bots} = await room();
  const button = page => page.get('netReady').textContent;
  const click = async page => { page.get('netReady').onclick(); await host.settle(); await guest.settle(); };
  const settle = async () => { await host.settle(); await guest.settle(); await host.settle(); };
  assert.deepEqual([host.files.asked.at(-1).what, guest.files.asked.at(-1).what], ['1 2 -1', '1 2 -1']);

  // The host changes fighter. The files are here at once, but the guest has to get them first.
  guest.files.slow = true;
  await click(host);
  host.choose('net-fighter-0', 6);
  await settle();
  assert.deepEqual([host.files.asked.at(-1).what, guest.files.asked.at(-1).what], ['6+1 2 -1', '6+1 2 -1']);
  assert.deepEqual([button(host), button(guest)], ['准备', '准备（已下载 0%）']);
  guest.files.asked.at(-1).arrive(125);
  assert.equal(button(guest), '准备（已下载 41%）');
  await click(guest);
  assert.deepEqual([button(guest), seats()[1][2]], ['正在下载 41%', false]);
  assert.match(guest.get('netMain').html, /到齐后自动准备/);
  guest.files.asked.at(-1).done();
  await settle();
  assert.deepEqual([button(guest), seats()[1][2]], ['取消准备', true]);

  // Another fighter after that: ready no more, and again without a click. What was wanted before no longer counts.
  host.choose('net-fighter-0', 7);
  await settle();
  const before = guest.files.asked.at(-1);
  assert.deepEqual([button(guest), seats()[1][2]], ['正在下载 0%', false]);
  host.choose('net-fighter-0', 2);
  await settle();
  before.arrive(200);
  before.done();
  await settle();
  assert.deepEqual([button(guest), seats()[1][2]], ['正在下载 0%', false]);
  guest.files.asked.at(-1).done();
  await settle();
  assert.deepEqual([button(guest), seats()[1][2]], ['取消准备', true]);

  // New rules have to be looked at. The files come all the same.
  host.choose('net-fighter-0', 1);
  await settle();
  assert.equal(button(guest), '正在下载 0%');
  host.choose('net-mode', 1);
  await settle();
  assert.deepEqual([guest.files.asked.at(-1).what, button(guest)], ['1 -1 0', '准备（已下载 0%）']);
  host.get('netBot').onclick();
  await settle();
  host.choose('net-fighter-2', 7);
  await settle();
  assert.deepEqual([bots(), guest.files.asked.at(-1).what], [[[7, 1]], '1+7 -1 0']);
  guest.files.asked.at(-1).done();
  await settle();
  assert.deepEqual([button(guest), seats()[1][2]], ['准备', false]);

  // A second click takes the first one back, and so does another choice.
  for (const [fighter, change] of [[6, () => click(guest)], [7, () => guest.choose('net-fighter-1', 2)]]) {
    guest.choose('net-fighter-1', fighter);
    await settle();
    await click(guest);
    assert.equal(button(guest), '正在下载 0%');
    await change();
    await settle();
    assert.equal(button(guest), '准备（已下载 0%）');
    guest.files.asked.at(-1).done();
    await settle();
    assert.deepEqual([button(guest), seats()[1][2]], ['准备', false]);
  }
});

test('changing fighter oneself is not taken for the change of another', async () => {
  const {host, guest, seats} = await room();
  guest.get('netReady').onclick();
  await guest.settle();
  assert.equal(seats()[1][2], true);
  guest.files.slow = true;
  guest.choose('net-fighter-1', 6);
  host.get('netReady').onclick();
  host.up();
  guest.down(); // The relay has not heard of the change yet and still says that the guest is ready.
  await guest.settle();
  guest.files.asked.at(-1).done();
  await guest.settle();
  assert.deepEqual([seats()[1], guest.get('netReady').textContent], [[6, 2, false], '准备']);
});

// An engine that plays a frame when a test says that its time has come. Frame `ending` ends the match.
function engineOf(ending = Infinity) {
  const engine = {
    paced: false, due: 0, frame: 0, waiting: [], times: [], begun: 0, rushed: 0,
    hash: () => 1000 + engine.frame,
    module: {
      _lf2_web_online_start_hp: () => 1, _lf2_web_online_begin() { engine.begun++; engine.frame = 0; return 1; }, _lf2_web_online_end() {},
      _lf2_web_online_catchup(on) { engine.rushed += on; }, _lf2_web_online_clear_input() {}, _lf2_web_online_input: () => 16,
      _lf2_web_online_hash: () => engine.hash(),
      _lf2_web_online_step(frame) {
        if (engine.frame === ending) return 0; // Nothing follows the result.
        engine.frame = frame;
        return frame === ending ? 2 : 1;
      },
      _lf2_web_online_pace(paced) { engine.paced = Boolean(paced); },
      _lf2_web_online_receive(time, frame, ...keys) {
        engine.times.push(time);
        return Number(frame === (engine.waiting.at(-1)?.frame ?? engine.frame) + 1 && !!engine.waiting.push({frame, keys}));
      },
      _lf2_web_online_play() {
        if (!engine.waiting.length || engine.paced && engine.due < engine.waiting[0].frame) return 0;
        const result = engine.module._lf2_web_online_step(engine.waiting.shift().frame);
        if (result !== 1) engine.waiting = [];
        return result || -1;
      },
    },
  };
  return engine;
}

// A page in a match as the second player, with a relay that says what the test says. `sent` is what the page answered.
async function match({rev, ending} = {}) {
  const {Rooms} = await import(pathToFileURL(path.join(root, 'relay/rooms.mjs')));
  const rooms = new Rooms(), host = pageOf(rooms), engine = engineOf(ending), page = pageOf(rooms, DATA, BUILD, engine.module);
  for (const [who, button] of [[host, 'netCreate'], [page, 'netJoin']]) {
    who.get('onlineToggle').onclick();
    if (who === page) who.get('netCode').value = [...rooms.rooms.keys()][0];
    who.get(button).onclick();
    while (!who.inside()) await who.settle();
  }
  page.up();
  page.down();
  const say = message => page.line.socket.onmessage({data: JSON.stringify(message)});
  const sent = () => page.line.up.splice(0).map(text => JSON.parse(text)).filter(m => m.type !== 'ping')
    .map(({type, frame, keys, hash}) => [type, frame, keys ?? hash]);
  const game = {game: 'match', epoch: 1};
  say({type: 'seat', ticket: 't', code: '123456', ...(rev && {rev})});
  const prepare = (frame, epoch) => say({type: 'prepare', ...game, epoch, seed: 7, frame, slot: 1, slots: [1 | 1 << 16, 2 | 2 << 16],
    config: {mode: 0, map: 2, difficulty: 1, delay: 3, hp: 500, bots: []}});
  prepare(0, 1);
  assert.deepEqual(sent(), [['check', 0, 1000]]);
  const frames = (from, to = from) => { for (let frame = from; frame <= to; frame++) say({type: 'frame', ...game, frame, keys: [0, 16]}); };
  const draw = due => { engine.due = due; page.context.Module.beforeFrame(page.clock.now()); };
  return {page, engine, say, sent, game, prepare, frames, draw};
}

test('frames are played when their time has come, and the input does not wait for it', async () => {
  const {page, engine, say, sent, game, prepare, frames, draw} = await match({rev: 2});
  assert.equal(engine.paced, false);
  say({type: 'go', ...game, frame: 0});
  assert.equal(engine.paced, true);
  assert.deepEqual(sent(), [['input', 1, 16], ['input', 2, 16], ['input', 3, 16]]);
  page.clock.time = 1234.5;
  frames(1, 2);
  assert.deepEqual(engine.times, [1234.5, 1234.5]);
  assert.deepEqual([engine.frame, sent()], [0, [['input', 4, 16], ['input', 5, 16]]]);
  draw(1);
  assert.equal(engine.frame, 1);
  assert.deepEqual(sent(), []);

  // Several can be due at once. The states are compared right after frame 60, whatever follows it.
  frames(3, 62);
  sent();
  draw(62);
  assert.equal(engine.frame, 62);
  assert.deepEqual(sent(), [['check', 60, 1060]]);

  // A page that is not drawn although it is not hidden plays them with the next ping.
  frames(63);
  sent();
  engine.due = 63;
  page.beat();
  assert.equal(engine.frame, 63);

  // After a break the match goes on from the last frame that arrived.
  frames(64, 65);
  sent();
  prepare(65, 2);
  assert.equal(engine.frame, 65);
  assert.deepEqual(sent(), [['check', 65, 1065]]);
});

test('a hidden page plays the frames as they arrive', async () => {
  const {page, engine, say, sent, game, frames} = await match({rev: 2});
  const turn = hidden => { page.context.document.hidden = hidden; page.listeners.visibilitychange(); };
  say({type: 'go', ...game, frame: 0});
  frames(1, 3);
  assert.equal(engine.frame, 0);
  sent();
  turn(true);
  assert.equal(engine.frame, 3);
  frames(4, 60);
  assert.equal(engine.frame, 60);
  assert.deepEqual(sent().slice(-3), [['input', 62, 0], ['check', 60, 1060], ['input', 63, 0]]);
  turn(false);
  frames(61);
  assert.deepEqual([engine.frame, sent()], [60, [['input', 64, 16]]]);
});

test('a relay that waits for the comparison gets it as before', async () => {
  const {engine, say, sent, game, frames} = await match();
  say({type: 'go', ...game, frame: 0});
  sent();
  frames(1, 60);
  assert.deepEqual([engine.paced, engine.frame], [false, 60]);
  assert.deepEqual(sent().slice(-2), [['check', 60, 1060], ['input', 63, 16]]);
});

test('nothing is sent or played after the result, and a frame that cannot be played ends the match', async () => {
  const {page, engine, say, sent, game, frames, draw} = await match({rev: 2, ending: 5});
  say({type: 'go', ...game, frame: 0});
  frames(1, 7);
  sent();
  draw(7);
  assert.deepEqual([engine.frame, sent()], [5, [['finish', 5, 1005]]]);
  frames(8, 9);
  draw(9);
  assert.deepEqual([engine.frame, sent()], [5, []]);

  // The same if the last frame is played as soon as it is here.
  const quick = await match({ending: 5});
  quick.say({type: 'go', ...quick.game, frame: 0});
  quick.frames(1, 5);
  assert.deepEqual(quick.sent().slice(-2).map(([type, frame]) => [type, frame]), [['input', 7], ['finish', 5]]);

  const other = await match({rev: 2});
  other.say({type: 'go', ...other.game, frame: 0});
  other.sent();
  other.engine.module._lf2_web_online_play = other.page.context.Module._lf2_web_online_play = () => -1;
  other.draw(0);
  other.draw(0);
  assert.deepEqual(other.sent().map(([type]) => type), ['abort'], 'once');
  assert.match(other.page.notice(), /无法推进/);
  assert.equal(page.notice(), '');
});

test('a line that breaks around the last frame does not cost the result', async () => {
  // The relay was ahead of the result, which was at frame 5, when the line broke.
  const record = (from, to) => ({type: 'history', from, data: Buffer.alloc(4 * (to - from + 1)).toString('base64')});
  const resume = async ({engine, say, sent, game, prepare}, missing) => {
    prepare(8, 2);
    const now = {...game, epoch: 2};
    if (missing) {
      await new Promise(done => setTimeout(done, 30));
      assert.deepEqual(sent().map(([type]) => type), []);
      say({type: 'room', code: '123456', edition: 'vanilla', phase: 'sync', slot: 1, players: [1, 2].map(team =>
        ({name: 'P' + team, team, fighter: 1, ready: true, connected: true})), config: {mode: 0, map: 2, difficulty: 1, delay: 3, hp: 500, bots: []}});
      say({...now, ...record(missing, 6)});
    }
    // Everybody is where the relay is, as far as there is anything to play.
    assert.deepEqual([engine.frame, sent()], [5, [['check', 8, 1005]]]);
    say({type: 'go', ...now, frame: 8});
    assert.deepEqual(sent(), [['finish', 5, 1005]], 'and no input');
    await new Promise(done => setTimeout(done, 30));
    assert.deepEqual(sent(), [], 'what is left of the record is not asked for');
  };

  // This page had told the result already.
  const first = await match({rev: 2, ending: 5});
  first.say({type: 'go', ...first.game, frame: 0});
  first.frames(1, 7);
  first.draw(7);
  assert.deepEqual(first.sent().at(-1), ['finish', 5, 1005]);
  await resume(first);
  assert.deepEqual([first.engine.begun, first.engine.rushed], [1, 0], 'it does not play the match again');
  // The line can break again before everybody has told it.
  first.prepare(8, 3);
  assert.deepEqual(first.sent(), [['check', 8, 1005]]);
  first.say({type: 'go', ...first.game, epoch: 3, frame: 8});
  assert.deepEqual(first.sent(), [['finish', 5, 1005]]);

  // This one still had some frames waiting for their time, and finds the result among them.
  const second = await match({rev: 2, ending: 5});
  second.say({type: 'go', ...second.game, frame: 0});
  second.frames(1, 7);
  second.draw(3);
  second.sent();
  second.prepare(8, 2);
  assert.deepEqual(second.sent(), [['finish', 5, 1005], ['check', 8, 1005]], 'the first belongs to the time before');
  second.say({type: 'go', ...second.game, epoch: 2, frame: 8});
  assert.deepEqual(second.sent(), [['finish', 5, 1005]]);

  // These have to catch up, one from the middle and one from the beginning.
  const third = await match({rev: 2, ending: 5});
  third.say({type: 'go', ...third.game, frame: 0});
  third.frames(1, 2);
  third.draw(2);
  third.sent();
  await resume(third, 3);
  assert.deepEqual([third.engine.begun, third.engine.rushed], [1, 1]);
  await resume(await match({rev: 2, ending: 5}), 1);

  // The next match is a new one, also for a page that has not heard how the last one ended.
  first.say({type: 'ended', reason: '对局结束', result: 2});
  for (const page of [first, second]) {
    page.prepare(0, 4);
    page.say({type: 'go', ...page.game, epoch: 4, frame: 0});
    assert.deepEqual(page.sent().map(([type, frame]) => [type, frame]), [['check', 0], ['input', 1], ['input', 2], ['input', 3]]);
    page.say({type: 'frame', ...page.game, epoch: 4, frame: 1, keys: [0, 16]});
    page.draw(1);
    assert.deepEqual([page.engine.frame, page.sent()], [1, [['input', 4, 16]]]);
  }
});

test('the players see how good all lines are', async () => {
  const {host, guest} = await room();
  const beat = (page, late, rtts) => {
    page.line.up.length = 0;
    page.beat();
    const ping = JSON.parse(page.line.up.pop());
    page.clock.time += late;
    page.line.socket.onmessage({data: JSON.stringify({type: 'pong', time: ping.time, rtts})});
    return ping;
  };
  const drawn = guest.get('netMain').html;
  assert.match(drawn, /id="netTrip0".*id="netTrip1"/s, 'the lines are there before the first number is');
  assert.equal(guest.get('netPing').textContent, '');
  for (let i = 0; i < 40; i++) beat(guest, i < 37 ? 35 : 120 + i, [48, null]);
  assert.equal(guest.get('netPing').textContent, '35–157 ms');
  assert.deepEqual([0, 1].map(i => guest.get('netTrip' + i).textContent), ['48 ms', '']);
  assert.equal(beat(guest, 20000, [48, 158]).rtt, 157);
  assert.equal(guest.get('netTrip1').textContent, '158 ms');
  assert.equal(guest.get('netMain').html, drawn, 'a list of choices that is open stays open');
  for (let i = 0; i < 3; i++) beat(guest, 20000);
  assert.equal(beat(guest, 0).rtt, 9999, 'the most that can be reported');
  host.choose('net-map', 5);
  await host.settle();
  await guest.settle();
  assert.equal(guest.get('netTrip1').textContent, '158 ms', 'also after the room was drawn anew');

  // The answers from before the seat were late because the page was loading.
  guest.line.socket.onmessage({data: JSON.stringify({type: 'seat', ticket: 't', code: '123456', rev: 2})});
  assert.equal('rtt' in beat(guest, 35, [48, 158]), false);
  assert.equal(guest.get('netPing').textContent, '35 ms');
});

test('the relay can find the input delay if it knows how', async () => {
  const {host} = await room();
  assert.match(host.get('netMain').html, /<option value="0" selected>自动（当前 3 帧）/, 'it does so in a new room');
  const say = message => host.line.socket.onmessage({data: JSON.stringify(message)});
  const configs = () => {
    const sent = host.line.up.splice(0).map(text => JSON.parse(text));
    for (const {type, time} of sent) if (type === 'ping') say({type: 'pong', time});
    return sent.filter(m => m.type === 'config').map(m => [m.config.auto, m.config.delay]);
  };
  const config = {mode: 0, map: 2, difficulty: 1, delay: 4, hp: 500, bots: []};
  const players = [1, 2].map(team => ({name: 'P' + team, team, fighter: 1, ready: false, connected: true}));
  const enter = (rev, auto) => {
    say({type: 'seat', ticket: 't', code: '123456', rev});
    say({type: 'room', code: '123456', edition: 'vanilla', phase: 'lobby', slot: 0, players, config: {...config, ...(auto && {auto})}});
  };
  enter(1);
  assert.doesNotMatch(host.get('netMain').html, /自动|netTrip/, 'an older relay does not pass the round trips on either');
  enter(2, true);
  assert.match(host.get('netMain').html, /<option value="0" selected>自动（当前 4 帧）/);
  assert.equal(host.shown().delay, 0);
  configs();
  host.choose('net-difficulty', 0);
  host.choose('net-delay', 6);
  host.choose('net-difficulty', 2);
  host.choose('net-delay', 0);
  assert.deepEqual(configs(), [[true, 4], [false, 6], [false, 6], [true, 6]]);
  enter(2);
  assert.match(host.get('netMain').html, /<option value="0" >自动<.*<option value="4" selected>4 帧/);
});

// The engine of a rollback match, as far as the page sees it. A test says what it wants to send and how far it is.
function rollbackOf(rules = 7) {
  const calls = [];
  const engine = {
    calls, out: [], now: 'ready', takes: true, end: {frame: 321, hash: 99, result: 2},
    // What the page has called since the last time, without the questions that change nothing.
    said: () => calls.splice(0),
    module: {rollback: {
      rules: () => rules,
      beginRoom(options) { calls.push(['begin', structuredClone(options)]); return engine.takes; },
      startHash: () => 77,
      start() { calls.push(['start']); engine.now = 'running'; },
      advance(time) { calls.push(['advance', time]); return true; },
      receive(from, bytes) { calls.push(['receive', from, [...bytes]]); return true; },
      takeDatagrams: () => engine.out.splice(0),
      clearInput() { calls.push(['clear']); },
      phase: () => engine.now,
      outcome: () => engine.end,
      stats: () => ({desyncFrame: 240, rollbackDepth: 3}),
      end() { calls.push(['end']); },
    }},
  };
  return engine;
}

// A page in a room with a relay that says what the test says, as player `slot` of two.
async function lobby({rules, rev = 3, slot = 1, config = {}, rb = [7, 7], names = ['甲', '乙']} = {}) {
  const {Rooms} = await import(pathToFileURL(path.join(root, 'relay/rooms.mjs')));
  const lockstep = engineOf(), engine = rollbackOf(rules);
  const page = pageOf(new Rooms(), DATA, BUILD, {...lockstep.module, ...engine.module});
  page.get('onlineToggle').onclick();
  page.get('netCreate').onclick();
  for (let i = 0; i < 20; i++) await tick();
  const sent = () => page.line.up.splice(0).map(text => JSON.parse(text)).filter(m => m.type !== 'ping');
  const [created] = sent();
  const say = message => page.line.socket.onmessage({data: JSON.stringify(message)});
  const state = {mode: 0, map: 2, difficulty: 1, delay: 3, auto: true, hp: 500, bots: [], ...config};
  const room = (more = {}) => say({type: 'room', code: '123456', edition: 'vanilla', phase: 'lobby', slot, config: state,
    players: names.map((name, i) => ({name, team: i + 1, fighter: 1, ready: false, connected: true, ...(rb[i] && {rb: rb[i]})})), ...more});
  say({type: 'seat', ticket: 't', code: '123456', rev});
  room();
  const html = () => page.get('netMain').html;
  // One line of the rules: what is chosen, all choices, and whether this player can choose.
  const row = key => {
    const [, attributes, options] = html().match(new RegExp(`<select id="net-${key}" ([^>]*)>(.*?)</select>`, 's'));
    const all = [...options.matchAll(/<option value="([^"]*)" (selected)?>([^<]*)</g)];
    return {value: all.find(option => option[2])?.[3], choices: all.map(option => option[3]), fixed: / disabled$/.test(attributes)};
  };
  const why = () => html().match(/<small id="netWhy">([^<]*)</)?.[1];
  return {page, engine, lockstep, created, say, sent, room, html, row, why, state};
}

test('a new room asks for rollback, and everybody sees which way it will be', async () => {
  const both = ['锁步', '回滚'], host = {slot: 0, config: {rollback: true}};
  const first = await lobby(host);
  assert.deepEqual([first.created.type, first.created.rb, first.created.config.rollback], ['create', 7, true]);
  assert.deepEqual(first.row('sync'), {value: '回滚', choices: both, fixed: false});
  assert.deepEqual(first.row('delay'), {value: '回滚时不使用', choices: ['回滚时不使用'], fixed: true});
  assert.equal(first.why(), undefined);

  // The host takes the other one. The input delay counts again, and keeps what was chosen before.
  first.page.choose('net-sync', 0);
  assert.deepEqual([first.row('sync').value, first.row('delay').value, first.row('delay').fixed], ['锁步', '自动（当前 3 帧）', false]);
  first.page.choose('net-delay', 5);
  first.page.choose('net-sync', 1);
  assert.deepEqual([first.row('sync').value, first.row('delay').value], ['回滚', '回滚时不使用']);
  assert.deepEqual(first.sent().map(({config: {rollback, auto, delay}}) => [rollback, auto, delay]),
    [[undefined, true, 3], [undefined, false, 5], [true, false, 5]]);

  // The others only see it.
  const guest = await lobby({config: {rollback: true}});
  assert.deepEqual([guest.row('sync').value, guest.row('sync').fixed, guest.row('delay').value], ['回滚', true, '回滚时不使用']);
  const plain = await lobby();
  assert.deepEqual([plain.row('sync').value, plain.row('sync').fixed, plain.row('delay').value, plain.why()],
    ['锁步', true, '自动（当前 3 帧）', undefined], 'the host has chosen it, so there is nothing to explain');
});

test('the room says why there is no rollback', async () => {
  const wanted = {slot: 0, config: {rollback: true}};
  const other = await lobby({...wanted, rb: [7, 0], names: ['甲', '乙&丙']});
  assert.deepEqual([other.row('sync').value, other.row('sync').fixed], ['回滚', false], 'it is still what the host asks for');
  assert.deepEqual([other.row('delay').value, other.row('delay').fixed], ['自动（当前 3 帧）', false], 'which counts now');
  assert.equal(other.why(), '乙&丙的游戏不支持回滚，本局改用锁步。');
  assert.equal((await lobby({...wanted, rb: [0, 7]})).why(), '你的游戏不支持回滚，本局改用锁步。');
  assert.equal((await lobby({...wanted, rb: [0, 0]})).why(), '你、乙的游戏不支持回滚，本局改用锁步。');
  assert.match((await lobby({...wanted, rb: [7, 8]})).why(), /回滚版本不同/);

  // Somebody else who joins can change it.
  const joined = await lobby(wanted);
  assert.equal(joined.why(), undefined);
  joined.room({players: ['甲', '乙', '丁'].map((name, i) => ({name, team: i + 1, fighter: 1, ready: false, connected: true, ...(i < 2 && {rb: 7})}))});
  assert.match(joined.why(), /^丁的/);

  // There is no choice in a stage, and none with an older relay.
  const stage = await lobby({slot: 0, config: {mode: 1, map: 0, rollback: true}});
  assert.deepEqual(stage.row('sync'), {value: '锁步', choices: ['锁步'], fixed: true});
  assert.match(stage.why(), /闯关和生存只有锁步/);
  assert.equal(stage.row('delay').fixed, false);
  stage.page.choose('net-mode', 0);
  assert.deepEqual([stage.row('sync').value, stage.why()], ['回滚', undefined], 'what was chosen before the stage');
  const old = await lobby({slot: 0, rev: 2});
  assert.deepEqual(old.row('sync'), {value: '锁步', choices: ['锁步'], fixed: true});
  assert.match(old.why(), /联机服务的版本较旧/);
});

test('only an engine that has rollback for rooms offers it', async () => {
  assert.equal('rb' in (await lobby({rules: 0})).created, false);
  const {Rooms} = await import(pathToFileURL(path.join(root, 'relay/rooms.mjs')));
  for (const rollback of [undefined, {begin() {}}]) {
    const page = pageOf(new Rooms(), DATA, BUILD, {rollback});
    page.get('onlineToggle').onclick();
    page.get('netCreate').onclick();
    while (!page.line.up.some(text => text.includes('"create"'))) await tick();
    assert.equal('rb' in JSON.parse(page.line.up.at(-1)), false);
  }
});

// The same page in a rollback match that has begun, unless `go` is false.
async function apart({go = true, ...options} = {}) {
  const seated = await lobby({config: {rollback: true}, ...options});
  const {page, engine, say, room} = seated, game = {game: 'match', epoch: 1};
  const config = {mode: 0, map: 2, difficulty: 1, delay: 3, auto: true, hp: 1000, bots: [], rollback: true};
  const prepare = (more = {}) => say({type: 'prepare', ...game, seed: 9, frame: 0, slot: 1, slots: [1 | 1 << 16, 2 | 2 << 16], config, rollback: 7, ...more});
  const draw = () => page.context.Module.beforeFrame(page.clock.now());
  room({phase: 'sync', config});
  prepare();
  if (go) {
    room({phase: 'playing', config});
    say({type: 'go', ...game, frame: 0});
    seated.sent();
    engine.said();
  }
  return {...seated, game, prepare, draw, config};
}
const packet = (to, first) => ({to, data: Uint8Array.from({length: 48}, (_, i) => first + i)});

test('a rollback match is played by its own engine, which talks to the others', async () => {
  const {page, engine, lockstep, say, sent, game, draw, room} = await apart({go: false});
  assert.deepEqual(engine.said(), [
    ['begin', {mode: 0, map: 2, difficulty: 1, hp: 1000, seed: 9, slot: 1, slots: [1 | 1 << 16, 2 | 2 << 16]}], ['clear']]);
  assert.deepEqual(sent(), [{type: 'check', frame: 0, hash: 77, ...game}]);

  // Somebody else may have heard the signal earlier.
  const text = Buffer.from(packet(0, 5).data).toString('base64');
  say({type: 'dgram', ...game, from: 0, data: [text, text]});
  assert.deepEqual(engine.said(), Array(2).fill(['receive', 0, [...packet(0, 5).data]]));
  room({phase: 'playing'});
  say({type: 'go', ...game, frame: 0});
  assert.deepEqual([engine.said().at(-1), sent(), page.get('onlineModal').open], [['start'], [], false], 'and no input');

  page.clock.time = 500.25;
  engine.out = [packet(0, 200), packet(0, 1)];
  draw();
  assert.deepEqual(engine.said(), [['advance', 500.25]]);
  const encode = first => Buffer.from(packet(0, first).data).toString('base64');
  assert.deepEqual(sent(), [{type: 'dgram', out: [[0, encode(200)], [0, encode(1)]], ...game}]);
  page.context.Module.beforeFrame(512.75); // The time of the picture, which is not that of the clock.
  assert.deepEqual([engine.said(), sent()], [[['advance', 512.75]], []], 'nothing to tell');

  // What does not fit into one packet over UDP goes out as several messages.
  engine.out = Array.from({length: 16}, (_, i) => packet(0, i));
  draw();
  const parts = sent();
  assert.deepEqual(parts.map(({out}) => out.length), [12, 4]);
  assert.ok(parts.every(part => JSON.stringify(part).length < 1100));
  assert.deepEqual(parts.flatMap(({out}) => out.map(([, data]) => data)), Array.from({length: 16}, (_, i) => encode(i)));

  // The relay may have split what the others sent, and mixed it. Neither they nor their line matter here.
  const mixed = [[0, 5], [2, 6], [0, 7], [2, 8]];
  engine.said();
  for (const [from, first] of mixed) say({type: 'dgram', ...game, from, data: [encode(first)]});
  assert.deepEqual(engine.said(), mixed.map(([from, first]) => ['receive', from, [...packet(0, first).data]]));

  // Nor does the alphabet that somebody writes it with.
  const high = Uint8Array.from({length: 48}, (_, i) => 255 - i % 9), plain = Buffer.from(high).toString('base64');
  const forUrls = plain.replaceAll('+', '-').replaceAll('/', '_');
  assert.ok(/-/.test(forUrls) && /_/.test(forUrls));
  say({type: 'dgram', ...game, from: 0, data: [plain, forUrls]});
  assert.deepEqual(engine.said(), Array(2).fill(['receive', 0, [...high]]));

  // What belongs to another match is not for this one.
  engine.said();
  say({type: 'dgram', ...game, game: 'other', from: 0, data: [text]});
  assert.deepEqual([engine.said(), lockstep.begun, lockstep.frame], [[], 0, 0]);
});

test('the result of a rollback match is told once, and the others still get the last input', async () => {
  const {page, engine, say, sent, game, draw, room} = await apart();
  engine.now = 'over';
  engine.out = [packet(0, 0)];
  draw();
  assert.deepEqual(sent().map(({out, ...message}) => message), [{type: 'dgram', ...game}, {type: 'finish', frame: 321, hash: 99, result: 2, ...game}]);
  engine.out = [packet(0, 1)];
  draw();
  assert.deepEqual(sent().map(({type}) => type), ['dgram']);
  engine.said();
  say({type: 'ended', reason: '对局结束', result: 2});
  room();
  assert.deepEqual([engine.said(), page.notice(), page.get('onlineModal').open], [[['end']], '蓝队获胜', true]);
  draw();
  assert.deepEqual([engine.said(), sent(), page.workers.size], [[], [], 0], 'it is over');

  for (const reason of ['第 240 帧状态不一致，本局已停止', '有玩家断线，本局已结束', '等待玩家超时，请重新准备', '本局已取消，回到准备区', '达到本局时长上限']) {
    const other = await apart();
    other.say({type: 'ended', reason});
    other.room();
    assert.deepEqual([other.page.notice(), other.page.get('netNotice').dataset.error, other.engine.said()], [reason, 'true', [['end']]]);
  }

  // Somebody closed the page. The relay says which seat, and the page has the name that goes with it.
  const off = '本局已取消，回到准备区';
  for (const [from, text] of [[0, '甲 离开了对局，本局已结束'], [1, '乙 离开了对局，本局已结束'], [7, off], [-1, off], ['0', off], [undefined, off]]) {
    const other = await apart();
    other.say({type: 'ended', reason: off, from});
    assert.deepEqual([other.page.notice(), other.page.get('netNotice').dataset.error, other.engine.said()], [text, 'true', [['end']]], `seat ${from}`);
  }
  // A result is a result, whoever is named with it.
  const won = await apart();
  won.say({type: 'ended', reason: '对局结束', result: 2, from: 0});
  assert.equal(won.page.notice(), '蓝队获胜');
});

test('states that differ, a map that is not there and a broken line end a rollback match', async () => {
  const {engine, sent, game, draw} = await apart();
  engine.now = 'desync';
  draw();
  draw();
  assert.deepEqual(sent(), [{type: 'desync', frame: 240, ...game}], 'once');

  const odd = await apart({go: false});
  odd.sent();
  odd.engine.takes = false;
  odd.prepare({game: 'next'});
  assert.deepEqual(odd.sent().map(({type, game}) => [type, game]), [['abort', 'next']]);
  assert.match(odd.page.notice(), /不支持该地图/);

  // The relay has ended the match while this page was away.
  const away = await apart();
  away.say({type: 'seat', ticket: 't', code: '123456', rev: 3});
  away.room();
  assert.deepEqual([away.engine.said(), away.page.notice()], [[['end']], '连接断开过，本局已结束']);
});

test('a hidden page goes on with a rollback match, without input', async () => {
  const {page, engine, say, sent, game, draw} = await apart();
  const [worker] = page.workers;
  assert.match(worker.source, /setInterval\(.*postMessage.*, 16\)/);
  worker.onmessage();
  assert.deepEqual(engine.said(), [], 'the picture sets the pace while there is one');
  page.context.document.hidden = true;
  page.listeners.visibilitychange();
  assert.deepEqual(engine.said(), [['clear']]);
  page.clock.time = 40;
  engine.out = [packet(0, 0)];
  worker.onmessage();
  assert.deepEqual([engine.said(), sent().map(({type}) => type)], [[['clear'], ['advance', 40]], ['dgram']]);
  say({type: 'dgram', ...game, from: 0, data: ['AAAA']});
  assert.deepEqual(engine.said(), [['receive', 0, [0, 0, 0]], ['clear'], ['advance', 40]]);
  page.context.document.hidden = false;
  page.listeners.visibilitychange();
  engine.said();
  say({type: 'dgram', ...game, from: 0, data: ['AAAA']});
  worker.onmessage();
  assert.deepEqual(engine.said(), [['receive', 0, [0, 0, 0]]]);

  // The same holds for a page with the room on top. It shows how far the engine had to go back.
  page.get('onlineToggle').onclick();
  engine.said();
  draw();
  assert.deepEqual(engine.said(), [['clear'], ['advance', 40]]);
  say({type: 'pong', time: 0});
  assert.equal(page.get('netPing').textContent, '40 ms · 回滚 3 帧');
  page.get('netClose').onclick();
  say({type: 'pong', time: 0});
  assert.equal(page.get('netPing').textContent, '40 ms');
  engine.said();
  page.beat(); // Neither hidden nor drawn.
  assert.deepEqual(engine.said(), [['advance', 40]]);
});

test('a room that asks for rollback still plays in lockstep if the relay says so', async () => {
  const {page, engine, lockstep, say, sent, game, prepare, draw} = await apart({go: false});
  engine.said();
  prepare({game: 'next', rollback: undefined});
  assert.deepEqual([engine.said(), lockstep.begun], [[['end']], 1], 'the other engine is done with');
  say({type: 'go', ...game, game: 'next', frame: 0});
  assert.deepEqual(sent().map(({type, frame}) => [type, frame]), [['check', 0], ['check', 0], ['input', 1], ['input', 2], ['input', 3]]);
  say({type: 'frame', ...game, game: 'next', frame: 1, keys: [0, 16]});
  lockstep.due = 1;
  draw();
  assert.deepEqual([lockstep.frame, engine.said(), page.workers.size], [1, [], 0]);

  // And back again, also for a page that has not heard how this one ended.
  page.context.Module._lf2_web_online_play = () => -1;
  draw();
  assert.deepEqual(sent().map(({type}) => type), ['input', 'abort']);
  prepare({game: 'third'});
  say({type: 'go', ...game, game: 'third', frame: 0});
  engine.said();
  draw();
  assert.deepEqual(engine.said(), [['advance', 0]]);
});

test('two pages play a rollback match through the relay, and lockstep if one of them cannot', async () => {
  const engines = [rollbackOf(), rollbackOf()], others = [engineOf(), engineOf()];
  const {host, guest, state} = await room(...engines.map(({module}, i) => ({...others[i].module, ...module})));
  const settle = async () => { for (let i = 0; i < 3; i++) { await host.settle(); await guest.settle(); } };
  const begin = async () => {
    for (const page of [host, guest]) page.get('netReady').onclick();
    await settle();
    host.get('netStart').onclick();
    await settle();
  };
  await settle();
  for (const page of [host, guest]) assert.match(page.get('netMain').html, /回滚时不使用/);
  await begin();
  assert.deepEqual(engines.map(engine => engine.said().map(([what]) => what).filter(what => what !== 'clear')), Array(2).fill(['begin', 'start']));
  engines[0].out = [packet(1, 3), packet(1, 4)];
  engines[1].out = [packet(0, 5)];
  for (const page of [host, guest]) page.context.Module.beforeFrame(100);
  await settle();
  const got = engine => engine.said().filter(([what]) => what === 'receive').map(([, from, bytes]) => [from, bytes[0], bytes.length]);
  assert.deepEqual(engines.map(got), [[[1, 5, 48]], [[0, 3, 48], [0, 4, 48]]]);
  engines[0].now = 'over';
  host.context.Module.beforeFrame(200);
  await settle();
  assert.equal(state.phase, 'playing', 'the other one has not said how it ended');
  engines[1].now = 'over';
  guest.context.Module.beforeFrame(200);
  await settle();
  assert.deepEqual([state.phase, host.notice(), guest.notice()], ['lobby', '蓝队获胜', '蓝队获胜']);
  assert.deepEqual(others.map(({begun}) => begun), [0, 0]);

  // Both have played to an end, but not to the same one. Four engines that are out of step two by two may find that out
  // no sooner.
  await begin();
  engines.forEach((engine, i) => { engine.now = 'over'; engine.end = {frame: 400 + i, hash: 5 + i, result: 1 + i}; });
  for (const page of [host, guest]) page.context.Module.beforeFrame(300);
  await settle();
  const differ = '第 400 帧状态不一致，本局已停止';
  assert.deepEqual([state.phase, host.notice(), guest.notice()], ['lobby', differ, differ]);
  assert.deepEqual([host, guest].map(page => [page.get('netNotice').dataset.error, page.get('netReady').textContent]), Array(2).fill(['true', '准备']));
  assert.deepEqual(engines.map(engine => engine.said().at(-1)), [['end'], ['end']]);

  // The host takes lockstep, and the other engine plays.
  engines.forEach(engine => engine.said());
  host.choose('net-sync', 0);
  await settle();
  await begin();
  assert.deepEqual([others.map(({begun}) => begun), engines.map(engine => engine.said())], [[1, 1], [[], []]]);

  // The same if somebody has no rollback, whatever the host would like.
  const old = [engineOf(), engineOf()], mixed = await room({...old[0].module, ...rollbackOf().module}, old[1].module);
  for (let i = 0; i < 3; i++) { await mixed.host.settle(); await mixed.guest.settle(); }
  assert.match(mixed.host.get('netMain').html, /客人的游戏不支持回滚/);
  assert.match(mixed.guest.get('netMain').html, /你的游戏不支持回滚/);
  for (const page of [mixed.host, mixed.guest]) { page.get('netReady').onclick(); await page.settle(); }
  await mixed.host.settle();
  mixed.host.get('netStart').onclick();
  for (let i = 0; i < 3; i++) { await mixed.host.settle(); await mixed.guest.settle(); }
  assert.deepEqual(old.map(({begun}) => begun), [1, 1]);
});

// Two pages in a room of `ver3` that has the fighters of `ntsd` along. The one that joins was somewhere else.
const TOGETHER = {characters: [{id: 1, name: 'Host 1'}, {id: 2, nameZh: '主方二'}], files: {},
  guests: [{edition: 'ntsd', characters: [{id: 1, name: 'Guest 1'}, {id: 38, nameZh: '客方三八'}]}]};
const KNOWN = {ver1: ['ntsd'], ver3: ['ntsd'], ntsd: ['ver3']};
const ticket = page => JSON.parse(Object.entries(page.kept).find(([key]) => /resume/.test(key))[1]);
const both = async (...work) => { for (const page of work) await page.settle(); };
async function company(...engines) {
  const seated = await roomOf(TOGETHER, engines, [{edition: 'ver3', guests: ['ntsd'], known: KNOWN}, {edition: 'ver1', known: KNOWN}]);
  await both(seated.host, seated.guest, seated.host);
  return seated;
}

test('a room brings its guests along to everybody who joins', async () => {
  const {host, guest, state} = await company();
  assert.deepEqual([state.guests, state.edition], [['ntsd'], 'ver3']);
  assert.deepEqual([host.loaded.switched, guest.loaded.switched], [[], [['ver3', 'ntsd']]]);
  for (const page of [host, guest]) {
    assert.equal(page.get('netTitle').textContent, '凯特 · 2xPlus ＋ 火影 NTSD · 准备区');
    assert.deepEqual(ticket(page).guests, ['ntsd']);
  }
  // Each edition has a list of its own.
  const lists = html => [...html.match(/<select id="net-fighter-0".*?<\/select>/s)[0].matchAll(/<optgroup label="([^"]*)">(.*?)<\/optgroup>/gs)]
    .map(([, title, options]) => [title, ...[...options.matchAll(/value="(\d+)" (?:selected)?>([^<]*)/g)].map(([, id, name]) => id + ' ' + name)]);
  assert.deepEqual(lists(host.get('netMain').html), [
    ['凯特 · 2xPlus', '1 Host 1', '2 主方二', '6 角色 6', '7 角色 7'], ['火影 NTSD', '100001 Guest 1', '100038 客方三八']]);

  // The relay gets the numbers that the fighters have at home. Nobody is taken for the one with the same number.
  guest.choose('net-fighter-1', SPAN + 1);
  host.get('netBot').onclick();
  await both(host, guest, host);
  host.choose('net-fighter-2', SPAN + 38);
  await both(host, guest, host);
  assert.deepEqual(state.members.map(({fighter, home}) => [fighter, home]), [[1, undefined], [1, 'ntsd']]);
  assert.deepEqual(state.config.bots.map(({fighter, home}) => [fighter, home]), [[38, 'ntsd']]);
  assert.match(host.get('netMain').html, /<span>Guest 1<\/span>/);
  assert.match(guest.get('netMain').html, /<span>客方三八<\/span>/);
  assert.deepEqual([host.shown()['fighter-2'], guest.shown()['fighter-1']], [SPAN + 38, SPAN + 1]);
  for (const page of [host, guest]) assert.match(page.files.asked.at(-1).what, /^1\+100001\+100038 /);
  // Another rule changes nothing about them.
  host.choose('net-difficulty', 2);
  host.choose('net-fighter-0', 2);
  await both(host, guest, host);
  assert.deepEqual(state.config.bots.map(({fighter, home}) => [fighter, home]), [[38, 'ntsd']]);
  assert.deepEqual(state.members.map(({fighter, home}) => [fighter, home]), [[2, undefined], [1, 'ntsd']]);
});

test('a match with guests uses rollback or lockstep like any other, and the engine hears where everybody comes from', async () => {
  const engines = [rollbackOf(), rollbackOf()], others = [engineOf(), engineOf()], begun = [];
  others.forEach(({module}, i) => { module._lf2_web_online_begin = (...given) => { (begun[i] ??= []).push(given); return 1; }; });
  const {host, guest, state} = await company(...engines.map(({module}, i) => ({...others[i].module, ...module})));
  const begin = async () => {
    for (const page of [host, guest]) { page.get('netReady').onclick(); await both(host, guest); }
    host.get('netStart').onclick();
    await both(host, guest, host);
    assert.equal(state.phase, 'playing');
  };
  guest.choose('net-fighter-1', SPAN + 38);
  await both(guest, host);
  for (const page of [host, guest]) {
    assert.match(page.get('netMain').html, /回滚时不使用/);
    assert.doesNotMatch(page.get('netMain').html, /netWhy/);
  }
  const seats = [1 | 1 << 16, 38 | 2 << 16 | 1 << 25];
  await begin();
  assert.deepEqual(engines.map(engine => engine.said().filter(([what]) => what === 'begin').map(([, {slot, slots}]) => [slot, slots.slice(0, 2)])),
    [[[0, seats]], [[1, seats]]]);

  for (const engine of engines) engine.now = 'over';
  for (const page of [host, guest]) page.context.Module.beforeFrame(200);
  await both(host, guest, host);
  assert.equal(state.phase, 'lobby');
  host.choose('net-sync', 0);
  await both(host, guest, host);
  await begin();
  for (const [i, [given, ...more]] of begun.entries()) assert.deepEqual([given[4], given.slice(5), more], [i, seats, []]);
});

test('everybody hears about a fighter who is not there, and can get ready again', async () => {
  const engines = [engineOf(), engineOf()];
  let takes = false;
  for (const {module} of engines) module._lf2_web_online_begin = () => Number(takes);
  const {host, guest, state} = await company(...engines.map(({module}) => module));
  const begin = async () => {
    for (const page of [host, guest]) { page.get('netReady').onclick(); await both(host, guest); }
    host.get('netStart').onclick();
    await both(host, guest, host);
  };
  // A page only offers those that there are. Another client may send any number.
  guest.line.socket.receive(JSON.stringify({type: 'select', fighter: 999, home: 'ntsd', team: 2}));
  await both(guest, host);
  assert.match(host.get('netMain').html, /<span>未知角色<\/span>/);
  await begin();
  assert.equal(state.phase, 'lobby');
  for (const page of [host, guest]) {
    assert.equal(page.notice(), 'P2 选的角色不存在，本局没有开始。换一个角色再准备');
    assert.deepEqual([page.get('netNotice').dataset.error, page.get('netReady').textContent, page.get('onlineModal').open], ['true', '准备', true]);
  }
  guest.choose('net-fighter-1', SPAN + 38);
  takes = true;
  await both(guest, host);
  await begin();
  assert.equal(state.phase, 'playing');
});

test('a new room has guests or not, as the player says', async () => {
  const {Rooms} = await import(pathToFileURL(path.join(root, 'relay/rooms.mjs')));
  const open = async (loaded, use) => {
    const rooms = new Rooms(), page = pageOf(rooms, TOGETHER, BUILD, {}, {known: KNOWN, ...loaded});
    page.get('onlineToggle').onclick();
    const {checked, disabled} = page.get('netGuests');
    use?.(page);
    page.get('netCreate').onclick();
    for (let i = 0; i < 30 && !page.answered(); i++) await page.settle();
    return [checked, !!disabled, page.loaded.switched, [...rooms.rooms.values()].map(({edition, guests}) => [edition, ...guests]), page.notice()];
  };
  const pick = edition => page => page.choose('net-edition', edition);
  const tick = checked => page => { Object.assign(page.get('netGuests'), {checked}).onchange(); };
  // It goes by the switch of the page, until the player says something else.
  assert.deepEqual(await open({edition: 'ver3'}), [false, false, [], [['ver3']], '']);
  assert.deepEqual(await open({edition: 'ver3', guests: ['ntsd']}), [true, false, [], [['ver3', 'ntsd']], '']);
  assert.deepEqual(await open({edition: 'ver3'}, tick(true)), [false, false, [['ver3', 'ntsd']], [['ver3', 'ntsd']], '']);
  assert.deepEqual(await open({edition: 'ver3', guests: ['ntsd']}, tick(false)), [true, false, [['ver3']], [['ver3']], '']);
  // Another edition has others, or none, and one after that may have them again. The label says whom.
  const offers = page => [page.get('netGuests').checked, page.get('netGuests').disabled, page.get('netGuestsLabel').textContent];
  assert.deepEqual(await open({edition: 'ver3', guests: ['ntsd']}, page => {
    assert.deepEqual(offers(page), [true, false, '带上ntsd 角色']);
    pick('vanilla')(page);
    assert.deepEqual(offers(page), [false, true, '带上别的版本的角色']);
    pick('ntsd')(page);
    assert.deepEqual(offers(page), [true, false, '带上ver3 角色']);
    pick('ver1')(page);
  }), [true, false, [['ver1', 'ntsd']], [['ver1', 'ntsd']], '']);
  assert.deepEqual(await open({edition: 'ver3', guests: ['ntsd']}, pick('ntsd')), [true, false, [['ntsd', 'ver3']], [['ntsd', 'ver3']], '']);
  assert.deepEqual(await open({edition: 'ver3', guests: ['ntsd']}, pick('vanilla')), [true, false, [['vanilla']], [['vanilla']], '']);
  assert.deepEqual(await open({edition: 'vanilla'}), [false, true, [], [['vanilla']], '']);
});

test('a page that comes back brings the guests of its room along', async () => {
  const {host, guest, state, rooms} = await company();
  guest.choose('net-fighter-1', SPAN + 38);
  await both(guest, host);
  rooms.detach(guest.line.socket.peer);
  const again = pageOf(rooms, TOGETHER, BUILD, {}, {edition: 'ver3', known: KNOWN}, guest.kept);
  again.network.ready();
  for (let i = 0; i < 4; i++) await both(again);
  assert.deepEqual([again.loaded.switched, again.notice(), again.shown()['fighter-1']], [[['ver3', 'ntsd']], '', SPAN + 38]);
  assert.deepEqual([state.members[1].home, state.members.length], ['ntsd', 2]);

  // A ticket from before there were guests is one of a room without them.
  const {host: old, rooms: others} = await room();
  assert.equal('guests' in ticket(old), false);
  others.detach(old.line.socket.peer);
  const back = pageOf(others, DATA, BUILD, {}, {guests: ['ntsd'], known: {vanilla: ['ntsd']}}, old.kept);
  back.network.ready();
  for (let i = 0; i < 4; i++) await both(back);
  assert.deepEqual([back.loaded.switched, back.notice()], [[['vanilla']], '']);
});

test('a page leaves a room whose guests are not its own, and says why', async () => {
  const {Rooms} = await import(pathToFileURL(path.join(root, 'relay/rooms.mjs')));
  const enter = async (rev, guests) => {
    const page = pageOf(new Rooms(), TOGETHER, BUILD, engineOf().module, {edition: 'ver3', guests: ['ntsd'], known: KNOWN});
    page.get('onlineToggle').onclick();
    page.get('netCreate').onclick();
    while (!page.line.up.some(text => text.includes('"create"'))) await tick();
    const say = message => page.line.socket.onmessage({data: JSON.stringify(message)});
    const state = {type: 'room', code: '123456', edition: 'ver3', phase: 'lobby', slot: 0, ...(guests && {guests}),
      players: [{name: '甲', team: 1, fighter: 1, ready: false, connected: true}], config: {mode: 0, map: 2, difficulty: 1, delay: 3, bots: []}};
    page.line.up.length = 0;
    say({type: 'seat', ticket: 't', code: '123456', rev});
    say(state);
    return {page, say, state, sent: () => page.line.up.splice(0).map(text => JSON.parse(text).type)};
  };
  // An older relay does not know what it was asked for, and says nothing about it.
  const old = await enter(3);
  assert.deepEqual([old.sent(), old.page.get('netNotice').dataset.error], [['leave'], 'true']);
  assert.match(old.page.notice(), /联机服务的版本较旧，房间不能带上别的版本的角色/);
  old.say(old.state); // Nothing else that is on the way matters now.
  old.say({type: 'error', error: '别的'});
  assert.deepEqual(old.sent(), []);
  old.say({type: 'left'});
  assert.match(old.page.notice(), /联机服务的版本较旧/, 'the reason stays');
  assert.equal(old.page.get('netGuests').checked, true, 'and the page can be used again');
  old.page.get('netCreate').onclick();
  assert.match(old.page.notice(), /正在连接/);

  const other = await enter(4, ['ver1']);
  assert.deepEqual(other.sent(), ['leave']);
  assert.match(other.page.notice(), /与本页不同/);
  const fine = await enter(4, ['ntsd']);
  assert.deepEqual([fine.sent(), fine.page.notice()], [[], '']);

  // Neither does a match begin with guests that this page does not have.
  fine.say({type: 'prepare', game: 'g', epoch: 1, seed: 1, frame: 0, slot: 0, slots: [1 | 1 << 16, 2 | 2 << 16], config: fine.state.config});
  assert.deepEqual(fine.sent(), ['abort']);
  fine.say({type: 'ended', reason: '本局已取消，回到准备区'});
  assert.match(fine.page.notice(), /与本页不同/);
});

test('a page that cannot have the guests of a room does not join it', async () => {
  const {rooms, code, state} = await company();
  const join = async loaded => {
    const page = pageOf(rooms, TOGETHER, BUILD, {}, loaded);
    page.get('onlineToggle').onclick();
    page.get('netCode').value = code;
    page.get('netJoin').onclick();
    for (let i = 0; i < 30 && !page.answered(); i++) await page.settle();
    assert.equal(state.members.length, 2);
    return page.notice();
  };
  assert.equal(await join({edition: 'ver3'}), '房间带着“火影 NTSD”的角色，当前网页不支持');
  assert.equal(await join({edition: 'ver3', known: KNOWN, old: true}), '引擎还不能带着别的版本的角色联机，请重新构建游戏');
});

test('pages can look for a direct way, unless the player does not want that', async () => {
  const first = await lobby();
  assert.deepEqual([first.created.rtc, first.created.hold], [1, 1]);
  assert.equal('rtc' in (await lobby({rules: 0})).created, false, 'only a rollback match has a use for it');

  const {Rooms} = await import(pathToFileURL(path.join(root, 'relay/rooms.mjs')));
  const created = async (page, choose = () => {}) => {
    page.get('onlineToggle').onclick();
    choose(page.get('netDirect'));
    page.get('netCreate').onclick();
    while (!page.line.up.some(text => text.includes('"create"'))) await tick();
    return JSON.parse(page.line.up.at(-1)).rtc;
  };
  const open = (kept, loaded) => pageOf(new Rooms(), DATA, BUILD, rollbackOf().module, loaded, kept);
  const kept = {};
  assert.equal(await created(open(kept), box => {
    assert.equal(box.checked, true);
    box.checked = false;
    box.onchange({target: box});
  }), undefined);
  const again = open(kept);
  assert.equal(await created(again), undefined, 'that is not forgotten');
  assert.equal(await created(open({}, {browser: 'old'})), undefined);
  assert.match(again.kept.lf2_net_direct, /off/);
});

test('datagrams take the direct way as well as the one through the relay', async () => {
  const player = (name, rtc, more) => ({name, team: 1, fighter: 1, ready: true, connected: true, rb: 7, ...(rtc && {rtc}), ...more});
  const players = [player('甲', 1), player('乙', 1), player('丙'), player('丁', 2)];
  const {page, engine, say, sent, room, prepare, game, draw, html, config} = await apart({go: false, rev: 5});
  assert.equal(page.ways.length, 0, 'the relay has not said that the others can do it');
  say({type: 'ended', reason: '测试'});
  say({type: 'seat', ticket: 't', code: '123456', rev: 5, stun: 18768});
  room({phase: 'sync', config, players});
  prepare();
  const [way] = page.ways;
  assert.deepEqual([way.options.slot, [...way.options.seats], way.options.stun], [1, [0], 'stun:127.0.0.1:18768']);
  room({phase: 'playing', config, players});
  say({type: 'go', ...game, frame: 0});
  sent();
  engine.said();

  // What the two tell each other goes through the relay.
  way.options.signal(0, '0abc');
  assert.deepEqual(sent(), [{type: 'signal', to: 0, data: '0abc', ...game}]);
  say({type: 'signal', ...game, from: 0, data: '0def'});
  say({type: 'signal', ...game, game: 'other', from: 0, data: '0def'});
  assert.deepEqual(way.heard, [[0, '0def']]);

  const names = () => [0, 1, 2, 3].map(i => page.context.document.getElementById('netWay' + i)?.textContent);
  assert.deepEqual(names(), ['中继', undefined, '中继', '中继']);
  way.open = [0];
  engine.out = [packet(0, 5), packet(2, 6)];
  draw();
  assert.deepEqual([way.sent, sent().map(({out}) => out.map(([to]) => to))], [[[0, 5]], [[0, 2]]], 'both ways');
  say({type: 'pong', time: 0});
  assert.deepEqual(names(), ['直连', undefined, '中继', '中继']);
  engine.said();
  way.options.receive(0, Uint8Array.of(1, 2));
  assert.deepEqual(engine.said(), [['receive', 0, [1, 2]]]);
  page.context.document.hidden = true;
  way.options.receive(0, Uint8Array.of(3));
  assert.deepEqual(engine.said(), [['receive', 0, [3]], ['clear'], ['advance', 0]], 'it sets the pace of a hidden page, too');
  page.context.document.hidden = false;

  // The relay is not heard any more. What is sent then would arrive all at once.
  page.clock.late = 2500;
  engine.out = [packet(0, 7)];
  draw();
  assert.deepEqual([way.sent.at(-1), sent()], [[0, 7], []]);
  say({type: 'pong', time: 0});
  engine.out = [packet(0, 8)];
  draw();
  assert.deepEqual([way.sent.at(-1), sent().length], [[0, 8], 1]);

  // It is for one match, also if this page has not heard that it is over.
  prepare({game: 'next'});
  assert.deepEqual([page.ways.length, way.closed, page.ways[1].closed], [2, true, false]);
  say({type: 'ended', reason: '对局结束', result: 1});
  assert.equal(page.ways[1].closed, true);
  room();
  assert.doesNotMatch(html(), /netWay/);
  prepare({game: 'lockstep', rollback: undefined});
  assert.equal(page.ways.length, 2);

  // A relay that does not pass on what they tell each other.
  const old = await apart({rev: 4});
  old.room({phase: 'sync', config, players});
  old.prepare({game: 'next'});
  assert.equal(old.page.ways.length, 0);
});

// Two pages in the middle of a rollback match, with the real relay. `begin` is false to stop before it begins.
async function fight({begin = true} = {}) {
  const engines = [rollbackOf(), rollbackOf()], seated = await room(...engines.map(({module}) => module)), {host, guest} = seated;
  const settle = async () => { for (let i = 0; i < 3; i++) await both(host, guest); };
  await settle();
  for (const page of [host, guest]) page.get('netReady').onclick();
  await settle();
  host.get('netStart').onclick();
  if (begin) await settle();
  const draw = () => { for (const page of [host, guest]) page.context.Module.beforeFrame(page.clock.now()); };
  const said = () => engines.map(engine => engine.said());
  said();
  return {...seated, engines, settle, draw, said};
}
const kinds = calls => calls.map(([kind]) => kind);

test('a rollback match goes on while a player has no line to the relay', async () => {
  const {host, guest, state, engines, settle, draw, said} = await fight();
  const {game} = state, [, way] = [host, guest].map(page => page.ways[0]);
  for (const seat of [0, 1]) [host, guest][seat].ways[0].open = [1 - seat];
  assert.deepEqual([host.badge(), guest.badge()], ['房间 ' + state.code, '房间 ' + state.code]);

  guest.cut();
  await host.settle();
  assert.deepEqual([host.badge(), guest.badge()], ['P2 掉线 · 45 秒', '重连中 · 45 秒']);
  assert.deepEqual([host, guest].map(page => page.get('onlineModal').open), [false, false], 'nothing is in the way');
  assert.match(host.get('netMain').html, /<small>客人 掉线了，对局最多再等 45 秒<\/small>/);
  engines[1].out = [packet(0, 9)];
  draw();
  assert.deepEqual(said(), [[['advance', 0]], [['advance', 0]]], 'the keys stay down');
  assert.deepEqual([way.sent, guest.line.up], [[[0, 9]], []]);
  for (const page of [host, guest]) {
    page.clock.late = 3000;
    page.beat();
  }
  assert.deepEqual([host.badge(), guest.badge()], ['P2 掉线 · 42 秒', '重连中 · 42 秒']);
  assert.deepEqual(said().map(kinds), [['advance'], ['advance']], 'also if nothing is drawn');

  // The first attempt fails, and the second one gets through.
  guest.call();
  guest.line.socket.readyState = 3;
  guest.line.socket.onclose();
  assert.equal(guest.badge(), '重连中 · 42 秒');
  guest.call();
  await tick();
  engines[1].out = [packet(0, 9)];
  draw();
  guest.beat();
  assert.deepEqual(guest.line.up.map(text => JSON.parse(text).type).filter(type => type !== 'ping'), ['resume'], 'nothing else before it');
  said();
  await settle();
  assert.equal(state.game, game);
  assert.deepEqual([host.badge(), guest.badge()], ['房间 ' + state.code, '房间 ' + state.code]);
  assert.deepEqual([host, guest].map(page => page.get('onlineModal').open), [false, false]);
  assert.deepEqual(said(), [[], []], 'the match does not begin again');
  assert.deepEqual([host, guest].map(page => page.ways.map(({again, closed}) => [again, closed])), [[[[1], false]], [[[0, 1], false]]],
    'and the two look for the direct way again');
  engines[1].out = [packet(0, 4)];
  draw();
  await settle();
  assert.deepEqual(said()[0].at(-1).slice(0, 2), ['receive', 1]);

  // The relay has not noticed that the line was broken.
  guest.cut(false);
  await guest.redial();
  await settle();
  assert.deepEqual([state.game, state.phase, guest.badge()], [game, 'playing', '房间 ' + state.code]);
  engines[0].now = engines[1].now = 'over';
  draw();
  await settle();
  assert.deepEqual([state.phase, host.notice(), guest.notice()], ['lobby', '蓝队获胜', '蓝队获胜']);
});

test('the time that is left counts from when the line of a player broke', async () => {
  const {page, room, config} = await apart({rev: 5});
  const news = (...lost) => room({phase: 'playing', config, players: ['甲', '乙', '丙<', '丁'].map((name, i) =>
    ({name, team: 1, fighter: 1, ready: true, connected: !lost.includes(i), rb: 7}))});
  news(2);
  page.clock.late = 5000;
  news(0, 2);
  assert.equal(page.badge(), 'P1、P3 掉线 · 40 秒');
  news(0);
  assert.equal(page.badge(), 'P1 掉线 · 45 秒');
  news();
  assert.equal(page.badge(), '房间 123456');
});

test('what the relay did not hear of a rollback match is told again', async () => {
  // Each of them happens while the line is broken, or is on it when it breaks.
  for (const early of [false, true]) {
    const over = await fight();
    if (!early) over.guest.cut();
    for (const engine of over.engines) engine.now = 'over';
    over.draw();
    if (early) over.guest.cut();
    await over.host.settle();
    assert.equal(over.state.phase, 'playing');
    await over.guest.redial();
    await over.settle();
    assert.deepEqual([over.host.notice(), over.guest.notice(), over.guest.get('onlineModal').open], ['蓝队获胜', '蓝队获胜', true]);

    const apart = await fight();
    if (!early) apart.guest.cut();
    apart.engines[1].now = 'desync';
    apart.draw();
    if (early) apart.guest.cut();
    await apart.guest.redial();
    await apart.settle();
    const differ = '第 240 帧状态不一致，本局已停止';
    assert.deepEqual([apart.host.notice(), apart.guest.notice()], [differ, differ]);

    const broken = await fight();
    if (!early) broken.guest.cut();
    broken.guest.context.Module.rollback.advance = () => { throw new Error('引擎坏了'); };
    broken.draw();
    if (early) broken.guest.cut();
    await broken.guest.redial();
    await broken.settle();
    assert.deepEqual([broken.host.notice(), broken.guest.notice(), broken.state.phase], ['本局已取消，回到准备区', '引擎坏了', 'lobby']);
  }
});

test('the line can break before a rollback match has begun', async () => {
  // The comparison of the first states is lost.
  const first = await fight({begin: false});
  first.host.up();
  await tick();
  first.guest.down();
  assert.deepEqual(kinds(first.said()[1]), ['begin', 'clear']);
  first.guest.cut();
  await first.host.settle();
  assert.equal(first.state.phase, 'sync');
  await first.guest.redial();
  await first.settle();
  assert.equal(first.state.phase, 'playing');
  assert.deepEqual(first.said().map(calls => kinds(calls).at(-1)), ['start', 'start']);

  // It has arrived, and what is lost is that the match begins.
  const second = await fight({begin: false});
  second.host.up();
  second.guest.down();
  second.guest.up();
  second.guest.cut();
  await second.host.settle();
  assert.equal(second.state.phase, 'playing');
  second.guest.context.Module.beforeFrame(5);
  assert.deepEqual(kinds(second.said()[1]), ['begin', 'clear', 'clear', 'advance'], 'the room is still on top of it');
  await second.guest.redial();
  assert.deepEqual([kinds(second.said()[1]), second.guest.get('onlineModal').open], [['clear', 'start'], false]);

  // This page has not even heard of it, so it is over for everybody.
  const third = await fight({begin: false});
  third.host.up();
  third.guest.cut();
  await third.host.settle();
  await third.guest.redial();
  await third.settle();
  assert.deepEqual([third.state.phase, third.host.notice(), third.guest.get('onlineModal').open], ['lobby', '有玩家断线，本局已结束', true]);
});

test('a page that comes back too late learns how the match ended', async () => {
  const {host, guest, state, engines, said, settle, draw} = await fight();
  for (const engine of engines) engine.now = 'over';
  draw();
  guest.up(); // It has told the result, and does not hear the answer.
  guest.cut();
  await host.settle();
  assert.deepEqual([state.phase, host.notice()], ['lobby', '蓝队获胜']);
  assert.equal(guest.badge(), '重连中 · 45 秒');
  said();
  await guest.redial();
  await settle();
  assert.deepEqual([guest.notice(), guest.get('netNotice').dataset.error, guest.get('onlineModal').open], ['蓝队获胜', 'false', true]);
  assert.deepEqual([kinds(said()[1]), guest.ways[0].closed, guest.get('netReady').textContent], [['end'], true, '准备']);

  // Nobody could wait any longer.
  const late = await fight();
  late.guest.cut();
  late.guest.clock.late = 46000;
  late.guest.call();
  late.guest.line.socket.onclose();
  assert.deepEqual([late.guest.notice(), late.guest.badge(), late.guest.get('onlineModal').open], ['重连超时，请重新加入房间', '联机', true]);
  assert.deepEqual([kinds(late.said()[1]), late.guest.workers.size, late.guest.ways[0].closed], [['end'], 0, true]);

  // The seat is gone. The relay says so, and the match does not stay on the screen.
  const gone = await fight();
  gone.guest.cut();
  gone.rooms.remove(gone.state.members[1]);
  await gone.guest.redial();
  await gone.host.settle();
  assert.equal(gone.host.badge(), '房间 ' + gone.state.code, 'nobody waits any more');
  assert.deepEqual([gone.guest.notice(), gone.guest.badge(), gone.guest.get('onlineModal').open], ['房间已过期，或当前游戏版本不一致', '联机', true]);
});

test('a page that is closed does not let the others wait', async () => {
  const {host, guest, state} = await fight();
  guest.listeners.pagehide();
  guest.up();
  await host.settle();
  assert.deepEqual([state.phase, host.notice()], ['lobby', '客人 离开了对局，本局已结束']);
  assert.equal(state.members.length, 2, 'the seat stays for the page that is loaded again');

  // Unless it has the result, which the others may find as well.
  const done = await fight();
  done.engines[1].now = 'over';
  done.draw();
  done.guest.listeners.pagehide();
  done.guest.up();
  done.rooms.detach(done.guest.line.socket.peer);
  await done.host.settle();
  assert.equal(done.state.phase, 'playing');
  done.engines[0].now = 'over';
  done.draw();
  await done.host.settle();
  assert.deepEqual([done.state.phase, done.host.notice()], ['lobby', '蓝队获胜']);

  // A match in lockstep waits for a page that is loaded again.
  const {page, say, sent, prepare, game} = await apart({rev: 5});
  prepare({game: 'next', rollback: undefined});
  say({type: 'go', ...game, game: 'next', frame: 0});
  sent();
  page.listeners.pagehide();
  assert.deepEqual(sent(), []);
});

test('with an older relay a broken line still ends a rollback match', async () => {
  const {page, engine, say, room} = await apart({rev: 4});
  page.cut();
  assert.deepEqual([engine.said(), page.get('onlineModal').open, page.badge()], [[['clear'], ['clear']], true, '房间 123456']);
  assert.match(page.notice(), /连接断开，正在重试 · 剩余 45 秒/);
  assert.match(page.get('netMain').html, /取消连接/);
  page.call();
  while (!page.line.up.some(text => text.includes('"resume"'))) await tick();
  say({type: 'seat', ticket: 't', code: '123456', rev: 4});
  room();
  assert.deepEqual([kinds(engine.said()).at(-1), page.notice(), page.get('onlineModal').open], ['end', '连接断开过，本局已结束', true]);
});

// What share.js stands for in a page that can get files: `missing` are those that neither its site nor anybody has given
// it yet, and `lent` those that come from others. A test says when they arrive.
function exchangeOf({missing = [], complete = true, ...more} = {}) {
  const exchange = {
    ...NO_FILES, missing, lent: [...missing], log: [], takes: [], complete,
    prepare: async (server, sharing) => { exchange.log.push(['prepare', sharing]); },
    reachable: () => true, share: () => ['ver1'],
    lacks: async (edition, guests, whole) => exchange.among(edition, guests, whole && !exchange.complete ? exchange.lent : exchange.missing),
    given: async (edition, guests) => exchange.among(edition, guests, exchange.lent),
    among: (edition, guests, sets) => [edition, ...guests.map(guest => 'guest:' + guest)].filter(of => sets.includes(of)),
    isComplete: () => exchange.complete,
    forget: async sets => { exchange.log.push(['forget', ...sets]); },
    enter({pass, holders, most}) { Object.assign(exchange, {pass, holders, most}); },
    leave() { exchange.log.push(['leave']); },
    give(id) { exchange.log.push(['give', id]); },
    take: (sets, progress) => new Promise((done, fail) => exchange.takes.push({sets, progress, fail, done() {
      exchange.missing = exchange.missing.filter(of => !sets.includes(of));
      done();
    }})),
    ...more,
  };
  return exchange;
}
const OTHER = {vanilla: '00', ver1: '01', ver3: '03'};
// A host who has everything, and somebody who comes from another edition and has not got that of the room.
async function strangers({build = BUILD, host = {}, known, ...exchange} = {}) {
  const {Rooms} = await import(pathToFileURL(path.join(root, 'relay/rooms.mjs')));
  const rooms = new Rooms();
  const giver = pageOf(rooms, DATA, BUILD, {}, {exchange: exchangeOf({share: () => ['vanilla'], ...host})});
  giver.get('onlineToggle').onclick();
  giver.get('netName').value = '房主';
  giver.get('netCreate').onclick();
  while (!giver.inside()) await giver.settle();
  const [code, state] = [...rooms.rooms][0];
  const own = ({edition}) => edition === 'vanilla' ? build : BUILD.slice(0, 2) + OTHER[edition] + BUILD.slice(4, 12) + 'feedbeef'.padEnd(52, '0');
  const guest = pageOf(rooms, DATA, own, {}, {edition: 'ver1', ...(known && {known}), exchange: exchangeOf({missing: ['vanilla'], ...exchange})});
  const join = async () => {
    guest.get('onlineToggle').onclick();
    guest.get('netName').value = '客人';
    guest.get('netCode').value = code;
    guest.get('netJoin').onclick();
    for (let i = 0; i < 5; i++) await guest.settle();
  };
  const settle = async () => { for (let i = 0; i < 3; i++) { await guest.settle(); await giver.settle(); } };
  return {rooms, state, code, host: giver, guest, join, settle, files: guest.loaded.exchange};
}

test('somebody whose site lacks the edition sits down first and gets it from the others', async () => {
  const {state, host, guest, join, settle, files} = await strangers();
  await join();
  assert.match(guest.get('netMain').html, /这个网站没有 LF2 原版.*最多约 12 MB/s);
  assert.equal(state.members.length, 1, 'not without asking');
  guest.get('netFetch').onclick();
  await settle();
  const [, member] = state.members;
  assert.deepEqual([member.build, member.fighter], ['0100aa63e35d'.padEnd(64, '0'), 1]);
  assert.match(guest.get('netTitle').textContent, /LF2 原版 · 正在取文件/);
  assert.equal(guest.get('netFrom0').textContent, '可以传给你');
  assert.match(host.get('netMain').html, /客人 还在取这个版本的文件/);
  assert.match(host.get('netMain').html, /还没选/);
  assert.equal(host.files.asked.at(-1).what, '1 2 -1', 'nothing for somebody who has not chosen');
  assert.deepEqual([files.pass === member.pass, files.holders('vanilla').length, files.holders('ver1').length, files.most()], [true, 1, 0, 1 << 20]);

  // How far it is, and how long it will take.
  assert.equal(files.takes.length, 1);
  const [{sets, progress, done}] = files.takes;
  assert.deepEqual([...sets], ['vanilla']);
  assert.equal(guest.get('netFetchLeft').textContent, '正在读取文件清单');
  files.speed = () => 1e5;
  progress({of: 'vanilla', here: 5e5, total: 2.5e6});
  assert.deepEqual([guest.get('netFetchLeft').textContent, guest.get('netFetchBar').value], ['0.5 / 2.5 MB，大约还要 20 秒', .2]);
  files.speed = () => 1e4;
  progress({of: 'vanilla', here: 5e5, total: 2.5e6});
  assert.match(guest.get('netFetchLeft').textContent, /大约还要 4 分钟/);

  // They are here. The player chooses a fighter like everybody else.
  assert.deepEqual(guest.loaded.switched, []);
  done();
  await settle();
  assert.deepEqual(guest.loaded.switched, [['vanilla']]);
  assert.deepEqual([member.build, state.news.players[1].stale], [BUILD, undefined]);
  assert.match(guest.get('netTitle').textContent, /准备区/);
  guest.choose('net-fighter-1', 6);
  await settle();
  for (const page of [guest, host]) page.get('netReady').onclick();
  await settle();
  assert.deepEqual([member.fighter, state.members.every(({ready}) => ready)], [6, true]);
  assert.doesNotMatch(host.get('netMain').html, /还没选|取文件/);
});

test('the pictures and sounds that follow are told of, and passed on when all are here', async () => {
  const {state, host, guest, join, settle, files} = await strangers({complete: false});
  let bytes = 12.34e6;
  guest.loaded.getLoading = () => ({borrowed: {bytes}});
  await join();
  guest.get('netFetch').onclick();
  assert.equal(guest.kept.lf2_net_fetch, 'vanilla', 'not asked again');
  await settle();
  files.takes[0].done();
  files.speed = () => 1e5;
  await settle();
  guest.beat();
  assert.equal(guest.get('netLeft').textContent, '正在从房间里取图片和声音，还差 12.3 MB，大约还要 3 分钟');
  assert.equal(host.get('netMain').html.includes('netLeft'), false);

  // Somebody who is away cannot give any. What has failed is asked for again when they are back.
  const before = guest.loaded.retried;
  host.cut();
  await guest.settle();
  guest.beat();
  assert.equal(guest.get('netLeft').textContent, '图片和声音还差 12.3 MB，能给的人现在不在房间里');
  assert.equal(guest.loaded.retried, before + 1);
  await host.redial();
  await settle();
  assert.equal(guest.loaded.retried, before + 2);

  bytes = 0;
  Object.assign(files, {complete: true, share: () => ['ver1', 'vanilla']});
  guest.network.filesHere();
  await settle();
  assert.equal(guest.get('netLeft').textContent, '');
  assert.deepEqual(state.members[1].share, ['ver1', 'vanilla']);
});

test('there are reasons why files from others do not help', async () => {
  const nobody = {host: {share: () => []}}, text = async options => {
    const {guest, join, state} = await strangers(options);
    await join();
    assert.equal(state.members.length, 1);
    assert.equal(guest.get('netNotice').dataset.error, 'true');
    return guest.notice();
  };
  assert.match(await text(nobody), /房间里现在也没有人能给/);
  assert.match(await text({reachable: () => false}), /联机服务也不能转交文件/);
  assert.match(await text({problem: () => '引擎未更新'}), /也不能向别人取。引擎未更新/);
  // The site has the edition, but other data, or another engine.
  assert.match(await text({missing: [], build: BUILD.replace('0000beef', '0000feed')}), /这个网站的 LF2 原版 与房间的玩法数据不同/);
  assert.match(await text({missing: [], build: BUILD.replace('aa63e35d', 'aa63e35e')}), /引擎版本不同/);

  // No files make up for another engine, so nobody is asked.
  const {guest, join} = await strangers();
  guest.context.Module.UTF8ToString = text => text ? BUILD.replace('aa63e35d', 'aa63e35e') : '{}';
  await join();
  assert.match(guest.notice(), /引擎版本不同/);

  // A room of one's own needs all of it, and not only what the engine has to have.
  const {guest: alone} = await strangers({missing: [], complete: false, lent: ['vanilla']});
  alone.get('onlineToggle').onclick();
  alone.choose('net-edition', 'vanilla');
  alone.get('netCreate').onclick();
  await alone.settle();
  assert.match(alone.notice(), /这个网站没有 LF2 原版。先加入有它的房间/);
});

test('whoever does not want the files stays where they were', async () => {
  const {state, guest, join, files} = await strangers();
  await join();
  guest.get('netLeave').onclick();
  await guest.settle();
  assert.ok(guest.get('netCreate'));
  assert.deepEqual([state.members.length, files.takes.length, guest.loaded.switched], [1, 0, []]);
});

test('files go on coming while the line to the relay is broken', async () => {
  for (const early of [false, true]) {
    const {state, guest, join, settle, files} = await strangers();
    await join();
    guest.get('netFetch').onclick();
    await settle();
    const {pass} = files;
    guest.cut();
    if (early) {
      files.takes[0].done();
      await guest.settle();
    }
    await guest.redial();
    await settle();
    assert.deepEqual([files.takes.length, files.pass === pass], [1, true], 'nothing begins again');
    if (!early) {
      assert.match(guest.get('netTitle').textContent, /正在取文件/);
      files.takes[0].done();
      await settle();
    }
    assert.equal(state.members[1].build, BUILD);
    assert.match(guest.get('netTitle').textContent, /准备区/);
  }
});

test('files from another time are brought up to date, and are of no use if that does not help', async () => {
  // Somebody has given the edition before, but the game data have changed since.
  const options = {missing: [], lent: ['vanilla'], build: BUILD.replace('0000beef', '0000feed')};
  const good = await strangers(options);
  await good.join();
  assert.deepEqual(good.guest.loaded.switched, [['vanilla']]);
  good.guest.get('netFetch').onclick();
  await good.settle();
  good.guest.context.Module.UTF8ToString = (read => text => text ? BUILD : read(text))(good.guest.context.Module.UTF8ToString);
  good.files.takes[0].done();
  await good.settle();
  assert.deepEqual(good.guest.loaded.switched, [['vanilla'], ['vanilla']], 'loaded again though it is the same edition');
  assert.equal(good.state.members[1].build, BUILD);

  const bad = await strangers(options);
  await bad.join();
  bad.guest.get('netFetch').onclick();
  await bad.settle();
  bad.files.takes[0].done();
  await bad.settle();
  assert.match(bad.guest.notice(), /玩法数据还是不同/);
  assert.ok(bad.files.log.some(([what, of]) => what === 'forget' && of === 'vanilla'));
  assert.equal(bad.state.members.length, 1);
});

test('leaving a room with half of an edition brings back what was played before', async () => {
  for (const complete of [true, false]) {
    const {state, guest, join, settle, files} = await strangers({complete});
    guest.loaded.getLoading = () => ({borrowed: {bytes: !complete && guest.loaded.edition === 'vanilla' ? 1e6 : 0}});
    await join();
    guest.get('netFetch').onclick();
    await settle();
    files.takes[0].done();
    await settle();
    guest.get('netLeave').onclick();
    await settle();
    assert.equal(state.members.length, 1);
    assert.deepEqual(guest.loaded.switched, complete ? [['vanilla']] : [['vanilla'], ['ver1']]);
    assert.match(guest.notice(), complete ? /^$/ : /LF2 原版 还没有取齐，已换回原来的版本/);
  }
  // Nobody has the files any more.
  const {guest, join, settle, files} = await strangers({complete: false});
  await join();
  guest.get('netFetch').onclick();
  await settle();
  files.takes[0].fail(new Error('房间里没有人能给这些文件'));
  await settle();
  assert.equal(guest.notice(), '房间里没有人能给这些文件');
  assert.ok(guest.get('netCreate'));
  assert.deepEqual(guest.loaded.switched, [], 'the page has never left its own');
});

// Its data came another time, but not its pictures. So the page loads it before it says anything to the relay.
test('whoever turns back on the way into a room gets back what was played before', async () => {
  const half = async build => {
    const all = await strangers({complete: false, missing: [], lent: ['vanilla'], ...(build && {build})}), {guest} = all;
    guest.loaded.getLoading = () => ({borrowed: {bytes: guest.loaded.edition === 'vanilla' ? 1e6 : 0}});
    return all;
  };
  const back = async ({guest, settle}) => {
    await settle();
    assert.deepEqual([guest.loaded.switched.at(-1), guest.loaded.edition], [['ver1'], 'ver1']);
    assert.ok(guest.get('netCreate'));
  };

  // While it is loading. Who tries again at once is still from where they came.
  const hasty = await half(), held = [];
  hasty.guest.loaded.mounting = () => new Promise(done => held.push(done));
  await hasty.join();
  assert.deepEqual(hasty.guest.loaded.switched, [['vanilla']]);
  hasty.guest.get('netLeave').onclick();
  await hasty.join();
  hasty.guest.get('netLeave').onclick();
  hasty.guest.loaded.mounting = null;
  for (const done of held) done();
  await back(hasty);

  // Because it turns out to be another version, and the player does not want the right one.
  const other = BUILD.slice(0, 12).padEnd(64, '7');
  const unwilling = await half(other);
  await unwilling.join();
  assert.match(unwilling.guest.get('netMain').html, /这个网站没有 LF2 原版/);
  unwilling.guest.get('netLeave').onclick();
  await back(unwilling);

  // Or nobody can give it.
  const late = await half(other);
  late.state.members[0].share = [];
  await late.join();
  assert.match(late.guest.notice(), /房间里现在也没有人能给/);
  await back(late);
});

test('a page that cannot get the files does not keep its seat, even if the line is broken just then', async () => {
  const {state, guest, join, settle, files} = await strangers();
  await join();
  guest.get('netFetch').onclick();
  await settle();
  guest.cut();
  files.takes[0].fail(new Error('房间里没有人能给这些文件'));
  await settle();
  assert.equal(state.members.length, 2);
  await guest.redial();
  await settle();
  assert.equal(state.members.length, 1);
  assert.equal(guest.notice(), '房间里没有人能给这些文件');
  assert.ok(guest.get('netCreate'));

  // The player is on the way out already. That must not end the next room as well.
  const {state: room, guest: leaver, join: enter, settle: wait, files: theirs, rooms} = await strangers();
  await enter();
  leaver.get('netFetch').onclick();
  await wait();
  const timers = [], {setTimeout: usual} = leaver.context;
  leaver.context.setTimeout = (work, after) => after === 3500 ? timers.push(work) : usual(work, after);
  leaver.get('netLeave').onclick();
  theirs.takes[0].fail(new Error('断了'));
  await wait();
  assert.deepEqual([timers.length, room.members.length, rooms.rooms.size, leaver.notice()], [1, 1, 1, '']);
});

test('the panel says why no files come', async () => {
  const {guest, join, settle, files} = await strangers({complete: false});
  guest.loaded.getLoading = () => ({borrowed: {bytes: 2e6}});
  files.trouble = () => '这个房间传的文件太多了';
  await join();
  guest.get('netFetch').onclick();
  await settle();
  guest.beat();
  assert.equal(guest.get('netFetchLeft').textContent, '这个房间传的文件太多了，会自动再试');
  files.takes[0].done();
  await settle();
  guest.beat();
  assert.equal(guest.get('netLeft').textContent, '图片和声音还差 2.0 MB，这个房间传的文件太多了');
  files.trouble = () => '';
  guest.beat();
  assert.match(guest.get('netLeft').textContent, /正在从房间里取/);
});

test('a page that is loaded again goes on getting the files', async () => {
  const {rooms, state, host, guest, join, settle} = await strangers();
  await join();
  guest.get('netFetch').onclick();
  await settle();
  guest.cut();
  const own = ({edition}) => edition === 'vanilla' ? BUILD : BUILD.slice(0, 2) + OTHER[edition] + BUILD.slice(4, 12).padEnd(60, '0');
  const again = pageOf(rooms, DATA, own, {}, {edition: 'ver1', exchange: exchangeOf({missing: ['vanilla']})}, guest.kept);
  again.network.ready();
  for (let i = 0; i < 3; i++) { await again.settle(); await host.settle(); }
  assert.match(again.get('netTitle').textContent, /正在取文件/, 'the player has agreed already');
  again.loaded.exchange.takes[0].done();
  for (let i = 0; i < 3; i++) await again.settle();
  assert.deepEqual([state.members.length, state.members[1].build], [2, BUILD]);
});

test('a page gives what the relay asks for, unless the player does not want to', async () => {
  const {guest, join, files} = await strangers({missing: []});
  await join();
  assert.deepEqual(files.log, [['prepare', true]]);
  guest.line.socket.onmessage({data: '{"type":"give","id":"k3y"}'});
  assert.deepEqual(files.log.at(-1), ['give', 'k3y']);
  guest.get('netLeave').onclick();
  await guest.settle();
  assert.deepEqual(files.log.at(-1), ['leave']);
  const share = guest.get('netShare');
  share.checked = false;
  share.onchange({target: share});
  assert.equal(guest.kept.lf2_net_share, 'off');
  await join();
  assert.deepEqual(files.log.at(-1), ['prepare', false]);
});

test('a room of one\'s own can only have what the page has', async () => {
  const {Rooms} = await import(pathToFileURL(path.join(root, 'relay/rooms.mjs')));
  const page = pageOf(new Rooms(), DATA, BUILD, {}, {edition: 'ver1', known: KNOWN, lacks: ['ver2', 'vanilla', 'guest:ver3']});
  page.get('onlineToggle').onclick();
  const [, options] = page.get('netMain').html.match(/id="net-edition".*?>(.*?)<\/select>/s);
  assert.deepEqual([...options.matchAll(/value="(\w+)"/g)].map(([, key]) => key), ['ver1', 'ver3', 'ntsd']);
  assert.equal(page.get('netGuests').disabled, false);
  page.choose('net-edition', 'ntsd');
  assert.equal(page.get('netGuests').disabled, true);
});

// A host and others in a room without guests. What the engines say depends on who is along.
const party = (...others) => gathering({}, ...others);
async function gathering(...everybody) {
  const {Rooms} = await import(pathToFileURL(path.join(root, 'relay/rooms.mjs')));
  const rooms = new Rooms(), own = ({guests}) => BUILD.slice(0, 12) + (guests.length ? 'feed' : 'beef').padEnd(52, '0');
  rooms.stun = 18768;
  const open = ({files = {}, module = {}, ...loaded} = {}) =>
    pageOf(rooms, TOGETHER, own, module, {edition: 'ver3', known: KNOWN, exchange: files && exchangeOf(files), ...loaded});
  const pages = everybody.map(open);
  for (const [i, page] of pages.entries()) {
    page.get('onlineToggle').onclick();
    page.get('netName').value = ['房主', '客人', '朋友'][i];
    page.get('netCode').value = [...rooms.rooms.keys()][0] ?? '';
    page.get(i ? 'netJoin' : 'netCreate').onclick();
    while (!page.inside()) await page.settle();
  }
  const settle = async () => { for (let i = 0; i < 3; i++) for (const page of pages) await page.settle(); };
  await settle();
  const [state] = rooms.rooms.values();
  const builds = () => state.members.map(({build}) => build.slice(12, 16)).join(' ');
  return {rooms, state, pages, settle, builds, seats: () => state.members.map(({fighter, home}) => home ? [fighter, home] : [fighter])};
}

test('the host changes the guests, and everybody loads them', async () => {
  const {state, pages: [host, guest], settle, builds, seats} = await party({});
  assert.deepEqual([host.shown().guests, guest.shown().guests], [0, undefined], 'only the host can change them');
  assert.match(guest.get('netMain').html, /<select id="net-guests" aria-label="互联" disabled>.*?关闭.*?ntsd 角色/);
  guest.get('netReady').onclick();
  await settle();
  const ticketed = ticket(guest).ticket;

  host.choose('net-guests', 1);
  assert.match(host.get('netTitle').textContent, /正在载入/);
  await settle();
  assert.deepEqual([state.guests, builds(), state.members[1].ready], [['ntsd'], 'feed feed', false]);
  for (const page of [host, guest]) {
    assert.deepEqual(page.loaded.switched, [['ver3', 'ntsd']], 'once');
    assert.match(page.get('netTitle').textContent, /＋ 火影 NTSD · 准备区/);
    assert.match(page.get('netMain').html, /<optgroup label="火影 NTSD">/);
    const {guests, build} = ticket(page);
    assert.deepEqual([[...guests], build.slice(12, 16)], [['ntsd'], 'feed'], 'for when the page comes back');
  }
  assert.equal(ticket(guest).ticket, ticketed);
  assert.equal(guest.notice(), '房主改了互联，换好后请重新准备');
  assert.equal(host.notice(), '');

  // Who has chosen one of them gets another fighter when they go, and so does a computer. The others stay.
  guest.choose('net-fighter-1', SPAN + 38);
  host.get('netBot').onclick();
  await settle();
  host.choose('net-fighter-2', SPAN + 38);
  await settle();
  assert.deepEqual([seats(), state.config.bots.map(({home}) => home)], [[[FIGHTERS[0]], [38, 'ntsd']], ['ntsd']]);
  host.choose('net-guests', 0);
  await settle();
  assert.deepEqual([state.guests, builds(), seats()], [[], 'beef beef', [[FIGHTERS[0]], [FIGHTERS[0]]]]);
  assert.deepEqual(state.config.bots.map(({fighter, home}) => [fighter, home]), [[FIGHTERS[0], undefined]]);
  assert.equal(guest.get('netMain').html.includes('optgroup'), false);
  for (const page of [host, guest]) { page.get('netReady').onclick(); await settle(); }
  assert.equal(host.get('netStart').disabled, false);
});

test('whoever lacks the new guests gets them from the others, or waits for the host', async () => {
  const lacks = {missing: ['guest:ntsd']};
  const {state, pages: [host, guest], settle, builds} = await party({files: lacks, lacks: ['guest:ntsd']});
  const {exchange} = guest.loaded;
  guest.choose('net-fighter-1', FIGHTERS[1]);
  await settle();
  guest.get('onlineModal').close();
  host.choose('net-guests', 1);
  await settle();
  assert.match(guest.get('netMain').html, /房主改了互联，这个网站没有 火影 NTSD 的角色/);
  assert.equal(guest.get('onlineModal').open, true);
  assert.deepEqual([builds(), exchange.takes.length], ['feed beef', 0]);
  assert.match(host.get('netMain').html, /客人 还在取这个版本的文件/);

  // The host thinks better of it before the player has answered. What that answer starts is over.
  const late = guest.get('netFetch').onclick;
  host.choose('net-guests', 0);
  await settle();
  assert.match(guest.get('netTitle').textContent, /准备区/);
  assert.deepEqual([builds(), guest.loaded.switched], ['beef beef', []]);
  assert.equal(state.members[1].fighter, FIGHTERS[1], 'the fighter stays');

  host.choose('net-guests', 1);
  await settle();
  guest.get('netFetch').onclick();
  await settle();
  assert.match(guest.get('netTitle').textContent, /正在取文件/);
  assert.equal(guest.get('netFetchWhat').textContent, '正在取 火影 NTSD 的角色 的玩法数据');
  assert.equal(guest.get('netFetchLeft').textContent, '房间里现在没有人能传给你，会自动再试');
  assert.equal(exchange.takes.length, 1);
  exchange.takes[0].done();
  await settle();
  assert.deepEqual([builds(), guest.loaded.switched], ['feed feed', [['ver3', 'ntsd']]]);
  assert.equal(state.members[1].fighter, FIGHTERS[1]);
  assert.throws(late, 'the button is gone');
});

test('a page that cannot have the new guests stays in the room until they go', async () => {
  const {pages: [host, guest], settle, builds} = await party({known: {}});
  host.choose('net-guests', 1);
  await settle();
  assert.match(guest.get('netTitle').textContent, /不能一起玩/);
  assert.equal(guest.get('netFetchWhat').textContent, '当前网页不支持“火影 NTSD”的角色');
  assert.equal(builds(), 'feed beef');
  host.choose('net-guests', 0);
  await settle();
  assert.match(guest.get('netTitle').textContent, /准备区/);
  assert.equal(builds(), 'beef beef');
});

test('only the last change of the guests counts for a page that is slow', async () => {
  const {pages: [host, guest], settle, builds} = await party({});
  const held = [];
  guest.loaded.mounting = () => new Promise(done => held.push(done));
  for (const along of [1, 0, 1]) {
    host.choose('net-guests', along);
    await settle();
  }
  assert.equal(builds(), 'feed beef');
  for (const done of held) done();
  await settle();
  assert.equal(builds(), 'feed feed');
  assert.match(guest.get('netTitle').textContent, /＋ 火影 NTSD · 准备区/);
});

test('the guests stay as they were if the relay does not take the change or never hears of it', async () => {
  const {state, pages: [host, guest], settle, builds} = await party({});
  // Somebody with an older game has come in the meantime.
  let held;
  host.loaded.mounting = () => new Promise(done => { held = done; });
  host.choose('net-guests', 1);
  await settle();
  state.members[1].files = undefined;
  held();
  host.loaded.mounting = null;
  await settle();
  assert.deepEqual([state.guests, builds(), host.loaded.switched], [[], 'beef beef', [['ver3', 'ntsd'], ['ver3']]]);
  assert.match(host.notice(), /有人的游戏版本较旧/);
  assert.match(host.get('netTitle').textContent, /准备区/);
  state.members[1].files = true;
  guest.choose('net-team-1', 3);
  await settle();

  host.loaded.mounting = () => new Promise(done => { held = done; });
  host.get('onlineToggle').onclick();
  host.choose('net-guests', 1);
  await settle();
  host.cut();
  held();
  host.loaded.mounting = null;
  await host.redial();
  await settle();
  assert.deepEqual([state.guests, builds(), host.loaded.guests.length], [[], 'beef beef', 0]);
  assert.match(host.get('netTitle').textContent, /准备区/);
  assert.equal(guest.loaded.switched.length, 0);
});

test('the panel says why the guests cannot be changed', async () => {
  const {pages: [host, old]} = await party({files: null});
  assert.equal(host.shown().guests, undefined);
  assert.match(host.get('netMain').html, /netWhy">[^<]*有人的游戏版本较旧，不能在准备区改互联/);
  assert.equal(old.get('netMain').html.includes('net-guests'), false);
  const {pages: [alone]} = await party();
  alone.loaded.lacks = ['guest:ntsd'];
  alone.choose('net-difficulty', 0);
  alone.choose('net-mode', 1);
  assert.match(alone.get('netMain').html, /这个网站没有ntsd 角色的文件，房间里也没有人能给，不能打开互联/);
});

test('a host who lacks the guests gets them from somebody in the room first', async () => {
  const lacks = {files: {missing: ['guest:ntsd']}, lacks: ['guest:ntsd']};
  const {state, pages: [host, guest], settle, builds} = await gathering(lacks, {files: {share: () => ['ver3', 'guest:ntsd']}});
  const {exchange} = host.loaded;
  assert.equal(host.get('netMain').html.includes('不能打开互联'), false);

  // The host may think better of it, before and after having agreed.
  host.choose('net-guests', 1);
  await settle();
  assert.match(host.get('netMain').html, /<b>这个网站没有 火影 NTSD 的角色<\/b>[^]*>不打开了<[^]*>取文件</);
  host.get('netLeave').onclick();
  await settle();
  assert.match(host.get('netTitle').textContent, /准备区/);
  host.choose('net-guests', 1);
  await settle();
  host.get('netFetch').onclick();
  await settle();
  assert.match(host.get('netTitle').textContent, /正在取文件/);
  assert.equal(host.get('netFrom1').textContent, '可以传给你');
  host.get('netStay').onclick();
  await settle();
  exchange.takes[0].done();
  exchange.missing = ['guest:ntsd'];
  await settle();
  assert.match(host.get('netTitle').textContent, /准备区/);
  assert.deepEqual([state.guests, builds(), host.loaded.switched, state.members.length], [[], 'beef beef', [], 2]);

  // Nobody hears of it before the host has them. A line that breaks ends it as well.
  host.choose('net-guests', 1);
  await settle();
  host.cut();
  await host.redial();
  await settle();
  exchange.takes[1].done();
  exchange.missing = ['guest:ntsd'];
  await settle();
  assert.match(host.get('netTitle').textContent, /准备区/);
  assert.deepEqual([state.guests, builds(), guest.loaded.switched], [[], 'beef beef', []]);

  host.choose('net-guests', 1);
  await settle();
  exchange.takes[2].done();
  await settle();
  assert.deepEqual([state.guests, builds(), host.loaded.switched, guest.loaded.switched], [['ntsd'], 'feed feed', [['ver3', 'ntsd']], [['ver3', 'ntsd']]]);
  assert.match(host.get('netTitle').textContent, /准备区/);
  assert.match(host.get('netMain').html, /netLeft/);
});

test('files take the direct way between two pages as long as nobody plays', async () => {
  const gives = {files: {share: () => ['ver3', 'guest:ntsd']}}, able = {get module() { return rollbackOf().module; }};
  const {state, pages: [host, guest, old], settle} = await gathering({...gives, module: able.module},
    {files: {missing: ['guest:ntsd']}, lacks: ['guest:ntsd'], module: able.module}, {files: {missing: ['guest:ntsd']}});
  const [hosts] = host.nears, [guests] = guest.nears;
  assert.deepEqual([host.nears.length, guest.nears.length, old.nears.length], [1, 1, 0], 'the third cannot do it');
  assert.equal(guests.options.stun, 'stun:127.0.0.1:18768');
  assert.deepEqual([hosts.met, guests.met], [[[2], []], [[1], []]], 'nobody needs anything');

  // The one who needs something looks for a way, and the relay passes on what the two say.
  host.choose('net-guests', 1);
  await settle();
  assert.deepEqual(guests.met, [[1], []], 'nothing before the player has agreed');
  guest.get('netFetch').onclick();
  await settle();
  assert.deepEqual([hosts.met, guests.met], [[[2], []], [[1], [1]]]);
  guests.options.signal(1, 't0abc');
  hosts.options.signal(2, 'g0def');
  await settle();
  assert.deepEqual([hosts.heard, guests.heard, old.nears.length], [[[2, 't0abc']], [[1, 'g0def']], 0]);
  assert.equal(hosts.options.answer, host.loaded.exchange.answer);
  const {share} = host.loaded.exchange;
  assert.deepEqual([share, () => []].map(share => (host.loaded.exchange.share = share, hosts.options.gives())), [true, false]);
  host.loaded.exchange.share = share;

  const {exchange} = guest.loaded;
  assert.deepEqual(exchange.holders('guest:ntsd').map(({id, ask}) => [id, typeof ask]), [[1, 'undefined']]);
  assert.deepEqual([0, 2].map(i => guest.get('netFrom' + i).textContent), ['可以传给你', '']);
  guests.open = [1];
  guest.beat();
  assert.equal(guest.get('netFrom0').textContent, '直接传给你');
  exchange.holders('guest:ntsd')[0].ask({want: 'x'}, 'signal');
  assert.deepEqual(guests.asked, [[1, {want: 'x'}, 'signal']]);
  exchange.complete = false;
  exchange.takes[0].done();
  guest.loaded.getLoading = () => ({borrowed: {files: 9, bytes: 5e6}});
  await settle();
  assert.deepEqual(guests.met, [[1], [1]], 'the pictures still have to come');
  assert.match(guest.get('netLeft').textContent, /正在从房间里直接取图片和声音，还差 5.0 MB/);

  // Somebody leaves and comes back with the same number.
  const before = guests.again.length;
  host.cut();
  await settle();
  await host.redial();
  await settle();
  assert.deepEqual(guests.again.slice(before), [1]);
  assert.equal(guests.closed, false);

  // During a match the line is for that.
  state.members.forEach(member => { member.ready = true; });
  host.get('netStart').onclick();
  await settle();
  assert.deepEqual([hosts.closed, guests.closed], [true, true]);
  assert.equal(exchange.holders('guest:ntsd')[0].ask, undefined);
});
