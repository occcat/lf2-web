import test from 'node:test';
import assert from 'node:assert/strict';
import {createHash, randomBytes} from 'node:crypto';
import {once} from 'node:events';
import http from 'node:http';
import {listen} from './server.mjs';
import {openLink} from './link.mjs';
import {LIMITS, settings} from './files.mjs';

const base = {edition: 'ver3', build: 'a'.repeat(64), v: 1, name: '队员', fighter: 11, files: 1};
const config = {mode: 0, delay: 3, difficulty: 1, map: 2, bots: []};
const sha = (...texts) => texts.map(text => createHash('sha256').update(text).digest('hex'));
const later = time => new Promise(resolve => setTimeout(resolve, time));
async function until(test, what) {
  for (const end = Date.now() + 4000; Date.now() < end; await later(2)) if (test()) return;
  assert.fail('waited in vain for ' + what);
}

// A relay with one room or more. Everybody is there over TCP and lends what `shares` says, with nothing for a client that
// is too old to know about it. Names of limits that matter to a test are in `limits`.
async function relay(t, limits) {
  const s = await listen({port: 0, tcpPort: 0, udpPort: 0, files: limits});
  t.after(s.close);
  const post = (path, key, body, headers, signal) => fetch('http://127.0.0.1:' + s.tcpPort + '/files' + path,
    {method: 'POST', body, signal, headers: {...(key && {authorization: 'Bearer ' + key}), ...headers}});
  async function person(hello, share) {
    const line = openLink('tcp', '127.0.0.1', s.tcpPort), heard = [], asked = [];
    t.after(() => line.close());
    line.on('message', m => (m.type === 'give' ? asked : heard).push(m));
    await once(line, 'open');
    const {files, ...older} = base;
    line.send({...(share ? {...base, share} : older), ...hello});
    await until(() => heard.some(m => m.type === 'seat'), 'a seat');
    const {pass, code, ticket} = heard.find(m => m.type === 'seat');
    const me = {line, heard, pass, code, ticket,
      last: type => heard.findLast(m => m.type === type),
      want: (want, signal) => post('/want', pass, JSON.stringify(want), {}, signal),
      // The next thing this one is asked to give.
      async asked() {
        await until(() => asked.length, 'somebody to be asked');
        return asked.shift().id;
      },
      isAsked: () => asked.length,
      async gives(bytes) {
        const key = await me.asked(), offer = await (await post('/offer', key)).json();
        return {offer, answer: await post('/give', key, bytes)};
      }};
    return me;
  }
  async function room(...shares) {
    const host = await person({type: 'create', config}, shares[0]), team = [host];
    for (const share of shares.slice(1)) team.push(await person({type: 'join', code: host.code}, share));
    return team;
  }
  return {s, post, person, room, url: 'http://127.0.0.1:' + s.tcpPort};
}
const manifest = {want: 'manifest', of: 'ntsd'};
// An upload of which only the first part comes, until it is given up.
function beginning(port, key, length, bytes) {
  const req = http.request({port, method: 'POST', path: '/files/give', agent: false,
    headers: {authorization: 'Bearer ' + key, 'content-length': length}});
  const end = new Promise(resolve => req.on('error', () => resolve('broken')).on('response', res => resolve(res.statusCode)));
  req.write(bytes);
  return {req, end};
}
// What arrives, and whether it was all of it.
async function arrives(res) {
  const parts = [];
  try { for await (const part of res.body) parts.push(part); } catch { return {bytes: Buffer.concat(parts), whole: false}; }
  return {bytes: Buffer.concat(parts), whole: true};
}

