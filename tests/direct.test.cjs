'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const SOURCE = fs.readFileSync(path.resolve(__dirname, '../web/direct.js'), 'utf8');
const turn = () => new Promise(setImmediate);

// Browsers in one network. A connection opens once each side has the description and an address of the other one, as in
// a real one. `reach` tells whether two seats can reach each other at all. With `answer`, they give files to each other
// instead of datagrams: it is what each of them has for a request.
function world(count, {reach = () => true, length = 600, answer} = {}) {
  const now = {time: 0, timers: new Map(), last: 0};
  const made = [];
  class Connection {
    constructor(owner, options) {
      Object.assign(this, {owner, options, id: made.length, addresses: [], connectionState: 'new'});
      made.push(this);
    }
    createDataChannel(label, options) {
      assert.deepEqual({...options}, {...(!answer && {ordered: false, maxRetransmits: 0}), negotiated: true, id: 0});
      const connection = this;
      if (answer) return this.channel = new Pipe(this);
      return this.channel = {
        readyState: 'connecting', bufferedAmount: 0, sent: 0,
        send(data) {
          assert.equal(this.readyState, 'open');
          this.sent++;
          const {channel} = connection.other;
          queueMicrotask(() => { if (channel.readyState === 'open') channel.onmessage({data: typeof data === 'string' ? data : new Uint8Array(data).buffer}); });
        },
      };
    }
    async setLocalDescription() {
      this.localDescription = {type: this.remote ? 'answer' : 'offer', sdp: `${this.id} `.padEnd(length, 'ü~?')};
      setImmediate(() => { for (const n of [1, 2]) this.onicecandidate({candidate: {candidate: `${this.id} address ${n}`}}); this.onicecandidate({candidate: null}); });
      this.meet();
    }
    async setRemoteDescription({type, sdp}) {
      assert.equal(type, this.localDescription ? 'answer' : 'offer');
      assert.equal(sdp.length, length);
      this.remote = made[parseInt(sdp)];
      this.meet();
    }
    async addIceCandidate({candidate}) {
      if (!this.remote) throw new Error('InvalidStateError');
      assert.equal(parseInt(candidate), this.remote.id, 'an address of another connection');
      this.addresses.push(candidate);
      this.meet();
    }
    meet() {
      const {remote} = this;
      if (remote?.remote !== this || !this.addresses.length || !remote.addresses.length || this.other || !reach(this.owner, remote.owner)) return;
      for (const [one, other] of [[this, remote], [remote, this]]) Object.assign(one, {other, connectionState: 'connected'}).channel.readyState = 'open';
      for (const one of [this, remote]) one.channel.onopen();
    }
    close() {
      this.connectionState = this.channel.readyState = 'closed';
      const {other} = this;
      if (other?.channel.readyState !== 'open') return;
      other.channel.readyState = 'closed';
      setImmediate(() => other.channel.onclose());
    }
  }
  // A channel that keeps everything in order. What it has taken leaves it after a while, `pace` bytes at each turn.
  class Pipe {
    constructor(connection) { Object.assign(this, {connection, readyState: 'connecting', bufferedAmount: 0, waiting: [], most: 0, bufferedAmountLowThreshold: 0}); }
    send(data) {
      assert.equal(this.readyState, 'open');
      if (data.byteLength > 16384) throw new Error('too long for some browsers');
      this.waiting.push(typeof data === 'string' ? data : new Uint8Array(data).buffer);
      this.bufferedAmount += data.byteLength ?? data.length;
      this.most = Math.max(this.most, this.bufferedAmount);
      if (this.waiting.length === 1) setImmediate(() => this.pump());
    }
    pump() {
      for (let left = all.pace; left > 0 && this.waiting.length && this.readyState === 'open';) {
        const [data] = this.waiting, size = data.byteLength ?? data.length, before = this.bufferedAmount;
        left -= size;
        this.waiting.shift();
        this.bufferedAmount -= size;
        this.connection.other.channel.onmessage({data});
        if (before > this.bufferedAmountLowThreshold && this.bufferedAmount <= this.bufferedAmountLowThreshold) this.onbufferedamountlow?.();
      }
      if (this.waiting.length && this.readyState === 'open' && all.pace) setImmediate(() => this.pump());
    }
  }
  const all = {now, made, texts: [], lost: () => false, pages: [], pace: 1 << 20, gives: true};
  all.open = (slot, seats) => {
    const context = vm.createContext({
      window: {}, btoa, atob, performance: {now: () => now.time}, Date: {now: () => 1e12 + now.time}, Blob, ReadableStream, Response,
      setTimeout: (work, after) => { now.timers.set(++now.last, {at: now.time + after, work}); return now.last; },
      clearTimeout: id => now.timers.delete(id), AbortController,
      setInterval(work, every) {
        const id = ++now.last, next = () => now.timers.set(id, {at: now.time + every, work: () => { next(); work(); }});
        next();
        return id;
      },
      clearInterval: id => now.timers.delete(id),
    });
    vm.runInContext(SOURCE, context);
    const ways = {
      RTCPeerConnection: class { constructor(options) { return new Connection(slot, options); } },
      stun: 'stun:relay.test:18768',
      signal(to, text) {
        assert.match(text, /^[\w+/=-]{1,900}$/, 'what the relay passes on');
        all.texts.push([slot, to, text]);
        if (!all.lost(slot, to, text)) setImmediate(() => all.pages[to].hear(slot, text));
      },
    };
    const page = {got: [], ...answer ? context.window.openNear({...ways, gives: () => all.gives, answer: (...request) => answer(slot, ...request)})
      : context.window.openDirect({...ways, slot, seats, receive: (from, bytes) => page.got.push([from, ...bytes])})};
    all.pages[slot] = page;
  };
  all.settle = async () => { for (let i = 0; i < 30; i++) await turn(); };
  all.pass = async time => {
    for (const end = now.time + time; ;) {
      const [id, next] = [...now.timers].sort((a, b) => a[1].at - b[1].at)[0] ?? [];
      if (!next || next.at > end) { now.time = end; break; }
      now.time = next.at;
      now.timers.delete(id);
      next.work();
      await all.settle();
    }
  };
  for (let slot = 0; slot < count; slot++) all.open(slot, [...Array(count).keys()].filter(seat => seat !== slot));
  // Whether what everybody sends right now gets there without the relay.
  all.talk = async () => {
    for (const page of all.pages) page.got.length = 0;
    all.pages.forEach((page, slot) => { for (let to = 0; to < count; to++) if (to !== slot) page.send(to, Uint8Array.of(slot, to, 255)); });
    await all.settle();
    return all.pages.map(({got}) => got.map(([from]) => from).sort());
  };
  return all;
}

