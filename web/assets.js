'use strict';

// Gets the game files into the browser: what is kept of them, and in which order they come. See docs/loading.md.

// What a file is called, wherever it comes from. The rest of its link may change: another host, or a signature.
window.assetName = url => url.split(/[?#]/)[0].split('/').pop();

// The manifest of an edition. With `guests`, other editions whose fighters play along, their files are in it as well,
// under guest/<edition>/. Everything that goes by `files` then brings, keeps and drops them like the edition's own.
// `get(path)` brings a JSON file of the site.
//
// `guests` in the answer tells what each of them adds: its `files`, and its `characters` with the `key` they go by
// outside the engine, such as "ntsd:38". The number alone is somebody else in another edition.
window.loadManifest = async (edition, guests, get) => {
  const manifestOf = key => get(`manifests/${key}.json`);
  const [manifest, ...added] = await Promise.all([manifestOf(edition), ...guests.map(async key => {
    const [{family, files, characters}, {paths}] = await Promise.all([manifestOf(key), get(`guests/${key}.json`)]);
    const folder = `guest/${key}/`;
    return {
      edition: key, family,
      files: Object.fromEntries(paths.filter(path => path in files).map(path => [folder + path, files[path]])),
      characters: characters.map(character => ({
        ...character, key: `${key}:${character.id}`, ...character.head && {head: folder + character.head},
      })),
    };
  })]);
  if (!added.length) return manifest;
  return {...manifest, files: Object.assign({}, manifest.files, ...added.map(({files}) => files)), guests: added};
};

// Keeps the game files in IndexedDB, so that opening the game again takes nothing from the network. A file is known by
// its name in cas/, which changes with the content, and is kept the way it came. The editions share their files.
//
// Nothing in here may keep the game from loading: files that cannot be kept simply come from the network again.
window.createAssetCache = ({indexedDB, storage, subtle, timeout = 3000}) => {
  const BATCH = 4 << 20; // How many bytes go into one transaction. More at once would hold up the match being played.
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

    // An edition is about to be played, with these files. What its `guests` from loadManifest() add is among them, and
    // is listed on its own as well: they may leave and come back, or join another edition.
    async begin(edition, urls, guests = []) {
      current = edition;
      await ready;
      if (!db) return;
      const lists = [
        [edition, urls],
        ...guests.map(({edition, files}) => ['guest/' + edition, Object.values(files).map(({url}) => url)]),
      ];
      await transact(['editions'], 'readwrite', store => {
        for (const [edition, urls] of lists) store.put({edition, names: [...new Set(urls.map(assetName))], used: Date.now()});
      }).catch(() => {});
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

// What has to be there before a match begins, of all that `lf2_web_battle_assets` lists for it: the fighters, the arena
// and the first enemies. Music starts whenever it comes.
window.openingFiles = groups => {
  const music = /^(guest\/\w+\/)?data\/(m_|mn|mg)/;
  const lists = groups.map(({kind, paths}) => ({kind, paths: paths.filter(path => !music.test(path))}));
  const first = [lists.find(({kind}) => kind === 'arena'), lists.find(({kind, paths}) => kind === 'wave' && paths.length)];
  return lists.filter(list => list.kind === 'object' || first.includes(list)).flatMap(({paths}) => paths);
};

// Brings the files of one edition, a few at a time, in the order in which the game needs them. Files with the same
// content come once.
//
// `files` lists what the manifest says about each path that is not there yet. `bring(path, info, hurry, signal)` gets
// the content of one. If it fails, the error says `gone` when the server has not got the file, and `offline` when no
// server answers at all. `write(path, bytes, info)` hands the content to the game.
//
// While somebody waits for files, only those are asked for. The others come behind the game, once `open()` allows it,
// and leave `spare` of the `lanes` free for what may be needed at any moment. Browsers open only six connections to a
// server that speaks HTTP/1.1 and sort the requests by their priority. Over HTTP/2, more lanes make up for the delay of
// each request.
window.createAssetQueue = ({files, bring, write, lanes = 32, spare = 16, failed = () => {}, finished = () => {}, retry = 5000}) => {
  const {assetName} = window;
  const byPath = new Map();
  const all = new Map(); // By name.
  for (const [path, info] of files) {
    const name = assetName(info.url);
    if (!all.has(name)) all.set(name, {info, paths: [], bytes: info.compressedSize ?? info.size, state: 'waiting', failures: 0, lost: false});
    all.get(name).paths.push(path);
    byPath.set(path, all.get(name));
  }

  const stopping = new AbortController();
  const {signal} = stopping;
  const running = new Set();
  const waits = new Set(); // Each with the files that it is still missing.
  let urgent = [], next = [], rest = [...all.values()];
  let open = false;
  const here = {files: 0, bytes: 0};

  // Paths that are here already, or that this edition does not have, are left out.
  const missing = paths => new Set(Array.from(paths, path => byPath.get(path)).filter(file => file && file.state !== 'here'));
  const awaited = file => [...waits].some(({files}) => files.has(file));
  // Whether files that somebody waits for are on their way. Those that have failed get their next try later.
  const busy = () => [...waits].some(({files}) => [...files].some(file => file.state !== 'failed'));
  const sum = list => ({files: list.length, bytes: list.reduce((bytes, file) => bytes + file.bytes, 0)});

  function take(list) {
    while (list.length) {
      const file = list.shift();
      if (file.state === 'waiting') return file;
    }
  }

  function fill() {
    while (!signal.aborted && running.size < lanes) {
      const hurried = take(urgent);
      const file = hurried ?? (open && running.size < lanes - spare && !busy() ? take(next) ?? take(rest) : null);
      if (!file) return;
      const run = get(file, !!hurried).finally(() => {
        running.delete(run);
        fill();
      });
      running.add(run);
    }
  }

  async function get(file, hurry) {
    file.state = 'coming';
    try {
      const bytes = await bring(file.paths[0], file.info, hurry, signal);
      if (signal.aborted) return;
      for (const path of file.paths) write(path, bytes, file.info);
      file.state = 'here';
      here.files++;
      here.bytes += file.bytes;
      for (const wait of waits) wait.without(file);
      if (open && here.files === all.size) finished();
    } catch (error) {
      if (signal.aborted) return;
      file.state = 'failed';
      file.failures++;
      file.lost ||= !!error.gone || !error.offline && file.failures >= 3;
      for (const wait of waits) {
        if (!wait.patient && wait.files.has(file)) wait.end(error);
        else if (file.lost) wait.without(file);
      }
      failed(error);
      // The connection may be back later. The game goes on without the file until then.
      setTimeout(() => again([file]), awaited(file) ? retry : retry * 2 ** Math.min(file.failures - 1, 4));
    }
  }

  // Those that somebody needed in the meantime are on their way already.
  function again(files) {
    for (const file of files) {
      if (file.state !== 'failed') continue;
      file.state = 'waiting';
      (awaited(file) ? urgent : rest).push(file);
    }
    fill();
  }

  function ask(files, patient, progress) {
    const total = sum([...files]);
    for (const file of files) if (file.state === 'failed') file.state = 'waiting';
    urgent = [...files, ...urgent.filter(file => !files.has(file))];
    return new Promise((done, fail) => {
      if (!files.size) return done();
      const wait = {
        files, patient,
        progress() {
          const left = sum([...files]);
          progress({files: total.files - left.files, bytes: total.bytes - left.bytes}, total);
        },
        without(file) {
          if (!files.delete(file)) return;
          wait.progress();
          if (!files.size) wait.end();
        },
        end(error) {
          waits.delete(wait);
          if (error) fail(error);
          else done();
        },
      };
      waits.add(wait);
      wait.progress();
      fill();
    });
  }

  return {
    // Done when all of `paths` are here, fails as soon as one cannot be had. `progress({files, bytes}, total)` tells
    // how far it is, for the first time at once. What was waited for before comes after these.
    need: (paths, progress = () => {}) => ask(missing(paths), false, progress),

    // The same for a match, which can do without a picture. What cannot be had is tried again, for as long as the
    // network is down. Files that are `lost` are not waited for. This never fails.
    gather: (paths, progress = () => {}) => ask(new Set([...missing(paths)].filter(file => !file.lost)), true, progress),

    // The paths that the server does not have, or that failed again and again. They may still come later.
    lost: () => [...all.values()].filter(file => file.lost && file.state !== 'here').flatMap(file => file.paths),

    // These come before the rest when nobody waits.
    prefer(paths) {
      next = [...missing(paths)];
      fill();
    },

    // Lets the rest come, in this order. What `paths` leaves out comes last.
    open(paths) {
      const first = missing(paths);
      rest = [...first, ...[...all.values()].filter(file => file.state !== 'here' && !first.has(file))];
      open = true;
      if (here.files === all.size) finished();
      fill();
    },

    // The network is back: what has failed is tried again at once.
    retry: () => again(all.values()),

    // Nothing is written any more after this. Done when nothing is on its way.
    async stop() {
      stopping.abort(new DOMException('another edition', 'AbortError'));
      await Promise.all(running);
    },

    stats() {
      const lacking = new Set([...waits].flatMap(wait => [...wait.files]));
      return {here: {...here}, total: sum([...all.values()]), awaited: sum([...lacking])};
    },
  };
};
