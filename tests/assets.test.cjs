'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const {createHash, webcrypto} = require('node:crypto');

const SOURCE = fs.readFileSync(path.resolve(__dirname, '../web/assets.js'), 'utf8');
const MB = 1 << 20;

// An IndexedDB in memory: transactions run one after another, and either happen as a whole or not at all. `quota` limits
// the bytes in `files`.
function fakeDisk({quota = Infinity} = {}) {
  const disk = {quota, stores: {}, keyPaths: {}, created: new Set(), databases: [], log: []};
  const used = stores => [...stores.files.values()].reduce((sum, bytes) => sum + bytes.byteLength, 0);
  let turn = Promise.resolve();

  function transaction(names, mode) {
    const tx = {error: null};
    const requests = [];
    const draft = {};
    const request = work => {
      assert.ok(!tx.over, 'the transaction is over');
      const req = {};
      requests.push(() => {
        req.result = work();
        req.onsuccess?.();
      });
      return req;
    };
    tx.objectStore = name => {
      assert.ok(names.includes(name), name + ' is not part of the transaction');
      const write = work => {
        assert.equal(mode, 'readwrite');
        return request(work);
      };
      return {
        get: key => request(() => draft[name].get(key)),
        getAll: () => request(() => [...draft[name].values()]),
        getAllKeys: () => request(() => [...draft[name].keys()]),
        put: (value, key) => write(() => { draft[name].set(disk.keyPaths[name] ? value[disk.keyPaths[name]] : key, structuredClone(value)); }),
        delete: key => write(() => { draft[name].delete(key); }),
        clear: () => write(() => { draft[name].clear(); }),
      };
    };
    turn = turn.then(async () => {
      for (const name of names) draft[name] = new Map(disk.stores[name]);
      for (let next; (next = requests.shift());) {
        next();
        await new Promise(setImmediate); // Everything that has waited for the request has run, and may have asked for more.
      }
      tx.over = true;
      const failure = disk.failure?.(names, mode) ??
        (mode === 'readwrite' && draft.files && used(draft) > disk.quota && used(draft) > used(disk.stores) ? 'QuotaExceededError' : null);
      disk.log.push({names: names.join(), mode, failure});
      if (failure) {
        tx.error = new DOMException('', failure);
        tx.onabort?.();
        return;
      }
      if (mode === 'readwrite') Object.assign(disk.stores, draft);
      tx.oncomplete?.();
    });
    return tx;
  }

  disk.indexedDB = {
    open(name, version) {
      assert.equal(version, 1);
      assert.ok(['lf2-assets', 'lf2-borrowed'].includes(name), name);
      const request = {};
      setImmediate(() => {
        request.result = {
          transaction, close() { this.closed = true; },
          createObjectStore(store, options) {
            disk.stores[store] = new Map();
            disk.keyPaths[store] = options?.keyPath;
          },
        };
        disk.databases.push(request.result);
        if (!disk.created.has(name)) {
          disk.created.add(name);
          request.onupgradeneeded();
        }
        request.onsuccess();
      });
      return request;
    },
  };
  disk.names = store => [...disk.stores[store].keys()].sort();
  disk.batches = () => disk.log.filter(entry => entry.names === 'files,sizes' && !entry.failure).length;
  return disk;
}

function open(disk, options = {}) {
  const window = {};
  // Without the Date of the test, which may stand for a clock of its own, the code would take the real one of its context.
  vm.runInNewContext(SOURCE, {window, setTimeout, clearTimeout, Uint8Array, Date});
  return window.createAssetCache({indexedDB: disk?.indexedDB, subtle: webcrypto.subtle, ...options});
}

// A file with content of its own, named the way tools/build_assets.py does it.
function asset(seed, size = 100) {
  const bytes = Buffer.alloc(size, seed + ' ');
  const name = createHash('sha256').update(bytes).digest('hex').slice(0, 20) + '.bmp';
  return {url: 'cas/' + name, name, bytes: new Uint8Array(bytes).buffer};
}

function server(files) {
  const requests = [];
  const get = file => async mode => {
    requests.push([file.name, mode]);
    return file.bytes;
  };
  return {requests, get, load: (cache, wanted = files) => Promise.all(wanted.map(file => cache.load(file.url, get(file))))};
}

const plain = value => JSON.parse(JSON.stringify(value));

test('opening the game again takes nothing from the network', async () => {
  const disk = fakeDisk();
  const files = Array.from({length: 40}, (_, i) => asset('file ' + i, 100 + i));
  const {requests, load} = server(files);

  const first = open(disk);
  await first.begin('ver1', files.map(file => file.url));
  await load(first);
  assert.ok(first.stats().saving);
  await first.settle();
  assert.equal(requests.length, 40);
  assert.ok(requests.every(([, mode]) => mode === 'no-store'), 'the browser would keep a second copy');
  assert.equal(disk.batches(), 1, 'one transaction for all files');
  const total = files.reduce((sum, file) => sum + file.bytes.byteLength, 0);
  assert.deepEqual(plain(first.stats()), {
    problem: '', saving: false, network: {files: 40, bytes: total}, cache: {files: 0, bytes: 0}, kept: {files: 40, bytes: total},
  });

  requests.length = 0;
  const second = open(disk);
  const contents = await load(second);
  assert.deepEqual(requests, []);
  contents.forEach((bytes, i) => assert.deepEqual(Buffer.from(bytes), Buffer.from(files[i].bytes)));
  assert.deepEqual(plain(second.stats().cache), {files: 40, bytes: total});
});

