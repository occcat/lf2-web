// Native client transports, also used by the optional loopback browser bridge.
import {EventEmitter} from 'node:events';
import net from 'node:net';
import dgram from 'node:dgram';
import {randomBytes} from 'node:crypto';
import {Ordered, MAX_DATAGRAM} from './ordered.mjs';

export function openLink(transport, host, port) {
  const link = new EventEmitter();
  let stopped = false;
  let destroy = () => {};
  let timer;
  const deadline = setTimeout(() => link.close(), 8000);
  const ready = send => {
    if (stopped) return;
    clearTimeout(deadline);
    link.send = data => { if (!stopped) send(data); };
    link.emit('open');
  };
  link.close = () => {
    if (stopped) return;
    stopped = true;
    clearTimeout(deadline);
    clearInterval(timer);
    destroy();
    link.emit('close');
  };
  if (transport === 'tcp') {
    const socket = net.createConnection({host, port});
    destroy = () => socket.destroy();
    socket.setNoDelay();
    socket.setEncoding('utf8');
    socket.on('connect', () => ready(data => socket.write(JSON.stringify(data) + '\n')));
    socket.on('close', link.close).on('error', link.close);
    let chunk = '';
    socket.on('data', data => {
      chunk += data;
      if (chunk.length > 256 * 1024) return link.close();
      const lines = chunk.split('\n');
      chunk = lines.pop();
      for (const line of lines) {
        let item;
        try { item = JSON.parse(line); } catch { return link.close(); }
        link.emit('message', item);
      }
    });
  } else if (transport === 'udp') {
    const sock = dgram.createSocket('udp4');
    const nonce = randomBytes(18).toString('base64url');
    let channel, id;
    const write = data => { if (!stopped) sock.send(data); };
    const handshake = () => write(JSON.stringify(id ? {open: nonce, id} : {hello: nonce, pad: '.'.repeat(48)}));
    destroy = () => {
      if (channel) sock.send(JSON.stringify({id, bye: true}));
      sock.close();
    };
    sock.on('error', link.close);
    sock.on('message', packet => {
      if (packet.length > MAX_DATAGRAM) return;
      let msg;
      try { msg = JSON.parse(packet); } catch { return; }
      if (channel) return channel.receive(msg);
      if (msg?.nonce === nonce && typeof msg.challenge === 'string') {
        id = msg.challenge;
        handshake();
      } else if (id && msg?.accepted === id) {
        clearInterval(timer);
        channel = new Ordered(id, write, data => link.emit('message', data), link.close);
        timer = setInterval(() => channel.tick(Date.now()), 25);
        ready(data => channel.send(data));
      }
    });
    sock.connect(port, host, () => {
      if (stopped) return;
      handshake();
      timer = setInterval(handshake, 350);
    });
  } else if (transport === 'http') {
    const url = new URL('/session', 'http://' + host + ':' + port);
    let token, active = false, ack = 0;
    const queue = [];
    const request = async (method, data) => {
      const res = await fetch(url, {method, signal: AbortSignal.timeout(5000),
        headers: {'content-type': 'application/json', ...(token ? {authorization: 'Bearer ' + token} : {})},
        body: data && JSON.stringify(data)});
      if (!res.ok) throw new Error('HTTP ' + res.status);
      return res.json();
    };
    destroy = () => { if (token) request('DELETE').catch(() => {}); };
    // The relay takes no more than 4096 bytes in one request, and four long messages are as much.
    const some = () => {
      const commands = [];
      for (let size = 0; queue.length && commands.length < 8; commands.push(queue.shift())) {
        size += Buffer.byteLength(JSON.stringify(queue[0])) + 1;
        if (commands.length && size > 4000) break;
      }
      return commands;
    };
    const poll = async () => {
      if (active || stopped) return;
      active = true;
      try {
        const {events} = await request('POST', {ack, commands: some()});
        for (const item of events) {
          if (item.id !== ack + 1) return link.close();
          ack = item.id;
          link.emit('message', item.data);
        }
      } catch { link.close(); }
      finally {
        active = false;
        if (queue.length && !stopped) queueMicrotask(poll);
      }
    };
    request('POST').then(data => {
      token = data.token;
      if (stopped) return destroy();
      timer = setInterval(poll, 16);
      ready(data => {
        if (queue.length >= 96) return link.close();
        queue.push(data);
        poll();
      });
    }).catch(link.close);
  } else throw new Error('Use http, tcp or udp');
  return link;
}