test('what one player of a room asks for comes from another one, byte by byte', async t => {
  const {s, room, url} = await relay(t, {rate: 1e9, total: 1e9});
  const [a, b] = await room([], ['ntsd']);
  assert.deepEqual(await (await fetch(url + '/files')).json(), {files: 1, most: 8 * 1024 * 1024});
  const bytes = randomBytes(1_000_003), names = sha('one', 'two');
  for (const [want, offer] of [[{want: 'blobs', of: 'ntsd', sha: names, except: [7]}, {want: 'blobs', of: 'ntsd', sha: names}],
    [manifest, manifest], [{want: 'guests', of: 'guest:ntsd'}, {want: 'guests', of: 'guest:ntsd'}]]) {
    const coming = a.want(want), came = coming.then(arrives), given = await b.gives(bytes), res = await coming;
    assert.deepEqual(given.offer, offer);
    assert.deepEqual([given.answer.status, await given.answer.json()], [200, {}]);
    assert.deepEqual([res.status, res.headers.get('x-from'), res.headers.get('content-length')], [200, '2', '1000003']);
    assert(bytes.equals((await came).bytes));
  }
  assert.deepEqual([s.files.jobs.size, s.files.gives.size, a.isAsked()], [0, 0, 0]);
  assert(!JSON.stringify(b.heard).includes(a.pass));
});

test('whoever lends an edition lends its part for guests too, and nobody is asked for what was not offered', async t => {
  const {room} = await relay(t);
  const [a, whole, part, old] = await room(['ver1'], ['ntsd'], ['guest:ntsd'], null);
  for (const [want, from] of [[{...manifest, of: 'ver2'}, null], [{...manifest, of: 'ver1'}, null], // Only its own.
    [{...manifest, except: [2]}, null], [manifest, whole], [{...manifest, of: 'guest:ntsd', except: [2]}, part]]) {
    const coming = a.want(want);
    if (from) await from.gives('x');
    assert.equal((await coming).status, from ? 200 : 404, JSON.stringify(want));
  }
  assert.deepEqual([whole, part, old, a].map(p => p.isAsked()), [0, 0, 0, 0]);
  assert.equal(old.pass, undefined);
});

test('a request with anything wrong in it is turned down and bothers nobody', async t => {
  const {s, room, post, url} = await relay(t);
  const [a, b] = await room([], ['ntsd']), status = async (...args) => (await post(...args)).status;
  const names = Array.from({length: 257}, (_, i) => sha(String(i))[0]);
  const blobs = {want: 'blobs', of: 'ntsd', sha: names.slice(0, 2)};
  for (const wrong of ['', 'x', 'null', '[]', '1', ...[{}, {want: 'blobs'}, {...manifest, of: 'ver4'}, {...manifest, of: null},
    {...manifest, of: ['ntsd']}, {...manifest, want: 'bgm'}, {...manifest, want: undefined}, {...manifest, sha: names.slice(0, 1)},
    {...blobs, sha: undefined}, {...blobs, sha: []}, {...blobs, sha: names}, {...blobs, sha: [names[0], names[0]]},
    {...blobs, sha: names[0]}, {...blobs, sha: [names[0].toUpperCase()]}, {...blobs, sha: [names[0].slice(1)]},
    {...blobs, sha: [[names[0]]]}, {...blobs, sha: ['../' + names[0].slice(3)]}, {...blobs, sha: {length: 1}},
    {...manifest, except: 2}, {...manifest, except: ['2']}, {...manifest, except: [null]},
    {...manifest, except: Array(17).fill(1)}].map(data => JSON.stringify(data))]) {
    assert.equal(await status('/want', a.pass, wrong), 400, wrong);
  }
  assert.equal(await status('/want', a.pass, ' '.repeat(32769)), 413);
  for (const key of [undefined, 'x', b.ticket, a.ticket]) assert.equal(await status('/want', key, JSON.stringify(manifest)), 401);
  for (const path of ['/offer', '/give']) for (const key of [undefined, 'x', a.pass]) assert.equal(await status(path, key), 410);
  for (const path of ['/', '/other', '/want/', '/want?x', '/give/x']) assert.equal(await status(path, a.pass, '{}'), 404, path);
  for (const [path, method] of [['', 'POST'], ['/want', 'GET'], ['/give', 'DELETE'], ['/offer', 'GET']])
    assert.equal((await fetch(url + '/files' + path, {method, headers: {authorization: 'Bearer ' + a.pass}})).status, 405);
  assert.equal(b.isAsked() + s.files.jobs.size, 0);

  // The most that can be asked for.
  const coming = a.want({...blobs, sha: names.slice(1)}), {offer} = await b.gives('x');
  assert.deepEqual([offer.sha, (await coming).status], [names.slice(1), 200]);

  // The seat is gone, and so is what it was good for.
  a.line.send({type: 'leave'});
  await until(() => a.last('left'), 'the end');
  assert.equal(await status('/want', a.pass, JSON.stringify(manifest)), 401);
});

