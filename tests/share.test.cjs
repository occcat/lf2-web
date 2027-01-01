'use strict';
// Game files that players in a room give to each other: what web/share.js takes, and what it gives. See docs/online.md.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const {createHash, webcrypto} = require('node:crypto');

const SOURCE = ['assets.js', 'share.js'].map(name => fs.readFileSync(path.resolve(__dirname, '../web', name), 'utf8')).join('\n');
const KB = 1024, MB = 1024 * KB;
const plain = value => JSON.parse(JSON.stringify(value));
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');

// What the scripts define. A second in there takes ten milliseconds here.
function load() {
  const window = {};
  vm.runInNewContext(SOURCE, {
    window, AbortController, AbortSignal, Blob, DataView, Date, URL, Uint8Array, clearTimeout,
    performance: {now: () => performance.now() * 100}, setTimeout: (call, time) => setTimeout(call, time / 100),
  });
  return window;
}
const {createTaker, filesAddress, lends, readGiven} = load();

// An edition as it lies on a site, and its files by their digest. Each of `sizes` is the path of a file and its length.
function site(edition, sizes, {paths = Object.keys(sizes), family = {ntsd: 'ntsd', vanilla: 'vanilla'}[edition] ?? 'kate', salt = ''} = {}) {
  const files = {}, contents = new Map();
  for (const [name, size] of Object.entries(sizes)) {
    const bytes = new Uint8Array(Buffer.alloc(size, name + salt + ' ')), digest = sha256(bytes);
    contents.set(digest, bytes.buffer);
    files[name] = {url: `cas/${digest.slice(0, 20)}-${digest.slice(0, 8)}.${name.split('.').pop()}.zst`, size: size * 2, compressedSize: size, codec: 'zstd-bmp', sha256: digest};
  }
  const character = {id: 1, name: 'Davis', nameZh: '戴维斯', head: 'sprite/a.bmp', featured: false, secret: false,
    moves: [{input: 'D>A', condition: '', skill: 'Ball', raw: 'hit_Fa', frame: 240, mp: 75, cost: '', note: '', also: ['walking']}]};
  return {contents, guests: {edition, family, paths},
    manifest: {edition, family, compression: 'zstd', characters: [character], files, bgm: {1: 'bgm/1.opus'}, silentBgm: []}};
}
const SMALL = {'data/data.txt': 300, 'data/davis.dat': 500, 'sprite/a.bmp': 700, 'sprite/b.bmp': 900};
const readOf = (given, of = given.manifest.edition) => readGiven(of, JSON.stringify(given.manifest), JSON.stringify(given.guests));

function record(bytes, name = sha256(new Uint8Array(bytes)), length = bytes.byteLength) {
  const head = Buffer.alloc(36);
  head.write(name, 'hex');
  head.writeUInt32BE(length, 32);
  return Buffer.concat([head, Buffer.from(bytes)]);
}
const tick = () => new Promise(setImmediate);
const caught = promise => promise.then(() => assert.fail('no error'), error => error);

test('the relay passes files on next to the way in for its messages', () => {
  assert.deepEqual(['ws://host:8770/ws', 'wss://host/', 'wss://host/relay/ws?x=1', 'ws://127.0.0.1:8770'].map(filesAddress),
    ['http://host:8770/files', 'https://host/files', 'https://host/relay/files', 'http://127.0.0.1:8770/files']);
  assert.deepEqual([lends(['ver3'], 'ver3'), lends(['ver3'], 'guest:ver3'), lends(['guest:ver3'], 'ver3'), lends(undefined, 'ver3')],
    [true, true, false, false]);
});

test('a list from somebody else is taken with names of our own and without anything unknown', () => {
  const given = site('ver3', SMALL, {paths: ['data/data.txt', 'sprite/a.bmp']});
  given.manifest.files['sprite/b.bmp'].url = 'https://elsewhere/spy.bmp';
  given.manifest.files['sprite/a.bmp'].codec = 'raw';
  given.manifest.characters[0].onclick = 'x';
  const {manifest, paths} = plain(readOf(given));
  assert.deepEqual(Object.keys(manifest).sort(), ['borrowed', 'characters', 'edition', 'family', 'files']);
  for (const [name, {url, codec, borrowed, size, compressedSize}] of Object.entries(manifest.files)) {
    const {sha256} = given.manifest.files[name];
    assert.equal(url, `cas/${sha256}.${name.split('.').pop()}${codec === 'raw' ? '' : '.zst'}`);
    assert.deepEqual([borrowed, size, compressedSize], [true, SMALL[name] * 2, SMALL[name]]);
  }
  assert.deepEqual(Object.keys(manifest.characters[0]), ['id', 'name', 'nameZh', 'head', 'featured', 'secret', 'moves']);
  assert.deepEqual(manifest.characters[0].moves[0].also, ['walking']);
  assert.deepEqual(paths, given.guests.paths);
  // Of a guest, only what it needs for that, whatever the other side sends.
  assert.deepEqual(Object.keys(readOf(given, 'guest:ver3').manifest.files), given.guests.paths);
});

