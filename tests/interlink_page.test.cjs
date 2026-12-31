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
    ...['const GUESTS_OF = ', 'const guestLabel = ', 'let interlink = ', 'function interlinkProblem(', 'const guestsFor = ', 'function showInterlink(', 'function readInterlink(',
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

test('the other way round, the fighters of Kate come along', () => {
  const page = pageAt('?ed=ntsd');
  page.run('mount("ntsd")');
  assert.deepEqual([page.shown(), page.address()], [[false, 'false', false, '凯特角色'], '?ed=ntsd']);
  page.run('flip()');
  assert.deepEqual([page.shown(), page.address()], [[true, 'true', false, '凯特角色'], '?ed=ntsd&guest=ver3']);

  const again = pageAt(page.address());
  assert.equal(again.run('readInterlink("ver3", "ntsd")'), '');
  again.run('mount("ntsd")');
  assert.deepEqual([again.shown(), again.address()], [page.shown(), page.address()]);
  // The switch stays on for whoever comes along in the next edition.
  again.run('mount("ver3")');
  assert.deepEqual([again.shown(), again.address()], [[true, 'true', false, '火影角色'], '?ed=ver3&guest=ntsd']);
  assert.equal(pageAt('').run('readInterlink("ntsd", "ntsd")'), '不认识网址里的客方版本');
});

test('where there are no guests the switch is greyed out and says why', () => {
  for (const [edition, supported, reason] of [
    ['vanilla', true, '此版本不支持'], ['ver1', false, '引擎尚未支持'], ['ntsd', false, '引擎尚未支持'],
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
  page.run('flip(); mount("vanilla"); mount("ver1")');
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

test('a room can turn the switch, and the switch stays as it is without one', () => {
  const [method] = PAGE.match(/^    switchEdition\(.*?^    }/ms);
  for (const [before, given, after] of [
    [false, [['ntsd']], true], [true, [[]], false], [true, [], true], [false, [], false],
  ]) {
    const mounted = [], context = vm.createContext({mountEdition: edition => mounted.push(edition), given});
    vm.runInContext(`let interlink = ${before}; ({${method}}).switchEdition('ver2', ...given)`, context);
    assert.deepEqual([vm.runInContext('interlink', context), mounted], [after, ['ver2']]);
  }
  const page = pageAt('');
  assert.deepEqual(plain(page.run("['ver1', 'ver2', 'ver3', 'ntsd', 'vanilla'].map(guestsFor)")), [['ntsd'], ['ntsd'], ['ntsd'], ['ver3'], []]);
  assert.deepEqual(plain(pageAt('', {supported: false}).run("guestsFor('ver1')")), []);
  assert.deepEqual(plain(page.run("['ver1', 'ver2', 'ver3', 'ntsd', 'vanilla'].map(key => guestLabel(key) ?? '')")),
    ['火影角色', '火影角色', '火影角色', '凯特角色', '']);
});

test('the window for rooms knows how the engine numbers fighters', () => {
  const [, given] = PAGE.match(/window\.installOnline\(\{\n(.*?)\n  \}\);/s);
  assert.match(given, /\bspan: GUEST_ID_SPAN\b/);
  assert.doesNotMatch(PAGE, /联机房间暂不支持互联/);
});
