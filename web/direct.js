'use strict';

// Brings the datagrams of a rollback match straight from page to page, see docs/online.md. The relay carries all of them
// as well. So nothing depends on this: whatever goes wrong in here, only the shorter way is missing.
//
// It is for one match and has to be closed with it, because a datagram does not say which match it belongs to.
//
// `slot` is the seat of this page and `seats` are those of the others who can do the same. `signal(to, text)` passes a
// text on to one of them, where it goes to `hear`. It may get lost on the way. `receive(from, bytes)` gets the datagrams.
// `stun` tells a page its own address as others see it.
window.openDirect = ({RTCPeerConnection, stun, slot, seats, signal, receive}) => {
  // The first letter of a text tells how many more belong to it. The relay takes 900 letters at once.
  const LETTERS = 899, TEXTS = 10;
  // Of two players the one in front calls, and calls again if there is no way after so many milliseconds. Every call is a
  // new connection, since what was said about the last one may be lost. The first one of a browser can also hang for long
  // where the next one takes no time.
  const PATIENCE = [4000, 8000, 16000, 32000];
  // Somebody who was heard of so many milliseconds ago is still there.
  const FRESH = 2000;
  // Much more than what is on its way at any time. The rest is not worth the wait: newer datagrams contain it.
  const BACKLOG = 2000;
  const lines = new Map(seats.map(seat => [seat, {seat, link: null, turn: 0, tries: 0, heard: -Infinity, early: []}]));

  const isOpen = ({link}) => link?.channel.readyState === 'open';
  const isFresh = line => isOpen(line) && performance.now() - line.heard < FRESH;

  function say({seat}, message) {
    const all = btoa(JSON.stringify(message)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
    const texts = all.match(new RegExp(`.{1,${LETTERS}}`, 'g'));
    if (texts.length > TEXTS) throw new Error('the description of the connection is too long');
    texts.forEach((text, i) => signal(seat, String(texts.length - 1 - i) + text));
  }

  function hangUp(line) {
    const {link} = line;
    line.link = null;
    link?.connection.close();
  }
  // Each side opens the same channel by itself, so nobody has to tell the other about it.
  function connect(line, turn) {
    hangUp(line);
    const connection = new RTCPeerConnection({iceServers: stun ? [{urls: stun}] : []});
    const channel = connection.createDataChannel('dgram', {ordered: false, maxRetransmits: 0, negotiated: true, id: 0});
    const link = line.link = {connection, channel, described: false};
    const current = work => event => { if (line.link === link) work(event); };
    line.turn = turn;
    channel.binaryType = 'arraybuffer';
    channel.onopen = current(() => { line.tries = 0; });
    channel.onclose = current(() => callLater(line));
    channel.onmessage = current(({data}) => {
      if (typeof data === 'string') return;
      line.heard = performance.now();
      receive(line.seat, new Uint8Array(data));
    });
    connection.onconnectionstatechange = current(() => {
      if (connection.connectionState === 'failed') callLater(line);
    });
    connection.onicecandidate = current(({candidate}) => { if (candidate) say(line, {turn, candidate}); });
    return link;
  }
  // The addresses of the other one may be here before the connection knows whom it is for.
  async function describe(line, link, type, sdp) {
    await link.connection.setRemoteDescription({type, sdp});
    if (line.link !== link) return;
    link.described = true;
    const known = line.early.filter(({turn}) => turn === line.turn);
    line.early = [];
    for (const {candidate} of known) link.connection.addIceCandidate(candidate).catch(() => {});
  }
  async function introduce(line, link) {
    await link.connection.setLocalDescription();
    if (line.link === link) say(line, {turn: line.turn, sdp: link.connection.localDescription.sdp});
  }

  function callLater(line) {
    if (slot > line.seat || line.timer || line.tries >= PATIENCE.length) return;
    line.timer = setTimeout(() => {
      line.timer = null;
      if (!isOpen(line) || line.link.connection.connectionState === 'failed') call(line);
    }, PATIENCE[line.tries++]);
  }
  function call(line) {
    callLater(line);
    quietly(() => introduce(line, connect(line, line.turn + 1)));
  }
  async function quietly(work) {
    try { await work(); } catch {} // Without a way, or until the next call, the relay is enough.
  }

  async function take(line, {turn, sdp, candidate}) {
    if (!Number.isInteger(turn)) return;
    if (candidate) {
      if (turn === line.turn && line.link?.described) await line.link.connection.addIceCandidate(candidate);
      else if (turn >= line.turn && line.early.length < 64) line.early.push({turn, candidate});
    } else if (typeof sdp !== 'string') {
      return;
    } else if (slot < line.seat) {
      if (turn === line.turn && line.link && !line.link.described) await describe(line, line.link, 'answer', sdp);
    } else if (turn > line.turn) {
      const link = connect(line, turn);
      await describe(line, link, 'offer', sdp);
      if (line.link === link) await introduce(line, link);
    }
  }

  for (const line of lines.values()) if (slot < line.seat) call(line);
  return {
    isOpen: seat => lines.has(seat) && isFresh(lines.get(seat)),
    send(seat, bytes) {
      const line = lines.get(seat);
      if (!line || !isOpen(line) || line.link.channel.bufferedAmount > BACKLOG) return;
      try { line.link.channel.send(bytes); } catch {}
    },
    hear(seat, text) {
      const line = lines.get(seat);
      if (!line) return;
      const left = Number(text[0]), before = line.part;
      const all = (before?.left === left + 1 ? before.text : '') + text.slice(1);
      line.part = left ? {left, text: all} : null;
      if (!left) quietly(() => take(line, JSON.parse(atob(all.replace(/-/g, '+').replace(/_/g, '/')))));
    },
    // Somebody is back in the room, or this page is. What was said in the meantime is lost.
    again(seat) {
      const line = lines.get(seat);
      if (!line || slot > seat || isFresh(line)) return;
      clearTimeout(line.timer);
      line.timer = null;
      line.tries = 0;
      call(line);
    },
    close() {
      for (const line of lines.values()) {
        clearTimeout(line.timer);
        hangUp(line);
      }
      lines.clear();
    },
  };
};
