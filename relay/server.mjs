import http from 'node:http';
import net from 'node:net';
import dgram from 'node:dgram';
import {randomBytes, createHmac} from 'node:crypto';
import {pathToFileURL} from 'node:url';
import {WebSocketServer} from 'ws';
import {Rooms, PROTOCOL} from './rooms.mjs';
import {Files, body, settings} from './files.mjs';
import {MAX_DATAGRAM, Ordered} from './ordered.mjs';

const LIMIT = 4096;
const read = text => { try { return JSON.parse(text); } catch { return null; } };
const access = () => randomBytes(24).toString('base64url');

// The answer to a binding request of STUN (RFC 5389), or nothing if `packet` is not one. It tells a client at which address
// it is seen from outside, which two clients have to know to send to each other directly.
const STUN_COOKIE = 0x2112a442;
function binding(packet, {address, port}) {
  if (packet.length < 20 || packet.length > 548 || packet.length % 4 || packet.readUInt16BE(0) !== 0x0001 ||
      packet.readUInt16BE(2) !== packet.length - 20 || packet.readUInt32BE(4) !== STUN_COOKIE) return;
  const answer = Buffer.alloc(32);
  answer.writeUInt16BE(0x0101, 0);
  answer.writeUInt16BE(12, 2);
  packet.copy(answer, 4, 4, 20); // The cookie and the number of the request.
  answer.writeUInt16BE(0x0020, 20); // XOR-MAPPED-ADDRESS
  answer.writeUInt16BE(8, 22);
  answer.writeUInt16BE(0x0001, 24); // IPv4
  answer.writeUInt16BE(port ^ STUN_COOKIE >>> 16, 26);
  answer.writeUInt32BE((Buffer.from(address.split('.')).readUInt32BE() ^ STUN_COOKIE) >>> 0, 28);
  return answer;
}

