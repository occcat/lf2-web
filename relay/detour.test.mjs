import assert from 'node:assert/strict';
import dgram from 'node:dgram';
import fs from 'node:fs';
import test from 'node:test';
import {setTimeout as pause} from 'node:timers/promises';
import vm from 'node:vm';
import {addressTowards, openDetour} from './detour.mjs';

// Pages with web/direct.js. What stands for the connection of a browser sends real packets, to whatever address it is told.
const LOCAL = 'a=candidate:1 1 udp 1 192.0.2.1 9 typ host\r\n'; // Nobody is there.
const made = [];
class Connection {
  constructor() {
    Object.assign(this, {connectionState: 'new', socket: dgram.createSocket('udp4'), name: made.length});
    made.push(this);
    this.socket.on('message', data => {
      if (this.channel.readyState !== 'open') {
        this.channel.readyState = 'open';
        this.channel.onopen();
      }
      if (data.length > 1) this.channel.onmessage({data: new Uint8Array(data).buffer});
    }).bind(0, '127.0.0.1');
  }
  createDataChannel() {
    return this.channel = {readyState: 'connecting', bufferedAmount: 0, send: data => this.to && this.socket.send(data, this.to.port, this.to.address)};
  }
  async setLocalDescription() {
    this.localDescription = {sdp: `v=0\r\na=mid:x\r\n${LOCAL}a=name:${this.name}\r\n`.padEnd(2000, '~')};
    setImmediate(() => this.onicecandidate({candidate: {candidate: LOCAL.slice(2).trim()}}));
  }
  async setRemoteDescription({sdp}) { this.remote = sdp; }
  async addIceCandidate({candidate, sdpMid}) {
    const [, address, port] = candidate.match(/ (127\.0\.0\.1) (\d+) typ host$/);
    assert.equal(sdpMid, 'x');
    this.to = {address, port};
    this.knocking = setInterval(() => this.socket.send('?', port, address), 5);
  }
  close() {
    clearInterval(this.knocking);
    if (this.connectionState !== 'closed') this.socket.close();
    this.connectionState = 'closed';
  }
}
const context = vm.createContext({window: {}, performance, setTimeout, clearTimeout, btoa, atob});
vm.runInContext(fs.readFileSync(new URL('../web/direct.js', import.meta.url), 'utf8'), context);
const until = async (done, what) => {
  for (const end = Date.now() + 5000; !done();) {
    assert.ok(Date.now() < end, what);
    await pause(5);
  }
};

// Two of them in a match, with `detour` at the line of the second one. `heard` is what the relay has passed on.
function play(detour) {
  const pages = [], heard = [], got = [[], []], about = {type: 'signal', game: 'g', epoch: 1};
  const page = (slot, signal) => context.window.openDirect({RTCPeerConnection: Connection, slot, seats: [1 - slot], signal,
    receive: (from, bytes) => got[slot].push(Buffer.from(bytes).toString())});
  const hear = (slot, m) => { heard.push(m.data); pages[slot].hear(m.from, m.data); };
  pages[1] = page(1, (to, data) => detour.pass({...about, to, data}, true, m => hear(m.to, {...m, from: 1})));
  pages[0] = page(0, (to, data) => detour.pass({...about, from: 0, data}, false, m => hear(1, m)));
  return {pages, heard, got};
}

test('two clients only find each other by the way in between, which can end without a word', async () => {
  const detour = openDetour({address: '127.0.0.1'});
  const {pages, heard, got} = play(detour);
  await until(() => pages[0].isOpen(1) || got[0].length || made.every(one => one.channel.readyState === 'open'), 'no way was found');
  // Nobody has heard of any other address, neither in a description nor by itself.
  assert.ok(made.slice(-2).every(({remote}) => remote.includes('a=name:') && !remote.includes('candidate')));
  assert.ok(heard.every(text => text.length <= 899));
  pages[0].send(1, Buffer.from('to the second'));
  pages[1].send(0, Buffer.from('to the first'));
  await until(() => got[0].length && got[1].length, 'nothing came');
  assert.deepEqual(got, [['to the first'], ['to the second']]);
  assert.ok(detour.bytes() >= 25);

  detour.cut();
  const before = detour.bytes();
  pages[0].send(1, Buffer.from('lost'));
  await pause(50);
  assert.deepEqual([got[1].length, detour.bytes()], [1, before]);
  assert.ok(made.slice(-2).every(({channel}) => channel.readyState === 'open'), 'somebody was told');
  // A new call is of no use.
  const said = heard.length;
  await pause(2000); // Until then the first one sees no need.
  pages[0].again(1);
  await pause(50);
  assert.equal(heard.length, said);
  pages.forEach(page => page.close());
  detour.close();
});

test('it ends by itself after so many bytes', async () => {
  const detour = openDetour({address: '127.0.0.1', most: 1000});
  const {pages, got} = play(detour);
  await until(() => made.slice(-2).every(one => one.channel.readyState === 'open'), 'no way was found');
  await until(() => {
    pages[0].send(1, Buffer.alloc(100));
    return detour.bytes() >= 1000;
  }, 'not enough has passed');
  await pause(20);
  const before = got[1].length;
  pages[0].send(1, Buffer.alloc(100));
  await pause(50);
  assert.equal(got[1].length, before);
  pages.forEach(page => page.close());
  detour.close();
});

test('the two ways between players who both need files are kept apart, and nonsense is left out', async () => {
  const detour = openDetour({address: '127.0.0.1'}), out = [];
  const signal = (letter, message) => letter + '0' + Buffer.from(JSON.stringify(message)).toString('base64url');
  const read = ({data}) => JSON.parse(Buffer.from(data.slice(2), 'base64url'));
  const turn = Date.now();
  for (const [m, outgoing] of [
    [{to: 7, data: signal('t', {turn, sdp: 'v=0\r\n'})}, true], [{from: 7, data: signal('g', {turn, sdp: 'v=0\r\n'})}, false],
    [{from: 7, data: signal('t', {turn, sdp: 'v=0\r\n'})}, false], [{to: 7, data: signal('g', {turn, sdp: 'v=0\r\n'})}, true],
    [{from: 7, data: 't0nonsense'}, false], [{from: 7, data: signal('g', {turn, candidate: {candidate: 'candidate:1'}})}, false],
  ]) detour.pass({type: 'signal', ...m}, outgoing, m => out.push(m));
  await until(() => out.length === 8, 'too little');
  await pause(20);
  assert.deepEqual(out.map(({to, from, data}) => [to, from, data[0]].join()), ['7,,t', '7,,t', ',7,g', ',7,g', ',7,t', ',7,t', '7,,g', '7,,g']);
  assert.ok(out.every(m => read(m).turn === turn));
  const ports = out.filter((m, i) => i % 2).map(m => read(m).candidate.candidate.split(' ')[5]);
  assert.equal(new Set(ports).size, 4);
  detour.close();
});

test('the address is one that others can reach', async () => {
  assert.match(await addressTowards('127.0.0.1'), /^\d+\.\d+\.\d+\.\d+$/);
});