test('a list with anything wrong in it is not taken at all', () => {
  const wrong = {
    'another edition': ({manifest}) => { manifest.edition = 'ver2'; },
    'another family': ({manifest}) => { manifest.family = 'ntsd'; },
    'the guests of another edition': ({guests}) => { guests.edition = 'ver2'; },
    'no files': ({manifest}) => { manifest.files = null; },
    'nothing to begin with': ({manifest, guests}) => { delete manifest.files['data/data.txt']; guests.paths.shift(); },
    'a guest with a file that is not there': ({guests}) => { guests.paths.push('sprite/c.bmp'); },
    'paths that are none': ({guests}) => { guests.paths = 'data/data.txt'; },
    'a path that is no text': ({guests}) => { guests.paths.push(['sprite/a.bmp']); },
    'a path that cannot be text': ({guests}) => { guests.paths.push({toString: 1, valueOf: 1}); },
    'no characters': ({manifest}) => { delete manifest.characters; },
    'a character twice': ({manifest}) => { manifest.characters.push(manifest.characters[0]); },
    'a number that is text': ({manifest}) => { manifest.characters[0].id = '"><img>'; },
    'a name that is none': ({manifest}) => { manifest.characters[0].name = {}; },
    'a name without end': ({manifest}) => { manifest.characters[0].name = 'x'.repeat(201); },
    'a move that is none': ({manifest}) => { manifest.characters[0].moves = [null]; },
    'a cost that is text': ({manifest}) => { manifest.characters[0].moves[0].mp = '<b>'; },
    'too many files': ({manifest}) => { for (let i = 0; i < 4100; i++) manifest.files[`sprite/${i}.bmp`] = manifest.files['sprite/a.bmp']; },
  };
  const file = {
    size: [-1, 1.5, '700', 16 * MB + 1, null], compressedSize: [0, 1e6, '700'], codec: [7, undefined], sha256: ['', 'A'.repeat(64), 'a'.repeat(63), 7, ['a'.repeat(64)], {toString: 1, valueOf: 1}],
  };
  for (const [key, values] of Object.entries(file)) {
    for (const value of values) wrong[`${key} ${JSON.stringify(value)}`] = ({manifest}) => { manifest.files['sprite/b.bmp'][key] = value; };
  }
  for (const name of ['../a.bmp', 'sprite/../a.bmp', '/a.bmp', 'sprite//a.bmp', './a.bmp', 'Sprite/a.bmp', 'sprite\\a.bmp', 'c:/a.bmp', 'a\0.bmp', 'a\n.bmp',
    'guest/ntsd/a.bmp', 'a.exe', 'a.html', 'a.bmp.js', 'replay.lfr', 'bgm/1.opus', '', 'x'.repeat(200) + '.bmp'])
    wrong[`the path ${JSON.stringify(name.slice(0, 30))}`] = ({manifest}) => { manifest.files[name] = manifest.files['sprite/a.bmp']; };
  // Each of them is small enough, but not all together.
  const many = (size, compressedSize) => ({manifest}) => {
    for (let i = 0; i < 100; i++) manifest.files[`sprite/${i}.bmp`] = {...manifest.files['sprite/a.bmp'], size, compressedSize, sha256: sha256('' + i)};
  };
  Object.assign(wrong, {'more than memory': many(12 * MB, 10), 'more than a download': many(MB, MB)});
  wrong['one file in two sizes'] = ({manifest}) => { manifest.files['sprite/c.bmp'] = {...manifest.files['sprite/a.bmp'], compressedSize: 5}; };

  readOf(site('ver3', SMALL));
  for (const [what, spoil] of Object.entries(wrong)) {
    const given = site('ver3', SMALL);
    spoil(given);
    assert.throws(() => readOf(given), error => error.wrong && error.explained, what);
  }
  const {guests} = site('ver3', SMALL);
  for (const text of ['', 'null', '[]', '{', ' '.repeat(2 * MB) + '{}']) assert.throws(() => readGiven('ver3', text, JSON.stringify(guests)), {wrong: true});
  for (const key of ['__proto__', 'constructor']) {
    const given = site('ver3', SMALL);
    given.guests.paths.push(key);
    assert.throws(() => readOf(given), {wrong: true}, key);
  }
});

// Somebody who takes the files of `given`. `answer(request, n)` stands for the relay: what it gives is a Response, or the
// files for one. `log` has what was asked for, with the files by their paths.
function taking(given, answer, options = {}) {
  const {manifest} = readOf(given), log = [], signals = [];
  const pathOf = new Map(Object.entries(given.manifest.files).map(([name, {sha256}]) => [sha256, name]));
  const taker = createTaker({
    address: 'http://relay/files', pass: 'p4ss', most: () => MB, holders: () => [{id: 7, away: false}], flaw: () => 0,
    isExactly: async (digest, bytes) => sha256(new Uint8Array(bytes)) === digest, ...options,
    async fetch(url, {method, body, signal, headers}) {
      assert.deepEqual([url, method, headers.Authorization], ['http://relay/files/want', 'POST', 'Bearer p4ss']);
      const request = JSON.parse(body);
      log.push({...request, ...request.sha && {sha: request.sha.map(digest => pathOf.get(digest))}});
      signals.push(signal);
      const result = await answer(request, log.length);
      signal.throwIfAborted();
      return result instanceof Response ? result : blobs(result);
    },
  });
  const file = (name, hurry, signal) => taker.file({of: manifest.edition, path: name, info: manifest.files[name], hurry}, signal);
  const has = request => request.sha.map(digest => given.contents.get(digest));
  return {taker, log, signals, manifest, file, has};
}
const blobs = (list, from = 7) => new Response(Buffer.concat(list.map(bytes => record(bytes))), {headers: {'X-From': from}});
const refusal = (status, error, headers) => new Response(JSON.stringify({error}), {status, headers});
// The same bytes, a few at a time. Breaks off after `until` of them.
const dribble = (bytes, step, until = Infinity, from = 7) => new Response(new ReadableStream({
  async start(stream) {
    for (let at = 0; at < bytes.length && at < until; at += step) {
      stream.enqueue(new Uint8Array(bytes.subarray(at, Math.min(at + step, until))));
      await tick();
    }
    if (until < bytes.length) stream.error(new Error('the line broke'));
    else stream.close();
  },
}), {headers: {'X-From': from}});

