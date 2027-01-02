// For the scripts that play real matches: stands between two clients that find a direct way to each other. What they send
// each other there goes through this computer, and can stop from one moment to the next without anybody being told, as when
// a cable is pulled out. It works on their signals alone, so neither of them has to help. See "直连的信令" in docs/online.md.
import dgram from 'node:dgram';
import {once} from 'node:events';
import {networkInterfaces} from 'node:os';

// The address of this computer that others in the same network can reach, on the way to `host`.
export async function addressTowards(host) {
  const socket = dgram.createSocket('udp4');
  socket.connect(9, host);
  await once(socket, 'connect');
  const {address} = socket.address();
  socket.close();
  const others = Object.values(networkInterfaces()).flat().filter(({family, internal}) => family === 'IPv4' && !internal);
  return address.startsWith('127.') ? others[0]?.address ?? address : address;
}

const pack = message => {
  const texts = Buffer.from(JSON.stringify(message)).toString('base64url').match(/.{1,898}/g);
  return texts.map((text, i) => String(texts.length - 1 - i) + text);
};

// Takes the signals of one client, in both directions. `address` is where both reach this computer. Once `most` bytes have
// passed, nothing does any more.
export function openDetour({address, most = Infinity}) {
  const ways = new Map(), parts = new Map();
  let cut = false, bytes = 0, before = Promise.resolve();

  // The client sends to the first socket, which stands for the other one. That one sends to the second socket.
  async function open() {
    const sockets = [0, 1].map(() => dgram.createSocket('udp4')), ends = [];
    sockets.forEach((socket, i) => socket.on('error', () => {}).on('message', (packet, {address, port}) => {
      // A client may try several ways to get here. The first one is as good as any.
      const end = ends[i] ??= {address, port}, to = ends[1 - i];
      if (cut ||= bytes >= most) return;
      if (!to || end.port !== port || end.address !== address) return;
      bytes += packet.length;
      sockets[1 - i].send(packet, to.port, to.address, () => {});
    }).bind(0));
    await Promise.all(sockets.map(socket => once(socket, 'listening')));
    return sockets;
  }

  // What becomes of a signal. Nobody hears of any address but those of the two sockets.
  async function change({data, ...rest}, outgoing) {
    // Signals about files begin with a letter that says who speaks: `t` is who needs them. Two can do both at once.
    const letter = rest.game === undefined ? data[0] : '';
    const way = [outgoing ? rest.to : rest.from, letter && (letter === 't') === outgoing].join(), part = way + outgoing;
    const text = data.slice(letter.length), left = Number(text[0]), known = parts.get(part);
    const all = (known?.left === left + 1 ? known.text : '') + text.slice(1);
    parts.set(part, {left, text: all});
    if (left) return [];
    const {turn, sdp} = JSON.parse(Buffer.from(all, 'base64url'));
    if (sdp === undefined || cut) return [];
    if (ways.get(way)?.turn !== turn) {
      ways.get(way)?.sockets.forEach(socket => socket.close());
      ways.set(way, {turn, sockets: await open()});
    }
    const {port} = ways.get(way).sockets[Number(outgoing)].address();
    const candidate = {candidate: `candidate:1 1 udp 2130706431 ${address} ${port} typ host`,
      sdpMid: sdp.match(/^a=mid:(\S+)/m)?.[1] ?? '0', sdpMLineIndex: 0};
    return [{turn, sdp: sdp.replace(/^a=(candidate|end-of-candidates).*\r?\n/gm, '')}, {turn, candidate}]
      .flatMap(pack).map(text => ({...rest, data: letter + text}));
  }

  return {
    // `outgoing` is what the client says. `deliver` gets what to pass on instead, always in order.
    pass(message, outgoing, deliver) {
      before = before.then(() => change(message, outgoing)).then(list => list.forEach(deliver), () => {});
    },
    // From now on nothing gets through, and no new way is found either.
    cut() { cut = true; },
    bytes: () => bytes,
    close() {
      cut = true;
      for (const {sockets} of ways.values()) sockets.forEach(socket => socket.close());
      ways.clear();
    },
  };
}