test('what is given has to come with its length, in time and after a look at the list', async t => {
  const {room, post, s} = await relay(t, {most: 1000});
  const [a, b] = await room([], ['ntsd']);
  const coming = a.want(manifest), key = await b.asked();
  assert.equal((await post('/give', key, 'too early')).status, 410);
  for (let i = 0; i < 2; i++) assert.deepEqual(await (await post('/offer', key)).json(), manifest, 'as often as it takes');
  const chunked = await fetch('http://127.0.0.1:' + s.port + '/files/give', {method: 'POST', duplex: 'half',
    headers: {authorization: 'Bearer ' + key}, body: new Blob(['abc']).stream()});
  assert.equal(chunked.status, 411);
  assert.equal((await post('/give', key, 'x'.repeat(1000))).status, 200);
  assert.equal((await arrives(await coming)).bytes.length, 1000);
  for (const path of ['/offer', '/give']) assert.equal((await post(path, key, 'again')).status, 410);

  const second = a.want(manifest);
  assert.equal((await b.gives('x'.repeat(1001))).answer.status, 413);
  assert.equal((await second).status, 404);
});

test('the line stays open for the next request, unless there is something on it that nobody wants', async t => {
  const {room, s} = await relay(t), [a, b] = await room([], ['ntsd']);
  const agent = new http.Agent({keepAlive: true, maxSockets: 1});
  t.after(() => agent.destroy());
  const ask = (method, path, key, body = '', part = body) => new Promise((resolve, reject) => {
    const req = http.request({port: s.port, method, path: '/files' + path, agent, headers: {authorization: 'Bearer ' + key,
      'content-length': body.length}});
    req.on('response', res => res.resume().on('end', () => resolve([res.statusCode, res.headers.connection, req.reusedSocket])));
    req.on('error', reject).write(part);
    if (part === body) req.end();
  });
  assert.deepEqual(await ask('GET', '', 'x'), [200, 'keep-alive', false]);
  assert.deepEqual(await ask('OPTIONS', '/want', 'x'), [204, 'keep-alive', true]);
  assert.deepEqual(await ask('POST', '/offer', 'x'), [410, 'keep-alive', true]);
  assert.deepEqual(await ask('POST', '/want', a.pass, '{}'), [400, 'keep-alive', true]);
  // A browser sends an upload again by itself if the line breaks, and by then nobody waits for it.
  assert.deepEqual(await ask('POST', '/give', 'x', Buffer.alloc(5e6), Buffer.alloc(1000)), [410, 'close', true]);
  const coming = a.want(manifest), key = await b.asked();
  assert.deepEqual(await ask('POST', '/offer', key), [200, 'keep-alive', false]);
  assert.deepEqual(await ask('POST', '/give', key, 'xyz'), [200, 'keep-alive', true]);
  assert.equal((await arrives(await coming)).bytes.length, 3);
});