test('files that are wanted at the same time come in one answer, in pieces of any length', async () => {
  const given = site('ver3', SMALL);
  const {log, file, has} = taking(given, request => dribble(Buffer.concat(has(request).map(bytes => record(bytes))), 37));
  const names = Object.keys(SMALL);
  const contents = await Promise.all(names.map(name => file(name, true)));
  assert.deepEqual(log, [{want: 'blobs', of: 'ver3', sha: names}]);
  contents.forEach((bytes, i) => assert.equal(sha256(new Uint8Array(bytes)), given.manifest.files[names[i]].sha256));
});

test('an answer has as much as comes in a moment, and not more than it may', async () => {
  const sizes = {'data/data.txt': 10, ...Object.fromEntries(Array.from({length: 40}, (_, i) => [`sprite/${i}.bmp`, 60 * KB])), 'sprite/large.bmp': 2 * MB};
  const given = site('ver3', sizes);
  let most = MB;
  const {log, file, has} = taking(given, async request => {
    if (log.length === 2) most = 100 * KB; // A match begins.
    return has(request);
  }, {most: () => most});
  await Promise.all(Object.keys(sizes).map(name => file(name)));
  const bytes = log.map(({sha}) => sha.reduce((sum, name) => sum + sizes[name], 0));
  assert.ok(bytes[0] <= 256 * KB && bytes[0] > 180 * KB, 'nothing is known about the line yet');
  for (const [i, sum] of bytes.entries()) if (i > 1) assert.ok(sum <= 100 * KB || log[i].sha.length === 1, String(sum));
  assert.deepEqual(log.at(-1).sha, ['sprite/large.bmp'], 'what is too large for that comes alone');

  const many = Object.fromEntries(Array.from({length: 300}, (_, i) => [`sprite/${i}.bmp`, 10 + i]));
  const other = taking(site('ver3', {'data/data.txt': 10, ...many}), request => other.has(request));
  await Promise.all(Object.keys(many).map(name => other.file(name)));
  assert.deepEqual(other.log.map(({sha}) => sha.length), [256, 44]);
});

test('what is urgent does not wait, and what has come before it stays', async () => {
  const sizes = {...SMALL, 'sprite/c.bmp': 1000, 'sprite/d.bmp': 1100};
  const given = site('ver3', sizes);
  const {log, signals, file, has} = taking(given, async request => {
    if (log.length > 1) return has(request);
    const [first] = has(request);
    return new Response(new ReadableStream({
      start(stream) {
        stream.enqueue(new Uint8Array(record(first)));
        signals[0].addEventListener('abort', () => stream.error(signals[0].reason));
      },
    }));
  });
  const later = ['sprite/a.bmp', 'sprite/b.bmp', 'sprite/c.bmp'].map(name => file(name));
  await later[0];
  assert.equal(signals[0].aborted, false);
  const urgent = [file('data/davis.dat', true), file('sprite/c.bmp', true)];
  assert.equal(signals[0].aborted, true);
  await Promise.all([...later, ...urgent]);
  assert.deepEqual(log.map(({sha}) => sha), [['sprite/a.bmp', 'sprite/b.bmp', 'sprite/c.bmp'], ['sprite/c.bmp', 'data/davis.dat'], ['sprite/b.bmp']]);
});

test('a file that is on its way is not asked for again when somebody needs it', async () => {
  let go;
  const {taker, log, signals, file, manifest, has} = taking(site('ver3', SMALL), async request => {
    await new Promise(done => { go = done; });
    return has(request);
  });
  const both = [file('sprite/a.bmp'), file('sprite/a.bmp')];
  while (!go) await tick();
  taker.hasten(manifest.files['sprite/a.bmp']);
  taker.hasten(manifest.files['sprite/b.bmp']); // Nobody has asked for this one.
  go();
  assert.equal(await both[0], await both[1]);
  assert.deepEqual([log.length, signals[0].aborted], [1, false]);
});

