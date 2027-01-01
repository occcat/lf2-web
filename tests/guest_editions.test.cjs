'use strict';
// Fighters of one edition as guests in another: how the page gets their files. See docs/loading.md.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const read = file => fs.readFileSync(path.resolve(__dirname, '../web', file), 'utf8');
const ASSETS = read('assets.js');
const LOADER = read('lf2_loader.js');

const plain = value => JSON.parse(JSON.stringify(value));
const file = (name, size = 10) => ({url: 'cas/' + name, size: size * 2, compressedSize: size, codec: 'zstd', sha256: name});

// Two hosts and a guest. `shared` is the same picture in all of them, `001.wav` another sound in each.
const SITE = {
  'manifests/ver1.json': {
    edition: 'ver1', family: 'kate', fileCount: 5, bgm: {'bgm/title.wma': 'bgm/a.mp3'},
    characters: [{id: 38, name: 'Hisana', head: 'sprite/kate/hisana_f.bmp', moves: ['a']}],
    files: {
      'data/data.txt': file('hosttable.txt'), 'data/hisana.dat': file('hisana.dat'),
      'sprite/kate/hisana_f.bmp': file('hisana.bmp'), 'sprite/sys/spark.bmp': file('shared.bmp'), 'data/001.wav': file('host1.wav'),
    },
  },
  'manifests/ver3.json': {
    edition: 'ver3', family: 'kate', characters: [], files: {'data/data.txt': file('table3.txt')},
  },
  'manifests/ntsd.json': {
    edition: 'ntsd', family: 'ntsd', bgm: {'bgm/title.wma': 'bgm/b.mp3'},
    characters: [
      {id: 38, name: 'Sasuke', nameZh: '宇智波佐助', head: 'sprite/sys/sasuke_f.bmp', moves: ['b', 'c']},
      {id: 2, name: 'Naruto', head: '', moves: []},
    ],
    files: {
      'data/data.txt': file('table.txt'), 'chars/sasuke.dat': file('sasuke.dat'), 'bg/leaf/1.bmp': file('leaf.bmp'),
      'sprite/sys/sasuke_f.bmp': file('sasuke.bmp'), 'sprite/sys/spark.bmp': file('shared.bmp'), 'data/001.wav': file('guest1.wav'),
    },
  },
  'guests/ntsd.json': {
    edition: 'ntsd', family: 'ntsd',
    paths: ['data/data.txt', 'chars/sasuke.dat', 'sprite/sys/sasuke_f.bmp', 'sprite/sys/spark.bmp', 'data/001.wav', 'data/gone.wav'],
  },
};
const LENT = SITE['guests/ntsd.json'].paths.slice(0, 5).map(name => 'guest/ntsd/' + name);

function site() {
  const requests = [];
  return {
    requests,
    async get(name) {
      requests.push(name);
      if (!SITE[name]) throw new Error('HTTP 404 ' + name);
      return structuredClone(SITE[name]);
    },
  };
}

function page() {
  const window = {};
  vm.runInNewContext(ASSETS, {window, setTimeout, clearTimeout, setImmediate, AbortController, DOMException, Uint8Array, Date});
  return window;
}

test('without guests, the manifest is all that is asked for, and it stays as it is', async () => {
  const {requests, get} = site();
  const manifest = await page().loadManifest('ver1', [], get);
  assert.deepEqual(requests, ['manifests/ver1.json']);
  assert.deepEqual(plain(manifest), SITE['manifests/ver1.json']);
});

test('the files of a guest join those of the edition in a folder of their own', async () => {
  const {requests, get} = site();
  const manifest = plain(await page().loadManifest('ver1', ['ntsd'], get));
  assert.deepEqual(requests.sort(), ['guests/ntsd.json', 'manifests/ntsd.json', 'manifests/ver1.json']);

  const {files, guests, ...others} = manifest;
  const {files: own, ...before} = SITE['manifests/ver1.json'];
  assert.deepEqual(others, before, 'the music and the fighters are those of the edition');
  assert.deepEqual(Object.keys(files), [...Object.keys(own), ...LENT], 'neither arenas nor what the server does not have');
  for (const name of Object.keys(own)) assert.deepEqual(files[name], own[name]);
  assert.equal(files['guest/ntsd/data/001.wav'].url, 'cas/guest1.wav');
  assert.deepEqual(guests.map(({edition, family}) => [edition, family]), [['ntsd', 'ntsd']]);
  assert.deepEqual(Object.keys(guests[0].files), LENT);
});