test('whoever cannot give is followed by the next, as long as nothing has arrived', async t => {
  const {room, post, s} = await relay(t, {list: 500, begin: 500, deaf: 4000});
  const [a, b, c, d] = await room([], ['ntsd'], ['ntsd'], ['ntsd']), others = [b, c, d];
  const from = async coming => (await coming).headers.get('x-from');

  // Everybody in turn, as long as nobody is asked twice.
  for (const giver of [b, c, d, b]) {
    const coming = a.want(manifest);
    await giver.gives('x');
    assert.equal(await from(coming), String(others.indexOf(giver) + 2));
  }
  // Nothing to give, and a line that breaks before the first byte.
  let coming = a.want(manifest);
  assert.equal((await c.gives('')).answer.status, 200);
  const key = await d.asked();
  await post('/offer', key);
  const {req, end} = beginning(s.port, key, 5, '');
  await until(() => [...s.files.jobs][0].step === 'giving', 'the upload');
  req.destroy();
  await end;
  await b.gives('x');
  assert.equal(await from(coming), '2');
  // One who never looks at the list, and one who does and then only says how much there will be.
  coming = a.want(manifest);
  const first = await c.asked(), begun = Date.now(), second = await d.asked();
  assert(Date.now() - begun >= 450);
  assert.equal((await post('/offer', first)).status, 410);
  await post('/offer', second);
  const never = beginning(s.port, second, 5, '');
  await b.gives('x');
  assert(Date.now() - begun >= 950);
  assert.equal(await never.end, 'broken');
  assert.equal(await from(coming), '2');
  // The first of them comes last from now on, but is asked if nobody else is left. Nobody is asked a second time.
  coming = a.want(manifest);
  for (const giver of [d, b, c]) await giver.gives('');
  const res = await coming;
  assert.deepEqual([res.status, await res.json()], [404, {error: 'nobody'}]);
  // That one has looked at the list again, and has the next turn.
  coming = a.want(manifest);
  await d.gives('x');
  await coming;
  // A lost line. That is no reason to wait for the time to run out.
  s.files.limits.list = 60000;
  coming = a.want(manifest);
  await b.asked();
  b.line.close();
  await c.gives('x');
  assert.equal(await from(coming), '3');
  assert.equal(s.files.person(s.rooms.rooms.get(a.code).members[1]).deaf, 0, 'that is nobody who does not listen');
  assert.equal(s.files.jobs.size, 0);
});

test('whoever is not busy is asked before somebody who is', async t => {
  const {room, post} = await relay(t);
  const [a, b, c, d] = await room([], [], ['ntsd'], ['ntsd']);
  const first = a.want(manifest), key = await c.asked();
  for (let i = 0; i < 3; i++) {
    const coming = b.want(manifest);
    await d.gives('x');
    assert.equal((await coming).headers.get('x-from'), '4');
  }
  await post('/offer', key);
  await post('/give', key, 'x');
  assert.equal((await first).status, 200);
});

test('once something has arrived, nobody takes over, and a break looks like one', async t => {
  const {room, post, s} = await relay(t, {stall: 300});
  const [a, b, c] = await room([], ['ntsd'], ['ntsd']), part = randomBytes(5000);
  for (const silent of [false, true]) {
    const giver = silent ? c : b, coming = a.want(manifest), key = await giver.asked();
    await post('/offer', key);
    const {req, end} = beginning(s.port, key, 9000, part), res = await coming, begun = Date.now();
    assert.deepEqual([res.status, res.headers.get('content-length')], [200, '9000']);
    if (!silent) setTimeout(() => req.destroy(), 50);
    const {bytes, whole} = await arrives(res);
    assert.deepEqual([whole, bytes.equals(part), await end], [false, true, 'broken']);
    assert(!silent || Date.now() - begun >= 250);
  }
  // Whoever asked goes away, before something has arrived or after that. Then nobody has to go on giving.
  for (const begun of [false, true]) {
    const gone = new AbortController(), coming = a.want(manifest, gone.signal).then(arrives).catch(() => {});
    const giver = begun ? c : b, key = await giver.asked();
    await post('/offer', key);
    const {end} = beginning(s.port, key, 9000, begun ? part : '');
    await until(() => [...s.files.jobs][0][begun ? 'sent' : 'req'], 'the upload');
    gone.abort();
    await coming;
    assert.equal(await end, 'broken');
    assert.equal((await post('/offer', key)).status, 410);
    assert.deepEqual([s.files.jobs.size, b.isAsked(), c.isAsked()], [0, 0, 0]);
  }
  assert.deepEqual([a, b, c].map(p => p.last('room').players.every(({connected}) => connected)), [true, true, true]);
});