test('a file that is listed twice or used by two editions is fetched once', async () => {
  const disk = fakeDisk();
  const [shared, one, two] = ['shared', 'one', 'two'].map(seed => asset(seed));
  const {requests, load} = server([]);
  const cache = open(disk);
  await cache.begin('ver1', [shared.url, one.url, shared.url]);
  await load(cache, [shared, one, shared]);
  await cache.settle();
  await cache.begin('ver2', [shared.url, two.url]);
  await load(cache, [shared, two]);
  await cache.settle();
  assert.deepEqual(requests.map(([name]) => name), [shared.name, one.name, two.name]);
  assert.deepEqual(disk.names('files'), [shared.name, one.name, two.name].sort());
  assert.deepEqual(disk.names('sizes'), disk.names('files'));
});

test('large downloads are written in batches and wait for the disk', async () => {
  const disk = fakeDisk();
  const files = Array.from({length: 200}, (_, i) => asset('large ' + i, MB));
  const cache = open(disk);
  await cache.begin('ntsd', files.map(file => file.url));
  const queue = [...files];
  let arrived = 0, most = 0;
  await Promise.all(Array.from({length: 12}, async () => {
    for (let file; (file = queue.shift());) {
      await cache.load(file.url, async () => {
        arrived += file.bytes.byteLength;
        most = Math.max(most, arrived - disk.stores.files.size * MB);
        return file.bytes;
      });
    }
  }));
  await cache.settle();
  assert.equal(disk.names('files').length, 200);
  assert.ok(disk.batches() <= 52, disk.batches() + ' transactions for 200 MB');
  assert.ok(most <= (64 + 12) * MB, most / MB + ' MB in memory');
});

test('the files an edition no longer lists are deleted once it has loaded', async () => {
  const disk = fakeDisk();
  const [old, kept, fresh, other] = ['old', 'kept', 'fresh', 'other'].map(seed => asset(seed));
  const {load} = server([]);
  for (const [edition, files] of [['ver2', [other]], ['ver1', [old, kept]], ['ver1', [kept, fresh]]]) {
    const cache = open(disk);
    await cache.begin(edition, files.map(file => file.url));
    await load(cache, files);
    await cache.settle();
  }
  assert.deepEqual(disk.names('files'), [kept.name, fresh.name, other.name].sort());
  assert.deepEqual(disk.names('sizes'), disk.names('files'));
});

test('when the disk is full, the editions played least recently make room', async t => {
  t.mock.timers.enable({apis: ['Date'], now: 1000});
  const disk = fakeDisk({quota: 350});
  const editions = {ver1: asset('ver1'), ver2: asset('ver2'), ver3: asset('ver3'), ntsd: asset('ntsd')};
  const play = async edition => {
    t.mock.timers.tick(1000);
    const cache = open(disk);
    await cache.begin(edition, [editions[edition].url]);
    const [bytes] = await server([]).load(cache, [editions[edition]]);
    assert.equal(bytes.byteLength, 100);
    await cache.settle();
    return cache;
  };
  for (const edition of ['ver1', 'ver2', 'ver3', 'ver1']) await play(edition);
  const cache = await play('ntsd');
  assert.deepEqual(disk.names('files'), ['ver1', 'ver3', 'ntsd'].map(edition => editions[edition].name).sort());
  assert.deepEqual(disk.names('editions'), ['ntsd', 'ver1', 'ver3']);
  assert.equal(cache.stats().problem, '');
});

test('an edition that does not fit at all still loads', async () => {
  const disk = fakeDisk({quota: 150});
  const files = ['a', 'b', 'c'].map(seed => asset(seed));
  const {requests, get, load} = server(files);
  const cache = open(disk);
  await cache.begin('ver1', files.map(file => file.url));
  assert.equal((await load(cache)).length, 3);
  await cache.settle();
  assert.equal(cache.stats().problem, 'full');

  // From now on the cache of the browser is the only one left.
  const late = asset('late');
  await cache.load(late.url, get(late));
  assert.deepEqual(requests.at(-1), [late.name, 'default']);
});

test('without IndexedDB everything comes from the network as before', async t => {
  const file = asset('file');
  const refused = {open() { throw new DOMException('', 'SecurityError'); }};
  const failing = {open() { const request = {}; setImmediate(() => request.onerror()); return request; }};
  let answer;
  const silent = {open: () => (answer = {})};
  for (const [name, indexedDB] of Object.entries({missing: undefined, refused, failing, silent})) {
    await t.test(name, async () => {
      const {requests, load} = server([file]);
      const cache = open(null, {indexedDB, timeout: 20});
      await cache.begin('ver1', [file.url]);
      assert.equal((await load(cache))[0], file.bytes);
      await cache.settle();
      assert.deepEqual(requests, [[file.name, 'default']]);
      assert.equal(cache.stats().problem, 'unavailable');
      assert.equal(await cache.clear(), false);
    });
  }
  let closed = false;
  answer.result = {close() { closed = true; }};
  answer.onsuccess();
  assert.ok(closed, 'a database that opens too late must not stay open');
});

