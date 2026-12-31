'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const SOURCE = fs.readFileSync(path.resolve(__dirname, '../web/direct.js'), 'utf8');
const turn = () => new Promise(setImmediate);

// Browsers in one network. A connection opens once each side has the description and an address of the other one, as in
// a real one. `reach` tells whether two seats can reach each other at all.
function world(count, {reach = () => true, length = 600} = {}) {
  const now = {time: 0, timers: new Map(), last: 0};
  const made = [];
  class Connection {
    constructor(owner, options) {
      Object.assign(this, {owner, options, id: made.length, addresses: [], connectionState: 'new'});
      made.push(this);
    }
    createDataChannel(label, options) {
      assert.deepEqual({...options}, {ordered: false, maxRetransmits: 0, negotiated: true, id: 0});
      const connection = this;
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
  const all = {now, made, texts: [], lost: () => false, pages: []};
  all.open = (slot, seats) => {
    const context = vm.createContext({
      window: {}, btoa, atob, performance: {now: () => now.time},
      setTimeout: (work, after) => { now.timers.set(++now.last, {at: now.time + after, work}); return now.last; },
      clearTimeout: id => now.timers.delete(id),
    });
    vm.runInContext(SOURCE, context);
    const page = {got: [], ...context.window.openDirect({
      RTCPeerConnection: class { constructor(options) { return new Connection(slot, options); } },
      stun: 'stun:relay.test:18768', slot, seats,
      signal(to, text) {
        assert.match(text, /^[\w+/=-]{1,900}$/, 'what the relay passes on');
        all.texts.push([slot, to, text]);
        if (!all.lost(slot, to, text)) setImmediate(() => all.pages[to].hear(slot, text));
      },
      receive: (from, bytes) => page.got.push([from, ...bytes]),
    })};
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