test('one answer at a time for a player, two for a room and eight in all, and the others wait for their turn', async t => {
  const {room, s} = await relay(t);
  const [a, b, c, d] = await room([], [], [], ['ntsd']), order = [], coming = [];
  const ask = async (who, name) => {
    const jobs = s.files.jobs.size;
    coming.push(who.want({want: 'blobs', of: 'ntsd', sha: sha(name)}).then(res => [name, res.status, res.headers.get('retry-after')]));
    await until(() => s.files.jobs.size > jobs, name);
  };
  for (const [who, name] of [[a, 'a1'], [a, 'a2'], [b, 'b1'], [c, 'c1'], [b, 'b2'], [a, 'a3'], [a, 'a4']]) await ask(who, name);
  const fifth = await a.want(manifest);
  assert.deepEqual([fifth.status, fifth.headers.get('retry-after'), await fifth.json()], [429, '1', {error: 'busy'}]);
  await until(() => d.isAsked() >= 2, 'two of them');
  await later(30);
  assert.equal(d.isAsked(), 2);
  const names = ['a1', 'a2', 'b1', 'c1', 'b2', 'a3', 'a4'];
  while (order.length < names.length) {
    const {offer} = await d.gives('x');
    order.push(names.find(name => sha(name)[0] === offer.sha[0]));
    assert([...s.files.jobs].filter(({step}) => step !== 'waiting').length <= 2);
  }
  assert.deepEqual(order, ['a1', 'b1', 'a2', 'c1', 'b2', 'a3', 'a4']);
  for (const [, status] of await Promise.all(coming)) assert.equal(status, 200);

  // There is an end to the wait.
  s.files.limits.queue = 400;
  for (const [who, name] of [[a, 'x1'], [b, 'x2'], [c, 'x3']]) await ask(who, name);
  const begun = Date.now();
  assert.deepEqual(await coming.at(-1), ['x3', 503, '5']);
  assert(Date.now() - begun >= 300 && Date.now() - begun < 10000);
  s.files.limits.queue = LIMITS.queue;
  for (let i = 0; i < 2; i++) await d.gives('');
  await Promise.all(coming);

  // Other rooms have their own turns, up to a point. Requests that go out together may arrive in any order, so each of them
  // waits until the one before it is there.
  const teams = [];
  for (let i = 0; i < 5; i++) teams.push(await room([], [], ['ntsd']));
  coming.length = 0;
  for (const [i, [x, y]] of teams.entries()) for (const who of [x, y]) await ask(who, 'room ' + i);
  const asked = () => teams.map(([,, giver]) => giver.isAsked());
  await until(() => asked().reduce((a, b) => a + b) >= 8, 'eight of them');
  await later(30);
  assert.deepEqual(asked(), [2, 2, 2, 2, 0]);
  for (const [,, giver] of teams) for (let i = 0; i < 2; i++) await giver.gives('x');
  for (const [name, status] of await Promise.all(coming)) assert.equal(status, 200, name);
});