test('a write that fails does not keep the game from loading', async () => {
  const disk = fakeDisk();
  disk.failure = (names, mode) => names.includes('files') && mode === 'readwrite' ? 'UnknownError' : null;
  const files = ['a', 'b'].map(seed => asset(seed));
  const cache = open(disk);
  await cache.begin('ver1', files.map(file => file.url));
  assert.equal((await server(files).load(cache)).length, 2);
  await cache.settle();
  assert.equal(cache.stats().problem, 'failed');
});

test('only the file that the manifest lists is genuine', async () => {
  const cache = open(fakeDisk());
  const {url, bytes} = asset('file');
  const size = bytes.byteLength;
  const page = new TextEncoder().encode('<title>Please log in</title>'.padEnd(size)).buffer;
  const sha256 = createHash('sha256').update(new Uint8Array(bytes)).digest('hex');
  // Older manifests give no digest. A compressed file is named after its content before that, and `size` is that of it.
  const packed = {url: 'https://files.example/cas/01234567890123456789-01234567.bmp.zst?signature=1', size: 5000, compressedSize: size, sha256};
  for (const file of [{url, size}, {url, size, compressedSize: size, sha256}, packed]) {
    assert.equal(await cache.genuine(file, bytes), true);
    assert.equal(await cache.genuine(file, page), false);
    // Pages that are not from this machine and not over HTTPS can only tell how much has arrived.
    const insecure = open(fakeDisk(), {subtle: undefined});
    assert.equal(await insecure.genuine(file, bytes), true);
    assert.equal(await insecure.genuine(file, bytes.slice(1)), false);
  }
});

test('a file is the same wherever it comes from', async () => {
  const disk = fakeDisk();
  const file = asset('file');
  const {requests, get} = server([file]);
  const links = [file.url, 'https://files.example/a/' + file.url, `https://files.example/${file.url}?X-Amz-Date=1&X-Amz-Signature=a/b.c#d`];
  for (const link of links) {
    const cache = open(disk);
    await cache.begin('ver1', [link]);
    assert.deepEqual(Buffer.from(await cache.load(link, get(file))), Buffer.from(file.bytes));
    await cache.settle();
  }
  assert.equal(requests.length, 1);
  assert.deepEqual(disk.names('files'), [file.name]);
});

test('a failed download is reported and can be tried again', async () => {
  const cache = open(fakeDisk());
  const file = asset('file');
  await assert.rejects(cache.load(file.url, async () => { throw new Error('offline'); }), /offline/);
  assert.equal(await cache.load(file.url, async () => file.bytes), file.bytes);
  await cache.settle();
});

test('a file that another tab has deleted is fetched again', async () => {
  const disk = fakeDisk();
  const file = asset('file');
  const {requests, load} = server([file]);
  const cache = open(disk);
  await cache.begin('ver1', [file.url]);
  await load(cache);
  await cache.settle();
  const other = open(disk);
  assert.equal(await other.clear(), true);
  assert.deepEqual([disk.names('files'), disk.names('sizes')], [[], []]);
  await load(cache);
  assert.equal(requests.length, 2);
  await cache.settle();
});

test('the browser is asked not to delete the files', async () => {
  const file = asset('file');
  const visit = async persisted => {
    const asked = [];
    const storage = {
      persisted: async () => persisted,
      persist: async () => { asked.push('persist'); return true; },
    };
    const cache = open(fakeDisk(), {storage});
    await cache.settle();
    assert.deepEqual(asked, [], 'there is nothing to keep yet');
    await cache.begin('ver1', [file.url]);
    await server([file]).load(cache);
    await cache.settle();
    return asked;
  };
  assert.deepEqual(await visit(false), ['persist']);
  assert.deepEqual(await visit(true), []);
});

test('clearing leaves nothing behind, and the game goes on', async () => {
  const disk = fakeDisk();
  const file = asset('file');
  const {requests, load} = server([file]);
  const cache = open(disk);
  await cache.begin('ver1', [file.url]);
  await load(cache);
  assert.equal(await cache.clear(), true); // The file is still on its way to the disk.
  assert.deepEqual(disk.names('files'), []);
  assert.deepEqual(plain(cache.stats().kept), {files: 0, bytes: 0});
  await load(cache);
  await cache.settle();
  assert.equal(requests.length, 2);
  assert.deepEqual(disk.names('files'), [file.name]);
});

test('a newer version of the page can take the database over', async () => {
  const disk = fakeDisk();
  const file = asset('file');
  const {requests, load} = server([file]);
  const cache = open(disk);
  await cache.begin('ver1', [file.url]);
  disk.databases[0].onversionchange();
  assert.ok(disk.databases[0].closed);
  await load(cache);
  await cache.settle();
  assert.deepEqual(requests, [[file.name, 'default']]);
});

