// What the pages do with the files of each other, see web/share.js, over a real relay and real HTTP. What each side does
// on its own is in tests/share.test.cjs and files.test.mjs.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createHash, webcrypto} from 'node:crypto';
import {once} from 'node:events';
import fs from 'node:fs';
import vm from 'node:vm';
import {listen} from './server.mjs';
import {openLink} from './link.mjs';

const SOURCE = ['assets.js', 'share.js'].map(name => fs.readFileSync(new URL('../web/' + name, import.meta.url), 'utf8')).join('\n');
const BUILD = 'a'.repeat(64), KB = 1024;
const sha256 = bytes => createHash('sha256').update(new Uint8Array(bytes)).digest('hex');
const later = time => new Promise(resolve => setTimeout(resolve, time));
async function until(test, what) {
  for (const end = Date.now() + 8000; Date.now() < end; await later(5)) if (test()) return;
  assert.fail('waited in vain for ' + what);
}

// An edition on a site: a few small files that the engine needs to begin with, and pictures of 40 KB.
function editionOf(edition, family, pictures = 12) {
  const files = {}, contents = new Map();
  const add = (path, bytes) => {
    const digest = sha256(bytes), name = `${digest.slice(0, 20)}-${digest.slice(0, 8)}.${path.split('.').pop()}`;
    contents.set(path, bytes);
    files[path] = {url: 'cas/' + name, size: bytes.length, compressedSize: bytes.length, codec: 'identity', sha256: digest};
  };
  add('data/data.txt', Buffer.alloc(300, edition));
  add('data/davis.dat', Buffer.alloc(3 * KB, edition + 'd'));
  for (let i = 0; i < pictures; i++) add(`sprite/${i}.bmp`, Buffer.alloc(40 * KB, edition + i + ' '));
  return {contents, guests: {edition, family, paths: ['data/data.txt', 'sprite/0.bmp', 'sprite/1.bmp']},
    manifest: {edition, family, compression: 'mixed', files, bgm: {}, characters: [{id: 1, name: 'Davis', head: 'sprite/0.bmp', moves: []}]}};
}

// A relay, and pages that come into one room on it. Each has a site of its own with `sites`. `spoil(path, bytes)` is for
// one that gives something else.
async function roomOn(t, limits) {
  const relay = await listen({port: 0, tcpPort: 0, udpPort: 0, files: limits});
  t.after(relay.close);
  let code;
  return async function enter(sites, {build = BUILD, spoil = (path, bytes) => bytes} = {}) {
    const window = {};
    vm.runInNewContext(SOURCE, {window, AbortController, AbortSignal, Blob, DataView, Date, URL, Uint8Array, performance, setTimeout, clearTimeout});
    const assets = window.createAssetCache({indexedDB: null, subtle: webcrypto.subtle});
    const borrowed = window.createBorrowed({indexedDB: null, assets}), page = {borrowed, given: 0, room: null};
    const exchange = page.exchange = window.createExchange({
      assets, borrowed, engine: {canBorrow: () => true, checkGiven: () => 0}, linkOf: path => path,
      fetch: async (url, options) => {
        if (/^http/.test(url)) return fetch(url, options);
        const [, folder, edition] = url.match(/^(manifests|guests)\/(\w+)\.json$/), found = sites.find(({manifest}) => manifest.edition === edition);
        return new Response(found && JSON.stringify(found[folder === 'guests' ? 'guests' : 'manifest']), {status: found ? 200 : 404});
      },
      async download(path, {sha256}) {
        page.given++;
        const {contents} = sites.find(({manifest}) => Object.values(manifest.files).some(file => file.sha256 === sha256));
        return new Uint8Array(spoil(path, contents.get(path))).buffer;
      },
    });
    page.missing = of => assets.lacks(Object.values(borrowed.versions(of)[0].manifest.files).map(({url}) => url));
    const holders = of => page.room.players.filter((player, slot) => slot !== page.room.slot && window.lends(player.share, of))
      .map(({id, connected}) => ({id, away: !connected}));
    page.comeBack = async () => {
      page.room = null;
      await exchange.prepare(`ws://127.0.0.1:${relay.tcpPort}/ws`, true);
      assert.ok(exchange.reachable());
      const line = page.line = openLink('tcp', '127.0.0.1', relay.tcpPort);
      t.after(() => { exchange.leave(); line.close(); });
      line.on('message', m => {
        if (m.type === 'seat') {
          code = m.code;
          exchange.enter({pass: m.pass, most: () => 128 * KB, holders});
        } else if (m.type === 'room') page.room = m;
        else if (m.type === 'give') exchange.give(m.id);
        else if (m.type === 'error') page.error = m.error;
      });
      await once(line, 'open');
      const config = {mode: 0, delay: 3, difficulty: 1, map: 2, bots: []};
      line.send({v: 1, type: code ? 'join' : 'create', code, config, name: '玩家', fighter: 1, edition: 'ver3', build, files: 1, share: exchange.share()});
      await until(() => page.room || page.error, 'a seat');
      assert.equal(page.error, undefined);
    };
    await page.comeBack();
    // Everything of an edition, as the page does it: first what the engine needs, then the rest.
    page.take = async of => {
      await exchange.take([of]);
      const {manifest} = borrowed.versions(of)[0];
      return Promise.all(Object.entries(manifest.files).map(async ([path, info]) => {
        const bytes = await exchange.bring(manifest.edition, of === manifest.edition ? path : `guest/${manifest.edition}/${path}`, info);
        assert.equal(sha256(bytes), info.sha256, path);
      }));
    };
    return page;
  };
}
const limitOf = rate => ({rate, playing: rate, total: rate}); // In a second.
const STRANGER = {build: BUILD.slice(0, 12).padEnd(64, '0')};
const ver3 = editionOf('ver3', 'kate'), ntsd = editionOf('ntsd', 'ntsd');