export async function listen({host = '127.0.0.1', port = 18766, tcpPort = 18767, udpPort = 18768,
  origins = [], maxPeers = 512, timeout = 15000, patience = 10000, files: limits = {}, ...options} = {}) {
  const rooms = new Rooms({...options, files: !!limits});
  const files = limits && new Files(rooms, limits);
  const peers = new Set(), sessions = new Map(), udpPeers = new Map();
  const originOK = origin => !origin || origins.includes(origin) ||
    /^https?:\/\/(localhost|127\.0\.0\.1|\[::1\])(:\d+)?$/.test(origin);
  // `behind` tells whether much of what was sent has not got through yet. Well before the peer is closed for that, there
  // is no point in sending what may as well be lost.
  const peerFor = (write, end, behind) => {
    // Polls keep an idle seat alive but must not consume command refill time.
    const peer = {
      last: Date.now(), refilledAt: Date.now(), allowance: 200, behind,
      send: data => { if (peers.has(peer)) write(data); },
      close: () => {
        if (!peers.delete(peer)) return;
        rooms.detach(peer);
        end();
      },
      receive: data => {
        if (!peers.has(peer)) return;
        const now = Date.now();
        peer.allowance = Math.min(200, peer.allowance + (now - peer.refilledAt) * .12) - 1;
        peer.last = peer.refilledAt = now;
        if (peer.allowance < 0 || !data || typeof data.type !== 'string') return peer.close();
        rooms.receive(peer, data);
      },
    };
    peers.add(peer);
    return peer;
  };

  // HTTP clients POST commands and consume an ordered, acknowledged event queue.
  const api = http.createServer(async (req, res) => {
    const reply = (code, obj, headers) => {
      // There is no use for what has not been read by now. On a line that stays open, all of it would still come in.
      const rest = !req.complete && (req.headers['transfer-encoding'] || Number(req.headers['content-length']) > 0);
      res.writeHead(code, {'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store',
        ...(rest && {Connection: 'close'}), ...headers});
      res.end(JSON.stringify(obj));
    };
    if (!originOK(req.headers.origin)) return reply(403, {error: 'origin'});
    if (req.headers.origin) {
      res.setHeader('Access-Control-Allow-Origin', req.headers.origin);
      res.setHeader('Access-Control-Allow-Headers', 'Content-Type, Authorization');
      res.setHeader('Access-Control-Allow-Methods', 'GET, POST, DELETE, OPTIONS');
      // A page does not see the headers of an answer that are not named here.
      res.setHeader('Access-Control-Expose-Headers', 'X-From, Retry-After');
      res.setHeader('Access-Control-Max-Age', '7200');
    }
    if (req.method === 'OPTIONS') return reply(204, {});
    if (req.method === 'GET' && req.url === '/healthz')
      return reply(200, {ok: true, protocol: PROTOCOL, rooms: rooms.rooms.size, peers: peers.size});
    if (req.method === 'POST' && req.url === '/session' && !req.headers.authorization) {
      if (peers.size >= maxPeers) return reply(503, {error: 'capacity'});
      const id = access();
      const session = {cursor: 0, events: []};
      session.peer = peerFor(data => {
        if (session.events.length >= 192) return session.peer.close();
        session.events.push({id: ++session.cursor, data});
      }, () => sessions.delete(id), () => session.events.length >= 96);
      sessions.set(id, session);
      return reply(201, {token: id, protocol: PROTOCOL});
    }
    if (files && /^\/files(\/|$)/.test(req.url)) return files.handle(req, res, reply);
    if (req.url !== '/session') return reply(404, {error: 'not-found'});
    const session = sessions.get(req.headers.authorization?.match(/^Bearer (\S+)$/)?.[1]);
    if (!session) return reply(401, {error: 'session'});
    if (req.method === 'DELETE') {
      session.peer.close();
      return reply(200, {ok: true});
    }
    if (req.method !== 'POST') return reply(405, {error: 'method'});
    let text;
    try { text = await body(req, LIMIT, patience); } catch { return; }
    if (!text) return reply(413, {error: 'size'});
    const sent = read(text);
    if (!sent || !Number.isSafeInteger(sent.ack) || sent.ack < 0 || sent.ack > session.cursor ||
        !Array.isArray(sent.commands) || sent.commands.length > 16) return reply(400, {error: 'body'});
    session.events = session.events.filter(e => e.id > sent.ack);
    if (!sent.commands.length) session.peer.last = Date.now();
    for (const command of sent.commands) session.peer.receive(command);
    return reply(200, {events: session.events.slice(0, 32)});
  });
  // For all kinds of requests alike. Each kind has a shorter limit of its own.
  api.requestTimeout = 60000 + (files ? files.longest(files.limits.most) : 0);
  api.headersTimeout = 8000;
  api.maxConnections = maxPeers * 2;

  const ws = new WebSocketServer({noServer: true, maxPayload: LIMIT, perMessageDeflate: false});
  api.on('upgrade', (req, socket, head) => {
    if (req.url !== '/ws' || !originOK(req.headers.origin) || peers.size >= maxPeers) return socket.destroy();
    ws.handleUpgrade(req, socket, head, stream => {
      const peer = peerFor(message => {
        if (stream.bufferedAmount > 128 * 1024) return peer.close();
        stream.send(JSON.stringify(message));
      }, () => stream.terminate(), () => stream.bufferedAmount > 32 * 1024);
      stream.on('message', (data, binary) => binary ? peer.close() : peer.receive(read(data)));
      stream.on('error', peer.close).on('close', peer.close);
    });
  });

  // The desktop program only knows this port. A message begins with a brace and a request with a capital letter, so the
  // first byte tells which of the two comes, and requests go where those to the port for pages go.
  const silent = new Set();
  const tcp = net.createServer(socket => {
    silent.add(socket);
    const drop = () => socket.destroy();
    socket.setTimeout(timeout, drop);
    socket.on('error', drop).on('close', () => silent.delete(socket));
    socket.once('data', first => {
      silent.delete(socket);
      socket.setTimeout(0);
      const requests = first[0] >= 0x41 && first[0] <= 0x5a;
      if (!requests && first[0] !== 0x7b) return drop();
      socket.pause();
      socket.unshift(first);
      if (requests) api.emit('connection', socket);
      else messages(socket);
      socket.resume();
    });
  });
  tcp.maxConnections = maxPeers * 2;
  const messages = socket => {
    if (peers.size >= maxPeers) return socket.destroy();
    socket.setNoDelay();
    socket.setEncoding('utf8');
    const peer = peerFor(data => {
      if (socket.writableLength > 128 * 1024) return peer.close();
      socket.write(JSON.stringify(data) + '\n');
    }, () => socket.destroy(), () => socket.writableLength > 32 * 1024);
    let line = '';
    socket.on('data', chunk => {
      line += chunk;
      let end;
      while ((end = line.indexOf('\n')) !== -1) {
        if (Buffer.byteLength(line.slice(0, end)) > LIMIT) return peer.close();
        peer.receive(read(line.slice(0, end)));
        line = line.slice(end + 1);
      }
      if (Buffer.byteLength(line) > LIMIT) peer.close();
    });
    socket.on('error', peer.close).on('close', peer.close);
  };

  const udp = dgram.createSocket('udp4');
  const secret = randomBytes(32);
  const cookie = (address, nonce, minute) => createHmac('sha256', secret)
    .update(address + '/' + nonce + '/' + minute).digest('base64url').slice(0, 24);
  udp.on('message', (packet, remote) => {
    // Nothing can be sent back to port 0, and trying to would throw.
    if (packet.length > MAX_DATAGRAM || !remote.port) return;
    const write = data => udp.send(data, remote.port, remote.address, () => {});
    // No JSON begins with a zero, and every request of STUN does.
    if (packet[0] === 0) {
      const answer = binding(packet, remote);
      return answer && write(answer);
    }
    const msg = read(packet);
    if (!msg) return;
    const key = remote.address + ':' + remote.port;
    const minute = Math.floor(Date.now() / 60000);
    // Prove return routability before allocating a peer. No response amplification.
    if (typeof msg.hello === 'string' && /^[\w-]{24}$/.test(msg.hello) && packet.length >= 80) {
      return write(JSON.stringify({challenge: cookie(key, msg.hello, minute), nonce: msg.hello}));
    }
    if (typeof msg.open === 'string' && /^[\w-]{24}$/.test(msg.open) &&
        (msg.id === cookie(key, msg.open, minute) || msg.id === cookie(key, msg.open, minute - 1))) {
      if (udpPeers.get(key)?.channel.id !== msg.id) {
        if (peers.size >= maxPeers) return;
        udpPeers.get(key)?.close();
        const peer = peerFor(data => peer.channel.send(data), () => udpPeers.delete(key),
          () => peer.channel.pending.size >= 48);
        peer.channel = new Ordered(msg.id, write, peer.receive, peer.close);
        udpPeers.set(key, peer);
      }
      return write(JSON.stringify({accepted: msg.id}));
    }
    const peer = udpPeers.get(key);
    if (peer && peer.channel.id === msg.id) {
      if (msg.bye === true) return peer.close();
      peer.channel.receive(msg);
    }
  });

  const bind = (service, fn) => new Promise((resolve, reject) => {
    service.once('error', reject);
    fn(() => {
      service.off('error', reject);
      service.on('error', err => console.error(err.message));
      resolve();
    });
  });
  let timer;
  const close = async () => {
    clearInterval(timer);
    for (const peer of peers) peer.close();
    for (const socket of silent) socket.destroy();
    ws.close();
    api.closeAllConnections();
    await Promise.all([api, tcp, udp].map(s => new Promise(resolve => {
      try { s.close(resolve); } catch { resolve(); }
    })));
  };
  try {
    await bind(api, ok => api.listen(port, host, ok));
    await bind(tcp, ok => tcp.listen(tcpPort, host, ok));
    await bind(udp, ok => udp.bind(udpPort, host, ok));
    rooms.stun = udp.address().port;
  } catch (err) { await close(); throw err; }

  timer = setInterval(() => {
    const now = Date.now();
    for (const peer of peers) {
      if (now - peer.last > timeout) peer.close();
      else peer.channel?.tick(now);
    }
    rooms.tick();
    if (files) files.tick();
  }, 6);
  return {rooms, files, close, port: api.address().port, tcpPort: tcp.address().port, udpPort: udp.address().port};
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const host = process.env.HOST || '127.0.0.1';
  const server = await listen({
    host, port: Number(process.env.PORT || 18766), tcpPort: Number(process.env.TCP_PORT || 18767),
    udpPort: Number(process.env.UDP_PORT || 18768), origins: (process.env.ALLOWED_ORIGINS || '').split(',').filter(Boolean),
    files: settings(process.env),
  });
  console.log(`LF2 · HTTP / WS ` + host + ':' + server.port + ' · TCP ' + server.tcpPort + ' · UDP ' + server.udpPort);
  for (const event of ['SIGINT', 'SIGTERM']) process.once(event, () => server.close());
}