// What another player gives: a list of files that are named after their whole digest.
function given(of, seeds, guest = seeds) {
  const files = Object.fromEntries(seeds.map(seed => {
    const {bytes} = asset(seed), sha256 = createHash('sha256').update(new Uint8Array(bytes)).digest('hex');
    return [seed + '.bmp', {url: `cas/${sha256}.bmp`, sha256, size: 100, bytes}];
  }));
  const manifest = {edition: of.split(':').pop(), files: Object.fromEntries(Object.entries(files)
    .map(([path, {bytes, ...info}]) => [path, info]))};
  return {of, manifest, paths: guest.map(seed => seed + '.bmp'), files: Object.values(files)};
}
async function borrow(disk, options) {
  const window = {};
  vm.runInNewContext(SOURCE, {window, setTimeout, clearTimeout, Uint8Array, Date});
  const indexedDB = disk?.indexedDB;
  const assets = window.createAssetCache({indexedDB, subtle: webcrypto.subtle, timeout: 20, ...options});
  const borrowed = window.createBorrowed({indexedDB, assets, timeout: 20});
  await borrowed.ready;
  const take = async ({of, manifest, paths, files}, some = files) => {
    await borrowed.keep(of, manifest, paths);
    for (const {url, bytes} of some) await assets.put(url, bytes);
  };
  return {assets, borrowed, take};
}
const isWhole = (borrowed, of) => borrowed.versions(of).some(({whole}) => whole);

test('files from other players are of no use where nothing can check them', async () => {
  const digest = bytes => createHash('sha256').update(new Uint8Array(bytes)).digest('hex');
  assert.equal((await borrow(null)).assets.canCheck(), true);
  assert.equal((await borrow(null, {subtle: undefined})).assets.canCheck(), false);
  assert.equal((await borrow(null, {subtle: undefined, digest})).assets.canCheck(), true);
});

test('a guest can come on its own or with its edition, and the last comes first', async () => {
  const {borrowed, take} = await borrow(fakeDisk());
  const whole = given('ver3', ['a', 'b', 'c'], ['a', 'b']), part = given('guest:ver3', ['a', 'd']);
  await take(whole, whole.files.slice(0, 1));
  await take(part);
  const paths = () => plain(borrowed.versions('guest:ver3').map(({manifest, whole}) => [Object.keys(manifest.files).join(), whole]));
  assert.deepEqual(paths(), [['a.bmp,d.bmp', true], ['a.bmp,b.bmp', false]]);
  await take(whole);
  assert.deepEqual(paths(), [['a.bmp,b.bmp', true], ['a.bmp,d.bmp', true]]);
});

test('what another player has given is still there the next time', async () => {
  const disk = fakeDisk();
  const own = asset('own'), ver3 = given('ver3', ['a', 'b', 'c'], ['a', 'b']);
  const first = await borrow(disk);
  await first.assets.begin('ver1', [own.url]);
  await server([own]).load(first.assets);
  assert.equal(first.borrowed.versions('ver3').length, 0);
  assert.equal(isWhole(first.borrowed, 'ver3'), false);
  await first.take(ver3, ver3.files.slice(0, 2));
  assert.equal(isWhole(first.borrowed, 'ver3'), false);
  assert.deepEqual(plain(first.assets.lacks(ver3.files.map(({url}) => url))), [ver3.files[2].url]);
  await first.assets.settle(); // Everything of ver1 is here. What belongs to nothing goes now.
  assert.equal(disk.names('files').length, 3);

  const second = await borrow(disk);
  assert.deepEqual(plain(second.borrowed.all()), ['ver3']);
  assert.deepEqual(plain(second.borrowed.versions('ver3')[0].manifest), {...plain(ver3.manifest), key: plain(second.borrowed.versions('ver3')[0].key)});
  // The first two are all that it needs as a guest.
  assert.equal(isWhole(second.borrowed, 'ver3'), false);
  assert.equal(isWhole(second.borrowed, 'guest:ver3'), true);
  assert.deepEqual(Object.keys(second.borrowed.versions('guest:ver3')[0].manifest.files), ['a.bmp', 'b.bmp']);
  await second.assets.put(ver3.files[2].url, ver3.files[2].bytes);
  assert.equal(isWhole(second.borrowed, 'ver3'), true);
  assert.deepEqual(Buffer.from(await second.assets.peek(ver3.files[0].url)), Buffer.from(ver3.files[0].bytes));
  assert.equal(await second.assets.peek('cas/nothing.bmp'), null);
  assert.deepEqual(plain(second.assets.stats().network), {files: 0, bytes: 0});
});

test('a guest that came on its own does not stand for its edition', async () => {
  const {borrowed, take} = await borrow(fakeDisk());
  await take(given('guest:ntsd', ['a']));
  assert.equal(isWhole(borrowed, 'guest:ntsd'), true);
  assert.equal(borrowed.versions('ntsd').length, 0);
  // The edition has begun to come. What is there already is no worse for that.
  await take(given('ntsd', ['b', 'c']), []);
  assert.equal(isWhole(borrowed, 'guest:ntsd'), true);
  assert.equal(isWhole(borrowed, 'ntsd'), false);
});