test('whoever gives something else is not asked for it again', async () => {
  const given = site('ver3', SMALL), other = new Uint8Array(700).buffer;
  const made = {id: 7, away: false}, honest = {id: 8, away: false};
  const {log, file, has} = taking(given, request => request.except?.includes(7) ? blobs(has(request), 8) : new Response(Buffer.concat([
    ...has({sha: request.sha.slice(0, 1)}).map(bytes => record(bytes)), // The first is fine. The second has the right name and length.
    ...request.sha.length > 1 ? [record(other, request.sha[1])] : [],
  ]), {headers: {'X-From': 7}}), {holders: () => [made, honest]});
  await Promise.all(['sprite/b.bmp', 'sprite/a.bmp', 'data/davis.dat'].map(name => file(name)));
  assert.deepEqual(log, [
    {want: 'blobs', of: 'ver3', sha: ['sprite/b.bmp', 'sprite/a.bmp', 'data/davis.dat']},
    {want: 'blobs', of: 'ver3', sha: ['sprite/a.bmp', 'data/davis.dat'], except: [7]},
  ]);

  // Somebody who sends what nobody has asked for, or more than there should be, is not listened to any further.
  for (const spoiled of [record(other), record(other, given.manifest.files['sprite/a.bmp'].sha256, 2 ** 32 - 1)]) {
    const {log, file, has} = taking(given, request => request.except ? blobs(has(request), 8) : new Response(spoiled, {headers: {'X-From': 7}}));
    await file('sprite/a.bmp');
    assert.deepEqual(log.map(({except}) => except), [undefined, [7]]);
  }
});

test('files come from somebody near if there is a way, and else through the relay', async () => {
  const given = site('ver3', SMALL), asked = [];
  let answer = request => blobs(has(request));
  const near = {id: 8, away: false, async ask(request, signal) {
    assert.ok(signal instanceof AbortSignal);
    asked.push(request.sha?.length ?? request.want);
    return answer(request);
  }};
  let there = [{id: 7, away: false}, near];
  const {taker, log, file, has} = taking(given, request => request.sha ? has(request) : new Response(JSON.stringify(given[{manifest: 'manifest', guests: 'guests'}[request.want]]), {headers: {'X-From': 7}}),
    {holders: () => there});
  await Promise.all([file('sprite/a.bmp'), file('sprite/b.bmp')]);
  assert.deepEqual([asked, log], [[2], []]);

  // It breaks before or in the middle. What has come by then stays.
  answer = () => { throw new Error('closed'); };
  await file('data/davis.dat');
  assert.deepEqual([asked.length, log.map(({sha}) => sha)], [2, [['data/davis.dat']]]);
  answer = request => {
    near.ask = null;
    const [first, second] = has(request).map(bytes => record(bytes));
    return dribble(Buffer.concat([first, second]), 50, first.length + 60);
  };
  log.length = 0;
  await Promise.all([file('sprite/a.bmp'), file('sprite/b.bmp')]);
  assert.deepEqual(log.map(({sha}) => sha), [['sprite/b.bmp']]);

  // Who has nothing for a moment is not struck off, neither here nor at the relay.
  near.ask = async () => new Response('', {headers: {'Content-Length': 0}});
  log.length = 0;
  await file('sprite/a.bmp');
  assert.deepEqual(log.map(({sha, except}) => [sha, except]), [[['sprite/a.bmp'], undefined]]);

  // After every answer that breaks off the relay has its turn.
  asked.length = log.length = 0;
  near.ask = async request => {
    asked.push(request.want);
    return blobs([new Uint8Array(3)]).arrayBuffer().then(buffer => new Response(buffer.slice(0, 3)));
  };
  for (let i = 0; i < 3; i++) await file('data/davis.dat');
  assert.deepEqual([asked.length, log.length], [3, 3]);

  // A list that is too long is not read.
  let stopped = false;
  near.ask = async ({want}) => new Response(new ReadableStream({cancel() { stopped = true; }}), {headers: {'Content-Length': 1e9}});
  assert.equal((await taker.list('ver3')).manifest.edition, 'ver3');
  assert.equal(stopped, true);

  // Both lists come from the same player, and whoever has given something wrong is not asked any more, in either way.
  near.ask = async ({want, sha}) => {
    asked.push(want);
    return sha ? blobs([new Uint8Array(700).buffer]) : new Response(want === 'guests' ? '{' : JSON.stringify(given.manifest));
  };
  asked.length = log.length = 0;
  assert.equal((await taker.list('ver3')).manifest.edition, 'ver3');
  assert.deepEqual([asked, log.map(({want, except}) => [want, except])], [['manifest', 'guests'], [['manifest', [8]], ['guests', [8]]]]);
  log.length = 0;
  await file('sprite/a.bmp');
  assert.deepEqual([asked.at(-1), log.map(({except}) => except)], ['blobs', [[8]]]);
});

test('a file that the engine cannot open is as good as none', async () => {
  const looked = [];
  const {file, has} = taking(site('ver3', SMALL), request => has(request), {flaw(name, bytes, size) {
    looked.push([name, bytes.byteLength, size]);
    return name === 'sprite/a.bmp' ? 3 : 0;
  }});
  const error = await caught(Promise.all([file('sprite/b.bmp'), file('sprite/a.bmp')]));
  assert.deepEqual([error.gone, error.unfit, error.explained], [true, true, true]);
  assert.deepEqual(looked, [['sprite/b.bmp', 900, 1800], ['sprite/a.bmp', 700, 1400]]);
});