test('nobody waits for ever, and nobody holds a place by being slow', async t => {
  const {room, post, s} = await relay(t, {list: 500, begin: 500, answer: 1450, stall: 1000, crawl: 2500, rate: 1e9, total: 1e9});
  const [a, b, c, d] = await room([], ['ntsd'], ['ntsd'], ['ntsd']);
  // All of them keep it waiting. After 1500 ms there would be nobody left to ask, which is another answer.
  let begun = Date.now();
  const res = await a.want(manifest);
  assert.deepEqual([res.status, res.headers.get('retry-after')], [503, '5']);
  assert(Date.now() - begun >= 1400, String(Date.now() - begun));
  const keys = [await b.asked(), await c.asked(), await d.asked()];
  for (const key of keys) assert.equal((await post('/offer', key)).status, 410);

  // The same when somebody has begun to give, but nothing has arrived yet.
  Object.assign(s.files.limits, {list: 20000, begin: 20000, answer: 2000});
  const late = a.want(manifest);
  await until(() => s.files.gives.size, 'somebody to be asked');
  const [key] = s.files.gives.keys();
  await post('/offer', key);
  const {end: promised} = beginning(s.port, key, 5, '');
  assert.deepEqual([(await late).status, await promised], [503, 'broken']);
  for (const p of [b, c, d]) while (p.isAsked()) await p.asked();
  s.files.limits.answer = 20000;

  // Whoever asked takes nothing. What the relay holds meanwhile does not grow, and the one who gives has to wait as well.
  const size = LIMITS.most, stuck = http.request({port: s.port, method: 'POST', path: '/files/want', agent: false,
    headers: {authorization: 'Bearer ' + a.pass}});
  stuck.on('error', () => {}).on('response', () => {}).end(JSON.stringify(manifest));
  begun = Date.now();
  await until(() => b.isAsked() + c.isAsked() + d.isAsked(), 'somebody to be asked');
  const giver = [b, c, d].find(p => p.isAsked()), given = giver.gives(Buffer.alloc(size)).catch(() => 'broken');
  await until(() => [...s.files.jobs][0].sent, 'the first bytes');
  const [job] = s.files.jobs;
  await later(200);
  const held = job.res.writableLength + job.req.readableLength;
  assert(job.sent < size && held <= 256 * 1024, `${job.sent} sent, ${held} held`);
  assert.equal(await given, 'broken');
  assert(Date.now() - begun >= 1000, String(Date.now() - begun));
  stuck.destroy();

  // A byte now and then is not enough either.
  const coming = a.want(manifest);
  await until(() => b.isAsked() + c.isAsked() + d.isAsked(), 'somebody to be asked');
  const slow = await [b, c, d].find(p => p.isAsked()).asked();
  await post('/offer', slow);
  const {req, end} = beginning(s.port, slow, 1000, 'x'), drip = setInterval(() => req.write('x'), 100);
  begun = Date.now();
  assert.equal((await arrives(await coming)).whole, false);
  clearInterval(drip);
  assert.equal(await end, 'broken');
  // The thousand bytes would take a hundred seconds.
  assert(Date.now() - begun >= 1300 && Date.now() - begun < 20000, String(Date.now() - begun));
});

