import {WebSocketServer} from 'ws';
import {openLink} from './link.mjs';

const [transport = 'udp', host = '127.0.0.1', remote, local = '18769'] = process.argv.slice(2);
const port = Number(remote || {http: 18766, tcp: 18767, udp: 18768}[transport]);
if (!['http','tcp','udp'].includes(transport) || !Number.isInteger(port) || port < 1 || port > 65535)
  throw new Error('Usage: node bridge.mjs http|tcp|udp host remote-port local-port');
const server = new WebSocketServer({
  host: '127.0.0.1', port: Number(local), path: '/ws', maxPayload: 4096,
  verifyClient: ({origin}) => /^https?:\/\/(localhost|127\.0\.0\.1)(:\d+)?$/.test(origin || ''),
});
server.on('connection', socket => {
  const link = openLink(transport, host, port);
  const pending = [];
  link.on('open', () => pending.splice(0).forEach(item => link.send(item)));
  link.on('close', () => socket.terminate());
  link.on('message', data => socket.send(JSON.stringify(data)));
  socket.on('message', data => {
    let item;
    try { item = JSON.parse(data); } catch { return socket.terminate(); }
    if (link.send) link.send(item);
    else if (pending.length < 16) pending.push(item);
    else socket.terminate();
  });
  socket.on('close', link.close).on('error', link.close);
});
server.on('listening', () => console.log('ws://127.0.0.1:' + local + '/ws → ' + transport + ' ' + host + ':' + port));