test('files from other players stay for as long as the page if they cannot be saved', async () => {
  const ver3 = given('ver3', ['a', 'b']);
  const broken = fakeDisk();
  broken.failure = (names, mode) => names.includes('files') && mode === 'readwrite' ? 'UnknownError' : null;
  for (const disk of [null, broken]) {
    const {assets, borrowed, take} = await borrow(disk);
    await take(ver3);
    await assets.settle();
    await assets.put(ver3.files[0].url, ver3.files[0].bytes);
    assert.equal(isWhole(borrowed, 'ver3'), true);
    const own = asset('own'), {requests, load} = server([own]);
    await load(assets);
    await load(assets, [{...ver3.files[1], name: 'b'}]);
    assert.deepEqual(requests.map(([name]) => name), [own.name], 'it is in the memory');
    await assets.clear();
    assert.equal(isWhole(borrowed, 'ver3'), false);
  }
});

test('a full disk can cost an edition from another player some files, and then it is not complete', async t => {
  t.mock.timers.enable({apis: ['Date'], now: 1000});
  const disk = fakeDisk({quota: 250});
  const first = await borrow(disk);
  await first.take(given('ver3', ['a', 'b']));
  await first.assets.settle();
  t.mock.timers.tick(1000);
  const own = ['own 1', 'own 2'].map(seed => asset(seed));
  await first.assets.begin('ver1', own.map(({url}) => url));
  await server(own).load(first.assets);
  await first.assets.settle();
  assert.deepEqual(disk.names('files'), own.map(({name}) => name).sort());
  for (const {borrowed} of [first, await borrow(disk)]) {
    assert.ok(borrowed.versions('ver3')[0]);
    assert.equal(isWhole(borrowed, 'ver3'), false);
  }
});

test('an edition from another player can be given up without touching the one of the site', async () => {
  const disk = fakeDisk();
  const own = asset('own'), ver3 = given('ver3', ['a']);
  const {assets, borrowed, take} = await borrow(disk);
  await assets.begin('ver3', [own.url]);
  await server([own]).load(assets);
  await take(ver3);
  const [{key}] = borrowed.versions('ver3');
  assert.match(key, /^borrowed\/ver3@\d+$/, 'not that of the edition of the site');
  await borrowed.drop(key);
  await assets.settle();
  assert.deepEqual(disk.names('files'), [own.name]);
  assert.deepEqual([plain(borrowed.all()), disk.names('lists')], [[], []]);
});

test('a complete edition from another player stays until a newer one is complete', async () => {
  const disk = fakeDisk();
  const {assets, borrowed, take} = await borrow(disk);
  const old = given('ver3', ['a', 'b']), anew = given('ver3', ['a', 'c', 'd']), wrong = given('ver3', ['a', 'e']);
  const here = (at = borrowed) => plain(at.versions('ver3').map(({manifest, whole}) => [Object.keys(manifest.files).map(path => path[0]).join(''), whole]));
  await take(old);
  await take(wrong, wrong.files.slice(0, 1));
  await take(anew, anew.files.slice(0, 2));
  await borrowed.tidy();
  await assets.settle();
  // The one in between was never complete. Only what the other two list is kept.
  assert.deepEqual(here(), [['acd', false], ['ab', true]]);
  assert.equal(disk.names('files').length, 3);
  assert.deepEqual(here((await borrow(disk)).borrowed), [['acd', false], ['ab', true]], 'also the next time');

  // Given up, or given once more, without losing the other.
  await borrowed.drop(borrowed.versions('ver3')[0].key);
  assert.deepEqual(here(), [['ab', true]]);
  await take(anew, []);
  const [{key}] = borrowed.versions('ver3');
  await take(old, []);
  assert.deepEqual(here(), [['ab', true]], 'the last one counts, and is complete');
  await take(anew, []);
  assert.notEqual(borrowed.versions('ver3')[0].key, key);

  await take(anew);
  await borrowed.tidy();
  await assets.settle();
  assert.deepEqual(here(), [['acd', true]]);
  assert.equal(disk.names('files').length, 3);
  assert.equal(disk.names('lists').length, 1);
});

test('a file from another player has to be exactly the one that was asked for', async () => {
  const {bytes} = asset('file');
  const sha256 = createHash('sha256').update(new Uint8Array(bytes)).digest('hex');
  const digest = data => createHash('sha256').update(new Uint8Array(data)).digest('hex');
  // Pages that are not from this machine and not over HTTPS need somebody else to compute it, or cannot tell.
  for (const [options, can] of [[{}, true], [{subtle: undefined, digest}, true], [{subtle: undefined}, false]]) {
    const {assets} = await borrow(null, options);
    assert.equal(await assets.isExactly(sha256, bytes), can);
    assert.equal(await assets.isExactly(sha256, bytes.slice(1)), false);
    assert.equal(await assets.isExactly(sha256.slice(0, 20), bytes), false);
    assert.equal(await assets.genuine({url: 'cas/a.bmp', size: 100, sha256}, bytes), true);
    assert.equal(await assets.genuine({url: 'cas/a.bmp', size: 100, sha256: '0'.repeat(64)}, bytes), !can);
  }
});