test('files leave room for the input of a match, and all rooms share the line of the relay', async t => {
  const KB = 1024, {room, s} = await relay(t, {rate: 800 * KB, playing: 200 * KB, total: 1200 * KB});
  const time = async jobs => {
    const begun = Date.now();
    await Promise.all(jobs.map(async ([who, giver, bytes]) => {
      const coming = who.want(manifest).then(arrives);
      await giver.gives(Buffer.alloc(bytes));
      assert.equal((await coming).bytes.length, bytes);
    }));
    return Date.now() - begun;
  };
  // On a busy computer it takes longer.
  const about = (real, wanted) => assert(real >= wanted * .9 - 30 && real < wanted * 4 + 1000, `${real} instead of ${wanted} ms`);
  const [a, b, c] = await room([], [], ['ntsd']);
  about(await time([[a, c, 400 * KB]]), 500);
  about(await time([[a, c, 200 * KB], [b, c, 200 * KB]]), 500); // Two answers do not make a room faster.
  for (const p of [a, b, c]) p.line.send({type: 'ready', ready: true});
  await until(() => a.last('room').players.every(({ready}) => ready), 'all to be ready');
  a.line.send({type: 'start'});
  await until(() => a.last('prepare'), 'the match');
  about(await time([[a, c, 100 * KB]]), 500);
  const others = [await room([], ['ntsd']), await room([], ['ntsd'])];
  about(await time(others.map(([x, y]) => [x, y, 300 * KB])), 500); // By itself each of them takes 375 ms.
  // What goes out at once is small, or the frames of the match would have to wait behind it.
  const sizes = [], write = http.ServerResponse.prototype.write;
  t.mock.method(http.ServerResponse.prototype, 'write', function (part) {
    sizes.push(part.length);
    return write.apply(this, arguments);
  });
  await time([[a, c, 30 * KB]]);
  assert(sizes.length >= 4 && Math.max(...sizes) <= 8 * KB, String(sizes));
  assert.equal(s.files.jobs.size, 0);
});

test('a pace that is slower than the patience is no reason to break off', async t => {
  const KB = 1024, {room} = await relay(t, {rate: 8 * KB, stall: 800}), [a, b] = await room([], ['ntsd']), begun = Date.now();
  const coming = a.want(manifest).then(arrives);
  await b.gives(Buffer.alloc(12 * KB));
  assert.equal((await coming).bytes.length, 12 * KB);
  assert(Date.now() - begun > 1300);
});

test('a room has a share for an hour and the relay one for a day, and small answers count as well', async t => {
  const {room, s} = await relay(t, {hour: 1000, day: 2500, least: 100});
  const ask = async ([a, b], bytes) => {
    let here = false;
    const coming = a.want(manifest).finally(() => { here = true; });
    await until(() => here || b.isAsked(), 'anything');
    if (here) return coming;
    const {answer} = await b.gives('x'.repeat(bytes));
    const res = await coming;
    assert.equal(answer.status, res.status === 200 ? 200 : 410);
    return res;
  };
  const first = await room([], ['ntsd']), second = await room([], ['ntsd']), third = await room([], ['ntsd']);
  for (const bytes of [1, 500, 300]) assert.equal((await ask(first, bytes)).status, 200);
  assert.equal(s.files.day.used, 900);
  const refused = async (team, bytes, error, asked = bytes > 1) => {
    const {turn} = s.files, res = await ask(team, bytes), wait = Number(res.headers.get('retry-after'));
    assert.deepEqual([res.status, await res.json()], [429, {error}]);
    assert.equal(s.files.turn > turn, asked, 'nobody is asked for what cannot be passed on');
    assert(wait > (error === 'day' ? 86000 : 3500) && wait <= (error === 'day' ? 86400 : 3600), String(wait));
  };
  await refused(first, 101, 'hour');
  assert.equal((await ask(first, 100)).status, 200);
  await refused(first, 1, 'hour');
  for (const team of [second, third]) assert.equal((await ask(team, 700)).status, 200);
  await refused(third, 101, 'day');
  assert.equal((await ask(third, 100)).status, 200);
  for (const team of [second, third]) await refused(team, 1, 'day');
  // Then the hour is over, and later the day.
  const now = Date.now();
  t.mock.method(Date, 'now', () => now + 3600_001);
  const {hour} = s.files.ledger([...s.rooms.rooms.values()][0]);
  assert.equal(hour.left(), 1000);
  hour.used = 300;
  assert.equal(hour.left(), 700, 'the next hour has begun');
  assert.equal(s.files.day.left(), 0);
  Date.now.mock.mockImplementation(() => now + 86400_001);
  assert.equal(s.files.day.left(), 2500);
});

