// A bad line on this computer, to stand between a page and the relay:
//   node relay/qa-line.mjs [--port 18770] [--to ws://127.0.0.1:18766/ws] [--trip 70] [--jitter 20] [--loss 2] [--drop 1]
// Put ws://127.0.0.1:18770/ws into the page instead of the address of the relay. A GET of http://127.0.0.1:18770/ tells
// how many messages each page has sent.
import {once} from 'node:events';
import {createServer} from 'node:http';
import {pathToFileURL} from 'node:url';
import {parseArgs} from 'node:util';
import {WebSocket, WebSocketServer} from 'ws';

// In milliseconds: the sender finds out about a lost packet when three more have arrived after it, which takes about
// this long at 30 messages a second. It sends the packet again one round trip after that.
const NOTICED = 100;

// When a message that is sent at `now` arrives, for one direction. `trip` is the whole way there and back, and each
// message takes up to `jitter` longer, both in milliseconds. Of a hundred messages, `loss` are lost on the way and sent
// again. As with TCP, nothing overtakes: all that follows waits for such a message. Of a hundred datagrams, `drop` never
// arrive, which is what the relay does to a player who is too slow. The answer is null then.
export function lane({trip = 0, jitter = 0, loss = 0, drop = 0}, random = Math.random) {
  let last = 0;
  return (now, datagram) => {
    if (datagram && random() * 100 < drop) return null;
    const again = random() * 100 < loss ? NOTICED + trip : 0;
    return last = Math.max(last, now + trip / 2 + random() * jitter + again);
  };
}

// Passes the messages of `from` on to `to`, late.
function pass(from, to, options, count = () => {}) {
  const arrival = lane(options), waiting = [];
  let timer;
  const wind = () => { timer = setTimeout(deliver, Math.max(0, waiting[0].at - performance.now())); };
  const deliver = () => {
    timer = undefined;
    if (to.readyState === WebSocket.CONNECTING) return void to.once('open', deliver);
    while (waiting.length && waiting[0].at <= performance.now()) to.send(waiting.shift().text);
    if (waiting.length) wind();
  };
  from.on('message', data => {
    const text = data.toString(), type = text.match(/"type":"(\w+)"/)?.[1];
    count(type);
    const at = arrival(performance.now(), type === 'dgram');
    if (at === null) return;
    waiting.push({at, text});
    if (!timer) wind();
  });
  from.on('close', () => { clearTimeout(timer); to.close(); }).on('error', () => to.close());
}

export async function openLine({port = 0, to, ...options}) {
  const pages = [];
  const http = createServer((_, answer) => {
    answer.setHeader('content-type', 'application/json');
    answer.end(JSON.stringify(pages));
  });
  const server = new WebSocketServer({server: http, path: '/ws'});
  server.on('connection', near => {
    // `most` is the largest number in any one second. The relay closes the line above an average of 120 a second.
    const page = {most: 0, sent: {}}, recent = [];
    pages.push(page);
    const far = new WebSocket(to);
    pass(near, far, options, type => {
      const now = performance.now();
      recent.push(now);
      while (recent[0] <= now - 1000) recent.shift();
      page.most = Math.max(page.most, recent.length);
      page.sent[type] = (page.sent[type] ?? 0) + 1;
    });
    pass(far, near, options);
  });
  http.listen(port, '127.0.0.1');
  await once(http, 'listening');
  return {
    pages, url: `ws://127.0.0.1:${http.address().port}/ws`,
    close: () => new Promise(done => {
      server.clients.forEach(client => client.terminate());
      http.close(done);
      http.closeAllConnections();
    }),
  };
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const text = {type: 'string'};
  const {values: {to = 'ws://127.0.0.1:18766/ws', port = 18770, ...rest}} = parseArgs({
    options: {port: text, to: text, trip: text, jitter: text, loss: text, drop: text}});
  const options = Object.fromEntries(Object.entries(rest).map(([key, value]) => [key, Number(value)]));
  if (![port, ...Object.values(options)].every(value => Number(value) >= 0)) throw new Error('Not a number of 0 or more');
  const line = await openLine({port: Number(port), to, ...options});
  console.log(line.url + ' → ' + to, JSON.stringify(options));
}