test('the errors say whether it is worth to wait', async () => {
  const nobody = () => refusal(404, 'nobody'), given = site('ver3', SMALL);
  const of = async (answer, options) => {
    const {log, file} = taking(given, answer, options);
    const {gone, offline, message} = await caught(file('sprite/a.bmp'));
    return [!!gone, !!offline, log.length, message];
  };
  assert.deepEqual(await of(nobody, {holders: () => []}), [true, false, 1, '房间里没有人能给这些文件']);
  assert.deepEqual(await of(nobody, {holders: () => [{id: 7, away: true}]}), [false, true, 1, '能给文件的人暂时不在']);
  assert.deepEqual(await of(nobody), [false, false, 1, '房间里没有人能给这些文件'], 'whoever has it may not have got it from the site');
  assert.deepEqual(await of(() => { throw new TypeError('failed'); }), [false, true, 3, '联机服务没有回应取文件的请求']);
  assert.deepEqual(await of(() => refusal(429, 'hour', {'Retry-After': 1800})), [false, true, 1, '这个房间传的文件太多了']);
  assert.deepEqual(await of(() => refusal(401, 'pass')), [false, true, 1, '联机服务不让取文件（HTTP 401）']);
  // Everybody has given something else.
  assert.deepEqual((await of(request => request.except ? nobody() : blobs([new ArrayBuffer(700)])))
    .slice(0, 3), [true, false, 2]);
  assert.deepEqual((await of(() => blobs([], ''))).slice(0, 3), [true, false, 6], 'an answer without a number');

  // What can only be waited for is also there for the player to read, until something comes.
  let full = true;
  const {taker, file, has} = taking(given, request => full ? refusal(429, 'day', {'Retry-After': 1800}) : blobs(has(request)));
  assert.equal(taker.trouble(), '');
  await caught(file('sprite/a.bmp'));
  assert.equal(taker.trouble(), '这个房间传的文件太多了');
  full = false;
  await file('sprite/a.bmp');
  assert.equal(taker.trouble(), '');
});

test('a busy relay and a broken line only take time', async () => {
  const given = site('ver3', SMALL);
  const {log, file, has} = taking(given, (request, n) => {
    if (n === 1) return refusal(503, 'busy', {'Retry-After': 5});
    if (n === 2) return refusal(429, 'busy', {'Retry-After': 1});
    const bytes = Buffer.concat(has(request).map(content => record(content)));
    return n < 6 ? dribble(bytes, 100, n === 3 ? 1000 : 20) : dribble(bytes, 100);
  });
  const names = Object.keys(SMALL);
  await Promise.all(names.map(name => file(name)));
  assert.deepEqual(log.map(({sha}) => sha.length), [4, 4, 4, 2, 2, 2]);

  const broken = taking(given, request => dribble(record(broken.has(request)[0]), 10, 50));
  const {offline, message} = await caught(broken.file('sprite/a.bmp'));
  assert.deepEqual([offline, message, broken.log.length], [true, '文件传到一半断了', 4]);
});

test('nothing is asked for any more after leaving, or after the edition has been left', async () => {
  const given = site('ver3', SMALL), never = () => new Promise(() => {});
  const {taker, log, signals, file} = taking(given, never);
  const leaving = new AbortController();
  const [left, kept] = [file('sprite/a.bmp', false, leaving.signal), file('sprite/b.bmp')].map(caught);
  while (!log.length) await tick();
  leaving.abort(new Error('another edition'));
  assert.equal((await left).message, 'another edition');
  assert.equal(signals[0].aborted, false, 'there is somebody left who waits');
  taker.close();
  assert.equal((await kept).gone, true);
  assert.equal(signals[0].aborted, true);
  assert.equal((await caught(file('sprite/a.bmp'))).gone, true);
  assert.equal(log.length, 1);
});

test('a list that is wrong is asked for from somebody else', async () => {
  const given = site('ver3', SMALL);
  const answers = (good, from) => ({want}) => new Response(good ? JSON.stringify(given[want]) : '{"edition":"ver3"}', {headers: {'X-From': from}});
  const {taker, log} = taking(given, request => answers(request.except, request.except ? 8 : 7)(request));
  assert.deepEqual(plain(await taker.list('ver3')), plain(readOf(given)));
  assert.deepEqual(log.at(-1), {want: 'guests', of: 'ver3', except: [7]});
  const alone = taking(given, request => request.except ? refusal(404, 'nobody') : answers(false, 7)(request));
  assert.equal((await caught(alone.taker.list('ver3'))).gone, true);
  const nameless = taking(given, answers(false, ''));
  assert.equal((await caught(nameless.taker.list('ver3'))).wrong, true);

  // The two lists belong together, and so do not come from two players.
  const people = [7, 8, 9].map(id => ({id, away: false}));
  const shared = taking(given, request => request.want === 'guests' && !request.except.includes(7) ? refusal(404, 'nobody')
    : answers(true, [7, 8, 9].find(id => !request.except?.includes(id)))(request), {holders: () => people});
  assert.deepEqual(plain(await shared.taker.list('ver3')), plain(readOf(given)));
  assert.deepEqual(shared.log.map(({want, except}) => [want, except]),
    [['manifest', undefined], ['guests', [8, 9]], ['manifest', [7]], ['guests', [7, 9]]]);
});