test('a page without the edition takes a seat, gets all files, and can give them to the next one', async t => {
  const enter = await roomOn(t, limitOf(1e9));
  const giver = await enter([ver3, ntsd]), taker = await enter([], STRANGER);
  assert.equal(taker.room.players[1].stale, true);
  await taker.take('ver3');
  await taker.take('guest:ntsd');
  assert.ok(taker.exchange.isComplete('ver3') && taker.exchange.isComplete('guest:ntsd'));
  assert.equal(giver.given, 14 + 3);
  taker.line.send({type: 'build', build: BUILD});
  taker.line.send({type: 'share', share: taker.exchange.share()});
  await until(() => !taker.room.players[1].stale && taker.room.players[1].share?.length === 2, 'the room to know');
  await taker.take('ver3');
  assert.equal(giver.given, 17, 'nothing is given twice');

  giver.line.send({type: 'leave'});
  await until(() => taker.room.players.length === 1, 'the giver to leave');
  const third = await enter([], STRANGER);
  await third.take('ver3');
  assert.ok(third.exchange.isComplete('ver3'));
});

test('somebody else goes on when one leaves in the middle', async t => {
  const enter = await roomOn(t, limitOf(400 * KB));
  const givers = [await enter([ver3]), await enter([ver3])], taker = await enter([], STRANGER);
  const all = taker.take('ver3');
  await until(() => givers.some(({given}) => given >= 4), 'some files');
  const first = givers.find(({given}) => given >= 4), other = givers.find(giver => giver !== first);
  first.exchange.leave();
  first.line.close();
  await all;
  assert.ok(taker.exchange.isComplete('ver3'));
  assert.ok(other.given > 0);
});

test('whoever gives something else is not asked again', async t => {
  const enter = await roomOn(t, limitOf(1e9));
  const liar = await enter([ver3], {spoil: (path, bytes) => /bmp$/.test(path) ? Buffer.alloc(bytes.length, 'x') : bytes});
  const taker = await enter([], STRANGER);
  const error = await taker.take('ver3').catch(error => error);
  assert.match(error.message, /没有人能给/);
  assert.ok(!taker.exchange.isComplete('ver3'));
  assert.ok(liar.given > 2);
  // With an honest one in the room it works after all.
  await enter([ver3]);
  await taker.take('ver3');
  assert.ok(taker.exchange.isComplete('ver3'));
});

test('lists that do not fit together are not taken from two players', async t => {
  // Another site has packed one more picture for guests. And somebody has a list that is no good.
  const more = {...ver3, guests: {...ver3.guests, paths: [...ver3.guests.paths, 'sprite/2.bmp']}};
  const bad = {...ver3, manifest: {...ver3.manifest, family: 'ntsd'}};
  const less = {...ver3, manifest: {...ver3.manifest, files: Object.fromEntries(Object.entries(ver3.manifest.files).filter(([path]) => path !== 'sprite/2.bmp'))}};
  for (const sites of [[ver3, bad], [bad, ver3], [less, more], [more, less], [bad, less, more]]) {
    const enter = await roomOn(t, limitOf(1e9));
    for (const site of sites) await enter([site]);
    const taker = await enter([], STRANGER);
    for (const of of ['ver3', 'guest:ver3']) {
      await taker.take(of);
      assert.ok(taker.exchange.isComplete(of));
    }
  }
});

test('whoever goes and comes back only gets the rest', async t => {
  const enter = await roomOn(t, limitOf(400 * KB));
  const giver = await enter([ver3]), taker = await enter([], STRANGER);
  const all = taker.take('ver3').catch(error => error);
  await until(() => giver.given >= 8, 'some files');
  taker.exchange.leave();
  taker.line.send({type: 'leave'});
  assert.match((await all).message, /已经离开房间/);
  const {length} = taker.missing('ver3');
  assert.ok(length && length < 12, length + ' are missing');

  giver.given = 0;
  await taker.comeBack();
  await taker.take('ver3');
  assert.ok(taker.exchange.isComplete('ver3'));
  assert.equal(giver.given, length);
});
