'use strict';

// Brings the datagrams of a rollback match straight to the other players, see docs/online.md. Those may have a page or the
// desktop program, which does the same. The relay carries all of them as well. So nothing depends on this: whatever goes
// wrong in here, only the shorter way is missing.
//
// It is for one match and has to be closed with it, because a datagram does not say which match it belongs to.
//
// `slot` is the seat of this page and `seats` are those of the others who can do the same. `signal(to, text)` passes a
// text on to one of them, where it goes to `hear`. It may get lost on the way. `receive(from, bytes)` gets the datagrams.
// `stun` tells a page its own address as others see it.
//
// A `reliable` one brings everything, in order, and texts as well. Then `closed()` hears of every end of a connection. Its
// first call has a number after `turn`.
window.openDirect = ({RTCPeerConnection, stun, slot, seats, signal, receive, reliable = false, turn = 0, closed = () => {}}) => {
  // The first letter of a text tells how many more belong to it. The relay takes 900 letters at once, and there may be one
  // in front, see openNear().
  const LETTERS = 898, TEXTS = 10;
  // Of two players the one in front calls, and calls again if there is no way after so many milliseconds. Every call is a
  // new connection, since what was said about the last one may be lost. The first one of a browser can also hang for long
  // where the next one takes no time.
  const PATIENCE = [4000, 8000, 16000, 32000];
  // Somebody who was heard of so many milliseconds ago is still there.
  const FRESH = 2000;
  // Much more than what is on its way at any time. The rest is not worth the wait: newer datagrams contain it.
  const BACKLOG = 2000;
  const lines = new Map(seats.map(seat => [seat, {seat, link: null, turn, tries: 0, heard: -Infinity, early: []}]));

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
    if (!link) return;
    link.connection.close();
    closed();
  }
  // Each side opens the same channel by itself, so nobody has to tell the other about it.
  function connect(line, turn) {
    hangUp(line);
    const connection = new RTCPeerConnection({iceServers: stun ? [{urls: stun}] : []});
    const channel = reliable ? connection.createDataChannel('files', {negotiated: true, id: 0})
      : connection.createDataChannel('dgram', {ordered: false, maxRetransmits: 0, negotiated: true, id: 0});
    const link = line.link = {connection, channel, described: false};
    const current = work => event => { if (line.link === link) work(event); };
    line.turn = turn;
    channel.binaryType = 'arraybuffer';
    channel.onopen = current(() => { line.tries = 0; });
    channel.onclose = current(() => {
      if (reliable) hangUp(line); // The other side may be done with it.
      callLater(line);
    });
    channel.onmessage = current(({data}) => {
      if (typeof data === 'string' && !reliable) return;
      line.heard = performance.now();
      receive(line.seat, typeof data === 'string' ? data : new Uint8Array(data));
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
    // The channel itself, if there is one. That is for a `reliable` one, where the sender has to look at what is on its way.
    channel: seat => lines.has(seat) && isOpen(lines.get(seat)) ? lines.get(seat).link.channel : null,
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

// Brings files straight from one to another while nobody plays, see docs/online.md. The relay has them as well, but it is
// much slower. During a match this has to be closed, because the match needs the line more.
//
// Players go by the `id` that the relay gives them. `signal(id, text)` passes a text on, where it goes to `hear`. `gives()`
// says whether this page has anything for the others. `answer(request, signal)` gets what somebody asks for, and gives what
// the relay would get: a text, a Blob, or nothing.
window.openNear = ({RTCPeerConnection, stun, signal, gives, answer}) => {
  // A browser takes at least so much in one message. What waits in the sender holds up everything urgent after it.
  const PIECE = 16 << 10, FULL = 512 << 10, LOW = 128 << 10;
  // The relay has to do if there is less than this in so many milliseconds of waiting. Somebody may have to get the files
  // from a site first. Nobody has to keep more than `MOST` for somebody else.
  const SPAN = 10000, LEAST = 640 << 10, MOST = 16 << 20;
  // Whoever takes files calls whoever gives them. Two players may do both, and then have two connections. The letter in
  // front of a text says who speaks.
  const takers = new Map(), givers = new Map();
  const slow = new Set(); // These are not called again.
  let last = 0;

  function open(id, taking) {
    const peer = {id, asked: null, waited: 0, got: 0, job: null, next: null, line: window.openDirect({
      // Whoever has loaded the page again calls with a higher number than before.
      RTCPeerConnection, stun, reliable: true, slot: taking ? 0 : 1, seats: [taking ? 1 : 0], turn: taking ? Date.now() : 0,
      signal: (to, text) => signal(id, (taking ? 't' : 'g') + text),
      receive: (from, data) => taking ? take(peer, data) : give(peer, data),
      closed() {
        peer.job?.abort();
        peer.job = peer.next = null;
        peer.asked?.fail(new Error('the direct way is closed'));
      },
    })};
    (taking ? takers : givers).set(id, peer);
    return peer;
  }
  const channelTo = (peer, seat) => peer?.line.channel(seat) ?? null;
  function close(peers, id) {
    peers.get(id).line.close();
    peers.delete(id);
  }

  // What comes is `{n, length}`, and then so many bytes in pieces, each behind the number of the request.
  function take(peer, data) {
    const {asked} = peer;
    if (!asked) return;
    if (typeof data === 'string') {
      let head;
      try { head = JSON.parse(data); } catch {}
      if (head?.n !== asked.n || asked.left !== undefined || !Number.isInteger(head.length) || head.length < 0) return;
      asked.begin(head.length);
    } else if (data.length > 4 && asked.left && new DataView(data.buffer).getUint32(0) === asked.n) asked.add(data.subarray(4));
  }

  async function give(peer, data) {
    if (typeof data !== 'string') return;
    let request;
    try { request = JSON.parse(data); } catch {}
    const {n, stop} = request ?? {};
    if (!Number.isInteger(n) || n < 1 || n > 0xffffffff) return;
    // Nobody waits for two answers, so a new request ends the one before. It has to wait until that one has come to its
    // end: however much somebody asks for, there is only one thing to do at a time.
    if (stop) {
      if (peer.job?.n === n) peer.job.abort();
      if (peer.next?.n === n) peer.next = null;
      return;
    }
    const waits = peer.job;
    waits?.abort();
    peer.next = request;
    if (waits) return;
    while (peer.next) {
      const job = peer.job = Object.assign(new AbortController(), {n: peer.next.n}), request = peer.next;
      peer.next = null;
      await fulfil(job, request, channelTo(peer, 0)).catch(() => {}); // The channel has closed in the meantime.
      if (peer.job !== job) return; // So it has, and there may be a new one.
      peer.job = null;
    }
  }
  async function fulfil({n, signal}, request, channel) {
    let found = '';
    try { found = await answer(request, signal) ?? ''; } catch {}
    const content = await new Blob([found]).arrayBuffer();
    if (signal.aborted) return;
    channel.send(JSON.stringify({n, length: content.byteLength}));
    for (let at = 0; at < content.byteLength; at += PIECE - 4) {
      if (channel.bufferedAmount > FULL) {
        channel.bufferedAmountLowThreshold = LOW;
        await new Promise(done => {
          channel.onbufferedamountlow = done;
          signal.addEventListener('abort', done, {once: true});
        });
        if (signal.aborted) return;
      }
      const some = new Uint8Array(content, at, Math.min(PIECE - 4, content.byteLength - at)), piece = new Uint8Array(4 + some.length);
      new DataView(piece.buffer).setUint32(0, n);
      piece.set(some, 4);
      channel.send(piece);
    }
  }

  // Asks somebody to whom there is a way, and gives a Response like the relay. See createTaker().
  function ask(id, request, abort) {
    const peer = takers.get(id), channel = channelTo(peer, 1);
    if (!channel) return Promise.reject(new Error('there is no direct way'));
    peer.asked?.fail(new Error('something else is wanted'));
    return new Promise((done, fail) => {
      abort?.throwIfAborted();
      const n = ++last;
      let body, since = performance.now();
      const tell = message => { if (channel.readyState === 'open') channel.send(JSON.stringify(message)); };
      // Looks at all the time spent on waiting for this player, since most answers do not take long.
      const look = () => {
        const now = performance.now();
        peer.waited += now - since;
        since = now;
        if (peer.waited < SPAN) return;
        const enough = peer.got >= LEAST * peer.waited / SPAN;
        peer.waited = peer.got = 0;
        if (enough) return;
        slow.add(id);
        close(takers, id);
      };
      const timer = setInterval(look, SPAN / 4);
      const end = () => {
        clearInterval(timer);
        abort?.removeEventListener('abort', quit);
        if (peer.asked === asked) peer.asked = null;
      };
      // Without an error, everything has come.
      const finish = error => {
        if (peer.asked !== asked) return;
        end();
        if (error) {
          tell({n, stop: true});
          body?.error(error);
          return fail(error);
        }
        body.close();
        look();
      };
      const quit = () => finish(abort.reason);
      const asked = peer.asked = {
        n,
        begin(length) {
          if (length > MOST) return finish(new Error('more than anybody has asked for'));
          asked.left = length;
          done(new Response(new ReadableStream({
            start(controller) { body = controller; },
            cancel() {
              if (peer.asked !== asked) return;
              end();
              tell({n, stop: true});
            },
          }), {headers: {'Content-Length': length}}));
          if (!length) finish();
        },
        add(bytes) {
          if (bytes.length > asked.left) return finish(new Error('more than announced'));
          asked.left -= bytes.length;
          peer.got += bytes.length;
          body.enqueue(bytes);
          if (!asked.left) finish();
        },
        fail: finish,
      };
      abort?.addEventListener('abort', quit, {once: true});
      tell({...request, n});
    });
  }

  return {
    // `present` are all in the room who can do this, and `wanted` those of them who have what this page needs.
    meet(present, wanted) {
      for (const id of [...takers.keys()]) if (!wanted.includes(id)) close(takers, id);
      for (const id of [...givers.keys()]) if (!present.includes(id)) close(givers, id);
      for (const id of wanted) if (!takers.has(id) && !slow.has(id)) open(id, true);
    },
    isOpen: id => !!channelTo(takers.get(id), 1),
    ask,
    // From somebody in the room.
    hear(id, text) {
      if (text[0] === 'g') takers.get(id)?.line.hear(1, text.slice(1));
      else if (text[0] === 't' && (givers.has(id) || gives())) (givers.get(id) ?? open(id, false)).line.hear(0, text.slice(1));
    },
    // Somebody is back in the room.
    again(id) {
      slow.delete(id);
      takers.get(id)?.line.again(1);
    },
    close() {
      for (const peers of [takers, givers]) for (const id of [...peers.keys()]) close(peers, id);
    },
  };
};