// People in one room, each with a site of their own that has `sites`. The relay between them does what relay/files.mjs
// does when nothing is in the way.
async function roomOf(...people) {
  const asked = [], jobs = new Map(), members = [];
  async function relay(url, {method = 'GET', body, headers, signal} = {}) {
    signal?.throwIfAborted();
    const key = headers?.Authorization.slice(7), path = new URL(url).pathname;
    if (path === '/files') return new Response(JSON.stringify({files: 1, most: 8 * MB}));
    assert.equal(method, 'POST');
    const job = jobs.get(key);
    if (path === '/files/offer') return new Response(JSON.stringify(job.request));
    if (path === '/files/give') {
      job.give(body ? await new Response(body).arrayBuffer() : null);
      return new Response('{}');
    }
    const {except = [], ...request} = JSON.parse(body);
    const giver = members.find(({id, exchange}) => id !== Number(key) && !except.includes(id) && lends(exchange.share(), request.of));
    asked.push([Number(key), giver?.id, request.want, request.of, request.sha?.length]);
    if (!giver) return refusal(404, 'nobody');
    const answer = new Promise(give => jobs.set('job' + asked.length, {request, give}));
    giver.exchange.give('job' + asked.length);
    const bytes = await answer;
    return bytes ? new Response(bytes, {headers: {'X-From': giver.id}}) : refusal(404, 'nobody');
  }
  for (const [i, {sites = [], giving = true, engine = {canBorrow: () => true, checkGiven: () => 0}}] of people.entries()) {
    const window = load(), downloads = [], id = i + 1;
    const assets = window.createAssetCache({indexedDB: null, subtle: webcrypto.subtle});
    const borrowed = window.createBorrowed({indexedDB: null, assets});
    const exchange = window.createExchange({
      assets, borrowed, engine, linkOf: path => path,
      fetch: async (url, options) => {
        if (/^http/.test(url)) return relay(url, options);
        const [, folder, edition] = url.match(/^(manifests|guests)\/(\w+)\.json$/);
        const found = sites.find(({manifest}) => manifest.edition === edition);
        return found ? new Response(JSON.stringify(found[folder === 'guests' ? 'guests' : 'manifest']), {headers: {'Content-Type': 'application/json'}})
          : new Response('', {status: 404});
      },
      async download(path, {sha256}) {
        downloads.push(path);
        return sites.map(({contents}) => contents.get(sha256)).find(Boolean) ?? Promise.reject(new Error('HTTP 404'));
      },
    });
    await exchange.prepare('ws://relay/ws', giving);
    exchange.enter({pass: String(id), most: () => MB,
      holders: of => members.filter(other => other.id !== id && lends(other.exchange.share(), of)).map(({id}) => ({id, away: false}))});
    members.push({id, window, assets, borrowed, exchange, downloads});
  }
  return {members, asked};
}

test('somebody without an edition gets what the engine needs first, and the rest when it is needed', async () => {
  const ver3 = site('ver3', {...SMALL, 'bg/1/bg.dat': 400, 'replay/1.lfr': 90}, {paths: ['data/data.txt', 'sprite/a.bmp']});
  const {members: [giver, taker], asked} = await roomOf({sites: [ver3, site('ntsd', SMALL, {salt: 'n'})]}, {sites: [site('ver1', SMALL)]});
  assert.deepEqual([plain(giver.exchange.share()), plain(taker.exchange.share())], [['ver3', 'ntsd'], ['ver1']]);
  assert.deepEqual(plain(await taker.exchange.lacks('ver3', ['ntsd'])), ['ver3', 'guest:ntsd']);
  assert.deepEqual(plain(await taker.exchange.lacks('ver1', [])), []);

  const told = [];
  await taker.exchange.take(['ver3', 'guest:ntsd'], state => told.push(plain(state)));
  assert.deepEqual(told.filter(({here}) => !here), [
    {of: 'ver3', here: 0, total: 0}, {of: 'ver3', here: 0, total: 1200}, {of: 'guest:ntsd', here: 0, total: 0}, {of: 'guest:ntsd', here: 0, total: 800}]);
  assert.deepEqual([told[4], told.at(-1)], [{of: 'ver3', here: 1200, total: 1200}, {of: 'guest:ntsd', here: 800, total: 800}]);
  assert.deepEqual(asked, [[2, 1, 'manifest', 'ver3', undefined], [2, 1, 'guests', 'ver3', undefined], [2, 1, 'blobs', 'ver3', 3],
    [2, 1, 'manifest', 'guest:ntsd', undefined], [2, 1, 'guests', 'guest:ntsd', undefined], [2, 1, 'blobs', 'guest:ntsd', 2]]);
  assert.deepEqual(plain(await taker.exchange.lacks('ver3', ['ntsd'])), []);
  assert.deepEqual(plain(await taker.exchange.given('ver3', ['ntsd'])), ['ver3', 'guest:ntsd']);
  assert.deepEqual(plain(taker.exchange.share()), ['ver1'], 'a part of an edition is of no use to others');
  const stock = async () => Promise.all(['ver1', 'ver3', 'guest:ntsd', 'vanilla'].map(taker.exchange.stock));
  assert.deepEqual(await stock(), ['site', 'part', 'part', 'none']);
  assert.deepEqual(plain(await taker.exchange.lacks('ver3', ['ntsd'], true)), ['ver3', 'guest:ntsd'], 'not enough to play it elsewhere');
  assert.deepEqual([await taker.exchange.isGone('manifests/ver3.json'), await taker.exchange.isGone('guests/ntsd.json'),
    await taker.exchange.isGone('manifests/vanilla.json')], [true, true, false], 'of what nobody has given, the site has to be asked');

  // The page mounts it as if it came from the site. Recordings and music do not come along.
  const gone = async () => { throw Object.assign(new Error('HTTP 404'), {gone: true}); };
  const {files, borrowed} = await taker.window.loadManifest('ver3', ['ntsd'], gone, taker.exchange.lend);
  assert.equal(borrowed, true);
  assert.deepEqual(Object.keys(files).filter(name => !name.startsWith('guest/')).sort(), [...Object.keys(SMALL), 'bg/1/bg.dat'].sort());
  for (const [name, info] of Object.entries(files)) {
    const bytes = await taker.exchange.bring('ver3', name, info, true);
    assert.equal(sha256(new Uint8Array(bytes)), info.sha256);
  }
  assert.equal(asked.slice(6).reduce((sum, [, , , , files]) => sum + files, 0), 4, 'only what was not here yet');
  assert.deepEqual(plain(taker.exchange.share()), ['ver1', 'ver3', 'guest:ntsd']);
  assert.deepEqual(await stock(), ['site', 'whole', 'whole', 'none']);
  // What was given away has not been kept.
  assert.equal(giver.downloads.length, 9);
  await taker.exchange.take(['ver3']);
  assert.deepEqual([asked.length, giver.downloads.length], [12, 9], 'only the lists');
  await taker.exchange.forget();
  assert.deepEqual(await stock(), ['site', 'none', 'none', 'none']);
});

