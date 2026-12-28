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
  vm.runInNewContext(SOURCE, {window, setTimeout, clearTimeout, Uint8Array});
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
  const files = Array.from({length: 50}, (_, i) => asset('large ' + i, 4 * MB));
  const cache = open(disk);
  await cache.begin('ntsd', files.map(file => file.url));
  const queue = [...files];
  let arrived = 0, most = 0;
  await Promise.all(Array.from({length: 12}, async () => {
    for (let file; (file = queue.shift());) {
      await cache.load(file.url, async () => {
        arrived += file.bytes.byteLength;
        most = Math.max(most, arrived - disk.stores.files.size * 4 * MB);
        return file.bytes;
      });
    }
  }));
  await cache.settle();
  assert.equal(disk.names('files').length, 50);
  assert.ok(disk.batches() <= 13, disk.batches() + ' transactions for 200 MB');
  assert.ok(most <= (64 + 12 * 4) * MB, most / MB + ' MB in memory');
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
