'use strict';

// Keeps the game files in IndexedDB, so that opening the game again takes nothing from the network. A file is known by
// its name in cas/, which changes with the content, and is kept the way it came. The editions share their files.
//
// Nothing in here may keep the game from loading: files that cannot be kept simply come from the network again.

// What a file is called, wherever it comes from. The rest of its link may change: another host, or a signature.
window.assetName = url => url.split(/[?#]/)[0].split('/').pop();

window.createAssetCache = ({indexedDB, storage, subtle, timeout = 3000}) => {
  const BATCH = 16 << 20; // How many bytes go into one transaction.
  const BACKLOG = 64 << 20; // From here on, downloads wait for the disk.
  const STORES = ['files', 'sizes', 'editions'];
  const {assetName} = window;

  let db = null;
  let problem = ''; // Why nothing is kept any more: 'unavailable', 'full' or 'failed'.
  let current = ''; // The edition being played.
  let writing = null;
  let backlog = 0;
  let wake = () => {};
  const sizes = new Map(); // Everything in the database, by name.
  const waiting = new Map(); // What still has to get there.
  const coming = new Map(); // Files on their way to the game. Some editions list the same one twice.
  const blocked = [];
  const network = {files: 0, bytes: 0}, cache = {files: 0, bytes: 0};

  const result = request => new Promise((done, fail) => {
    request.onsuccess = () => done(request.result);
    request.onerror = () => fail(request.error);
  });

  // Calls `use` with the stores. Done as soon as everything is in the database.
  function transact(names, mode, use) {
    return new Promise((done, fail) => {
      const transaction = db.transaction(names, mode, {durability: 'relaxed'});
      let value;
      transaction.oncomplete = () => done(value);
      transaction.onabort = () => fail(transaction.error || new Error('aborted'));
      Promise.resolve(use(...names.map(name => transaction.objectStore(name)))).then(answer => { value = answer; }, fail);
    });
  }

  // Some browsers never answer.
  const connect = () => new Promise((done, fail) => {
    const request = indexedDB.open('lf2-assets', 1);
    let late = false;
    const timer = setTimeout(() => {
      late = true;
      fail(new Error('no answer'));
    }, timeout);
    request.onupgradeneeded = () => {
      request.result.createObjectStore('files');
      request.result.createObjectStore('sizes');
      request.result.createObjectStore('editions', {keyPath: 'edition'});
    };
    request.onerror = () => {
      clearTimeout(timer);
      fail(request.error);
    };
    request.onsuccess = () => {
      clearTimeout(timer);
      if (late) request.result.close();
      else done(request.result);
    };
  });

  const ready = (async () => {
    try {
      db = await connect();
      db.onclose = () => { db = null; problem = 'failed'; };
      db.onversionchange = () => { db.close(); db.onclose(); };
      const [names, bytes] = await transact(['sizes'], 'readonly', store => Promise.all([result(store.getAllKeys()), result(store.getAll())]));
      names.forEach((name, i) => sizes.set(name, bytes[i]));
    } catch {
      db = null;
      problem = 'unavailable';
    }
  })();

  async function read(name) {
    if (waiting.has(name)) return waiting.get(name);
    if (!db || !sizes.has(name)) return null;
    const bytes = await transact(['files'], 'readonly', store => result(store.get(name))).catch(() => null);
    if (!bytes) sizes.delete(name); // Another tab has made room.
    return bytes;
  }

  // Deletes the files that no edition lists any more. If there are none and `room` is needed, gives up the editions
  // that have not been played for the longest time until there are some. Tells whether anything has gone.
  async function sweep(room) {
    const loose = await transact(STORES, 'readwrite', async (files, kept, editions) => {
      const [names, lists] = await Promise.all([result(kept.getAllKeys()), result(editions.getAll())]);
      lists.sort((a, b) => a.used - b.used);
      for (;;) {
        const listed = new Set(lists.flatMap(list => list.names));
        const loose = names.filter(name => !listed.has(name));
        const oldest = lists.findIndex(list => list.edition !== current);
        if (loose.length || !room || oldest < 0) {
          for (const name of loose) {
            files.delete(name);
            kept.delete(name);
          }
          return loose;
        }
        editions.delete(lists.splice(oldest, 1)[0].edition);
      }
    });
    for (const name of loose) sizes.delete(name);
    return loose.length > 0;
  }

  async function save(batch) {
    for (;;) {
      try {
        await transact(['files', 'sizes'], 'readwrite', (files, kept) => {
          for (const [name, bytes] of batch) {
            files.put(bytes, name);
            kept.put(bytes.byteLength, name);
          }
        });
        for (const [name, bytes] of batch) sizes.set(name, bytes.byteLength);
        return;
      } catch (error) {
        const full = error?.name === 'QuotaExceededError';
        if (full && await sweep(true).catch(() => false)) continue;
        problem = full ? 'full' : 'failed';
        return;
      }
    }
  }

  async function write() {
    while (waiting.size) {
      if (backlog < BATCH) {
        await new Promise(done => {
          wake = done;
          setTimeout(done, 500);
        });
      }
      const batch = [];
      let bytes = 0;
      for (const entry of waiting) {
        batch.push(entry);
        if ((bytes += entry[1].byteLength) >= BATCH) break;
      }
      if (!problem) await save(batch);
      for (const [name] of problem ? [...waiting] : batch) {
        backlog -= waiting.get(name)?.byteLength ?? 0;
        waiting.delete(name);
      }
      for (const go of blocked.splice(0)) go();
    }
    writing = null;
  }

  async function keep(name, bytes) {
    if (!db || problem || waiting.has(name)) return;
    waiting.set(name, bytes);
    backlog += bytes.byteLength;
    writing ??= write();
    if (backlog >= BATCH) wake();
    while (backlog > BACKLOG) await new Promise(go => blocked.push(go));
  }

  async function fetchOnce(name, download) {
    await ready;
    let bytes = await read(name);
    const from = bytes ? cache : network;
    if (!bytes) {
      // What is kept here need not be in the cache of the browser as well.
      bytes = await download(db && !problem ? 'no-store' : 'default');
      await keep(name, bytes);
    }
    from.files++;
    from.bytes += bytes.byteLength;
    return bytes;
  }

  return {
    // Whether `bytes` are the file that a manifest lists, not the page of an error or a part of the file. The digest is
    // that of the bytes as they come. Manifests without one only list uncompressed files, whose name starts with it.
    async genuine({url, size, compressedSize = size, sha256 = assetName(url).slice(0, 20)}, bytes) {
      if (!subtle) return bytes.byteLength === compressedSize; // A page that is not from this machine and not over HTTPS.
      const digest = new Uint8Array(await subtle.digest('SHA-256', bytes));
      return Array.from(digest, byte => byte.toString(16).padStart(2, '0')).join('').startsWith(sha256);
    },

    // The content of a file as an ArrayBuffer. `download(mode)` has to bring it if it is not here, with `mode` as the
    // `cache` option of the request, and has to fail if it is not genuine.
    load(url, download) {
      const name = assetName(url);
      if (!coming.has(name)) coming.set(name, fetchOnce(name, download).finally(() => coming.delete(name)));
      return coming.get(name);
    },

    // An edition is about to be played, with these files.
    async begin(edition, urls) {
      current = edition;
      await ready;
      if (!db) return;
      const names = [...new Set(urls.map(assetName))];
      await transact(['editions'], 'readwrite', store => { store.put({edition, names, used: Date.now()}); }).catch(() => {});
    },

    // Everything is loaded: time to finish writing, and to drop what earlier versions of the editions have left.
    async settle() {
      wake();
      await writing;
      if (!db || !sizes.size) return;
      await sweep(false).catch(() => {});
      try {
        if (!await storage.persisted()) await storage.persist();
      } catch {} // Only for pages from this machine or over HTTPS.
    },

    async clear() {
      await ready;
      wake();
      await writing;
      if (!db) return false;
      const cleared = await transact(['files', 'sizes'], 'readwrite', (files, kept) => {
        files.clear();
        kept.clear();
      }).then(() => true, () => false);
      if (cleared) {
        sizes.clear();
        problem = '';
      }
      return cleared;
    },

    stats: () => ({
      problem, saving: waiting.size > 0, network: {...network}, cache: {...cache},
      kept: {files: sizes.size, bytes: [...sizes.values()].reduce((sum, size) => sum + size, 0)},
    }),
  };
};