test('every two pages of a match find each other', async () => {
  const all = world(3);
  await all.settle();
  assert.equal(all.made.length, 6, 'one for each pair at each end');
  assert.deepEqual(JSON.parse(JSON.stringify(all.made[0].options)), {iceServers: [{urls: 'stun:relay.test:18768'}]});
  assert.equal(all.pages[0].isOpen(1), false, 'nothing has come this way yet');
  assert.deepEqual(await all.talk(), [[1, 2], [0, 2], [0, 1]]);
  assert.deepEqual(all.pages[2].got.sort(), [[0, 0, 2, 255], [1, 1, 2, 255]], 'as it was sent');
  assert.deepEqual(all.pages.map((page, slot) => [0, 1, 2].map(seat => page.isOpen(seat))),
    [[false, true, true], [true, false, true], [true, true, false]]);
  await all.pass(60000);
  assert.equal(all.made.length, 6, 'nobody calls twice');
  assert.equal(all.pages[0].isOpen(1), false, 'the other one has gone quiet');
});

test('a long description goes out in several texts, and a part of one does no harm', async () => {
  const all = world(2, {length: 2000});
  await all.settle();
  assert.ok(all.texts.some(([, , text]) => text.startsWith('2')));
  assert.deepEqual(await all.talk(), [[1], [0]]);

  // One text is lost: whatever else of it arrives does not count, and what comes next does.
  let other;
  for (const part of ['2', '1', '0']) {
    other = world(2, {length: 2000});
    other.lost = (from, to, text) => text.startsWith(part) && text.length > 400 && other.now.time === 0;
    await other.settle();
    assert.deepEqual(await other.talk(), [[], []]);
    await other.pass(5000);
    assert.deepEqual([part, await other.talk(), other.now.time], [part, [[1], [0]], 5000]);
    assert.equal(other.made.filter(({owner}) => owner === 0).length, 2);
  }

  for (const text of ['', '0', '0!!', 'x', '0' + btoa('null'), '0' + btoa('{"turn":9}'), '0' + btoa('{"turn":"9","sdp":"0 "}'),
    '0' + btoa('{"turn":1e9,"sdp":{}}'), '0' + btoa('{"turn":1,"candidate":7}')]) {
    for (const [page, seat] of [[other.pages[0], 1], [other.pages[1], 0], [other.pages[0], 3]]) page.hear(seat, text);
  }
  await other.settle();
  assert.deepEqual(await other.talk(), [[1], [0]], 'nonsense changes nothing');
});