test('a lost line does not stop what is on its way, and leaving does', async t => {
  const {room, post, person, s} = await relay(t);
  const [a, b] = await room([], ['ntsd']), part = Buffer.alloc(3000);
  const coming = a.want(manifest), key = await b.asked();
  await post('/offer', key);
  const {req, end} = beginning(s.port, key, 9000, part), res = await coming;
  a.line.close();
  await until(() => !b.last('room').players[0].connected, 'the news');
  const back = await person({type: 'resume', ticket: a.ticket}, []);
  assert.equal(back.pass, a.pass);
  req.end(Buffer.alloc(6000));
  assert.deepEqual([(await arrives(res)).bytes.length, await end], [9000, 200]);

  const waits = back.want(manifest).catch(() => 'broken');
  await b.asked();
  back.line.send({type: 'leave'});
  assert.equal(await waits, 'broken');
  assert.equal(s.files.jobs.size, 0);
});

test('a page of another address may ask as well, and sees who gave', async t => {
  const {room, url, post} = await relay(t);
  const [a, b] = await room([], ['ntsd']), origin = 'http://localhost:18765';
  const before = await fetch(url + '/files/want', {method: 'OPTIONS', headers: {origin,
    'access-control-request-method': 'POST', 'access-control-request-headers': 'authorization'}});
  assert.equal(before.status, 204);
  assert.equal(before.headers.get('access-control-allow-origin'), origin);
  assert.match(before.headers.get('access-control-allow-headers'), /Authorization/);
  assert.match(before.headers.get('access-control-allow-methods'), /POST/);
  assert.equal(before.headers.get('access-control-max-age'), '7200');
  const coming = post('/want', a.pass, JSON.stringify(manifest), {origin});
  await b.gives('x');
  const {headers} = await coming;
  assert.equal(headers.get('access-control-allow-origin'), origin);
  for (const name of ['X-From', 'Retry-After']) assert(headers.get('access-control-expose-headers').split(', ').includes(name));
  assert.equal((await post('/want', a.pass, JSON.stringify(manifest), {origin: 'https://unlisted.invalid'})).status, 403);
  assert.equal(b.isAsked(), 0);
});

test('whoever runs the relay can turn this off or set the limits', async t => {
  assert.deepEqual(settings({}), {});
  assert.deepEqual(settings({FILES: '1', FILES_RATE: '', FILES_PER_DAY: '1.5'}), {day: 1.5 * 1024 * 1024});
  assert.deepEqual(settings({FILES_RATE: '1', FILES_RATE_PLAYING: '2', FILES_RATE_ALL: '3', FILES_PER_HOUR: '4', FILES_PER_DAY: '5'}),
    {rate: 1024, playing: 2048, total: 3072, hour: 4 * 1024 * 1024, day: 5 * 1024 * 1024});
  for (const wrong of ['x', '-1', '1,5', '2MB', 'Infinity', 'NaN'])
    for (const name of ['FILES_RATE', 'FILES_PER_DAY']) assert.throws(() => settings({[name]: wrong}), new RegExp(name));
  assert.throws(() => settings({FILES_RATE_ALL: '0'}), /FILES_RATE_ALL/);
  assert.deepEqual(settings({FILES_PER_HOUR: '0', FILES_PER_DAY: '0'}), {hour: 0, day: 0}, 'no limit');
  assert.equal(settings({FILES: '0', FILES_RATE: '1'}), false);

  // The slower it has to be, the more time there is for an answer.
  for (const [limits, seconds] of [[{}, 522], [{playing: 32 * 1024}, 1034], [{total: 2 * 1024 * 1024}, 351], [{crawl: 8 * 1024 * 1024}, 11]])
    assert.equal(Math.round((await relay(t, limits)).s.files.longest(8 * 1024 * 1024) / 1000), seconds);

  const {url, room} = await relay(t, false), [a] = await room([]);
  assert.equal(a.pass, undefined);
  for (const path of ['', '/want']) assert.equal((await fetch(url + '/files' + path, {method: path ? 'POST' : 'GET'})).status, 404);
});
