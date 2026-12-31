import assert from 'node:assert/strict';
import {once} from 'node:events';
import test from 'node:test';
import {WebSocket, WebSocketServer} from 'ws';
import {lane, openLine} from './qa-line.mjs';

// Numbers in a fixed order, from 0 to 1.
const series = (...numbers) => () => numbers.shift() ?? assert.fail('no more numbers were expected');

test('a bad line delays the messages and keeps them in order', () => {
  // For each message: whether it is lost, and how much longer it takes.
  const plain = lane({trip: 70, jitter: 20}, series(.5, 0, .5, 1, .5, 0));
  assert.deepEqual([0, 33, 40].map(now => plain(now, false)), [35, 88, 88]);
  const lossy = lane({trip: 70, loss: 2}, series(.5, 0, .01, 0, .5, 0, .5, 0));
  assert.deepEqual([0, 33, 66, 300].map(now => lossy(now, false)), [35, 238, 238, 335], 'what follows waits for it');
  // For a datagram, whether it is thrown away comes first.
  const dropping = lane({trip: 70, drop: 10}, series(.05, .5, .5, 0, .5, 0));
  assert.deepEqual([dropping(0, true), dropping(1, true), dropping(2, false)], [null, 36, 37]);
});

test('messages go both ways over a bad line, which counts them', async () => {
  const relay = new WebSocketServer({port: 0, host: '127.0.0.1'});
  await once(relay, 'listening');
  relay.on('connection', socket => socket.on('message', data => socket.send(data.toString())));
  const line = await openLine({to: `ws://127.0.0.1:${relay.address().port}`, trip: 40});
  const page = new WebSocket(line.url), came = [];
  await once(page, 'open');
  const from = performance.now(), sent = Array.from({length: 20}, (_, i) => JSON.stringify({type: i % 2 ? 'dgram' : 'ping', i}));
  await new Promise(done => {
    page.on('message', data => { came.push(data.toString()); if (came.length === sent.length) done(); });
    sent.forEach(text => page.send(text));
  });
  assert.deepEqual(came, sent);
  assert.ok(performance.now() - from >= 39, 'not before the round trip is over');
  const [{most, sent: counts}] = await (await fetch(line.url.replace('ws:', 'http:').replace('/ws', '/'))).json();
  assert.deepEqual([most, counts], [20, {ping: 10, dgram: 10}]);
  const closed = once(page, 'close');
  relay.clients.forEach(socket => socket.close());
  await closed;
  await line.close();
  relay.close();
});