test('addresses may come before the connection knows whom it is for', async () => {
  const all = world(2), held = [];
  // The description of either side comes after its addresses.
  all.lost = (from, to, text) => {
    if (!atob(text.slice(1).replace(/-/g, '+').replace(/_/g, '/')).includes('"sdp"')) return false;
    held.push([from, to, text]);
    return true;
  };
  for (let i = 0; i < 2; i++) {
    await all.settle();
    const [from, to, text] = held.shift();
    all.pages[to].hear(from, '5AAAA'); // The rest of it is lost.
    all.pages[to].hear(from, text);
  }
  await all.settle();
  assert.deepEqual(await all.talk(), [[1], [0]]);
  assert.equal(all.made.length, 2, 'at the first attempt');
});

test('who does not get an answer calls again, but not forever', async () => {
  for (const loser of [0, 1]) {
    const all = world(2);
    all.lost = from => from === loser && all.now.time < 4000;
    await all.settle();
    assert.deepEqual(await all.talk(), [[], []]);
    await all.pass(4000);
    assert.deepEqual(await all.talk(), [[1], [0]], 'the second attempt has nothing to do with the first');
  }

  const never = world(2, {reach: () => false});
  await never.pass(600000);
  assert.deepEqual([await never.talk(), never.now.timers.size], [[[], []], 0]);
  assert.equal(never.made.filter(({owner}) => owner === 0).length, 5);
  assert.ok(never.made.slice(0, -2).every(({connectionState}) => connectionState === 'closed'), 'none is left behind');

  // Some browsers have none, or do not allow it.
  const context = vm.createContext({window: {}, btoa, atob, performance, setTimeout: () => 1, clearTimeout() {}});
  vm.runInContext(SOURCE, context);
  const none = context.window.openDirect({slot: 0, seats: [1], signal: assert.fail, receive: assert.fail});
  await turn();
  none.hear(1, '0' + btoa('{"turn":5,"sdp":"0 "}'));
  none.send(1, Uint8Array.of(1));
  none.again(1);
  await turn();
  assert.equal(none.isOpen(1), false);
  none.close();
});

test('a way that breaks is found again', async () => {
  const all = world(2);
  await all.settle();
  all.made[0].connectionState = 'failed';
  all.made[0].onconnectionstatechange();
  await all.pass(4000);
  assert.deepEqual([await all.talk(), all.made.length], [[[1], [0]], 4]);

  all.made[2].channel.readyState = 'closed';
  all.made[2].channel.onclose();
  await all.pass(4000);
  assert.deepEqual([await all.talk(), all.made.length], [[[1], [0]], 6]);

  // Who comes back to the room is called at once, unless the way is still there.
  for (const page of all.pages) page.again(page === all.pages[0] ? 1 : 0);
  await all.settle();
  assert.equal(all.made.length, 6);
  await all.pass(3000);
  for (const page of all.pages) page.again(page === all.pages[0] ? 1 : 0);
  await all.settle();
  assert.deepEqual([await all.talk(), all.made.length], [[[1], [0]], 8], 'and only one of them calls');
});

test('an attempt that was given up has nothing more to say', async () => {
  const all = world(2);
  all.lost = from => from === 1 && all.now.time < 4000;
  await all.settle();
  const [old] = all.made;
  await all.pass(4000);
  await all.talk();
  const {length} = all.texts, {size} = all.now.timers;
  all.pages[0].got.length = 0;
  old.onicecandidate({candidate: {candidate: '0 address 3'}});
  old.channel.onmessage({data: Uint8Array.of(7).buffer});
  old.channel.onclose();
  old.onconnectionstatechange();
  assert.deepEqual([all.texts.length, all.pages[0].got, all.now.timers.size], [length, [], size]);

  // Only bytes are datagrams.
  all.made[2].channel.onmessage({data: '3'});
  assert.deepEqual(all.pages[0].got, []);
});