test('a fighter of a guest is known by its edition and its number there', async () => {
  const manifest = await page().loadManifest('ver1', ['ntsd'], site().get);
  assert.deepEqual(plain(manifest.guests[0].characters), [
    {id: 38, name: 'Sasuke', nameZh: '宇智波佐助', head: 'guest/ntsd/sprite/sys/sasuke_f.bmp', moves: ['b', 'c'], key: 'ntsd:38'},
    {id: 2, name: 'Naruto', head: '', moves: [], key: 'ntsd:2'},
  ]);
  assert.ok(manifest.files[manifest.guests[0].characters[0].head]);
  assert.deepEqual(manifest.characters.map(({id, key}) => [id, key]), [[38, undefined]]);
});

test('a new link reaches a file wherever it is listed', async () => {
  const manifest = await page().loadManifest('ver1', ['ntsd'], site().get);
  for (const info of Object.values(manifest.files)) info.url += '?signed';
  for (const info of Object.values(manifest.guests[0].files)) assert.match(info.url, /^cas\/[\w.]+\?signed$/);
});

test('a guest without a list fails like a missing manifest', async () => {
  await assert.rejects(page().loadManifest('ver1', ['ver3'], site().get), /404 guests\/ver3\.json/);
});

// A site that lacks some of the files, and a player who has given editions.
function partly(lacking, others) {
  const asked = [];
  const get = async name => {
    if (lacking.includes(name)) throw Object.assign(new Error('HTTP 404 ' + name), {gone: true});
    return structuredClone(SITE[name]);
  };
  const lend = of => {
    asked.push(of);
    return others[of] ?? null;
  };
  return {asked, get, lend};
}
const borrowed = {
  edition: 'ntsd', family: 'ntsd', borrowed: true, characters: [{id: 5, name: 'Lee', head: '', moves: []}],
  files: {'data/data.txt': {...file('theirs.txt'), borrowed: true}},
};

test('what the site lacks is taken from what other players have given', async () => {
  const {asked, get, lend} = partly(['manifests/ver3.json', 'manifests/ntsd.json', 'guests/ntsd.json'], {
    'guest:ntsd': {manifest: borrowed, paths: ['data/data.txt']}, ver3: {manifest: {...SITE['manifests/ver3.json'], borrowed: true}, paths: []},
  });
  const mixed = await page().loadManifest('ver1', ['ntsd'], get, lend);
  assert.deepEqual(asked, ['guest:ntsd'], 'only what the site does not have');
  assert.equal(mixed.borrowed, undefined, 'the edition itself is that of the site');
  assert.equal(mixed.guests[0].borrowed, true);
  assert.equal(mixed.files['guest/ntsd/data/data.txt'].url, 'cas/theirs.txt');
  assert.equal(mixed.guests[0].characters[0].key, 'ntsd:5');
  assert.equal((await page().loadManifest('ver3', [], get, lend)).borrowed, true);
});

test('a manifest is never used with a list of files from somewhere else', async () => {
  const {get, lend} = partly(['guests/ntsd.json'], {'guest:ntsd': {manifest: borrowed, paths: ['data/data.txt']}});
  const {guests: [guest]} = await page().loadManifest('ver1', ['ntsd'], get, lend);
  assert.deepEqual(plain(guest.files), {'guest/ntsd/data/data.txt': borrowed.files['data/data.txt']});
});

test('an edition that nobody has given is missing, and a site that does not answer is no reason to look for it', async () => {
  const {get} = partly(['manifests/ver3.json'], {});
  await assert.rejects(page().loadManifest('ver3', [], get, () => null), /404/);
  const offline = async () => { throw Object.assign(new Error('no answer'), {offline: true}); };
  await assert.rejects(page().loadManifest('ver3', [], offline, () => assert.fail('asked')), /no answer/);
});