// All that is still to come of what the page has been lent, as the queue of the page asks for it.
async function rest(borrowed, exchange, of) {
  const edition = of.split(':').pop(), folder = of === edition ? '' : `guest/${edition}/`;
  for (const [name, info] of Object.entries(borrowed.versions(of)[0].manifest.files)) await exchange.bring(edition, folder + name, info);
}

test('another version from another room does not cost the one that is complete', async () => {
  const old = site('ntsd', SMALL, {salt: 'old'}), anew = site('ntsd', SMALL, {salt: 'new'});
  const {members: [first, taker]} = await roomOf({sites: [old]}, {});
  const {exchange, borrowed, window} = taker;
  const dataOf = of => exchange.lend(of)?.manifest.files['data/data.txt'].sha256;
  const [before, after] = [old, anew].map(({manifest}) => manifest.files['data/data.txt'].sha256);
  await exchange.take(['ntsd']);
  await rest(borrowed, exchange, 'ntsd');
  first.exchange.leave();
  exchange.leave();
  assert.deepEqual([await exchange.stock('ntsd'), dataOf('guest:ntsd')], ['whole', before]);

  // Here the other one is a guest. Its data are what the room needs, though some pictures are still to come.
  const enter = async () => {
    const own = window.createExchange({
      assets: taker.assets, borrowed, engine: {canBorrow: () => true, checkGiven: () => 0}, linkOf: path => path,
      fetch: async (url, {body} = {}) => {
        if (!/^http/.test(url)) return new Response('', {status: 404});
        if (/files$/.test(url)) return new Response('{"files":1}');
        const {want, sha} = JSON.parse(body), {contents, guests, manifest} = anew;
        return want === 'blobs' ? blobs(sha.map(name => contents.get(name)), 1) : new Response(JSON.stringify({guests, manifest}[want]), {headers: {'X-From': 1}});
      },
    });
    await own.prepare('ws://relay/ws', true);
    own.enter({pass: 'p', most: () => MB, holders: () => [{id: 1, away: false}]});
    return own;
  };
  const other = await enter(), lent = of => other.lend(of)?.manifest.files['data/data.txt'].sha256;
  await other.take(['guest:ntsd']);
  assert.deepEqual([lent('guest:ntsd'), other.isComplete('guest:ntsd')], [after, false]);
  assert.deepEqual(plain(other.share()), ['ntsd'], 'the whole one is still good enough for others');
  other.leave();
  assert.deepEqual([lent('guest:ntsd'), other.isComplete('guest:ntsd')], [before, true], 'elsewhere the rest does not come');

  // The whole edition as well, and the engine cannot use it. Then the one from before is back.
  const last = await enter();
  await last.take(['ntsd']);
  assert.deepEqual([last.lend('ntsd').manifest.files['data/data.txt'].sha256, plain(last.share())], [after, []]);
  await last.forget(['ntsd']);
  assert.deepEqual([last.lend('ntsd').manifest.files['data/data.txt'].sha256, last.isComplete('ntsd')], [before, true]);
  await last.take(['ntsd']);
  await rest(borrowed, last, 'ntsd');
  await last.tidy();
  last.leave();
  assert.deepEqual([last.lend('ntsd').manifest.files['data/data.txt'].sha256, borrowed.versions('ntsd').length], [after, 1]);
});

test('files go on from somebody who has them from somebody else', async () => {
  const ver3 = site('ver3', SMALL);
  const {members: [giver, second, third]} = await roomOf({sites: [ver3]}, {}, {});
  const all = async ({exchange, borrowed}) => {
    await exchange.take(['ver3']);
    await rest(borrowed, exchange, 'ver3');
  };
  await all(second);
  giver.exchange.leave();
  assert.deepEqual(plain(giver.exchange.share()), []);
  await all(third);
  assert.deepEqual(plain(third.exchange.share()), ['ver3']);
});