test('nothing is left of a match that is over', async () => {
  const all = world(2);
  await all.settle();
  const [old] = all.texts.filter(([from]) => from === 0);
  all.pages[0].send(1, Uint8Array.of(1));
  for (const page of all.pages) page.close();
  await all.settle();
  assert.deepEqual([all.pages[1].got, all.now.timers.size], [[], 0]);
  assert.ok(all.made.every(({connectionState}) => connectionState === 'closed'));
  for (const page of all.pages) page.send(page === all.pages[0] ? 1 : 0, Uint8Array.of(1));
  all.pages[1].hear(0, old[2]);
  all.pages[0].again(1);
  await all.pass(60000);
  assert.equal(all.made.length, 2);

  // It is closed while it is still looking for a way.
  const early = world(2);
  for (const page of early.pages) page.close();
  await early.pass(60000);
  assert.deepEqual([early.made.length, early.made[0].connectionState, early.now.timers.size], [1, 'closed', 0]);
});

test('a line that does not keep up gets no more datagrams', async () => {
  const all = world(2);
  await all.settle();
  const {channel} = all.made[0];
  channel.bufferedAmount = 5000;
  all.pages[0].send(1, Uint8Array.of(1));
  assert.equal(channel.sent, 0);
  channel.bufferedAmount = 0;
  channel.send = () => { throw new Error('the browser has had enough'); };
  all.pages[0].send(1, Uint8Array.of(1));
  assert.deepEqual(await all.talk(), [[1], []]);
});

// Files. Each of them has one as long as it is asked for.
const bytesOf = (size, seed = 0) => Uint8Array.from({length: size}, (_, i) => i * 7 + (i >> 8) + seed);
const near = (count, answer = (slot, {size, seed}) => new Blob([bytesOf(size, seed)]), options) => world(count, {answer, ...options});
const read = async (all, response) => {
  let result;
  const reading = response.arrayBuffer().then(buffer => { result = Buffer.from(buffer); }, error => { result = error; });
  for (let i = 0; i < 50 && !result; i++) await all.settle();
  await reading;
  return result;
};
const met = async (...options) => {
  const all = near(2, ...options);
  all.pages[1].meet([0], [0]);
  all.pages[0].meet([1], []);
  await all.settle();
  return all;
};

test('whoever needs files calls those who have them, and gets what it asks for', async () => {
  const asked = [], all = await met((slot, request) => (asked.push([slot, request]), request.want === 'manifest' ? '{"名": 1}' : new Blob([bytesOf(request.size)])));
  assert.deepEqual([all.made.length, all.pages[1].isOpen(0), all.pages[0].isOpen(1)], [2, true, false]);
  const manifest = await all.pages[1].ask(0, {want: 'manifest', of: 'ver3'});
  assert.equal(manifest.headers.get('Content-Length'), '10');
  assert.equal(await manifest.text(), '{"名": 1}');
  assert.deepEqual(asked.map(([slot, {want, of}]) => [slot, want, of]), [[0, 'manifest', 'ver3']]);

  // More than the browser should have to hold at once.
  const asking = all.pages[1].ask(0, {want: 'blobs', size: 3 << 20});
  await all.settle();
  assert.deepEqual(await read(all, await asking), Buffer.from(bytesOf(3 << 20)));
  assert.ok(all.made.every(({channel}) => channel.most < 600 << 10), all.made.map(({channel}) => channel.most).join());
  const nothing = await all.pages[1].ask(0, {want: 'blobs', size: 0});
  assert.deepEqual([nothing.headers.get('Content-Length'), (await nothing.arrayBuffer()).byteLength], ['0', 0]);

  // Nobody needs anything any more.
  all.pages[1].meet([0], []);
  await all.settle();
  assert.ok(all.made.every(({connectionState}) => connectionState === 'closed'));
  await assert.rejects(all.pages[1].ask(0, {}));
  await all.pass(60000);
  assert.deepEqual([all.made.length, all.now.timers.size], [2, 0]);
});

