// The window for online rooms with the real relay, over a line that only delivers when a test says so.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const {pathToFileURL} = require('node:url');
const vm = require('node:vm');

const root = path.join(__dirname, '..');
const source = ['assets.js', 'online.js'].map(name => fs.readFileSync(path.join(root, 'web', name), 'utf8')).join('\n');
const FIGHTERS = [1, 2, 6, 7];
const DATA = {characters: [], files: {}};
// What the engine says stands for itself and its game data.
const BUILD = '0100aa63e35d0000beef'.padEnd(64, '0');
const tick = () => new Promise(done => setImmediate(done));

// As much of a page as the window needs. Its contents come from what the script writes into `netMain`.
function pageOf(rooms, data = DATA, build = BUILD) {
  const elements = new Map();
  const element = (extra = {}) => Object.defineProperties({
    dataset: {}, textContent: '', value: '', classList: {toggle() {}, add() {}, remove() {}},
    querySelector: () => element(), focus() {}, showModal() { this.open = true; }, close() { this.open = false; },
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
      for (const [, attributes] of html.matchAll(/<(?:button|input) ([^>]*)>/g)) {
        const id = attributes.match(/id="([^"]+)"/)?.[1];
        if (!id) continue;
        elements.set(id, element({id, value: attributes.match(/value="([^"]*)"/)?.[1] ?? '', disabled: / disabled$/.test(attributes)}));
        this.ids.push(id);
      }
    },
    querySelectorAll(query) { return query === '[data-remove]' ? this.removes : this.selects; },
  });
  elements.set('netMain', main);
  for (const id of ['onlineToggle', 'onlineModal', 'netPing', 'netNotice', 'netTitle', 'netClose']) elements.set(id, element());

  const line = {up: [], down: []};
  class WebSocket {
    static OPEN = 1;
    constructor() {
      this.readyState = 1;
      this.peer = {send: message => line.down.push(JSON.stringify(message))};
      this.receive = message => rooms.receive(this.peer, JSON.parse(message));
      line.socket = this;
      setImmediate(() => this.onopen());
    }
    send(message) { line.up.push(message); }
    close() { this.readyState = 3; }
  }
  const window = {addEventListener() {}};
  const context = vm.createContext({
    window, WebSocket, URL, structuredClone, performance, TextEncoder, Date, JSON, setTimeout, clearTimeout, setInterval: () => 0, clearInterval() {},
    location: {protocol: 'http:', host: ''}, sessionStorage: {getItem: () => null, setItem() {}}, navigator: {},
    document: {hidden: false, getElementById: id => elements.get(id) ?? null, querySelectorAll: () => [], addEventListener() {}},
    Module: {
      _lf2_web_online_options: () => 0, _lf2_web_online_build: () => 1,
      UTF8ToString: text => text ? build : JSON.stringify({fighters: FIGHTERS, maps: [{id: 0}, {id: 2}, {id: 5}], stages: [0, 10]}),
    },
  });
  vm.runInContext(source, context);
  window.installOnline({
    game: {getEdition: () => 'vanilla', isReady: () => true, unlockAudio() {}, getState: () => ({scene: 0})},
    manifest: () => data, canvas: element(), escapeText: String, beforeOpen() {},
  });
  const get = id => elements.get(id) ?? assert.fail(`there is no ${id}`);
  return {
    get, line, notice: () => elements.get('netNotice').textContent,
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
  };
}

// A host and a guest in the same room, with nothing on the way.
async function room() {
  const {Rooms} = await import(pathToFileURL(path.join(root, 'relay/rooms.mjs')));
  const rooms = new Rooms(), host = pageOf(rooms), guest = pageOf(rooms);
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
  return {host, guest, state, seats, bots};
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