test('nobody gives anything without wanting to, and nothing that is not asked for the right way', async () => {
  const ver3 = site('ver3', SMALL, {paths: ['data/data.txt']});
  const {members: [giver, taker], asked} = await roomOf({sites: [ver3], giving: false}, {});
  assert.deepEqual(plain(giver.exchange.share()), []);
  assert.equal((await caught(taker.exchange.take(['ver3']))).gone, true);
  assert.deepEqual(asked, [[2, undefined, 'manifest', 'ver3', undefined]]);

  // A file that the site has lost is left out, and so is one that is not part of what is asked for.
  const lossy = site('ver3', SMALL, {paths: ['data/data.txt']});
  lossy.contents.delete(lossy.manifest.files['sprite/a.bmp'].sha256);
  const {members: [one]} = await roomOf({sites: [lossy]});
  const digest = name => lossy.manifest.files[name].sha256;
  const given = async request => {
    let body;
    const exchange = one.window.createExchange({
      assets: one.assets, borrowed: one.borrowed, engine: {}, linkOf: path => path,
      download: async (path, {sha256}) => lossy.contents.get(sha256) ?? Promise.reject(new Error('HTTP 404')),
      fetch: async (url, {body: sent} = {}) => {
        if (/files$/.test(url)) return new Response('{"files":1}');
        if (/offer$/.test(url)) return new Response(JSON.stringify(request));
        if (/give$/.test(url)) body = Buffer.from(await new Response(sent).arrayBuffer());
        return new Response(url.startsWith('guests') ? JSON.stringify(lossy.guests) : url.startsWith('manifests/ver3') ? JSON.stringify(lossy.manifest) : '',
          {status: /ver[12]|ntsd|vanilla/.test(url) ? 404 : 200});
      },
    });
    await exchange.prepare('ws://relay/ws', true);
    await exchange.give('x');
    return body;
  };
  const blobsOf = (of, ...names) => given({want: 'blobs', of, sha: names.map(digest)});
  assert.deepEqual(await blobsOf('ver3', 'sprite/b.bmp', 'sprite/a.bmp'), record(lossy.contents.get(digest('sprite/b.bmp'))));
  assert.equal((await blobsOf('ver2', 'sprite/b.bmp')).length, 0);
  const list = JSON.parse(await given({want: 'manifest', of: 'guest:ver3'}));
  assert.deepEqual([Object.keys(list.files), list.fileCount, list.totalBytes, list.compressedBytes, 'bgm' in list],
    [['data/data.txt'], 1, 600, 300, false]);
  assert.deepEqual(JSON.parse(await given({want: 'guests', of: 'guest:ver3'})), lossy.guests);
});

test('whoever asks a page directly gets what the relay would get, and no more', async () => {
  const sizes = {...SMALL, 'sprite/big1.bmp': 700 * KB, 'sprite/big2.bmp': 600 * KB, 'sprite/big3.bmp': 200 * KB, 'sprite/huge.bmp': 3 * MB};
  const ver3 = site('ver3', sizes, {paths: ['data/data.txt']}), digest = name => ver3.manifest.files[name].sha256;
  const {members: [giver, mean]} = await roomOf({sites: [ver3]}, {sites: [ver3], giving: false});
  const {answer} = giver.exchange, lengthOf = async (...request) => (await new Response(await answer(...request)).arrayBuffer()).byteLength;
  const blobsOf = (...names) => lengthOf({want: 'blobs', of: 'ver3', sha: names.map(digest)});
  assert.equal(JSON.parse(await answer({want: 'manifest', of: 'ver3', n: 1})).edition, 'ver3');
  assert.deepEqual(JSON.parse(await answer({want: 'guests', of: 'guest:ver3'})).paths, ['data/data.txt']);
  assert.equal(await blobsOf('sprite/a.bmp', 'data/davis.dat'), 1200 + 2 * 36);
  assert.equal(await blobsOf('sprite/big1.bmp', 'sprite/big3.bmp'), 900 * KB + 2 * 36);
  assert.equal(await blobsOf('sprite/big1.bmp', 'sprite/big2.bmp'), 700 * KB + 36, 'not everything at once');
  assert.equal(await blobsOf('sprite/huge.bmp', 'sprite/a.bmp'), 3 * MB + 36);

  const sha = [digest('sprite/a.bmp')];
  for (const request of [undefined, {}, {want: 'blobs', of: 'ver3'}, {want: 'blobs', of: 'ver3', sha: 'x'}, {want: 'blobs', of: 'ver3', sha: [...sha, ...sha]},
    {want: 'blobs', of: 'ver3', sha: Array.from({length: 257}, (_, i) => String(i))}, {want: 'blobs', of: 'ver3', sha: [null, {}]},
    {want: 'blobs', of: 'ntsd', sha}, {want: 'manifest', of: 'ver1'}, {want: 'manifest', of: ['ver3']}, {want: 'constructor', of: 'ver3'}])
    assert.equal(await lengthOf(request), 0, JSON.stringify(request));
  assert.equal(await mean.exchange.answer({want: 'manifest', of: 'ver3'}), '');
});

test('a page that cannot look at files says so', async () => {
  const {members: [old, blind]} = await roomOf({engine: {}}, {});
  assert.match(old.exchange.problem(), /引擎未更新/);
  assert.equal(blind.exchange.problem(), '');
  const window = load(), assets = window.createAssetCache({indexedDB: null, subtle: undefined});
  const exchange = window.createExchange({assets, borrowed: window.createBorrowed({indexedDB: null, assets}), engine: {canBorrow: () => true}});
  assert.match(exchange.problem(), /127\.0\.0\.1/);
});