test('two pages can give files to each other at the same time', async () => {
  const all = near(3, (slot, {size}) => new Blob([bytesOf(size, slot)]));
  for (const [slot, others] of [[0, [1, 2]], [1, [0]], [2, []]]) all.pages[slot].meet([0, 1, 2].filter(id => id !== slot), others);
  await all.settle();
  assert.equal(all.made.length, 6);
  const files = await Promise.all([[0, 1], [1, 0], [0, 2]].map(([slot, from]) => all.pages[slot].ask(from, {size: 9000 + slot}).then(res => read(all, res))));
  assert.deepEqual(files, [[9000, 1], [9001, 0], [9000, 2]].map(([size, seed]) => Buffer.from(bytesOf(size, seed))));
  // One of them leaves.
  for (const slot of [0, 2]) all.pages[slot].meet([0, 2].filter(id => id !== slot), slot ? [] : [2]);
  all.pages[1].close();
  await all.settle();
  assert.deepEqual([all.pages[0].isOpen(1), all.pages[0].isOpen(2)], [false, true]);
});

test('an answer that is not wanted any more stops, and the next one begins', async () => {
  const all = await met();
  all.pace = 64 << 10;
  const first = new AbortController(), [, giver] = all.made.map(({channel}) => channel).sort((a, b) => a.connection.owner - b.connection.owner).reverse();
  const long = await all.pages[1].ask(0, {size: 8 << 20}, first.signal);
  const reading = long.arrayBuffer().catch(error => error);
  for (let i = 0; i < 5; i++) await turn();
  first.abort(new Error('something is urgent'));
  const short = await all.pages[1].ask(0, {size: 5000, seed: 3});
  assert.deepEqual(await read(all, short), Buffer.from(bytesOf(5000, 3)), 'nothing of the first is in it');
  assert.match((await reading).message, /something is urgent/);
  assert.ok(giver.bufferedAmount < 1000, 'the rest was not sent');

  // Whoever reads it can give up as well.
  const other = await all.pages[1].ask(0, {size: 8 << 20}), reader = other.body.getReader();
  await reader.read();
  await reader.cancel();
  await all.settle();
  assert.ok(giver.bufferedAmount < 1000);
  assert.deepEqual(await read(all, await all.pages[1].ask(0, {size: 70000})), Buffer.from(bytesOf(70000)));
});

test('a way that breaks or is silent does not hold up the files', async () => {
  const all = await met();
  all.pace = 64 << 10;
  const long = await all.pages[1].ask(0, {size: 8 << 20}), reading = long.arrayBuffer().catch(error => error);
  all.made.find(({owner}) => owner === 0).close();
  assert.match((await reading).message, /closed/);
  await all.settle();
  assert.equal(all.pages[1].isOpen(0), false);
  await all.pass(4000);
  assert.equal(all.pages[1].isOpen(0), true, 'it is found again');

  // Nothing comes, although the way is open. The relay has to do until the other one is back in the room.
  all.pace = 0;
  const asking = all.pages[1].ask(0, {size: 10}).catch(error => error);
  await all.pass(9000);
  assert.equal(all.pages[1].isOpen(0), true);
  await all.pass(1000);
  assert.match((await asking).message, /closed/);
  all.pages[1].meet([0], [0]);
  await all.pass(60000);
  assert.equal(all.pages[1].isOpen(0), false);
  all.pace = 1 << 20;
  all.pages[1].again(0);
  all.pages[1].meet([0], [0]);
  await all.settle();
  assert.equal((await read(all, await all.pages[1].ask(0, {size: 10}))).length, 10);
});

test('a way that is slower than the relay is given up, however short the answers are', async () => {
  for (const [size, lasts] of [[70000, true], [5000, false]]) {
    const waits = [], all = await met(async () => {
      await new Promise(done => waits.push(done));
      return new Blob([bytesOf(size)]);
    });
    for (let i = 0; i < 30 && all.pages[1].isOpen(0); i++) {
      const asking = all.pages[1].ask(0, {});
      await all.settle();
      await all.pass(1000);
      waits.pop()();
      await all.settle();
      assert.equal((await read(all, await asking)).length, size, 'what has come is good');
      await all.pass(3000); // Nobody waits for anything here.
    }
    assert.equal(all.pages[1].isOpen(0), lasts);
    all.pages[1].meet([0], [0]);
    await all.pass(60000);
    assert.deepEqual([all.pages[1].isOpen(0), all.now.timers.size], [lasts, 0]);
  }
});