test('the data of the guests is there before the engine starts, and what they share comes once', async () => {
  const window = page();
  const {files} = await window.loadManifest('ver1', ['ntsd'], site().get);
  const brought = [], written = [];
  const finished = new Promise(done => {
    const queue = window.createAssetQueue({
      files: Object.entries(files), finished: done,
      bring: async (name, {url}) => { brought.push(url); return url; },
      write: (name, bytes) => written.push(name),
    });
    // As in mountEdition() of the page.
    queue.need(Object.keys(files).filter(name => /\.(dat|txt|lua)$/.test(name))).then(async () => {
      assert.deepEqual(written.sort(), ['data/data.txt', 'data/hisana.dat', 'guest/ntsd/chars/sasuke.dat', 'guest/ntsd/data/data.txt']);
      await queue.gather(['guest/ntsd/sprite/sys/sasuke_f.bmp']); // A match with him.
      assert.equal(written.at(-1), 'guest/ntsd/sprite/sys/sasuke_f.bmp');
      assert.equal(written.length, 5);
      queue.open([]);
    });
  });
  await finished;
  assert.deepEqual(written.sort(), Object.keys(files).sort());
  assert.equal(brought.length, new Set(brought).size);
  assert.equal(brought.length, Object.keys(files).length - 1);
});

// Just enough of IndexedDB. What it does when something goes wrong is up to tests/assets.test.cjs.
function database() {
  const stores = {files: new Map(), sizes: new Map(), editions: new Map()};
  const transaction = () => {
    const tx = {};
    let open = 0;
    const request = work => {
      const req = {};
      open++;
      setImmediate(() => {
        req.result = work();
        req.onsuccess?.();
        setImmediate(() => { if (!--open) tx.oncomplete(); });
      });
      return req;
    };
    tx.objectStore = name => ({
      get: key => request(() => stores[name].get(key)),
      getAll: () => request(() => [...stores[name].values()]),
      getAllKeys: () => request(() => [...stores[name].keys()]),
      put: (value, key) => request(() => stores[name].set(key ?? value.edition, value)),
      delete: key => request(() => stores[name].delete(key)),
    });
    return tx;
  };
  const indexedDB = {
    open() {
      const request = {result: {transaction}};
      setImmediate(() => request.onsuccess());
      return request;
    },
  };
  return {indexedDB, kept: () => [...stores.files.keys()].sort(), listed: () => [...stores.editions.keys()].sort()};
}

test('the files of a guest are kept while it plays along, and for the next time', async () => {
  const window = page();
  const disk = database();
  const downloaded = [];
  // Plays one edition until everything has come, in a page that has just been opened.
  async function play(edition, guests) {
    const cache = window.createAssetCache({indexedDB: disk.indexedDB, storage: {persisted: async () => true}});
    const manifest = await window.loadManifest(edition, guests, site().get);
    const urls = Object.values(manifest.files).map(({url}) => url);
    await cache.begin(edition, urls, manifest.guests);
    downloaded.length = 0;
    await Promise.all(urls.map(url => cache.load(url, async () => {
      downloaded.push(window.assetName(url));
      return new ArrayBuffer(8);
    })));
    await cache.settle();
  }
  const own = ['hisana.bmp', 'hisana.dat', 'host1.wav', 'hosttable.txt', 'shared.bmp'];
  const lent = ['guest1.wav', 'sasuke.bmp', 'sasuke.dat', 'table.txt'];

  await play('ver1', []);
  assert.deepEqual(disk.listed(), ['ver1']);
  assert.deepEqual(disk.kept(), own);

  await play('ver1', ['ntsd']);
  assert.deepEqual(downloaded.sort(), lent, 'only what the edition does not have itself');
  assert.deepEqual(disk.kept(), [...own, ...lent].sort());
  assert.deepEqual(disk.listed(), ['guest/ntsd', 'ver1']);

  await play('ver1', []);
  assert.deepEqual(downloaded, []);
  assert.deepEqual(disk.kept(), [...own, ...lent].sort(), 'he may come back');

  await play('ver3', ['ntsd']);
  assert.deepEqual(downloaded, ['table3.txt'], 'the same guest somewhere else');
});

test('the files of a guest stay for as long as the edition is played with it', async () => {
  const window = page();
  const disk = database();
  const cache = window.createAssetCache({indexedDB: disk.indexedDB, storage: {persisted: async () => true}});
  const manifest = await window.loadManifest('ver1', ['ntsd'], site().get);
  const urls = Object.values(manifest.files).map(({url}) => url);
  await cache.begin('ver1', urls); // A page that only knows the files.
  await Promise.all(urls.map(url => cache.load(url, async () => new ArrayBuffer(8))));
  await cache.settle();
  assert.deepEqual(disk.kept(), [...new Set(urls.map(window.assetName))].sort());
});