// A queue for `files`, by path with the name of the content, 10 bytes each. Requests wait until the test answers them.
function queueOf(files, options = {}) {
  const window = {};
  const requests = [], timers = [], written = [], events = [];
  vm.runInNewContext(SOURCE, {window, setTimeout: (run, ms) => timers.push([ms, run]), AbortController, DOMException});
  const queue = window.createAssetQueue({
    files: Object.entries(files).map(([path, name]) => [path, {url: 'cas/' + name, size: 10, ...(/^lent/.test(name) && {borrowed: true})}]), lanes: 3, spare: 1, retry: 5,
    bring: (path, info, hurry, signal) => new Promise((done, fail) => {
      const no = why => () => fail(Object.assign(new Error(path), why));
      requests.push({path, hurry, told: false, done: () => done(path + '!'), fail: no({}), gone: no({gone: true}), offline: no({offline: true})});
      signal.addEventListener('abort', () => fail(signal.reason));
    }),
    write: (path, bytes) => written.push(path + ' ' + bytes),
    failed: error => events.push('no ' + error.message),
    finished: () => events.push('finished'),
    ...options,
  });
  return {
    queue, timers, written, events,
    // What has been asked for since the last call. Behind the game, nothing is urgent.
    asked: () => requests.filter(request => !request.told && (request.told = true)).map(({path, hurry}) => path + (hurry ? '!' : '')).join(' '),
    async answer(paths, how = 'done') {
      for (const path of paths.split(' ')) requests.findLast(request => request.path === path)[how]();
      await new Promise(setImmediate);
    },
  };
}

const named = paths => Object.fromEntries(paths.split(' ').map(path => [path, path]));

test('only what is waited for is asked for, until the rest may come', async () => {
  const {queue, asked, answer, events, written} = queueOf(named('a b c d e f g h'));
  assert.equal(asked(), '');
  const progress = [];
  let over = false;
  queue.need(['c', 'd', 'a', 'b', 'unknown'], (done, total) => progress.push(`${done.files}/${total.files} ${done.bytes}/${total.bytes}`)).then(() => { over = true; });
  assert.equal(asked(), 'c! d! a!');
  await answer('d');
  assert.equal(asked(), 'b!');
  await answer('c a');
  assert.equal(over, false);
  assert.deepEqual(plain(queue.stats()), {here: {files: 3, bytes: 30}, total: {files: 8, bytes: 80}, awaited: {files: 1, bytes: 10}, borrowed: {files: 0, bytes: 0}});
  await answer('b');
  assert.equal(over, true);
  assert.deepEqual(progress, ['0/4 0/40', '1/4 10/40', '2/4 20/40', '3/4 30/40', '4/4 40/40']);
  assert.deepEqual(written, ['d d!', 'c c!', 'a a!', 'b b!']);

  // One lane stays free for what may be needed.
  assert.equal(asked(), '');
  queue.open(['h', 'a', 'g']);
  assert.equal(asked(), 'h g');
  await answer('h');
  assert.equal(asked(), 'e');
  await answer('g e');
  assert.equal(asked(), 'f');
  assert.deepEqual(events, []);
  await answer('f');
  assert.deepEqual(events, ['finished']);
  await queue.need(['a', 'h']);
});

test('what a match waits for goes before everything else', async () => {
  const {queue, asked, answer} = queueOf(named('a b c d e f g h'));
  queue.open([]);
  assert.equal(asked(), 'a b');
  queue.prefer(['f', 'b', 'g']);
  await answer('a');
  assert.equal(asked(), 'f');

  // `b` is on its way already. Nothing else starts until all of it is there, not even in a free lane.
  queue.need(['b', 'h', 'e']);
  assert.equal(asked(), 'h!');
  await answer('f');
  assert.equal(asked(), 'e!');
  await answer('h e');
  assert.equal(asked(), '');
  await answer('b');
  assert.equal(asked(), 'g c');

  // Another choice replaces the last one. What is needed last is needed most.
  queue.prefer([]);
  await answer('g');
  assert.equal(asked(), 'd');
  const later = queueOf(named('a b c d e f'));
  later.queue.need(['a', 'b', 'c', 'd', 'e']);
  assert.equal(later.asked(), 'a! b! c!');
  later.queue.need(['f', 'e']);
  await later.answer('a b c');
  assert.equal(later.asked(), 'f! e! d!');
});

test('the same content comes once for all its paths', async () => {
  const {queue, asked, answer, written, events} = queueOf({a: 'one', b: 'two', c: 'one'});
  let over = false;
  queue.need(['c']).then(() => { over = true; });
  assert.equal(asked(), 'a!');
  await answer('a');
  assert.deepEqual([over, written], [true, ['a a!', 'c a!']]);
  assert.deepEqual(plain(queue.stats().total), {files: 2, bytes: 20});
  queue.open([]);
  await answer('b');
  assert.deepEqual(events, ['finished']);

  const empty = queueOf({});
  empty.queue.open([]);
  await empty.queue.need(['a']);
  assert.deepEqual(empty.events, ['finished']);
});

