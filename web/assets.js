'use strict';

// Gets the game files into the browser: what is kept of them, and in which order they come. See docs/loading.md.

// What a file is called, wherever it comes from. The rest of its link may change: another host, or a signature.
window.assetName = url => url.split(/[?#]/)[0].split('/').pop();

// The manifest of an edition. With `guests`, other editions whose fighters play along, their files are in it as well,
// under guest/<edition>/. Everything that goes by `files` then brings, keeps and drops them like the edition's own.
// `get(path)` brings a JSON file of the site, and its error says `gone` if the site does not have it. Then `lend(of)` is
// asked for what other players have given, see createBorrowed(). A manifest from there says `borrowed`.
//
// `guests` in the answer tells what each of them adds: its `files`, and its `characters` with the `key` they go by
// outside the engine, such as "ntsd:38". The number alone is somebody else in another edition.
window.loadManifest = async (edition, guests, get, lend = () => null) => {
  // Of a guest, the list of its files has to fit the manifest. So both come from the site, or none of them.
  async function partOf(key, guest) {
    try {
      return await Promise.all([get(`manifests/${key}.json`), guest && get(`guests/${key}.json`)]);
    } catch (error) {
      const given = error.gone && lend((guest ? 'guest:' : '') + key);
      if (!given) throw error;
      return [given.manifest, given];
    }
  }
  const [[manifest], ...added] = await Promise.all([partOf(edition), ...guests.map(async key => {
    const [{family, files, characters, borrowed}, {paths}] = await partOf(key, true);
    const folder = `guest/${key}/`;
    return {
      edition: key, family, ...borrowed && {borrowed},
      files: Object.fromEntries(paths.filter(path => path in files).map(path => [folder + path, files[path]])),
      characters: characters.map(character => ({
        ...character, key: `${key}:${character.id}`, ...character.head && {head: folder + character.head},
      })),
    };
  })]);
  if (!added.length) return manifest;
  return {...manifest, files: Object.assign({}, manifest.files, ...added.map(({files}) => files)), guests: added};
};

// Opens a database that has these `stores`, each with the options to create it with. `gone` hears when it closes by
// itself, or when a newer page needs it. Some browsers never answer.
const openDatabase = (indexedDB, name, stores, timeout, gone) => new Promise((done, fail) => {
  const request = indexedDB.open(name, 1);
  let late = false;
  const timer = setTimeout(() => {
    late = true;
    fail(new Error('no answer'));
  }, timeout);
  request.onupgradeneeded = () => {
    for (const [store, options] of Object.entries(stores)) request.result.createObjectStore(store, options);
  };
  request.onerror = () => {
    clearTimeout(timer);
    fail(request.error);
  };
  request.onsuccess = () => {
    clearTimeout(timer);
    const db = request.result;
    if (late) return db.close();
    db.onclose = gone;
    db.onversionchange = () => {
      db.close();
      gone();
    };
    done(db);
  };
});

const requested = request => new Promise((done, fail) => {
  request.onsuccess = () => done(request.result);
  request.onerror = () => fail(request.error);
});

// Calls `use` with the stores. Done as soon as everything is in the database.
const transactIn = (db, names, mode, use) => new Promise((done, fail) => {
  const transaction = db.transaction(names, mode, {durability: 'relaxed'});
  let value;
  transaction.oncomplete = () => done(value);
  transaction.onabort = () => fail(transaction.error || new Error('aborted'));
  Promise.resolve(use(...names.map(name => transaction.objectStore(name)))).then(answer => { value = answer; }, fail);
});

// Keeps the game files in IndexedDB, so that opening the game again takes nothing from the network. A file is known by
// its name in cas/, which changes with the content, and is kept the way it came. The editions share their files.
//
// Nothing in here may keep the game from loading: files that cannot be kept simply come from the network again.
//
// `digest(bytes)` gives the SHA-256 in hexadecimal digits where the browser has no `subtle`, if anything can.
window.createAssetCache = ({indexedDB, storage, subtle, digest = () => null, timeout = 3000}) => {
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
  // The site does not have the files that came from other players. Those that do not get into the database stay here.
  const borrowed = new Set(), held = new Map();
  const coming = new Map(); // Files on their way to the game. Some editions list the same one twice.
  const blocked = [];
  const network = {files: 0, bytes: 0}, cache = {files: 0, bytes: 0};

  const result = requested;
  const transact = (names, mode, use) => transactIn(db, names, mode, use);

  const ready = (async () => {
    try {
      const stores = {files: undefined, sizes: undefined, editions: {keyPath: 'edition'}};
      db = await openDatabase(indexedDB, 'lf2-assets', stores, timeout, () => { db = null; problem = 'failed'; });
      const [names, bytes] = await transact(['sizes'], 'readonly', store => Promise.all([result(store.getAllKeys()), result(store.getAll())]));
      names.forEach((name, i) => sizes.set(name, bytes[i]));
    } catch {
      db = null;
      problem = 'unavailable';
    }
  })();

  const isHere = name => waiting.has(name) || held.has(name) || !!db && sizes.has(name);

  async function read(name) {
    if (waiting.has(name)) return waiting.get(name);
    if (held.has(name)) return held.get(name);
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
      for (const [name, bytes] of problem ? [...waiting] : batch) {
        if (problem && borrowed.has(name)) held.set(name, bytes);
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

  const listed = (edition, urls) => ({edition, names: [...new Set(urls.map(assetName))], used: Date.now()});
  async function sha256Of(bytes) {
    if (!subtle) return digest(bytes);
    const sum = new Uint8Array(await subtle.digest('SHA-256', bytes));
    return Array.from(sum, byte => byte.toString(16).padStart(2, '0')).join('');
  }

  return {
    ready,

    // Whether `bytes` are the file that a manifest lists, not the page of an error or a part of the file. The digest is
    // that of the bytes as they come. Manifests without one only list uncompressed files, whose name starts with it.
    async genuine({url, size, compressedSize = size, sha256 = assetName(url).slice(0, 20)}, bytes) {
      const sum = await sha256Of(bytes);
      if (!sum) return bytes.byteLength === compressedSize; // A page that is not from this machine and not over HTTPS.
      return sum.startsWith(sha256);
    },

    // The same for a file from another player, where the number of bytes proves nothing.
    isExactly: async (sha256, bytes) => sha256.length === 64 && await sha256Of(bytes) === sha256,

    canCheck: () => !!(subtle || digest(new ArrayBuffer(0))),

    // Those of `urls` whose files would have to come from somewhere. Only after `ready`.
    lacks: urls => [...new Set(urls)].filter(url => !isHere(assetName(url))),

    // The content of a file if it is here, or nothing.
    async peek(url) {
      await ready;
      return read(assetName(url));
    },

    // These files are about to come from other players, while something else may be played. Without a list of their own
    // they would be taken for leftovers. `key` is not that of an edition. Without `urls` there are none any more.
    async expect(key, urls) {
      await ready;
      if (!db) return;
      await transact(['editions'], 'readwrite', store => {
        if (urls) store.put(listed(key, urls));
        else store.delete(key);
      }).catch(() => {});
    },

    // One of them is here, and is the right one.
    async put(url, bytes) {
      await ready;
      const name = assetName(url);
      if (isHere(name)) return;
      borrowed.add(name);
      if (!db || problem) held.set(name, bytes);
      else await keep(name, bytes);
    },

    // The content of a file as an ArrayBuffer. `download(mode)` has to bring it if it is not here, with `mode` as the
    // `cache` option of the request, and has to fail if it is not genuine.
    load(url, download) {
      const name = assetName(url);
      if (!coming.has(name)) coming.set(name, fetchOnce(name, download).finally(() => coming.delete(name)));
      return coming.get(name);
    },

    // An edition is about to be played, with these files. What its `guests` from loadManifest() add is among them, and
    // is listed on its own as well: they may leave and come back, or join another edition. What is borrowed has its own
    // list already, see createBorrowed(), and for an edition like that `edition` is the key of that list.
    async begin(edition, urls, guests = []) {
      current = edition;
      await ready;
      if (!db) return;
      const lists = [
        [edition, urls],
        ...guests.filter(({borrowed}) => !borrowed).map(({edition, files}) => ['guest/' + edition, Object.values(files).map(({url}) => url)]),
      ];
      await transact(['editions'], 'readwrite', store => {
        for (const [edition, urls] of lists) store.put(listed(edition, urls));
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
      held.clear();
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

// What came from other players because the site does not have it, see share.js. `of` says what that is: `ver3` is a whole
// edition, and `guest:ntsd` only what its fighters need in others. `manifest` is the one of the edition, and `paths` are
// those of its files that it needs as a guest.
//
// The files themselves are in `assets`, named after their whole SHA-256. Files of the site have shorter names, which can
// be given to other contents on purpose, and would then be taken for those of the site from then on.
//
// What is here stays listed while the rest is still to come, so that it does not have to come twice. Another room may
// have another version of the same. The last one that is complete stays until that is complete as well.
window.createBorrowed = ({indexedDB, assets, timeout = 3000}) => {
  const lists = new Map(); // By `key`, which is also that of the list in `assets`.
  const urls = ({files}) => Object.values(files).map(({url}) => url);

  let db = null;
  const ready = (async () => {
    try {
      db = await openDatabase(indexedDB, 'lf2-borrowed', {lists: {keyPath: 'key'}}, timeout, () => { db = null; });
      const kept = await transactIn(db, ['lists'], 'readonly', store => requested(store.getAll()));
      for (const list of kept) lists.set(list.key, list);
    } catch {
      db = null;
    }
    await assets.ready;
  })();
  const write = async use => { if (db) await transactIn(db, ['lists'], 'readwrite', use).catch(() => {}); };

  const isWhole = ({manifest}) => !assets.lacks(urls(manifest)).length;
  // Of an edition that is to be a guest, only the files that it needs for that.
  function part(of, {key, manifest, paths, ...list}) {
    const files = of === list.of ? manifest.files : Object.fromEntries(paths.map(path => [path, manifest.files[path]]));
    return {key, paths, manifest: {...manifest, key, files}};
  }
  const newest = () => [...lists.values()].sort((a, b) => b.at - a.at);

  async function drop(...keys) {
    if (!keys.length) return;
    for (const key of keys) {
      lists.delete(key);
      await assets.expect(key);
    }
    await write(store => { for (const key of keys) store.delete(key); });
  }

  return {
    ready,
    // What there is of it, the newest first, each with its `key`. `whole` says that nothing is to come any more. The
    // browser may have deleted some of the files since. Whoever has an edition also has what it needs as a guest.
    versions: of => newest().filter(list => list.of === of || 'guest:' + list.of === of)
      .map(list => part(of, list)).map(list => ({...list, whole: isWhole(list)})),
    all: () => [...new Set([...lists.values()].map(({of}) => of))],

    // To be called before the first of the files comes.
    async keep(of, manifest, paths) {
      const others = newest().filter(list => list.of === of), text = JSON.stringify(urls(manifest));
      const at = Math.max(Date.now(), (newest()[0]?.at ?? 0) + 1);
      const again = others.find(list => JSON.stringify(urls(list.manifest)) === text);
      const list = {key: again?.key ?? `borrowed/${of}@${at}`, of, at, manifest, paths};
      lists.set(list.key, list);
      await assets.expect(list.key, urls(manifest));
      await write(store => { store.put(list); });
      const spare = others.find(list => list !== again && isWhole(list));
      await drop(...others.filter(list => list !== again && list !== spare).map(({key}) => key));
    },
    // The files go the next time that there is something to tidy up.
    drop,
    // Everything that was to come is here: older versions are of no use any more.
    async tidy() {
      await ready;
      const done = new Set(), old = [];
      for (const list of newest()) {
        if (done.has(list.of)) old.push(list.key);
        else if (isWhole(list)) done.add(list.of);
      }
      await drop(...old);
    },
  };
};

// Large files that can be late, because music starts whenever it comes.
window.isMusic = path => /^(guest\/\w+\/)?data\/(m_|mn|mg)/.test(path);

// What has to be there before a match begins, of all that `lf2_web_battle_assets` lists for it: the fighters, the arena
// and the first enemies. Online, a match does not wait for the next ones either. They come in time from a site, but not
// from other players. So where `isSlow(path)` says that, all of the chapter has to be there, or of a survival game.
window.openingFiles = (groups, isSlow = () => false) => {
  const lists = groups.map(group => ({...group, paths: group.paths.filter(path => !window.isMusic(path))}));
  const waves = lists.filter(({kind}) => kind === 'wave'), chapter = ({stage}) => Math.floor(stage / 10);
  const first = [lists.find(({kind}) => kind === 'arena'), waves.find(({paths}) => paths.length)];
  const last = lists.lastIndexOf(waves.findLast(wave => chapter(wave) === chapter(waves[0])));
  return lists.flatMap((list, i) => list.kind === 'object' || first.includes(list) ? list.paths
    : i <= last ? list.paths.filter(isSlow) : []);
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
//
// Files of other players, which are `borrowed`, have lanes of their own. Many of them come at once, see createTaker(). One
// that is on its way may still have to wait there: `hasten(info)` says that somebody needs it.
window.createAssetQueue = ({files, bring, write, lanes = 32, spare = 16, failed = () => {}, finished = () => {}, hasten = () => {}, retry = 5000}) => {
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
  const running = [new Set(), new Set()]; // From the site, and from other players.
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

  function take(list, borrowed) {
    for (let i = 0; i < list.length;) {
      if (list[i].state !== 'waiting') list.splice(i, 1);
      else if (!!list[i].info.borrowed === borrowed) return list.splice(i, 1)[0];
      else i++;
    }
  }

  function fill() {
    for (const borrowed of [false, true]) {
      const [most, free] = borrowed ? [64, 16] : [lanes, spare], on = running[Number(borrowed)];
      while (!signal.aborted && on.size < most) {
        const hurried = take(urgent, borrowed);
        const file = hurried ?? (open && on.size < most - free && !busy() ? take(next, borrowed) ?? take(rest, borrowed) : null);
        if (!file) break;
        const run = get(file, !!hurried).finally(() => {
          on.delete(run);
          fill();
        });
        on.add(run);
      }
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
    for (const file of files) {
      if (file.state === 'failed') file.state = 'waiting';
      else if (file.state === 'coming') hasten(file.info);
    }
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

    // The network is back, or somebody who has the files: what has failed is tried again at once, and may be had now.
    retry() {
      for (const file of all.values()) if (file.state === 'failed') file.lost = false;
      again(all.values());
    },

    // Nothing is written any more after this. Done when nothing is on its way.
    async stop() {
      stopping.abort(new DOMException('another edition', 'AbortError'));
      await Promise.all(running.flatMap(runs => [...runs]));
    },

    stats() {
      const lacking = new Set([...waits].flatMap(wait => [...wait.files]));
      const borrowed = [...all.values()].filter(file => file.info.borrowed && file.state !== 'here');
      return {here: {...here}, total: sum([...all.values()]), awaited: sum([...lacking]), borrowed: sum(borrowed)};
    },
  };
};
