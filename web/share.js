'use strict';

// Game files that players in an online room give to each other, see docs/online.md. The relay passes them on. Everything
// that arrives may be made up: the list of the files, what it says about them, and the files.
//
// `of` says what somebody gives: `ver3` is a whole edition, and `guest:ntsd` only what its fighters need in others.
{
  const FAMILIES = {vanilla: 'vanilla', ver1: 'kate', ver2: 'kate', ver3: 'kate', ntsd: 'ntsd'};
  const KINDS = /\.(bmp|wav|dat|txt)$/;
  // What the engine needs before it can load an edition. The rest can come later.
  const DATA = /\.(dat|txt)$/;
  // In bytes: a file and all files of an edition when they are unpacked, all of them as they come, and a list of them.
  const FILE = 16 << 20, TOTAL = 2 ** 30, PACKED = 64 << 20, LIST = 2 << 20;
  const FILES = 4096;
  const HEAD = 36, NAMES = 256; // The bytes before each file, and how many files the relay takes at once.
  const {assetName} = window;

  const editionOf = of => of.split(':').pop();
  const isGuest = of => of.startsWith('guest:');
  // Errors that the player can read, in the terms of createAssetQueue().
  const failure = (message, about) => Object.assign(new Error(message), {explained: true}, about);

  // Whoever has all of an edition also has what it needs as a guest.
  window.lends = (share = [], of) => share.includes(of) || isGuest(of) && share.includes(editionOf(of));

  // Where the relay of a room passes files on: next to the way in for its messages.
  window.filesAddress = server => {
    const url = new URL(server);
    url.protocol = url.protocol.replace('ws', 'http');
    url.pathname = url.pathname.replace(/\/(ws)?$/, '') + '/files';
    url.search = url.hash = '';
    return url.href;
  };

  // Reads what somebody calls the manifest of `of` and the list of files that it needs as a guest. They are taken as a
  // whole or not at all. Where a file is said to be does not matter: it is named after its whole digest from now on.
  window.readGiven = (of, manifestText, guestsText) => {
    const edition = editionOf(of), family = FAMILIES[edition];
    const demand = (fine, what) => {
      if (!fine) throw failure(`取来的文件清单有错，没有使用（${what}）`, {wrong: true});
    };
    const parse = text => {
      demand(text.length <= LIST, '太长');
      try { return JSON.parse(text) ?? {}; } catch { demand(false, '不是 JSON'); }
    };
    const whole = (value, least, most) => Number.isInteger(value) && value >= least && value <= most;
    const text = (value, most = 200) => {
      demand(typeof value === 'string' && value.length <= most, '文字');
      return value;
    };
    const list = (value, most) => {
      demand(Array.isArray(value) && value.length <= most, '列表');
      return value;
    };

    const manifest = parse(manifestText), guests = parse(guestsText);
    for (const part of [manifest, guests]) demand(part.edition === edition && part.family === family, '不是这个版本');

    const files = {}, lengths = new Map();
    let total = 0, packed = 0;
    demand(typeof manifest.files === 'object' && manifest.files, '没有文件');
    const entries = Object.entries(manifest.files);
    demand(entries.length <= FILES, '文件太多');
    for (const [path, info] of entries) {
      const kind = path.match(KINDS)?.[1];
      const steps = path.split('/');
      demand(kind && path.length <= 200 && !/[A-Z\\:\x00-\x1f]/.test(path) && steps[0] !== 'guest' &&
        !steps.some(step => ['', '.', '..'].includes(step)), '路径');
      const {size, compressedSize, codec, sha256} = info ?? {};
      demand(whole(size, 0, FILE) && whole(compressedSize, 1, size + (64 << 10)), '大小');
      demand(typeof sha256 === 'string' && /^[a-f0-9]{64}$/.test(sha256), '摘要');
      demand((lengths.get(sha256) ?? compressedSize) === compressedSize, '大小');
      if (!lengths.has(sha256)) packed += compressedSize;
      lengths.set(sha256, compressedSize);
      total += size;
      files[path] = {url: `cas/${sha256}.${kind}${codec === 'raw' ? '' : '.zst'}`, size, compressedSize,
        codec: text(codec, 32), sha256, borrowed: true};
    }
    demand(total <= TOTAL && packed <= PACKED, '文件太大');

    const paths = [...new Set(list(guests.paths, FILES))];
    demand(paths.every(path => typeof path === 'string' && Object.hasOwn(files, path)) && paths.includes('data/data.txt'), '客方的文件');

    const characters = list(manifest.characters, 256).map(one => {
      const {id, name, nameZh = '', head = '', featured, secret, moves} = one ?? {};
      demand(whole(id, 0, 99999), '角色');
      return {
        id, name: text(name), nameZh: text(nameZh), head: Object.hasOwn(files, head) ? head : '',
        featured: !!featured, secret: !!secret,
        moves: list(moves, 512).map(move => {
          const {input, skill, raw = '', condition = '', note = '', cost = '', frame, mp, also} = move ?? {};
          const clean = {input, skill, raw, condition, note, cost};
          for (const key of Object.keys(clean)) text(clean[key]);
          if (frame != null) demand(whole(clean.frame = frame, 0, 9999), '招式');
          if (mp != null) demand(Number.isFinite(clean.mp = mp), '招式');
          if (also != null) clean.also = list(also, 32).map(where => text(where));
          return clean;
        }),
      };
    });
    demand(new Set(characters.map(({id}) => id)).size === characters.length, '角色');

    const wanted = isGuest(of) ? Object.fromEntries(paths.map(path => [path, files[path]])) : files;
    return {manifest: {edition, family, borrowed: true, characters, files: wanted}, paths};
  };

  // The same two lists in the form in which they are given away: without the music, recordings, and links of this site.
  function listsOf(of, {manifest, paths}) {
    const {edition, family, compression, characters} = manifest;
    const given = isGuest(of) ? paths.filter(path => path in manifest.files) : Object.keys(manifest.files);
    const files = Object.fromEntries(given.filter(path => KINDS.test(path)).map(path => {
      const {url, size, compressedSize, codec, sha256} = manifest.files[path];
      return [path, {url: 'cas/' + assetName(url), size, compressedSize, codec, sha256}];
    }));
    const sum = key => Object.values(files).reduce((bytes, info) => bytes + info[key], 0);
    return {
      manifest: {edition, family, fileCount: Object.keys(files).length, compression, totalBytes: sum('size'),
        compressedBytes: sum('compressedSize'), characters, files},
      guests: {edition, family, paths: paths.filter(path => path in files)},
    };
  }

  const toBytes = hex => Uint8Array.from(hex.match(/../g), pair => parseInt(pair, 16));
  const toHex = bytes => Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('');

  // Done early if `signal` says so.
  const sleep = (time, signal) => new Promise(done => {
    const timer = setTimeout(done, time);
    signal?.addEventListener('abort', () => {
      clearTimeout(timer);
      done();
    }, {once: true});
  });

  // Calls `take(sha256, bytes)` for each file in a stream, one after the other, as they come. Before each there is its
  // SHA-256 in 32 bytes and its length in four. `lengthOf` says how long it has to be, if anybody has asked for it.
  async function eachFile(stream, lengthOf, take) {
    const reader = stream.getReader();
    let part = new Uint8Array(HEAD), filled = 0, sha256 = '';
    try {
      for (;;) {
        const {done, value} = await reader.read();
        if (done) break;
        for (let at = 0; at < value.length;) {
          const some = value.subarray(at, at + part.length - filled);
          part.set(some, filled);
          filled += some.length;
          at += some.length;
          if (filled < part.length) break;
          filled = 0;
          if (sha256) {
            await take(sha256, part.buffer);
            part = new Uint8Array(HEAD);
            sha256 = '';
            continue;
          }
          sha256 = toHex(part.subarray(0, 32));
          const length = new DataView(part.buffer).getUint32(32);
          if (length !== lengthOf(sha256)) throw failure('对方给的不是要的文件', {wrong: true});
          part = new Uint8Array(length);
        }
      }
      if (filled || sha256) throw new Error('cut off');
    } finally {
      reader.cancel().catch(() => {});
    }
  }

  // Gets files from others in the room. The relay gives each player one answer at a time, so there are many files in
  // each. What is needed in a hurry does not wait for the answer that is on its way: that one is given up, and what has
  // not arrived of it is asked for again later.
  //
  // `address` and `pass` are for the relay. `most()` says how many bytes one answer may have by now. `holders(of)` lists the
  // others in the room who have it, each with the `id` from the relay, and whether they are `away` for a moment. Where there
  // is a direct way to one, its `ask(request, signal)` gives the same answer as the relay, much faster, see openNear().
  // `isExactly(sha256, bytes)` and `flaw(path, bytes, size)` look at what has come. The latter answers 0 if the engine can
  // open it. See createAssetQueue() for what the errors say.
  window.createTaker = ({fetch, address, pass, most, holders, isExactly, flaw}) => {
    const wanted = new Map(); // By name.
    const closing = new AbortController();
    let current = null, running = false;
    let speed = 0; // Bytes in a second, as far as is known.
    let trouble = '';
    let detour = false; // A direct answer has broken off. The next one comes through the relay.

    function end(file, error, bytes) {
      if (wanted.get(file.name) !== file) return;
      wanted.delete(file.name);
      if (error) file.fail(error);
      else file.done(bytes);
    }

    // The relay answers with a stream, or says why not. What may be different in a moment is asked for again.
    async function ask(request, except, signal) {
      const known = [...except].filter(id => id > 0);
      const body = JSON.stringify({...request, ...known.length && {except: known}});
      const later = (message, about) => failure(trouble = message, {offline: true, ...about});
      const near = !detour && holders(request.of).find(({id, ask}) => ask && !except.has(id));
      detour = false;
      // Who has nothing at the moment may have it again soon. Otherwise the relay finds somebody.
      if (near) try {
        const res = await near.ask(request, signal);
        if (res.headers.get('Content-Length') !== '0') {
          trouble = '';
          return {res, from: near.id, direct: true};
        }
      } catch (cause) {
        if (signal.aborted) throw cause;
      }
      for (let tries = 1; ; tries++) {
        let res, pause = tries;
        try {
          const headers = {Authorization: 'Bearer ' + pass};
          res = await fetch(address + '/want', {method: 'POST', body, signal, cache: 'no-store', headers});
        } catch (cause) {
          if (signal.aborted) throw cause;
          if (tries >= 3) throw later('联机服务没有回应取文件的请求', {cause});
        }
        if (res?.ok) {
          trouble = '';
          return {res, from: Number(res.headers.get('X-From')) || 0};
        }
        if (res) {
          const {error} = await res.json().catch(() => ({}));
          if (res.status === 404 && error === 'nobody') {
            const left = holders(request.of).filter(({id}) => !known.includes(id));
            if (left.some(({away}) => away)) throw later('能给文件的人暂时不在');
            // Those who are here have given nothing. That may be different the next time.
            throw failure('房间里没有人能给这些文件', {gone: !left.length});
          }
          pause = Number(res.headers.get('Retry-After')) || 1;
          if (![429, 503].includes(res.status)) throw later(`联机服务不让取文件（HTTP ${res.status}）`);
          if (pause > 30 || tries >= 20) throw later('这个房间传的文件太多了');
        }
        await sleep(pause * 1000, signal);
        signal.throwIfAborted();
      }
    }

    // What belongs into one answer: whatever is in a hurry first, in the order in which it was asked for.
    function choose() {
      const all = [...wanted.values()], first = all.find(({hurry}) => hurry) ?? all[0];
      const kind = ({of, hurry, refused}) => [of, hurry, ...[...refused].sort()].join();
      // As much as comes in about one and a half seconds. Then there is not much to give up when something is urgent.
      const limit = Math.min(most(), Math.max(64 << 10, speed * 1.5 || 256 << 10));
      const batch = new Map();
      let bytes = 0;
      for (const file of all) {
        if (kind(file) !== kind(first) || batch.has(file.sha256)) continue;
        if (file !== first && bytes + file.packed > limit || batch.size === NAMES) break;
        batch.set(file.sha256, file);
        bytes += file.packed;
      }
      return batch;
    }

    async function bring(batch, signal) {
      const left = new Map(batch), [{of, refused}] = batch.values(), began = performance.now();
      let bytes = 0, from = 0, direct = false;
      // Somebody else may have it. Who did not want to give their number is only asked a few times.
      const refuse = file => {
        file.refused.add(from || -1 - file.refused.size);
        if (file.refused.size >= 6) end(file, failure('房间里没有人能给这个文件', {gone: true}));
      };
      try {
        const answer = await ask({want: 'blobs', of, sha: [...left.keys()]}, refused, signal);
        ({from, direct = false} = answer);
        await eachFile(answer.res.body, sha256 => left.get(sha256)?.packed, async (sha256, content) => {
          const file = left.get(sha256);
          left.delete(sha256);
          bytes += content.byteLength;
          if (!await isExactly(sha256, content)) return refuse(file);
          if (flaw(file.path, content, file.size)) end(file, failure('取来的文件引擎打不开', {gone: true, unfit: true}));
          else end(file, null, content);
        });
      } catch (error) {
        if (!error.wrong) {
          detour = direct && !signal.aborted;
          throw error;
        }
      } finally {
        const time = (performance.now() - began) / 1000;
        if (bytes > 32 << 10 && time > .05) speed = speed ? (speed + bytes / time) / 2 : bytes / time;
      }
      left.forEach(refuse);
    }

    async function run() {
      if (running) return;
      running = true;
      await sleep(0); // Those who ask at the same time share an answer.
      for (let misses = 0; wanted.size && !closing.signal.aborted;) {
        const batch = choose(), abort = new AbortController();
        const files = [...batch.values()];
        current = {files, hurry: files[0].hurry, abort};
        try {
          await bring(batch, abort.signal);
          misses = 0;
        } catch (error) {
          if (abort.signal.aborted) continue;
          if (files.some(file => !wanted.has(file.name))) misses = 0; // It broke, but some have come.
          else if (error.explained || ++misses > 3) {
            misses = 0;
            for (const file of files) end(file, error.explained ? error : failure('文件传到一半断了', {offline: true}));
          } else await sleep(500 * misses, abort.signal);
        }
      }
      current = null;
      running = false;
    }

    // Answers only come from `only`, if that is named.
    async function text(want, of, refused, only) {
      const {signal} = closing;
      const except = new Set([...refused, ...only ? holders(of).map(({id}) => id).filter(id => id !== only) : []]);
      for (let tries = 1; ; tries++) {
        const {res, from, direct = false} = await ask({want, of}, except, signal);
        if (Number(res.headers.get('Content-Length')) > LIST) {
          res.body?.cancel().catch(() => {});
          throw failure('取来的文件清单太长', {wrong: true, from});
        }
        try { return {from, text: await res.text()}; } catch (cause) {
          if (signal.aborted) throw cause;
          detour = direct;
          if (tries === 3) throw failure('文件清单传到一半断了', {cause, offline: true});
        }
      }
    }

    return {
      // What readGiven() makes of the two lists. Both come from the same player, because sites differ. Somebody who gives
      // a wrong one, or only one of them, is not asked again.
      async list(of) {
        const except = new Set();
        for (;;) {
          let from = 0;
          try {
            const manifest = await text('manifest', of, except);
            from = manifest.from;
            const guests = await text('guests', of, except, from);
            return window.readGiven(of, manifest.text, guests.text);
          } catch (error) {
            from ||= error.from;
            if (!error.explained || error.offline || !from || except.has(from)) throw error;
            except.add(from);
          }
        }
      },

      // The content of one file. `path` is that in the manifest of `of`, which gives `info`.
      file({of, path, info, hurry = false}, signal) {
        const name = assetName(info.url);
        let file = wanted.get(name);
        if (file) {
          if (hurry) this.hasten(info);
        } else {
          file = {name, of, path, hurry, sha256: info.sha256, size: info.size, packed: info.compressedSize, refused: new Set()};
          file.promise = new Promise((done, fail) => Object.assign(file, {done, fail}));
          wanted.set(name, file);
          if (closing.signal.aborted) end(file, failure('已经离开房间', {gone: true}));
          if (hurry && current && !current.hurry) current.abort.abort();
        }
        signal?.addEventListener('abort', () => {
          end(file, signal.reason);
          if (current?.files.every(({name}) => !wanted.has(name))) current.abort.abort();
        }, {once: true});
        run();
        return file.promise;
      },

      // Somebody waits for a file that was asked for without hurry. One that is on its way already stays there.
      hasten(info) {
        const file = wanted.get(assetName(info.url));
        if (!file || file.hurry) return;
        file.hurry = true;
        if (current && !current.hurry && !current.files.includes(file)) current.abort.abort();
      },

      speed: () => speed,
      // Why nothing comes at the moment, if the relay says so or does not say anything.
      trouble: () => trouble,

      close() {
        closing.abort();
        current?.abort.abort();
        for (const file of [...wanted.values()]) end(file, failure('已经离开房间', {gone: true}));
      },
    };
  };

  // Everything about files from and for others in the room, for the page that has a site of its own.
  //
  // `linkOf(path)` is where the site has a JSON file, and `download(path, info)` brings one of its game files. `engine` is
  // the Module of the page, which looks at what others give.
  window.createExchange = ({fetch, linkOf, download, assets, borrowed, engine}) => {
    const answers = new Map(); // What the site says it has, by path.
    const shelves = new Map(); // The lists of its own editions.
    let own = [], line = null;

    // Whether the site has a JSON file, or null if that is not clear. Some sites answer with a page instead of an error.
    function onSite(path) {
      if (!answers.has(path)) answers.set(path, (async () => {
        try {
          const res = await fetch(linkOf(path), {method: 'HEAD', cache: 'no-cache'});
          if (res.ok) return !/html/.test(res.headers.get('Content-Type'));
          if ([404, 410].includes(res.status)) return false;
        } catch {}
        answers.delete(path);
        return null;
      })());
      return answers.get(path);
    }
    async function siteHas(of) {
      const paths = [`manifests/${editionOf(of)}.json`, ...isGuest(of) ? [`guests/${editionOf(of)}.json`] : []];
      const known = await Promise.all(paths.map(onSite));
      return known.includes(false) ? false : known.includes(null) ? null : true;
    }

    async function lookAround() {
      const has = await Promise.all(Object.keys(FAMILIES).map(edition => siteHas('guest:' + edition)));
      own = Object.keys(FAMILIES).filter((edition, i) => has[i]);
    }
    async function isOpen(address) {
      try {
        const res = await fetch(address, {cache: 'no-store', signal: AbortSignal.timeout(3000)});
        return res.ok && !!(await res.json()).files;
      } catch {
        return false;
      }
    }

    const dataOf = list => Object.entries(list.manifest.files).filter(([path]) => DATA.test(path));
    // What others have given is of use in a room as soon as the engine can load it. There the last that came is the right
    // one, because it came for this room. Elsewhere the rest would never come, so something complete is better.
    function lend(of) {
      const usable = borrowed.versions(of).filter(list => !assets.lacks(dataOf(list).map(([, {url}]) => url)).length);
      return !line && usable.find(({whole}) => whole) || usable[0] || null;
    }
    const isComplete = of => !!lend(of)?.whole;

    // The list of something that this page can give, with its files by their digest.
    async function shelf(of) {
      const edition = editionOf(of);
      if (own.includes(edition)) {
        if (!shelves.has(edition)) {
          const json = async path => {
            const res = await fetch(linkOf(path), {cache: 'no-cache'});
            if (!res.ok) throw new Error('HTTP ' + res.status);
            return res.json();
          };
          const reading = Promise.all([json(`manifests/${edition}.json`), json(`guests/${edition}.json`)])
            .then(([manifest, {paths}]) => shelfOf({manifest, paths}));
          shelves.set(edition, reading);
          reading.catch(() => shelves.delete(edition));
        }
        return shelves.get(edition);
      }
      return isComplete(of) ? shelfOf(lend(of)) : null;
    }
    const shelfOf = list => ({...list, files: new Map(Object.entries(list.manifest.files)
      .filter(([path, {sha256}]) => KINDS.test(path) && sha256).map(([path, info]) => [info.sha256, [path, info]]))});

    // What somebody asks for, as the relay wants to have it. What is not here is left out.
    // More than the `limit` is left out, except for the first file. Nobody waits for it any more after `signal`.
    async function collect({want, of, sha, limit = Infinity, signal}) {
      const found = window.lends(share(), of) && await shelf(of);
      if (!found) return '';
      if (want !== 'blobs') return JSON.stringify(listsOf(of, found)[want]);
      let bytes = 0;
      const wanted = sha.filter(name => found.files.has(name))
        .filter((name, i) => (bytes += found.files.get(name)[1].compressedSize) <= limit || !i);
      const contents = new Map(), queue = [...wanted];
      const get = async (name, list) => {
        const [path, info] = list.files.get(name);
        return await assets.peek(info.url) ?? await download(path, info);
      };
      // The links to the files of the site may have expired since. Then a new list has new ones.
      let renewed;
      const again = async name => {
        if (found.manifest.borrowed) return;
        shelves.delete(editionOf(of));
        return get(name, await (renewed ??= shelf(of)));
      };
      await Promise.all(Array.from({length: 8}, async () => {
        for (let name; !signal?.aborted && (name = queue.shift());) {
          const bytes = await get(name, found).catch(() => again(name)).catch(() => null);
          if (bytes) contents.set(name, bytes);
        }
      }));
      return new Blob(wanted.filter(name => contents.has(name)).flatMap(name => {
        const head = new Uint8Array(HEAD);
        head.set(toBytes(name));
        new DataView(head.buffer).setUint32(32, contents.get(name).byteLength);
        return [head, contents.get(name)];
      }));
    }

    async function fetchLent(edition, path, info, hurry, signal) {
      const kept = await assets.peek(info.url);
      if (kept) return kept;
      signal?.throwIfAborted();
      if (!line?.taker) throw failure('这个文件要到有它的房间里才能取', {offline: true});
      const [, guest, inner] = path.match(/^guest\/(\w+)\/(.*)/) ?? [];
      const bytes = await line.taker.file({of: guest ? 'guest:' + guest : edition, path: inner ?? path, info, hurry}, signal);
      await assets.put(info.url, bytes);
      return bytes;
    }

    function share() {
      if (!line?.open) return [];
      const given = borrowed.all().filter(isComplete);
      return [...own, ...given.filter(of => !window.lends(own, of) && !(isGuest(of) && given.includes(editionOf(of))))];
    }

    return {
      // Why this page cannot take files from others, or nothing if it can.
      problem: () => !engine.canBorrow?.() ? '引擎未更新，不能使用别人给的文件，请重新构建游戏'
        : !assets.canCheck() ? '这样打开的网页不能核对文件，不能向别人取。请用 127.0.0.1 或 HTTPS 的地址打开' : '',

      siteHas,
      // For loadManifest().
      lend,

      // Whether others have given the edition with this JSON file, and the site still does not have it.
      async isGone(path) {
        await borrowed.ready;
        const [, edition] = path.match(/(\w+)\.json$/);
        return borrowed.all().some(of => editionOf(of) === edition) && await onSite(path) === false;
      },

      // What the site does not have of an edition with these guests, and only others can give.
      async given(edition, guests) {
        await borrowed.ready;
        const sets = [edition, ...guests.map(guest => 'guest:' + guest)];
        const has = await Promise.all(sets.map(siteHas));
        return sets.filter((of, i) => has[i] === false);
      },
      // What is missing of that. In a room it is enough if the engine can load it. Elsewhere nobody gives the rest, so it
      // has to be `whole`.
      async lacks(edition, guests, whole = false) {
        return (await this.given(edition, guests)).filter(of => whole ? !isComplete(of) : !lend(of));
      },
      isComplete,
      // Where that would come from now: the `site`, or others who have given it `whole`, a `part` or `none` of it.
      async stock(of) {
        await borrowed.ready;
        if (await siteHas(of) !== false) return 'site';
        return isComplete(of) ? 'whole' : borrowed.versions(of).length ? 'part' : 'none';
      },
      // The engine cannot use what it has just been lent. There may be something older that it can. Without `sets`,
      // everything goes.
      async forget(sets) {
        const lent = sets ? sets.map(lend).filter(Boolean) : borrowed.all().flatMap(of => borrowed.versions(of));
        await borrowed.drop(...new Set(lent.map(({key}) => key)));
      },
      tidy: () => borrowed.tidy(),

      // Before this page enters a room, or comes back to it: whether its relay passes files on, and what this page could
      // give then. What is on its way goes on.
      async prepare(server, giving) {
        const address = window.filesAddress(server);
        const [reachable] = await Promise.all([isOpen(address), borrowed.ready, lookAround()]);
        if (line?.address !== address) this.leave();
        line = Object.assign(line ?? {address}, {reachable, open: reachable && giving});
      },
      reachable: () => !!line?.reachable,
      share,

      // This page has a seat, and may have had it before. `most` and `holders` are those of createTaker().
      enter({pass, most, holders}) {
        if (!line || !pass || line.taker && line.pass === pass) return;
        line.taker?.close();
        line.pass = pass;
        line.taker = window.createTaker({
          fetch, address: line.address, pass, most, holders,
          isExactly: assets.isExactly, flaw: (path, bytes, size) => engine.checkGiven(path, bytes, size),
        });
      },
      leave() {
        line?.taker?.close();
        line = null;
      },

      // Gets what the engine needs to load these. The rest comes one by one, see bring(). As long as there is a room, a
      // broken line only holds it up. `progress({of, here, total})` counts bytes. There is no total before the list is here.
      async take(sets, progress = () => {}) {
        const taker = line?.taker;
        if (!taker) throw failure('联机服务没有让本页取文件');
        const insist = async work => {
          for (let tries = 1; ;) {
            try { return await work(); } catch (error) {
              if (error.gone || error.wrong || line?.taker !== taker || !error.offline && tries++ >= 3) throw error;
              await sleep(2000);
            }
          }
        };
        for (const of of sets) {
          progress({of, here: 0, total: 0});
          const {manifest, paths} = await insist(() => taker.list(of));
          await borrowed.keep(of, manifest, paths);
          const needed = new Map(dataOf({manifest}).map(([path, info]) => [info.url, [path, info]]));
          const missing = assets.lacks([...needed.keys()]).map(url => needed.get(url));
          const total = missing.reduce((bytes, [, {compressedSize}]) => bytes + compressedSize, 0);
          let here = 0;
          progress({of, here, total});
          await Promise.all(missing.map(async ([path, info]) => {
            await assets.put(info.url, await insist(() => taker.file({of, path, info, hurry: true})));
            progress({of, here: here += info.compressedSize, total});
          }));
        }
      },

      // One file of the `edition` on the page, under the path that loadManifest() gives it. See createAssetQueue(). If it
      // does not come, the error says that it was `lent`.
      bring: (...file) => fetchLent(...file).catch(error => { throw Object.assign(error, {lent: true}); }),
      hasten: info => line?.taker?.hasten(info),
      speed: () => line?.taker?.speed() ?? 0,
      trouble: () => line?.taker?.trouble() ?? '',

      // What somebody else gets who asks this page directly. The relay does not stand in between, so nobody has looked at
      // the question yet. Nothing is as good an answer as any.
      async answer({want, of, sha} = {}, signal) {
        if (!['manifest', 'guests', 'blobs'].includes(want) || typeof of !== 'string') return '';
        if (want !== 'blobs') return collect({want, of});
        if (!Array.isArray(sha) || sha.length > NAMES || new Set(sha).size < sha.length) return '';
        return collect({want, of, sha, limit: 1 << 20, signal});
      },
      // The relay asks for something that somebody else needs. An empty answer says that it is not to be had here.
      async give(id) {
        if (!line) return;
        const {address} = line;
        const headers = {Authorization: 'Bearer ' + id};
        const post = (path, body) => fetch(address + path, {method: 'POST', body, cache: 'no-store', headers});
        try {
          const res = await post('/offer');
          if (res.ok) await post('/give', await collect(await res.json()).catch(() => ''));
        } catch {} // The relay asks somebody else after a while.
      },
    };
  };
}