test('a file that does not arrive is told and tried again', async () => {
  const {queue, asked, answer, events, timers} = queueOf(named('a b c'));
  const told = assert.rejects(queue.need(['a', 'b']), /^Error: b$/);
  await answer('b', 'fail');
  await told;
  assert.deepEqual([asked(), events.join(), timers.map(([ms]) => ms).join()], ['a! b!', 'no b', '5']);
  await answer('a');
  queue.open([]);
  assert.equal(asked(), 'c');
  await answer('c', 'fail');
  assert.equal(asked(), '');
  for (const wait of [10, 20, 40, 80, 80]) {
    for (const [, run] of timers.splice(0)) run();
    assert.equal(asked(), 'b c'); // Nobody waits for it any more.
    await answer('b c', 'fail');
    assert.deepEqual(timers.map(([ms]) => ms), [wait, wait]);
  }
  for (const [, run] of timers.splice(0)) run();
  await answer('b c');
  assert.equal(events.at(-1), 'finished');
});

test('a file that failed behind the game is tried at once when a match needs it', async () => {
  const {queue, asked, answer, events, timers} = queueOf(named('a b c d'));
  queue.open([]);
  assert.equal(asked(), 'a b');
  await answer('a', 'fail');
  assert.equal(asked(), 'c');
  let over = false;
  queue.need(['a', 'b']).then(() => { over = true; });
  assert.equal(asked(), 'a!');
  // The time for the next try comes while it is on its way already.
  for (const [, run] of timers.splice(0)) run();
  assert.equal(asked(), '');
  await answer('c a b');
  assert.deepEqual([over, asked()], [true, 'd']);
  await answer('d');
  assert.deepEqual(events, ['no a', 'finished']);
});

test('a match waits while the network is down, and does without a file that is not to be had', async () => {
  const {queue, asked, answer, events, timers} = queueOf(named('a b c d e f g'));
  const again = () => { for (const [, run] of timers.splice(0)) run(); };
  queue.open(['e', 'f']);
  assert.equal(asked(), 'e f');
  const progress = [];
  let over = false;
  queue.gather(['a', 'b', 'c'], (done, total) => progress.push(`${done.files}/${total.files}`)).then(() => { over = true; });
  assert.deepEqual([asked(), progress.join()], ['a!', '0/3']);
  await answer('e a');
  assert.equal(asked(), 'b! c!');

  // Tried again at the same pace all the time. What else there is may come until then.
  for (let i = 0; i < 6; i++) {
    await answer('b c', 'offline');
    assert.deepEqual([over, timers.splice(-2).map(([ms, run]) => (timers.push([ms, run]), ms))], [false, [5, 5]]);
    if (!i) {
      assert.equal(asked(), 'd');
      await answer('f d');
      assert.equal(asked(), 'g');
    }
    again();
    assert.equal(asked(), 'b! c!');
  }
  assert.deepEqual(plain(queue.lost()), []);

  // The server says no. The other one fails without a reason, and has failed often enough by now.
  await answer('b', 'gone');
  assert.deepEqual([over, plain(queue.lost()), progress.at(-1)], [false, ['b'], '2/3']);
  await answer('c', 'fail');
  assert.deepEqual([over, plain(queue.lost()), progress.at(-1)], [true, ['b', 'c'], '3/3']);
  await queue.gather(['b', 'c', 'a']); // The next match does not wait for them either.
  assert.equal(asked(), '');

  // They still come when they can.
  await answer('g');
  again();
  assert.equal(asked(), 'b c');
  await answer('b c');
  assert.deepEqual([plain(queue.lost()), events.at(-1)], [[], 'finished']);
});

test('when the network is back, everything that failed is tried again at once', async () => {
  const {queue, asked, answer, timers} = queueOf(named('a b c'));
  queue.open([]);
  assert.equal(asked(), 'a b');
  await answer('a b', 'offline');
  assert.equal(asked(), 'c');
  await answer('c', 'offline');
  queue.gather(['b']);
  assert.equal(asked(), 'b!');
  await answer('b', 'offline');
  queue.retry();
  assert.equal(asked(), 'b!');
  await answer('b');
  assert.equal(asked(), 'a c');
  for (const [, run] of timers.splice(0)) run(); // Their time comes all the same.
  assert.equal(asked(), '');
});

test('files of other players do not take the lanes of the site, and many of them are asked for at once', async () => {
  const lent = Array.from({length: 70}, (_, i) => 'lent' + i), hastened = [];
  const {queue, asked, answer} = queueOf(named(['a', ...lent, 'b', 'c'].join(' ')), {hasten: ({url}) => hastened.push(url)});
  queue.open(['a', ...lent, 'b', 'c']);
  assert.equal(asked(), ['a', 'b', ...lent.slice(0, 48)].join(' '), 'some lanes of both stay free');
  assert.deepEqual(plain(queue.stats().borrowed), {files: 70, bytes: 700});

  // Two of them are needed. One may still be waiting for its turn where the files come from, the other has not been asked for.
  queue.gather(['lent3', 'lent60', 'a']);
  assert.equal(asked(), 'lent60!');
  assert.deepEqual(hastened, ['cas/lent3', 'cas/a']);
  await answer('lent0 lent1');
  assert.equal(asked(), '', 'nothing else before these are here');
  assert.deepEqual(plain(queue.stats().borrowed), {files: 68, bytes: 680});
  await answer('lent3 lent60 a');
  assert.equal(asked(), 'lent48 lent49 lent50 c', 'as many as there were');
});

