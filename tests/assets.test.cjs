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
  const disk = {quota, stores: {}, databases: [], log: [], opened: 0};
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
      assert.deepEqual([name, version], ['lf2-assets', 1]);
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
        if (!disk.keyPaths) {
          disk.keyPaths = {};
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

// A queue for `files`, by path with the name of the content, 10 bytes each. Requests wait until the test answers them.
function queueOf(files, options = {}) {
  const window = {};
  const requests = [], timers = [], written = [], events = [];
  vm.runInNewContext(SOURCE, {window, setTimeout: (run, ms) => timers.push([ms, run]), AbortController, DOMException});
  const queue = window.createAssetQueue({
    files: Object.entries(files).map(([path, name]) => [path, {url: 'cas/' + name, size: 10}]), lanes: 3, spare: 1, retry: 5,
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
  assert.deepEqual(plain(queue.stats()), {here: {files: 3, bytes: 30}, total: {files: 8, bytes: 80}, awaited: {files: 1, bytes: 10}});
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

test('nothing is written after another edition was chosen', async () => {
  const {queue, asked, answer, written, events, timers} = queueOf(named('a b c d'));
  queue.need(['a', 'b']);
  await answer('a');
  await queue.stop();
  assert.deepEqual([asked(), written, events, timers], ['a! b!', ['a a!'], [], []]);
  queue.open([]);
  assert.equal(asked(), '');
});
