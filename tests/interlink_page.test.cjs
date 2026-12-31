'use strict';
// The switch of the page that brings the fighters of another edition along, its address, and rooms. See docs/loading.md.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const read = file => fs.readFileSync(path.resolve(__dirname, '..', file), 'utf8');
const PAGE = read('web/index.html');
const plain = value => JSON.parse(JSON.stringify(value));

// Pieces of the page's script, by how they begin. Each goes on to the end of its block or line.
function piece(start) {
  const from = PAGE.indexOf('\n  ' + start) + 1;
  assert.ok(from, start);
  const line = PAGE.slice(from, PAGE.indexOf('\n', from));
  return /[{[(>]$/.test(line) ? PAGE.slice(from, PAGE.indexOf('\n  ', PAGE.slice(from).search(/\n  [}\]]/) + from) + 6) : line;
}

function pageAt(address, {supported = true} = {}) {
  const small = {textContent: ''}, button = {
    disabled: false, attributes: {}, classes: new Set(), querySelector: () => small,
    classList: {toggle(name, on) { on ? button.classes.add(name) : button.classes.delete(name); }},
    setAttribute(name, value) { this.attributes[name] = value; },
  };
  const location = {href: 'http://here/' + address};
  const context = vm.createContext({
    URL, location, Module: supported ? {_lf2_web_set_guests() {}} : {},
    document: {getElementById: id => id === 'btnInterlink' ? button : assert.fail(id)},
    history: {state: null, replaceState(state, title, url) { location.href = String(url); }},
  });
  vm.runInContext([
    'let activeEdition, activeManifest;',
    ...['const GUESTS_OF = ', 'let interlink = ', 'function interlinkProblem(', 'function showInterlink(', 'function readInterlink(',
      'let addressFollows = ', 'function showInterlinkInAddress(', 'const GUEST_ID_SPAN = ', 'const guestEditions = ', 'const roster = ',
      'const engineId = ', 'const keyOf = ', 'const homeOf = ', 'const plays = ', 'function visibleCharacter(',
      "document.getElementById('btnInterlink').onclick = "].map(piece),
    // What mountEdition() does with them.
    `function mount(edition) { activeEdition = edition; interlink &&= !interlinkProblem(); showInterlink(); showInterlinkInAddress(); }
     const mountEdition = async edition => mount(edition);
     const flip = () => { document.getElementById('btnInterlink').onclick(); };`,
  ].join('\n'), context);
  const run = code => vm.runInContext(code, context);
  return {
    run, button, address: () => location.href.slice('http://here/'.length),
    shown: () => [button.classes.has('active'), button.attributes['aria-pressed'], button.disabled, small.textContent],
  };
}

test('the switch is off at first and leaves the address alone', () => {
  for (const address of ['', '?ed=ver3', '?seed=7&theme=dark']) {
    const page = pageAt(address);
    assert.equal(page.run('readInterlink(new URL(location.href).searchParams.get("guest"), "ver3") ?? ""'), '');
    page.run('mount("ver3")');
    assert.deepEqual(page.shown(), [false, 'false', false, '火影角色']);
    page.run('mount("ntsd"); mount("vanilla")');
    assert.equal(page.address(), address);
  }
});

test('the address follows the switch, and the switch the address', () => {
  const page = pageAt('?seed=7');
  page.run('mount("ver1"); flip()');
  assert.deepEqual(page.shown(), [true, 'true', false, '火影角色']);
  assert.equal(page.address(), '?seed=7&ed=ver1&guest=ntsd');
  page.run('mount("ver3")'); // The other modes of the same game keep the guests.
  assert.equal(page.address(), '?seed=7&ed=ver3&guest=ntsd');

  const again = pageAt(page.address());
  assert.equal(again.run('readInterlink("ntsd", "ver3")'), '');
  again.run('mount("ver3")');
  assert.deepEqual([again.shown(), again.address()], [[true, 'true', false, '火影角色'], page.address()]);
  again.run('flip()');
  assert.deepEqual([again.shown()[0], again.address()], [false, '?seed=7&ed=ver3']);
  again.run('mount("ver2")'); // An address that names an edition has to name the right one.
  assert.equal(again.address(), '?seed=7&ed=ver2');
});

test('a page that could not start with guests can go on without them', () => {
  const page = pageAt('?ed=ver3&guest=ntsd');
  page.run('readInterlink("ntsd", "ver3"); activeEdition = "ver3"; showInterlink()'); // The game has not begun.
  assert.deepEqual(page.shown(), [true, 'true', false, '火影角色']);
  page.run('flip()');
  assert.deepEqual([page.shown()[0], page.address()], [false, '?ed=ver3']);
});

test('where there are no guests the switch is greyed out and says why', () => {
  for (const [edition, supported, reason] of [
    ['ntsd', true, '稍后提供'], ['vanilla', true, '此版本不支持'], ['ver1', false, '引擎尚未支持'], ['ntsd', false, '稍后提供'],
  ]) {
    const page = pageAt(`?ed=${edition}&guest=ntsd`, {supported});
    assert.equal(page.run(`readInterlink("ntsd", "${edition}")`), reason);
    page.run(`mount("${edition}")`);
    assert.deepEqual([page.shown(), page.address()], [[false, 'false', true, reason], `?ed=${edition}`]);
  }
  const page = pageAt('?ed=ver1&guest=ver3');
  assert.equal(page.run('readInterlink("ver3", "ver1")'), '不认识网址里的客方版本');
  page.run('mount("ver1")');
  assert.deepEqual(page.shown(), [false, 'false', false, '火影角色']);
  // Changing to an edition that cannot have guests turns it off for good.
  page.run('flip(); mount("ntsd"); mount("ver1")');
  assert.deepEqual([page.shown()[0], page.address()], [false, '?ed=ver1']);
});

test('fighters with the same number are told apart by their edition', () => {
  const page = pageAt('');
  page.run(`activeEdition = 'ver3'; activeManifest = {
    characters: [{id: 0}, {id: 33, name: 'host'}, {id: 38, name: 'Hisana'}],
    guests: [{edition: 'ntsd', characters: [{id: 33, key: 'ntsd:33'}, {id: 38, key: 'ntsd:38', name: 'Guest'}]}],
  };`);
  assert.deepEqual(plain(page.run('roster().filter(visibleCharacter).map(keyOf)')), ['ver3:33', 'ver3:38', 'ntsd:38']);
  assert.deepEqual(plain(page.run('guestEditions()')), ['ntsd']);
  // The numbers in what the engine tells are its own.
  const span = Number(read('crates/lf2-core/src/constants.rs').match(/GUEST_ID_SPAN: u32 = ([\d_]+)/)[1].replaceAll('_', ''));
  const who = player => plain(page.run(`roster().filter(c => plays(${JSON.stringify(player)}, c)).map(keyOf)`));
  assert.deepEqual(who({charId: 38}), ['ver3:38']);
  assert.deepEqual(who({charId: span + 38}), ['ntsd:38']);
  assert.deepEqual(who({charId: span + 38, isRandom: true}), []);
  assert.deepEqual(who({charId: -1}), []);
  page.run('activeManifest = null');
  assert.deepEqual(plain(page.run('[roster(), guestEditions()]')), [[], []]);
});

test('a match does not wait for the music of guests either', () => {
  const window = {};
  vm.runInNewContext(read('web/assets.js'), {window});
  const paths = ['guest/ver3/sprite/a.bmp', 'guest/ver3/data/m_1.wav', 'guest/ver3/data/001.wav', 'data/m_1.wav'];
  assert.deepEqual(plain(window.openingFiles([{kind: 'object', paths}])), [paths[0], paths[2]]);
});

// The window for rooms, as far as it matters before the relay is asked. `lines` are the connections it has opened.
function rooms(closed, resume = null) {
  const elements = new Map(), lines = [], editions = [];
  const byId = id => elements.get(id) ?? elements.set(id, {
    dataset: {}, value: '', textContent: '', classList: {toggle() {}}, querySelector: () => ({}), querySelectorAll: () => [],
    focus() {}, showModal() { this.open = true; }, close() { this.open = false; },
  }).get(id);
  class WebSocket {
    static OPEN = 1;
    readyState = 1;
    sent = [];
    constructor() { lines.push(this); }
    send(message) { this.sent.push(JSON.parse(message).type); }
    close() {}
  }
  const window = {addEventListener() {}};
  vm.runInNewContext(read('web/online.js'), {
    window, WebSocket, URL, performance, setTimeout, clearTimeout, clearInterval() {}, setInterval() {},
    location: {protocol: 'http:', host: ''}, Module: {},
    sessionStorage: {getItem: key => key.endsWith('resume') ? JSON.stringify(resume) : null, setItem() {}},
    document: {getElementById: byId, querySelectorAll: () => [], addEventListener() {}},
  });
  const network = window.installOnline({
    game: {getEdition: () => 'ver1', isReady: () => true, unlockAudio() {}, switchEdition: async edition => { editions.push(edition); }},
    manifest: () => ({}), canvas: byId('canvas'), escapeText: String, beforeOpen() {}, gather() {}, closed,
  });
  const open = () => byId('onlineToggle').onclick();
  const enter = button => {
    open();
    Object.assign(byId('net-edition'), {value: 'ver2'});
    byId('netName').value = '某人';
    byId('netCode').value = '123456';
    byId(button).onclick();
  };
  return {network, open, enter, lines, editions, notice: () => [byId('netNotice').textContent, byId('netNotice').dataset.error]};
}

test('no room is made or joined with guests around', async () => {
  let reason = '先关掉互联';
  const page = rooms(() => reason);
  page.open();
  assert.deepEqual(page.notice(), [reason, 'true']);
  for (const button of ['netCreate', 'netJoin']) {
    page.enter(button);
    assert.deepEqual([page.notice(), page.lines.length], [[reason, 'true'], 0], button);
  }
  reason = '';
  page.enter('netCreate');
  assert.equal(page.lines.length, 1);

  // A page that comes back to its room with guests in the address does not take them along.
  const back = rooms(() => '先关掉互联', {ticket: 't', edition: 'ver3'});
  back.network.ready();
  back.lines[0].onopen();
  await new Promise(done => setImmediate(done));
  assert.deepEqual([back.notice(), back.editions], [['先关掉互联', 'true'], []]);
  assert.ok(!back.lines[0].sent.includes('resume'));
});

test('the page tells rooms about its guests', () => {
  const [, given] = PAGE.match(/window\.installOnline\(\{\n(.*?)\n  \}\);/s);
  const [, closed] = given.match(/closed: (.*),$/m);
  assert.match(vm.runInNewContext(`let interlink = true; (${closed})()`), /^联机房间暂不支持互联/);
  assert.equal(vm.runInNewContext(`let interlink = false; (${closed})()`), '');
});