// Runs the loader with an engine that is made of `exports`.
async function engine(exports) {
  const sandbox = {
    console, TextEncoder, TextDecoder, addEventListener() {},
    WebAssembly: {instantiate: async () => ({instance: {exports}})},
    document: {currentScript: {src: 'http://127.0.0.1/lf2_kate.js'}, getElementById: () => null, addEventListener() {}},
    Module: {noInitialRun: true, wasmBinary: new Uint8Array(1)},
  };
  sandbox.window = sandbox;
  vm.runInNewContext(LOADER, sandbox, {filename: 'web/lf2_loader.js'});
  return sandbox.Module.ready;
}

test('the engine is told which editions send guests, and that there are none', async () => {
  const memory = new WebAssembly.Memory({initial: 1});
  const told = [], held = new Set(), known = ['ntsd', 'ver3', 'vanilla'];
  const Module = await engine({
    memory,
    lf2_vfs_alloc(size) { held.add(size); return 64; },
    lf2_vfs_free(ptr, size) { held.delete(size); },
    lf2_web_set_guests(ptr, len) {
      told.push(Buffer.from(memory.buffer, ptr, len).toString());
      return told.at(-1).split(',').filter(guest => known.includes(guest)).length;
    },
  });
  assert.deepEqual(plain(Module.setGuests(['ntsd'])), ['ntsd']);
  assert.deepEqual(plain(Module.setGuests(['ver3', 'vanilla'])), ['ver3', 'vanilla']);
  assert.deepEqual(plain(Module.setGuests([])), []);
  assert.deepEqual(told.splice(0), ['ntsd', 'ver3,vanilla', '']);
  // An engine that knows only some of them plays without any, and does not look for their files.
  assert.deepEqual(plain(Module.setGuests(['ntsd', 'lf3'])), []);
  assert.deepEqual(told, ['ntsd,lf3', '']);
  assert.equal(held.size, 0, 'the memory is given back');
  assert.equal(typeof Module._lf2_web_set_guests, 'function');
});

test('an engine that knows no guests gets none', async () => {
  const Module = await engine({memory: new WebAssembly.Memory({initial: 1})});
  assert.deepEqual(plain(Module.setGuests(['ntsd'])), []);
});

test('the engine looks at files that others have given, and hears whose the edition is', async () => {
  const memory = new WebAssembly.Memory({initial: 1}), held = new Map(), log = [];
  const textAt = (ptr, len) => Buffer.from(memory.buffer, ptr, len).toString();
  let end = 64;
  const answer = 30000;
  const Module = await engine({
    memory,
    lf2_vfs_alloc(size) { const at = end; end += size; held.set(at, size); return at; },
    lf2_vfs_free(ptr) { held.delete(ptr); },
    lf2_web_check_file(path, pathLen, ptr, len, size) {
      log.push([textAt(path, pathLen), textAt(ptr, len), size]);
      return 3;
    },
    lf2_web_sha256(ptr, len) {
      Buffer.from(memory.buffer, answer).write(`sum of ${textAt(ptr, len)}\0`);
      return answer;
    },
    lf2_web_set_borrowed(borrowed) { log.push(borrowed); },
  });
  assert.equal(Module.canBorrow(), true);
  assert.equal(Module.checkGiven('sprite/a.bmp', new Uint8Array(Buffer.from('packed')).buffer, 1234), 3);
  assert.equal(Module.sha256(new Uint8Array(Buffer.from('abc')).buffer), 'sum of abc');
  assert.equal(Module.sha256(new ArrayBuffer(0)), 'sum of ');
  Module.setBorrowed(true);
  Module.setBorrowed(false);
  assert.deepEqual(log, [['sprite/a.bmp', 'packed', 1234], 1, 0]);
  assert.equal(held.size, 0, 'the memory is given back');

  const old = await engine({memory});
  assert.deepEqual([old.canBorrow(), old.sha256(new ArrayBuffer(0))], [false, null]);
  old.setBorrowed(false);
});