test('a file that nobody had is waited for again when somebody with it comes back', async () => {
  const {queue, asked, answer} = queueOf(named('lent1 b'));
  queue.gather(['lent1']);
  assert.equal(asked(), 'lent1!');
  await answer('lent1', 'gone');
  assert.deepEqual(plain(queue.lost()), ['lent1']);
  let over = false;
  queue.gather(['lent1']).then(() => { over = true; });
  await new Promise(setImmediate);
  assert.equal(over, true, 'a match does not wait for what cannot be had');

  queue.open([]);
  assert.equal(asked(), 'b');
  queue.retry();
  assert.equal(asked(), 'lent1');
  assert.deepEqual(plain(queue.lost()), []);
  over = false;
  queue.gather(['lent1']).then(() => { over = true; });
  await new Promise(setImmediate);
  assert.equal(over, false);
  await answer('lent1');
  assert.equal(over, true);
});

test('a file that fails without a reason gets three tries before a match goes on without it', async () => {
  const {queue, asked, answer, timers} = queueOf(named('a b'));
  let over = false;
  queue.gather(['a']).then(() => { over = true; });
  for (const [tries, given] of [[1, false], [2, false], [3, true]]) {
    assert.equal(asked(), 'a!');
    await answer('a', 'fail');
    assert.deepEqual([over, queue.lost().length], [given, given ? 1 : 0], `after ${tries}`);
    timers.pop()[1]();
  }
});

test('a match begins with its fighters, the arena and the first enemies', () => {
  const kate = ['data/m_12.wav', 'data/mn03.wav', 'data/mg1.wav'];
  const groups = [
    {kind: 'object', id: 1, paths: ['f1', kate[0]]}, {kind: 'object', id: 7, paths: []}, {kind: 'object', id: 9, paths: ['f9']},
    {kind: 'arena', id: 3, paths: ['bg3', 'data/010.wav']}, {kind: 'wave', stage: 0, wave: 0, paths: [kate[1]]},
    {kind: 'wave', stage: 0, wave: 1, paths: ['w1', kate[2]]}, {kind: 'wave', stage: 0, wave: 2, paths: ['w2']},
    {kind: 'arena', id: 4, paths: ['bg4']}, {kind: 'jukebox', paths: ['data/m_1.wav']},
  ];
  const window = {};
  vm.runInNewContext(SOURCE, {window});
  assert.deepEqual(plain(window.openingFiles(groups)), ['f1', 'f9', 'bg3', 'data/010.wav', 'w1']);
  assert.deepEqual(plain(window.openingFiles([])), []);
});

test('files that others give are all there for the chapter, and for a survival game', () => {
  const window = {};
  vm.runInNewContext(SOURCE, {window});
  const wave = (stage, wave, ...paths) => ({kind: 'wave', stage, wave, paths});
  const groups = [
    {kind: 'object', id: 1, paths: ['f1', 'data/m_9.wav']}, {kind: 'arena', id: 3, paths: ['bg3']}, wave(12, 0, 'w1'), wave(12, 1, 'w2', 'own'),
    {kind: 'arena', id: 4, paths: ['bg4', 'data/m_2.wav']}, wave(13, 0, 'w3'), {kind: 'arena', id: 5, paths: ['bg5']}, wave(20, 0, 'w4'),
    {kind: 'jukebox', paths: ['data/m_1.wav']},
  ];
  const slow = path => path !== 'own';
  const opening = ['f1', 'bg3', 'w1'], chapter = [...opening, 'w2', 'bg4', 'w3'];
  assert.deepEqual(plain(window.openingFiles(groups)), opening);
  assert.deepEqual(plain(window.openingFiles(groups, slow)), chapter);
  // The next chapter may be the one where the arena of the last stage ends.
  assert.deepEqual(plain(window.openingFiles(groups.slice(0, 6), slow)), chapter);
  // A survival game has one stage. A versus match has no waves.
  assert.deepEqual(plain(window.openingFiles([groups[1], wave(50, 0, 'w1'), wave(50, 49, 'w2')], slow)), ['bg3', 'w1', 'w2']);
  assert.deepEqual(plain(window.openingFiles([groups[0], groups[1], groups.at(-1)], slow)), ['f1', 'bg3']);
});

test('nothing is written after another edition was chosen', async () => {
  const {queue, asked, answer, written, events, timers} = queueOf(named('a b c d'));
  queue.need(['a', 'b']);
  await answer('a');
  await queue.stop();
  assert.deepEqual([asked(), written, events, timers], ['a! b!', ['a a!'], [], []]);
  queue.open([]);
  assert.equal(asked(), '');
});