test('whoever has loaded the page again finds a new way', async () => {
  const waits = [], all = await met(async (slot, {size}) => {
    await new Promise(done => waits.push(done));
    return new Blob([bytesOf(size)]);
  });
  await all.pass(5000);
  all.pages[1].ask(0, {size: 99}).catch(() => {});
  await all.settle();
  all.open(1);
  all.pages[1].meet([0], [0]);
  await all.settle();
  const asking = all.pages[1].ask(0, {size: 10});
  await all.settle();
  assert.equal(waits.length, 2);
  for (const done of waits) {
    done();
    await all.settle();
  }
  assert.deepEqual(await read(all, await asking), Buffer.from(bytesOf(10)), 'not what the page has asked for before');
  assert.ok(all.made.slice(0, 2).some(({connectionState}) => connectionState === 'closed'));
});

test('nobody can make a page do much at once, or keep much', async () => {
  const asked = [], all = await met((slot, request, signal) => new Promise(done => asked.push({request, signal, done})));
  const [taker, giver] = [1, 0].map(slot => all.made.find(({owner}) => owner === slot).channel);
  const heard = [];
  taker.onmessage = ({data}) => heard.push(data);
  for (let n = 1; n <= 100; n++) taker.send(JSON.stringify({n}));
  await all.settle();
  assert.deepEqual([asked.length, asked[0].request.n, asked[0].signal.aborted], [1, 1, true]);
  asked[0].done('x');
  await all.settle();
  assert.deepEqual([asked.length, asked[1].request.n, heard.length], [2, 100, 0], 'only the last one counts');
  taker.send(JSON.stringify({n: 101}));
  taker.send(JSON.stringify({n: 101, stop: true}));
  await all.settle();
  asked[1].done('x');
  await all.settle();
  assert.deepEqual([asked.length, heard.length], [2, 0]);

  // And nobody can announce more than anybody would ask for.
  const other = await met();
  const asking = other.pages[1].ask(0, {size: 8 << 20});
  const mean = other.made.find(({owner}) => owner === 0).channel;
  mean.connection.channel.onmessage = () => {};
  mean.send('{"n":1,"length":1099511627776}');
  await assert.rejects(asking, /more than anybody/);

  // Somebody with nothing to give does not take calls.
  const poor = near(2);
  poor.gives = false;
  poor.pages[1].meet([0], [0]);
  await poor.settle();
  assert.deepEqual(poor.made.map(({owner}) => owner), [1]);
});

test('nonsense from the other side does no harm', async () => {
  const answers = [], all = await met((slot, request) => { answers.push(request); throw new Error('no'); });
  const [taker, giver] = [1, 0].map(slot => all.made.find(({owner}) => owner === slot).channel);
  for (const data of ['', '{', 'null', '7', '{"n":0}', '{"n":"1"}', '{"n":1.5}', '{"n":4294967296}', '{"stop":true}', '{"n":9,"stop":true}', Uint8Array.of(1, 2, 3)]) taker.send(data);
  for (const data of ['', 'null', '{"n":1,"length":5}', Uint8Array.of(0, 0, 0, 1, 5)]) giver.send(data);
  await all.settle();
  assert.deepEqual(answers, []);
  assert.equal((await (await all.pages[1].ask(0, {want: 'x'})).arrayBuffer()).byteLength, 0, 'an error is nothing');

  const wrong = [['{"n":2,"length":-1}', '{"n":2,"length":"5"}', '{"n":3,"length":5}', '{"n":2,"length":5}', '{"n":2,"length":1}', Uint8Array.of(0, 0, 0, 3, 9), Uint8Array.of(0, 0, 0, 2, 1, 2), Uint8Array.of(0, 0, 0, 2), Uint8Array.of(0, 0, 0, 2, 3, 4, 5)]];
  giver.connection.channel.onmessage = () => {}; // Somebody else answers.
  const asking = all.pages[1].ask(0, {});
  for (const data of wrong.flat()) giver.send(data);
  await all.settle();
  assert.deepEqual([...Buffer.from(await (await asking).arrayBuffer())], [1, 2, 3, 4, 5]);
  const more = all.pages[1].ask(0, {});
  giver.send('{"n":3,"length":1}');
  giver.send(Uint8Array.of(0, 0, 0, 3, 9, 9));
  await all.settle();
  await assert.rejects(more.then(res => res.arrayBuffer()), /more than announced/);

  for (const text of ['', 'x', 't', 'g', 'g0', 't0!!', 'g0' + btoa('null')]) for (const id of [0, 5]) all.pages[1].hear(id, text);
  await all.settle();
});
