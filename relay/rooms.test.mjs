import test, {mock} from 'node:test';
import assert from 'node:assert/strict';
import {once, EventEmitter} from 'node:events';
import net from 'node:net';
import dgram from 'node:dgram';
import {WebSocket} from 'ws';
import {listen} from './server.mjs';
import {openLink} from './link.mjs';
import {Rooms} from './rooms.mjs';
import {MAX_DATAGRAM, Ordered} from './ordered.mjs';

const config = {mode: 0, delay: 3, difficulty: 1, map: 2, bots: [{fighter: 52,team: 2}]};
const base = {edition: 'vanilla', build: 'a'.repeat(64), v: 1, name: '队员', fighter: 11};
function players(count, options = {}) {
  let time = 0;
  const rooms = new Rooms({now: () => time, ...options});
  const fresh = () => {
    const events = [];
    const p = {events, send: m => events.push(m), last: type => events.findLast(e => e.type === type),
      post: m => rooms.receive(p,m)};
    return p;
  };
  const team = Array.from({length: count}, fresh);
  team[0].post({...base,type:'create',config});
  const {code} = team[0].last('seat');
  const room = rooms.rooms.get(code);
  for (const p of team.slice(1)) p.post({...base,type:'join',code});
  const start = () => {
    for (const p of team) p.post({type:'ready',ready:true});
    team[0].post({type:'start'});
    const {game, epoch} = team[0].last('prepare');
    const g = {game, epoch};
    for (const p of team) p.post({...g,type:'check',frame:0,hash:42});
    return g;
  };
  return {rooms, team, room, code, fresh, start, now: () => time, tick: ms => { time += ms; rooms.tick(); }};
}

// Players whose input for a frame is there `delay` frames early, and who agree on every check. `input` and `check` may hold
// one back. Returns when each frame went out.
function run({team, room, now, tick}, g, frames, step, input = () => true, check = () => true) {
  const at = [], sent = team.map(() => room.game.n), checked = team.map(() => room.game.n);
  const first = room.game.n;
  while (at.length < frames) {
    team.forEach((p, i) => {
      const {n} = room.game;
      if (n % 60 === 0 && checked[i] < n && check(i, n)) p.post({...g, type: 'check', frame: checked[i] = n, hash: n});
      while (sent[i] < n + room.config.delay && input(i, sent[i] + 1)) p.post({...g, type: 'input', frame: ++sent[i], keys: 0});
    });
    if (room.game.n === first + at.length) tick(typeof step === 'function' ? step() : step);
    assert(room.game && room.game.n - first <= at.length + 1, 'two frames at once');
    if (room.game.n > first + at.length) at.push(now());
  }
  return at;
}
const gaps = at => at.slice(1).map((time, i) => time - at[i]);

test('version/host/slot guards, ordered inputs, checkpoints and replay after reconnect', () => {
  const {team:[a,b],start,room,rooms,code,fresh,tick} = players(2);
  const x = fresh();
  x.post({...base,build:'b'.repeat(64),type:'join',code});
  assert(x.last('error'));
  b.post({type:'config',config:{...config,map:3}});
  assert.equal(room.config.map, 2);
  const g = start();
  assert.equal(room.phase, 'playing');
  b.post({...g,type:'input',frame:1,keys:8,slot:0});
  b.post({...g,type:'input',frame:1,keys:2});
  tick(50);
  assert.equal(room.game.n,0);
  a.post({...g,type:'input',frame:1,keys:1});
  assert.equal(room.game.pending.get(1).size,1);
  a.post({...g,type:'input',frame:1,keys:16});
  tick(50);
  assert.deepEqual(a.last('frame').keys,[16,8]);
  const ticket = b.last('seat').ticket;
  rooms.detach(b);
  tick(25000);
  assert.equal(room.phase,'waiting');
  x.post({...base,type:'resume',ticket});
  assert.equal(x.last('room').slot,1);
  assert(!rooms.tickets.has(ticket));
  const second = {...g,epoch:g.epoch+1};
  x.post({...second,type:'replay',from:1});
  assert.deepEqual([...Buffer.from(x.last('history').data,'base64')],[16,8,0,0]);
  for (const p of [a,x]) p.post({...second,type:'check',frame:1,hash:123});
  a.post({...g,type:'input',frame:2,keys:128});
  assert.equal(room.game.pending.size,0);
  for(let frame=2;frame<=60;frame++) {
    for(const p of [a,x]) p.post({...second,type:'input',frame,keys:0});
    tick(33);
  }
  for(const [hash,p] of [a,x].entries()) p.post({...second,type:'check',frame:60,hash});
  assert.equal(room.phase,'lobby');
  assert.match(a.last('ended').reason,/不一致/);
  rooms.detach(a);
  tick(46000);
  assert.equal(x.last('room').slot,0);
});

test('reject fifth player and invalid starts, verify pipelined finish, then rematch', () => {
  const {team,room,start,tick} = players(5);
  assert.equal(room.members.length,4);
  assert(team.pop().last('error'));
  team[0].post({type:'start'});
  assert.equal(room.game,null);
  const g = start();
  for(let frame=1;frame<=3;frame++) {
    for (const p of team) p.post({...g,type:'input',frame,keys:0});
    tick(33);
  }
  for(const p of team) p.post({...g,type:'finish',result:1,hash:9,frame:2});
  assert.equal(team[0].last('ended').result,1);
  assert.notEqual(start().game,g.game);
  team[2].post({type:'leave'});
  assert.equal(room.phase,'lobby');
});

test('UDP drops, duplicates and out-of-order datagrams are repaired without replaying commands', () => {
  const packets = [], delivered = [];
  const sender = new Ordered('id', s=>packets.push(JSON.parse(s)),assert.fail,assert.fail);
  const receiver = new Ordered('id', s=>sender.receive(JSON.parse(s)),x=>delivered.push(x),assert.fail);
  for(const n of [1,2,3]) sender.send(n);
  receiver.receive(packets[2]);
  receiver.receive(packets[2]);
  receiver.receive(packets[0]);
  assert.deepEqual(delivered,[1]);
  sender.tick(Date.now()+250);
  receiver.receive(packets[3]);
  assert.deepEqual(delivered,[1,2,3]);
  assert.equal(sender.pending.size,0);
});

async function client(t, transport, port) {
  const events = new EventEmitter();
  const q = [];
  const store = m => {q.push(m);events.emit('event');};
  const web = transport === 'ws';
  const c = web ? new WebSocket('ws://127.0.0.1:'+port+'/ws') : openLink(transport,'127.0.0.1',port);
  t.after(()=>c.close());
  c.on('message',m=>store(web?JSON.parse(m):m));
  await once(c,'open');
  return {
    send: obj => c.send(web?JSON.stringify(obj):obj),
    async get(type) {
      const signal = AbortSignal.timeout(4000);
      while(!q.some(m=>m.type===type)) await once(events,'event',{signal}).catch(()=>assert.fail(transport+' waiting '+type+' got '+JSON.stringify(q.slice(-1))));
      return q.splice(q.findIndex(m=>m.type===type),1)[0];
    },
  };
}

test('real HTTP, WS, TCP and UDP clients share the same four-player game', {timeout:10000}, async t=>{
  const s=await listen({port:0,tcpPort:0,udpPort:0});
  t.after(s.close);
  const members=await Promise.all(['ws','http','tcp','udp'].map((k,i)=>client(t,k,[s.port,s.port,s.tcpPort,s.udpPort][i])));
  members[0].send({...base,type:'create',config});
  const {code}=await members[0].get('seat');
  for(const c of members.slice(1)){
    c.send({...base,type:'join',code});
    assert.equal((await c.get('seat')).code,code);
  }
  for(const c of members)c.send({type:'ready',ready:true});
  let state;
  do state=await members[0].get('room');while(state.players.length!==4 || state.players.some(p=>!p.ready));
  members[0].send({type:'start'});
  const g=await members[0].get('prepare');
  const game={game:g.game,epoch:g.epoch};
  for(const c of members)c.send({...game,type:'check',frame:0,hash:77});
  await Promise.all(members.map(c=>c.get('go')));
  for(let frame=1;frame<=4;++frame) {
    members.forEach((c,i)=>c.send({...game,type:'input',frame,keys:2<<i}));
    for(const c of members)assert.deepEqual((await c.get('frame')).keys,[2,4,8,16]);
  }
  for (const c of members) {
    c.send({type:'leave'});
    await c.get('left');
  }
  assert.equal(s.rooms.rooms.size,0);
  assert.equal(s.rooms.tickets.size,0);
});

// The line of the desktop program: TCP, one JSON message in each line of UTF-8. Several messages
// may share a packet, and a packet may end in the middle of one.
async function desktop(t, port) {
  const socket = net.createConnection({host: '127.0.0.1', port});
  t.after(() => socket.destroy());
  socket.setEncoding('utf8');
  const events = new EventEmitter(), q = [];
  let rest = '';
  socket.on('data', chunk => {
    const lines = (rest + chunk).split('\n');
    rest = lines.pop();
    q.push(...lines.map(line => JSON.parse(line)));
    events.emit('event');
  });
  await once(socket, 'connect');
  return {
    send(...messages) {
      const text = messages.map(m => JSON.stringify(m) + '\n').join('');
      socket.write(text.slice(0, text.length >> 1));
      socket.write(text.slice(text.length >> 1));
    },
    async get(type) {
      const signal = AbortSignal.timeout(4000);
      while (!q.some(m => m.type === type))
        await once(events, 'event', {signal}).catch(() => assert.fail('desktop waiting ' + type + ' got ' + JSON.stringify(q.slice(-1))));
      return q.splice(q.findIndex(m => m.type === type), 1)[0];
    },
  };
}

test('a desktop program on TCP and a web page on WS share a room from the lookup to the result', {timeout: 10000}, async t => {
  // The match runs faster than a player would see it. Nothing else depends on the clock.
  const s = await listen({port: 0, tcpPort: 0, udpPort: 0, now: () => Date.now() * 8});
  t.after(s.close);
  // Both ask their engine what stands for itself and its game data, and get the same.
  const build = '0100aa63e35d0000beef'.padEnd(64, '0');
  const page = await client(t, 'ws', s.port);
  page.send({...base, build, type: 'create', name: '网页', config: {...config, bots: []}});
  const {code} = await page.get('seat');

  // The desktop program has one edition. It asks which one the room plays before it asks for a seat,
  // and turns the answers of the relay into its own words: lf2-desktop/src/room.rs knows these texts.
  const stranger = await desktop(t, s.tcpPort);
  stranger.send({type: 'ping', time: 5}, {v: 1, type: 'lookup', code: '000000'});
  assert.equal((await stranger.get('pong')).time, 5);
  assert.equal((await stranger.get('error')).error, '找不到这个房间');
  stranger.send({v: 1, type: 'lookup', code});
  assert.deepEqual(await stranger.get('found'), {type: 'found', edition: 'vanilla', code, build});
  stranger.send({...base, build: build.replace('aa63', 'aa64'), type: 'join', code, name: 'Other'});
  assert.equal((await stranger.get('error')).error, '游戏版本、引擎或玩法资源不一致');

  const native = await desktop(t, s.tcpPort);
  native.send({type: 'ping', time: 1}, {v: 1, type: 'lookup', code});
  await native.get('found');
  native.send({...base, build, type: 'join', code, name: 'Desktop', fighter: 1});
  assert.equal((await native.get('seat')).code, code);
  // A change, then a ping: its pong says that the relay is done with the change.
  native.send({type: 'select', fighter: 2, team: 2}, {type: 'ping', time: 2});
  assert.equal((await native.get('pong')).time, 1);
  assert.equal((await native.get('pong')).time, 2);
  native.send({type: 'ready', ready: true});
  page.send({type: 'ready', ready: true});
  let room;
  do room = await page.get('room'); while (room.players.length !== 2 || room.players.some(p => !p.ready));
  assert.deepEqual(room.players.map(p => [p.name, p.fighter, p.team]), [['网页', 11, 1], ['Desktop', 2, 2]]);
  page.send({type: 'start'});

  const seats = [page, native];
  const prepared = await Promise.all(seats.map(c => c.get('prepare')));
  assert.deepEqual(prepared.map(p => p.slot), [0, 1]);
  assert.deepEqual(prepared[1].slots, [11 | 1 << 16, 2 | 2 << 16]);
  const game = {game: prepared[0].game, epoch: prepared[0].epoch};
  for (const c of seats) c.send({...game, type: 'check', frame: 0, hash: 7});
  await Promise.all(seats.map(c => c.get('go')));
  const delay = prepared[0].config.delay;
  for (let frame = 1; frame <= 62; ++frame) {
    // Each side sends its buttons a few frames ahead, the first ones together.
    const ahead = frame === 1 ? Array.from({length: delay}, (_, i) => i + 1) : [frame + delay - 1];
    const inputs = i => ahead.map(n => ({...game, type: 'input', frame: n, keys: 2 << i}));
    inputs(0).forEach(page.send);
    native.send(...inputs(1));
    for (const c of seats) assert.deepEqual(await c.get('frame'), {type: 'frame', ...game, frame, keys: [2, 4]});
    if (frame === 60) for (const c of seats) c.send({...game, type: 'check', frame, hash: 60});
  }
  for (const c of seats) c.send({...game, type: 'finish', frame: 62, hash: 62, result: 2});
  for (const c of seats) {
    const ended = await c.get('ended');
    assert.deepEqual([ended.reason, ended.result], ['对局结束', 2]);
  }
  native.send({type: 'leave'});
  await native.get('left');
  do room = await page.get('room'); while (room.players.length !== 1);
  assert.equal(room.phase, 'lobby');
});

test('different round trips keep the input stream ordered, and a check does not hold it up', () => {
  for (const rtt of [20, 50, 100, 150, 250]) {
    const {team, start, room, now, tick} = players(2);
    team[0].post({type:'config', config:{...config, delay:Math.ceil(rtt/33)}});
    const g = start();
    const queue = new Map();
    let time = 0;
    const schedule = frame => team.forEach((p, i) => {
      const at = time + (i ? rtt : 5);
      const jobs = queue.get(at) || [];
      jobs.push(() => p.post({...g, type:'input', keys:(frame+i)%128*2, frame}));
      queue.set(at, jobs);
    });
    for (let i = 1; i <= room.config.delay; ++i) schedule(i);
    let seen = 0, last;
    while (seen < 180 && ++time < 12000) {
      for (const job of queue.get(time) || []) job();
      tick(1);
      if (room.game.n === seen) continue;
      const frame = ++seen;
      // The buffer covers the round trip. Once the first input is here every frame is on time, also after a check.
      if (frame > 2) assert.equal(now() - last, 33, `${rtt} ms, frame ${frame}`);
      last = now();
      assert.equal(room.game.n, frame);
      for (const p of team) assert.deepEqual(p.last('frame').keys, [frame%128*2, (frame+1)%128*2]);
      if (frame % 60 === 0) {
        const jobs = queue.get(time + rtt) || [];
        jobs.push(() => team.forEach(p => p.post({...g, type:'check', hash:frame, frame})));
        queue.set(time + rtt, jobs);
      }
      schedule(frame + room.config.delay);
    }
    assert.equal(seen, 180, rtt + ' ms');
  }
});

test('HTTP session creation, origin rules, acknowledgement and cleanup', async t => {
  const s = await listen({port:0, tcpPort:0, udpPort:0});
  t.after(s.close);
  const url = 'http://127.0.0.1:' + s.port;
  const post = headers => fetch(url + '/session', {method:'POST', headers});
  assert.equal((await post({origin:'https://unlisted.invalid'})).status,403);
  assert.equal((await post({authorization:'Bearer expired'})).status,401);
  const {token} = await (await post({origin:'http://localhost:18765'})).json();
  const headers = {authorization:'Bearer ' + token};
  const poll = (ack, commands = []) => fetch(url + '/session',
    {method:'POST',headers,body: JSON.stringify({ack, commands})}).then(r => r.json());
  const first = await poll(0,[{type:'ping',time:100}]);
  assert.deepEqual(first.events,[{id:1,data:{type:'pong',time:100}}]);
  assert.deepEqual(await poll(0),first);
  assert.deepEqual((await poll(1)).events,[]);
  await fetch(url + '/session',{method:'DELETE',headers});
  assert.equal((await fetch(url + '/healthz').then(r=>r.json())).peers,0);
});

// The end of a line, be it a proper one or not.
const ended = socket => new Promise(resolve => socket.on('error', () => {}).once('close', resolve));

test('a request that is too long hears so, and one that does not come to its end is given up', async t => {
  const s = await listen({port: 0, tcpPort: 0, udpPort: 0, patience: 200});
  t.after(s.close);
  for (const port of [s.port, s.tcpPort]) {
    const url = 'http://127.0.0.1:' + port + '/session';
    const {token} = await (await fetch(url, {method: 'POST'})).json();
    const headers = {authorization: 'Bearer ' + token};
    const post = body => fetch(url, {method: 'POST', headers, body});
    assert.equal((await post('x'.repeat(4097))).status, 413);
    assert.equal((await post('x'.repeat(4096))).status, 400);
    assert.equal((await post('')).status, 400);
    // What the relay says to a request that stops in the middle, until it ends the line.
    const stuck = async (length, sent) => {
      const socket = net.connect(port, '127.0.0.1').setEncoding('utf8');
      let answer = '';
      socket.on('data', text => { answer += text; });
      socket.write(`POST /session HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer ${token}\r\nContent-Length: ${length}\r\n\r\n${sent}`);
      const begun = Date.now();
      await ended(socket);
      assert(Date.now() - begun < 2000);
      return answer;
    };
    assert.equal(await stuck(30, '{"ack":0,'), '');
    assert.match(await stuck(1e6, 'x'.repeat(5000)), /^HTTP\/1.1 413 /, 'without waiting for the rest');
    assert.equal((await post('{"ack":0,"commands":[]}')).status, 200, 'the session is still there');
  }
});

test('the port for TCP takes requests as well, and neither gets in the way of the other', {timeout: 10000}, async t => {
  const s = await listen({port: 0, tcpPort: 0, udpPort: 0});
  t.after(s.close);
  const url = 'http://127.0.0.1:' + s.tcpPort;
  const host = await desktop(t, s.tcpPort);
  host.send({...base, type: 'create', config});
  const {code} = await host.get('seat');
  assert.deepEqual(await (await fetch(url + '/healthz')).json(), {ok: true, protocol: 1, rooms: 1, peers: 1});
  // The rules about other pages are the same.
  assert.equal((await fetch(url + '/session', {method: 'POST', headers: {origin: 'https://unlisted.invalid'}})).status, 403);
  // A session by requests and a page share the port with the program.
  for (const other of [await client(t, 'http', s.tcpPort), await client(t, 'ws', s.tcpPort)]) {
    other.send({...base, type: 'join', code});
    assert.equal((await other.get('seat')).code, code);
  }
  assert.equal(s.rooms.rooms.get(code).members.length, 3);

  // A message or a request may come in any number of pieces.
  const pieces = async text => {
    const socket = net.connect(s.tcpPort, '127.0.0.1').setNoDelay().setEncoding('utf8');
    t.after(() => socket.destroy());
    for (const piece of text) {
      socket.write(piece);
      await new Promise(resolve => setTimeout(resolve, 1));
    }
    return (await once(socket, 'data'))[0];
  };
  assert.equal(await pieces('{"type":"ping","time":5}\n'), '{"type":"pong","time":5}\n');
  assert.match(await pieces('GET /healthz HTTP/1.1\r\nHost: x\r\n\r\n'), /^HTTP\/1.1 200 OK\r\n/);

  // What is neither of them is not worth an answer.
  for (const text of ['\n', ' {"type":"ping"}\n', '[]\n', 'get / HTTP/1.1\r\n\r\n', '\x16\x03\x01', '\0']) {
    const socket = net.connect(s.tcpPort, '127.0.0.1');
    const heard = [];
    socket.on('data', data => heard.push(data));
    socket.write(text);
    await ended(socket);
    assert.equal(heard.length, 0, JSON.stringify(text));
  }
  host.send({type: 'ping', time: 6});
  assert.equal((await host.get('pong')).time, 6);
});

test('whoever connects and says nothing is not kept, and does not hold up the end', {timeout: 5000}, async t => {
  for (const timeout of [300, 15000]) {
    const s = await listen({port: 0, tcpPort: 0, udpPort: 0, timeout});
    t.after(s.close);
    const quiet = net.connect(s.tcpPort, '127.0.0.1').resume();
    await once(quiet, 'connect');
    const begun = Date.now(), end = ended(quiet);
    await fetch('http://127.0.0.1:' + s.tcpPort + '/healthz'); // By now the relay knows the quiet one.
    if (timeout === 300) await end;
    else await Promise.all([s.close(), end]);
    assert(timeout === 300 ? Date.now() - begun >= 250 : Date.now() - begun < 2000);
  }
  const s = await listen({port: 0, tcpPort: 0, udpPort: 0, timeout: 200, maxPeers: 1});
  t.after(s.close);
  const late = net.connect(s.tcpPort, '127.0.0.1').setEncoding('utf8');
  t.after(() => late.destroy());
  late.write('GET /healthz HTTP/1.1\r\n');
  await new Promise(resolve => setTimeout(resolve, 500));
  late.write('Host: x\r\n\r\n');
  assert.match((await once(late, 'data'))[0], / 200 OK/, 'whoever has begun to speak has more time');
  const many = Array.from({length: 4}, () => ended(net.connect(s.tcpPort, '127.0.0.1').resume()));
  const begun = Date.now();
  await Promise.any(many);
  assert(Date.now() - begun < 150, 'there is an end to how many there can be');
});

test('a missing input pauses immediately and expires cleanly', () => {
  const {team, start, room, tick} = players(2);
  const g = start();
  team[0].post({...g, type:'input', keys:32, frame:1});
  tick(19000);
  assert.equal(room.game.n,0);
  tick(1001);
  assert.equal(room.phase,'lobby');
  assert.match(team[0].last('ended').reason,/超时/);
});

// Whatever throws while a message is dealt with takes the relay down, and all rooms with it.
test('no message of a match can stop the relay, whatever is wrong or missing in it', () => {
  const kinds = {check: {frame: 0, hash: 42}, finish: {frame: 60, hash: 42, result: 1}, input: {frame: 61, keys: 0},
    replay: {from: 1}, dgram: {out: [[0, 'AAAA']]}, desync: {frame: 60}, signal: {to: 0, data: 'AAAA'}};
  // How to get from `prepare` to each phase of a match.
  const agree = ({team, g}) => { for (const p of team) p.post({...g, type: 'check', frame: 0, hash: 42}); };
  const phases = {
    sync: () => {},
    playing: agree,
    comparing: s => { agree(s); run(s, s.g, 60, 33, undefined, i => i > 0); },
    finishing: s => { agree(s); run(s, s.g, 60, 33); s.team[0].post({...s.g, type: 'finish', frame: 60, hash: 60, result: 1}); },
    waiting: s => { agree(s); s.rooms.detach(s.team[0]); },
  };
  const match = (rollback, reach) => {
    const s = players(2), [a] = s.team;
    s.room.config = {...s.room.config, rollback};
    for (const m of s.room.members) m.rb = 1;
    for (const p of s.team) p.post({type: 'ready', ready: true});
    a.post({type: 'start'});
    const {game, epoch} = a.last('prepare');
    reach(Object.assign(s, {g: {game, epoch}}));
    assert.equal(!!s.room.game.rollback, rollback);
    return s;
  };
  for (const [rollback, phase] of [...Object.keys(phases).map(phase => [false, phase]), [true, 'sync'], [true, 'playing']]) {
    for (const [type, fields] of Object.entries(kinds)) {
      for (const field of Object.keys(fields)) {
        for (const value of [undefined, null, '0', -2, 0.5, {}, []]) {
          const {team: [, b], room, g} = match(rollback, phases[phase]);
          const message = {...g, type, ...fields, [field]: value};
          const what = `${rollback ? 'rollback' : 'lockstep'}, ${phase}: ${type} with ${field} ${JSON.stringify(value)}`;
          assert.doesNotThrow(() => b.post(message), what);
          assert.equal(room.game?.id, g.game, what); // And the match goes on.
        }
      }
    }
  }
});

test('a UDP packet that cannot be answered is dropped', async t => {
  const make = dgram.createSocket.bind(dgram);
  let socket;
  mock.method(dgram, 'createSocket', (...args) => socket = make(...args));
  t.after(() => mock.restoreAll());
  const s = await listen({port: 0, tcpPort: 0, udpPort: 0});
  t.after(s.close);
  const hello = Buffer.from(JSON.stringify({hello: 'x'.repeat(24), pad: '.'.repeat(48)}));
  assert.doesNotThrow(() => socket.emit('message', hello, {address: '127.0.0.1', port: 0, family: 'IPv4', size: hello.length}));
});

test('messages of a finished match do not hide why it ended', () => {
  const late = ['input', 'check', 'finish', 'replay', 'abort'];
  for (const [end, reason] of [
    [({team}) => team[1].post({type:'leave'}), /已离开/],
    [({team}, g) => team[1].post({...g, type:'abort'}), /已取消/],
    [({tick}) => tick(20001), /超时/],
    [({team}, g) => team.forEach((p, hash) => p.post({...g, type:'check', frame:60, hash})), /不一致/],
  ]) {
    const match = players(2), {team:[a, b], room, start, tick} = match;
    const g = start();
    for (let frame = 1; frame <= 60; frame++) {
      for (const p of [a, b]) p.post({...g, type:'input', frame, keys:0});
      tick(33);
    }
    end(match, g);
    assert.equal(room.phase, 'lobby');
    assert.match(a.last('ended').reason, reason);
    const seen = a.events.length;
    for (const type of late) a.post({...g, type, frame:61, from:1, keys:0, hash:1, result:0});
    assert.deepEqual(a.events.slice(seen), []);
    // What was never possible here is still refused.
    a.post({type:'dance'});
    assert.equal(a.last('error').error, '当前操作不可用');
    if (room.members.length > 1) {
      b.post({type:'start'});
      assert.equal(b.last('error').error, '当前操作不可用');
      assert.notEqual(start().game, g.game);
    }
  }
});

test('the host names the health of a versus match, and 500 stands for none', () => {
  const {team: [a, b], room, start} = players(2);
  assert.equal(room.config.hp, 500, 'a client older than the choice names none');
  b.post({type: 'config', config: {...config, hp: 2000}});
  assert.equal(room.config.hp, 500, 'only the host');
  a.post({type: 'config', config: {...config, hp: 2000}});
  assert.equal(room.config.hp, 2000);
  assert.equal(b.last('room').config.hp, 2000);
  for (const hp of [0, 499, 750, 5001, -500, 1000.5, '1000', true]) {
    a.events.length = 0;
    a.post({type: 'config', config: {...config, hp}});
    assert(a.last('error'), String(hp));
    assert.equal(room.config.hp, 2000, String(hp));
  }
  start();
  for (const member of [a, b]) assert.equal(member.last('prepare').config.hp, 2000);
});

test('the timer that sends the frames does not slow the match down', () => {
  let turn = 0;
  for (const step of [1, 4, 5, 6, () => 1 + turn++ * 7 % 6]) {
    const match = players(2), g = match.start();
    const at = run(match, g, 1200, step);
    const mean = (at.at(-1) - at[0]) / (at.length - 1);
    assert(Math.abs(mean - 33) < .1, `${step}: ${mean} ms`);
    assert(Math.min(...gaps(at)) >= 27, String(step));
  }
});

test('after a pause the frames go on at their usual pace, without a burst', () => {
  for (const step of [1, 6]) {
    const match = players(2), g = match.start(), {now} = match;
    run(match, g, 20, step);
    // The second player is silent for a while, then sends all that is missing together.
    const back = now() + 500;
    const at = run(match, g, 40, step, i => i === 0 || now() >= back);
    const pause = gaps(at).findIndex(gap => gap > 100);
    assert(pause >= 0 && at[pause + 1] >= back && at[pause + 1] < back + step);
    const after = gaps(at.slice(pause + 1));
    assert(after.length > 30);
    assert(Math.min(...after) >= 27 && Math.max(...after) <= 39, after.join());
  }
});

test('a frame that is due goes out with the last input, not with the next look at the clock', () => {
  const {team: [a, b], room, start, tick} = players(2);
  const g = start();
  tick(33);
  a.post({...g, type: 'input', frame: 1, keys: 2});
  assert.equal(room.game.n, 0);
  b.post({...g, type: 'input', frame: 1, keys: 4});
  assert.deepEqual(a.last('frame').keys, [2, 4]);
  // Both are early with the next one. It waits for its time.
  for (const p of [a, b]) p.post({...g, type: 'input', frame: 2, keys: 0});
  tick(32);
  assert.equal(room.game.n, 1);
  tick(1);
  assert.equal(room.game.n, 2);
});

test('the match goes on while the states are compared, until the next comparison is due', () => {
  const match = players(3), {team: [a, b, c], room, tick} = match, g = match.start();
  const at = run(match, g, 119, 1, undefined, () => false);
  assert(gaps(at).every(gap => gap === 33));
  // Nobody has said anything about frame 60 yet, so frame 120 has to wait.
  for (const p of [a, b, c]) for (const frame of [120, 121]) p.post({...g, type: 'input', frame, keys: 0});
  tick(500);
  assert.equal(room.game.n, 119);
  for (const p of [a, b]) p.post({...g, type: 'check', frame: 60, hash: 6});
  tick(33);
  assert.equal(room.game.n, 119);
  c.post({...g, type: 'check', frame: 60, hash: 6});
  assert.equal(room.game.n, 120, 'at once');
  tick(33);
  assert.equal(room.game.n, 121);
  // The one for frame 120 is a new comparison.
  for (const [hash, p] of [a, b, c].entries()) p.post({...g, type: 'check', frame: 120, hash});
  assert.match(a.last('ended').reason, /^第 120 帧状态不一致/);
});

test('states that differ end the match and name the frame that was compared', () => {
  const match = players(2), {team: [a, b], room} = match, g = match.start();
  run(match, g, 90, 6, undefined, () => false);
  a.post({...g, type: 'check', frame: 60, hash: 1});
  a.post({...g, type: 'check', frame: 60, hash: 2}); // Only the first counts.
  b.post({...g, type: 'check', frame: 61, hash: 1}); // There is nothing to compare here.
  assert.equal(room.phase, 'playing');
  b.post({...g, type: 'check', frame: 60, hash: 2});
  assert.equal(room.phase, 'lobby');
  for (const p of [a, b]) assert.deepEqual([p.last('ended').reason, p.last('ended').result], ['第 60 帧状态不一致，本局已停止', undefined]);
});

test('a result counts while a comparison is still open', () => {
  const open = () => {
    const match = players(2), g = match.start();
    run(match, g, 62, 6, undefined, () => false);
    const [a, b] = match.team;
    return {...match, a, b, check: (p, frame, hash = 5) => p.post({...g, type: 'check', frame, hash}),
      finish: (p, frame, hash = 5) => p.post({...g, type: 'finish', frame, hash, result: 1})};
  };
  // The first player is done before the second one has even checked frame 60.
  let m = open();
  m.check(m.a, 60);
  m.finish(m.a, 62);
  m.tick(200);
  assert.deepEqual([m.room.phase, m.room.game.n], ['playing', 62], 'no more frames after a result');
  m.check(m.b, 60);
  assert.equal(m.room.phase, 'playing');
  m.finish(m.b, 62);
  assert.deepEqual([m.a.last('ended').reason, m.a.last('ended').result], ['对局结束', 1]);

  // The match ends on the very frame that is compared. A client then sends the result only.
  m = open();
  m.finish(m.a, 60);
  m.finish(m.b, 60);
  assert.deepEqual([m.b.last('ended').reason, m.b.last('ended').result], ['对局结束', 1]);

  // One sees the end there and the other does not. That must not leave them waiting for each other.
  for (const order of [['check', 'finish'], ['finish', 'check']]) {
    m = open();
    m[order[0]](m.a, 60);
    m[order[1]](m.b, 60);
    assert.match(m.a.last('ended').reason, /^第 60 帧状态不一致/, order.join());
  }

  // An open comparison still tells that the states had come apart before the end.
  m = open();
  m.check(m.a, 60, 1);
  m.finish(m.a, 62);
  m.check(m.b, 60, 2);
  assert.match(m.a.last('ended').reason, /^第 60 帧状态不一致/);
});

test('a client that plays the frames later than they arrive can still tell the result', () => {
  for (const [behind, accepted] of [[0, true], [3 + 16, true], [3 + 17, false], [-1, false]]) {
    const match = players(2), {team, room} = match, g = match.start();
    run(match, g, 40, 6);
    for (const p of team) p.post({...g, type: 'finish', frame: 40 - behind, hash: 1, result: 2});
    assert.equal(room.phase, accepted ? 'lobby' : 'playing', String(behind));
    if (accepted) assert.equal(team[0].last('ended').result, 2);
  }
});

test('a comparison that was open when a player left is forgotten when the player is back', () => {
  const match = players(2), {team: [a, b], room, rooms, fresh} = match, g = match.start();
  run(match, g, 65, 6, undefined, () => false);
  a.post({...g, type: 'check', frame: 60, hash: 1});
  rooms.detach(b);
  a.post({...g, type: 'check', frame: 60, hash: 1});
  const back = fresh();
  back.post({...base, type: 'resume', ticket: b.last('seat').ticket});
  const again = {...g, epoch: g.epoch + 1};
  assert.equal(back.last('prepare').frame, 65);
  match.team[1] = back;
  // The first check is about frame 65 now, and nobody goes on before that.
  a.post({...again, type: 'check', frame: 60, hash: 1});
  back.post({...again, type: 'check', frame: 60, hash: 2});
  assert.equal(room.phase, 'sync');
  for (const p of [a, back]) p.post({...again, type: 'check', frame: 65, hash: 3});
  assert.equal(room.phase, 'playing');
  const at = run(match, again, 70, 1);
  assert.equal(room.game.n, 135);
  assert(gaps(at).every(gap => gap === 33));
});

test('a result that a broken line held up counts after everybody is back', () => {
  const match = players(2), {team: [a, b], room, rooms, fresh} = match, g = match.start();
  run(match, g, 65, 6);
  // The match was decided at frame 61. Only the first player could still say so.
  a.post({...g, type: 'finish', frame: 61, hash: 9, result: 2});
  rooms.detach(b);
  const back = fresh();
  back.post({...base, type: 'resume', ticket: b.last('seat').ticket});
  const again = {...g, epoch: g.epoch + 1};
  for (const p of [a, back]) p.post({...again, type: 'finish', frame: 61, hash: 9, result: 2});
  assert.equal(room.phase, 'sync', 'first everybody has to be there');
  for (const p of [a, back]) p.post({...again, type: 'check', frame: 65, hash: 9});
  assert.equal(room.phase, 'playing');
  for (const p of [a, back]) p.post({...again, type: 'finish', frame: 61, hash: 9, result: 2});
  for (const p of [a, back]) assert.deepEqual([p.last('ended').reason, p.last('ended').result], ['对局结束', 2]);
});

test('a pong tells the round trip of everybody in the room, and nobody else hears of it', () => {
  const {team: [a, b], room, rooms, fresh, code} = players(2);
  const ping = (p, rtt) => { p.post({type: 'ping', time: 7, rtt}); return p.last('pong'); };
  const x = fresh();
  assert.deepEqual(ping(x, 40), {type: 'pong', time: 7}, 'no seat yet');
  assert.deepEqual(ping(a), {type: 'pong', time: 7, rtts: [null, null]}, 'an older client');
  const seen = b.events.length;
  assert.deepEqual(ping(a, 0).rtts, [0, null]);
  assert.deepEqual(ping(a, 41).rtts, [41, null]);
  assert.equal(b.events.length, seen);
  assert.deepEqual(ping(b, 9999).rtts, [41, 9999]);
  for (const rtt of [-1, 10000, 12.5, '30', null, NaN, true, [5]]) assert.deepEqual(ping(b, rtt).rtts, [41, 9999], String(rtt));
  assert.equal(b.last('seat').rev, 6);

  // It stays with the seat, over a lost line as well, and goes with the player.
  x.post({...base, type: 'join', code});
  assert.deepEqual(ping(x, 80).rtts, [41, 9999, 80]);
  rooms.detach(b);
  assert.deepEqual(ping(a).rtts, [41, 9999, 80]);
  const back = fresh();
  back.post({...base, type: 'resume', ticket: b.last('seat').ticket});
  assert.equal(back.last('seat').rev, 6);
  assert.deepEqual(ping(back).rtts, [41, 9999, 80]);
  back.post({type: 'leave'});
  assert.deepEqual(ping(x).rtts, [41, 80]);
  assert.equal(room.members.length, 2);
});

test('an automatic buffer covers the slowest player when the match starts', () => {
  const start = (rtts, auto = true, delay = 5) => {
    const {team, room} = players(3);
    team[0].post({type: 'config', config: {...config, delay, auto}});
    team.forEach((p, i) => p.post({type: 'ping', time: 0, rtt: rtts[i]}));
    for (const p of team) p.post({type: 'ready', ready: true});
    team[0].post({type: 'start'});
    for (const p of team) for (const type of ['prepare', 'room']) assert.deepEqual(p.last(type).config, room.config);
    assert.equal(room.phase, 'sync');
    return room.config.delay;
  };
  for (const [worst, delay] of [[0, 2], [51, 2], [52, 3], [84, 3], [85, 4], [100, 4], [150, 5], [249, 8], [250, 8], [9999, 8]]) {
    assert.equal(start([worst, 0, 0]), delay, worst + ' ms');
    assert.equal(start([undefined, worst]), delay, worst + ' ms, only one tells');
  }
  assert.equal(start([]), 5, 'nobody tells');
  assert.equal(start([250, 250, 250], false), 5, 'chosen by hand');
  assert.equal(start([250, 250, 250], undefined, 1), 8);
});

test('the choice of an automatic buffer is part of the rules, and an older client leaves it out', () => {
  const {team: [a, b], room} = players(2);
  assert.equal(room.config.auto, false);
  a.post({type: 'config', config: {...config, auto: true}});
  assert.equal(b.last('room').config.auto, true);
  for (const auto of [1, 'true', {}]) {
    a.events.length = 0;
    a.post({type: 'config', config: {...config, auto}});
    assert(a.last('error'), String(auto));
    assert.equal(room.config.auto, true);
  }
  a.post({type: 'config', config});
  assert.equal(room.config.auto, false);
});

// A room of players who can all play by rollback, in the versus mode unless `rules` says otherwise. `versions` are theirs,
// and `more` is what else each of them says of itself.
function apart(versions, rules = {}, options = {}, more = () => ({})) {
  let time = 0;
  const rooms = new Rooms({now: () => time, ...options});
  const fresh = () => {
    const events = [];
    const p = {events, send: m => events.push(m), last: type => events.findLast(e => e.type === type),
      all: type => events.filter(e => e.type === type), post: m => rooms.receive(p, m)};
    return p;
  };
  const team = versions.map(fresh);
  let code;
  for (const [i, p] of team.entries()) {
    p.post({...base, type: i ? 'join' : 'create', code, rb: versions[i], config: {...config, bots: [], rollback: true, ...rules}, ...more(i)});
    code ??= p.last('seat').code;
  }
  const room = rooms.rooms.get(code);
  // Up to where everybody has the same world. `begin` goes on from there.
  const prepare = () => {
    for (const p of team) p.post({type: 'ready', ready: true});
    team[0].post({type: 'start'});
    const {game, epoch} = team[0].last('prepare');
    return {game, epoch};
  };
  const begin = () => {
    const g = prepare();
    for (const p of team) p.post({...g, type: 'check', frame: 0, hash: 42});
    assert.equal(room.phase, 'playing');
    return g;
  };
  return {rooms, team, room, code, fresh, prepare, begin, now: () => time, tick: ms => { time += ms; rooms.tick(); }};
}

test('a match is played by rollback only if everybody can do it the same way', () => {
  const chosen = (versions, rules) => {
    const {team, room, prepare} = apart(versions, rules);
    prepare();
    assert.equal(room.phase, 'sync');
    for (const p of team) assert.equal(p.last('prepare').rollback ?? 0, room.game.rollback);
    assert.equal(!room.game.history, !!room.game.rollback);
    return room.game.rollback;
  };
  assert.equal(chosen([1, 1]), 1);
  assert.equal(chosen([255, 255, 255, 255]), 255);
  for (const versions of [[1, 2], [2, 1], [1, undefined], [undefined, 1], [1, 1, 2], [undefined, undefined], [0, 0]])
    assert.equal(chosen(versions), 0, String(versions));
  for (const wrong of [256, -1, 1.5, '1', true, null]) assert.equal(chosen([wrong, wrong]), 0, String(wrong));
  for (const rules of [{rollback: false}, {rollback: undefined}, {mode: 1, map: 0}, {mode: 2, map: 50}])
    assert.equal(chosen([1, 1], rules), 0, JSON.stringify(rules));
});

test('the room tells who can play by rollback, and what it is told on the way back in counts', () => {
  const {team: [a, b], rooms, room, fresh, prepare} = apart([3, 3]);
  const told = p => p.last('room').players.map(p => p.rb);
  assert.deepEqual(told(a), [3, 3]);
  assert.equal(a.last('room').config.rollback, true);
  const again = rb => {
    const peer = fresh(), ticket = room.members[1].ticket;
    rooms.detach(room.members[1].peer);
    peer.post({...base, type: 'resume', ticket, rb});
    return told(a)[1];
  };
  assert.equal(again(4), 4);
  assert.equal(again('4'), undefined);
  assert.equal(again(undefined), undefined);
  assert.equal(again(3), 3);
  for (const rollback of [0, 1, 'true', []]) {
    a.events.length = 0;
    a.post({type: 'config', config: {...config, rollback}});
    assert(a.last('error'), String(rollback));
  }
  assert.equal(room.config.rollback, true);
});

test('what older clients receive has no trace of rollback', () => {
  const {team: [a, b], start} = players(2);
  start();
  assert.deepEqual(Object.keys(a.last('prepare')), ['type', 'epoch', 'game', 'seed', 'frame', 'config', 'slots', 'slot']);
  assert.deepEqual(Object.keys(b.last('room').players[0]), ['name', 'team', 'fighter', 'ready', 'connected']);
  assert.deepEqual(Object.keys(b.last('room').config), ['mode', 'map', 'difficulty', 'delay', 'auto', 'hp', 'bots']);
});

test('a rollback match starts together and then knows no frames of the relay', () => {
  const {team: [a, b], room, prepare, tick} = apart([1, 1], {auto: true, delay: 5});
  for (const p of [a, b]) p.post({type: 'ping', time: 0, rtt: 250});
  const g = prepare();
  assert.equal(a.last('prepare').config.delay, 5, 'the buffer is not adjusted');
  a.post({...g, type: 'check', frame: 0, hash: 1});
  assert.equal(room.phase, 'sync');
  b.post({...g, type: 'check', frame: 0, hash: 1});
  assert.equal(room.phase, 'playing');
  for (const p of [a, b]) assert.deepEqual(p.last('go'), {type: 'go', ...g, frame: 0});
  const seen = [a.events.length, b.events.length];
  for (const p of [a, b]) {
    for (let frame = 1; frame <= 5; frame++) p.post({...g, type: 'input', frame, keys: 2});
    p.post({...g, type: 'replay', from: 1});
    p.post({...g, type: 'check', frame: 0, hash: 2});
    p.post({...g, type: 'check', frame: 60, hash: 2});
  }
  for (let i = 0; i < 60; i++) tick(33);
  assert.deepEqual([a.events.length, b.events.length], seen);
  assert.equal(room.phase, 'playing');

  // Whoever starts from another world is found out as before.
  const other = apart([1, 1]), again = other.prepare();
  for (const [hash, p] of other.team.entries()) p.post({...again, type: 'check', frame: 0, hash});
  assert.match(other.team[0].last('ended').reason, /^第 0 帧状态不一致/);
});

const letters = (n, c = 'A') => c.repeat(n);

test('datagrams reach the seat they are for, all of one message together', () => {
  const {team: [a, b, c], prepare, tick} = apart([1, 1, 1]);
  const g = prepare();
  const take = () => [a, b, c].map(p => p.events.splice(0).filter(e => e.type === 'dgram'));
  take();
  // Clients find each other before everybody is ready to start.
  a.post({...g, type: 'dgram', from: 2, out: [[1, 'AAAA'], [2, 'BBBB'], [1, 'Cc+/09=='], [1, 'x-_y']]});
  assert.deepEqual(take(), [[],
    [{type: 'dgram', ...g, from: 0, data: ['AAAA', 'Cc+/09==', 'x-_y']}],
    [{type: 'dgram', ...g, from: 0, data: ['BBBB']}]]);
  for (const p of [a, b, c]) p.post({...g, type: 'check', frame: 0, hash: 1});
  tick(6);
  take();
  c.post({...g, type: 'dgram', out: [[0, 'DDDD']]});
  assert.deepEqual(take(), [[{type: 'dgram', ...g, from: 2, data: ['DDDD']}], [], []]);
  b.post({...g, type: 'dgram', out: Array.from({length: 16}, (_, i) => [i % 2 * 2, letters(400, 'abcdefghijklmnop'[i])])});
  const [forA, none, forC] = take();
  assert.deepEqual([forA.length, none.length, forC.length], [1, 0, 1]);
  assert.deepEqual(forC[0].data.map(d => d[0] + d.length), ['b400', 'd400', 'f400', 'h400', 'j400', 'l400', 'n400', 'p400']);
});

test('a message with anything wrong in it is dropped as a whole, without an answer', () => {
  const {team: [a, b, c], begin} = apart([1, 1, 1]);
  const g = begin(), good = [1, 'AAAA'];
  for (const p of [a, b, c]) p.events.length = 0;
  for (const out of [undefined, null, {}, 'AAAA', [], Array(17).fill(good), good, [good, []], [good, [1]], [good, [1, 'AAAA', 1]],
    [good, null], [good, {0: 1, 1: 'AAAA', length: 2}], [good, [0, 'AAAA']], [good, [3, 'AAAA']], [good, [-1, 'AAAA']],
    [good, ['2', 'AAAA']], [good, [1.5, 'AAAA']], [good, [2, letters(401)]], [good, [2, '']], [good, [2, 5]], [good, [2, null]],
    [good, [2, ['AAAA']]], [good, [2, 'AA AA']], [good, [2, 'AAAA\n']], [good, [2, '\u0000']], [good, [2, '\u4e2d']], [good, [2, 'AA"A']]])
    a.post({...g, type: 'dgram', out});
  for (const wrong of [{game: 'other'}, {epoch: g.epoch + 1}, {epoch: g.epoch - 1}]) a.post({...g, ...wrong, type: 'dgram', out: [good]});
  assert.deepEqual([a, b, c].map(p => p.events.length), [0, 0, 0]);
  a.post({...g, type: 'dgram', out: [good]});
  assert.deepEqual([a, b, c].map(p => p.events.length), [0, 1, 0]);
});

test('a match that the relay leads passes no datagrams on', () => {
  const {team: [a, b], start, room, tick} = players(2), g = start();
  const seen = [a.events.length, b.events.length];
  a.post({...g, type: 'dgram', out: [[1, 'AAAA']]});
  assert.deepEqual([a.events.length, b.events.length], seen);
  tick(20001);
  assert.equal(room.phase, 'lobby', 'and they do not keep it alive');
});

test('a rollback match ends when anybody is silent for 20 seconds, whoever that is', () => {
  for (const silent of [0, 1, 2]) {
    const {team, room, begin, tick} = apart([1, 1, 1]), g = begin();
    const nothing = [[], [[silent, 'AAAA']]]; // To nobody, and to oneself.
    const talk = ms => {
      for (let n = 0; n < ms / 100 && room.game; n++) {
        tick(100);
        for (const [i, p] of team.entries()) p.post({...g, type: 'dgram', out: i === silent ? nothing[n % 2] : [[(i + 1) % 3, 'AAAA']]});
      }
    };
    talk(19900);
    team[silent].post({...g, type: 'dgram', out: [[(silent + 1) % 3, 'AAAA']]});
    talk(20000);
    assert.equal(room.phase, 'playing');
    talk(200);
    assert.equal(room.phase, 'lobby');
    assert.match(team[silent].last('ended').reason, /等待玩家超时/);
  }
});

test('whoever is still loading has 90 seconds, whatever the datagrams say', () => {
  const {team: [a, b], room, prepare, tick} = apart([1, 1]), g = prepare();
  for (let i = 0; i < 90; i++) {
    tick(1000);
    for (const [i, p] of [a, b].entries()) p.post({...g, type: 'dgram', out: [[1 - i, 'AAAA']]});
  }
  assert.equal(room.phase, 'sync');
  tick(1);
  assert.match(a.last('ended').reason, /等待玩家超时/);

  // The time to the first datagram counts from the start of the match, not from before.
  const other = apart([1, 1]);
  const again = other.prepare();
  other.tick(80000);
  for (const p of other.team) p.post({...again, type: 'check', frame: 0, hash: 1});
  other.tick(20000);
  assert.equal(other.room.phase, 'playing');
  other.tick(1);
  assert.equal(other.room.phase, 'lobby');
});

test('a rollback match takes two hours at most', () => {
  const {team, room, prepare, tick} = apart([1, 1]), g = prepare();
  const talk = seconds => {
    for (let i = 0; i < seconds; i += 10) {
      tick(10000);
      for (const [i, p] of team.entries()) p.post({...g, type: 'dgram', out: [[1 - i, 'AAAA']]});
    }
  };
  talk(60);
  for (const p of team) p.post({...g, type: 'check', frame: 0, hash: 1});
  talk(7200);
  assert.equal(room.phase, 'playing');
  tick(1);
  assert.equal(team[0].last('ended').reason, '达到本局时长上限');
});

// A rollback match of four players, each on another transport. All of them can do what `also` says.
async function mixed(t, also = {rtc: 1}) {
  const s = await listen({port: 0, tcpPort: 0, udpPort: 0});
  t.after(s.close);
  const team = await Promise.all(['ws', 'http', 'tcp', 'udp'].map((k, i) => client(t, k, [s.port, s.port, s.tcpPort, s.udpPort][i])));
  let code;
  for (const [i, c] of team.entries()) {
    c.send({...base, type: i ? 'join' : 'create', code, rb: 1, ...also, config: {...config, bots: [], rollback: true}});
    const seat = await c.get('seat');
    code ??= seat.code;
  }
  for (const c of team) c.send({type: 'ready', ready: true});
  let state;
  do state = await team[0].get('room'); while (state.players.length !== 4 || state.players.some(p => !p.ready));
  team[0].send({type: 'start'});
  const {game, epoch, rollback} = await team[0].get('prepare');
  assert.equal(rollback, 1);
  return {s, team, game, epoch, room: s.rooms.rooms.get(code)};
}

test('datagrams go through every transport, and a long message does not cost a UDP player the seat', {timeout: 10000}, async t => {
  const {team, game, epoch} = await mixed(t);
  // What a frame takes: 48 bytes for everybody else.
  for (const [i, c] of team.entries())
    c.send({game, epoch, type: 'dgram', out: [0, 1, 2, 3].filter(to => to !== i).map(to => [to, letters(64, 'abcd'[i])])});
  for (const [i, c] of team.entries()) {
    const got = [await c.get('dgram'), await c.get('dgram'), await c.get('dgram')].sort((a, b) => a.from - b.from);
    assert.deepEqual(got, [0, 1, 2, 3].filter(from => from !== i).map(from => ({type: 'dgram', game, epoch, from, data: [letters(64, 'abcd'[from])]})));
  }
  // As much as fits in one message of a client.
  const collect = async (c, count) => {
    const data = [];
    while (data.length < count) data.push(...(await c.get('dgram')).data);
    return data;
  };
  for (const [count, size] of [[9, 400], [16, 200], [16, 64], [16, 1]]) {
    const sent = Array.from({length: count}, (_, i) => letters(size, 'abcdefghijklmnop'[i]));
    for (const from of [0, 1, 2]) {
      team[from].send({game, epoch, type: 'dgram', out: sent.map(data => [3, data])});
      assert.deepEqual(await collect(team[3], count), sent, `${count} × ${size}`);
    }
  }
  const back = Array.from({length: 14}, (_, i) => letters(64, 'abcdefghijklmnop'[i]));
  team[3].send({game, epoch, type: 'dgram', out: back.map(data => [0, data])});
  assert.deepEqual(await collect(team[0], 14), back);
  team[3].send({type: 'ping', time: 9});
  assert.equal((await team[3].get('pong')).time, 9);
});

test('a rollback match has a result when everybody tells the same', () => {
  const {team: [a, b, c], room, prepare, begin, tick} = apart([1, 1, 1]), g = prepare();
  const done = (p, more) => p.post({...g, type: 'finish', frame: 900, hash: 7, result: 2, ...more});
  done(b, {hash: 9}); // Nothing has been played yet.
  for (const p of [a, b, c]) p.post({...g, type: 'check', frame: 0, hash: 42});
  done(a);
  done(a, {hash: 8}); // Only the first counts.
  for (const wrong of [{frame: 0}, {frame: 216001}, {frame: 1.5}, {frame: undefined}, {hash: -1}, {hash: null}, {result: 5}, {result: -2},
    {result: undefined}, {game: 'other'}, {epoch: 9}]) done(b, wrong);
  b.post({...g, type: 'check', frame: 900, hash: 7});
  done(b);
  assert.equal(room.phase, 'playing');
  // Those who are done help the last one to get there.
  c.events.length = 0;
  a.post({...g, type: 'dgram', out: [[2, 'AAAA']]});
  assert.equal(c.last('dgram').from, 0);
  tick(20000);
  assert.equal(room.phase, 'playing');
  done(c);
  for (const p of [a, b, c]) assert.deepEqual([p.last('ended').reason, p.last('ended').result], ['对局结束', 2]);
  assert.equal(room.phase, 'lobby');
  assert.notEqual(begin().game, g.game);

  for (const [frame, result] of [[1, -1], [216000, 0]]) {
    const {team, begin} = apart([1, 1]), g = begin();
    for (const p of team) p.post({...g, type: 'finish', frame, hash: 0, result});
    assert.equal(team[0].last('ended').result, result);
  }
});

test('results that differ in anything end a rollback match without one', () => {
  for (const [other, frame] of [[{hash: 8}, 900], [{result: 1}, 900], [{frame: 899}, 899], [{frame: 901}, 900]]) {
    for (const swap of [false, true]) {
      const {team, room, begin} = apart([1, 1]), g = begin();
      const votes = [{}, other];
      if (swap) votes.reverse();
      for (const [i, p] of team.entries()) p.post({...g, type: 'finish', frame: 900, hash: 7, result: 2, ...votes[i]});
      assert.equal(room.phase, 'lobby');
      assert.deepEqual([team[0].last('ended').reason, team[0].last('ended').result], [`第 ${frame} 帧状态不一致，本局已停止`, undefined]);
    }
  }
});

test('after the first result the others have 20 seconds, whether they talk or not', () => {
  for (const talk of [false, true]) {
    const {team: [a, b, c], room, begin, tick} = apart([1, 1, 1]), g = begin();
    for (let i = 0; i < 19; i++) {
      tick(1000);
      for (const p of [b, c]) p.post({...g, type: 'dgram', out: [[0, 'AAAA']]});
    }
    a.post({...g, type: 'finish', frame: 500, hash: 1, result: 1});
    // The first player has not sent a datagram for longer than that by now, and does not have to any more.
    for (let i = 0; i < 20; i++) {
      tick(1000);
      if (i === 10) c.post({...g, type: 'finish', frame: 500, hash: 1, result: 1}); // That gives nobody more time.
      if (talk) for (const [i, p] of [a, b].entries()) p.post({...g, type: 'dgram', out: [[1 - i, 'AAAA']]});
    }
    assert.equal(room.phase, 'playing', String(talk));
    tick(1);
    assert.match(b.last('ended').reason, /等待玩家超时/);
  }
});

test('whoever finds the states apart stops the match', () => {
  for (const ready of [true, false]) {
    const {team: [a, b], room, begin, prepare} = apart([1, 1]), g = ready ? begin() : prepare(), phase = room.phase;
    for (const wrong of [{frame: -1}, {frame: '60'}, {frame: undefined}, {frame: 60, game: 'other'}, {frame: 60, epoch: 9}])
      b.post({...g, type: 'desync', ...wrong});
    assert.equal(room.phase, phase);
    b.post({...g, type: 'desync', frame: 60});
    for (const p of [a, b]) assert.deepEqual([p.last('ended').reason, p.last('ended').result], ['第 60 帧状态不一致，本局已停止', undefined]);
  }
  // The relay compares the states by itself in the other matches.
  const {team: [a], room, start} = players(2);
  a.post({...start(), type: 'desync', frame: 60});
  assert.equal(room.phase, 'playing');
});

test('a rollback match does not survive a lost line, and the player comes back to the lobby', () => {
  for (const ready of [true, false]) {
    const {team: [a, b, c], room, rooms, fresh, begin, prepare, tick} = apart([1, 1, 1]);
    const g = ready ? begin() : prepare(), {ticket} = b.last('seat');
    rooms.detach(b);
    for (const p of [a, c]) {
      assert.equal(p.last('ended').reason, '有玩家断线，本局已结束');
      assert.deepEqual([p.last('room').phase, p.last('room').players.map(p => p.connected)], ['lobby', [true, false, true]]);
      assert(p.events.indexOf(p.last('ended')) < p.events.indexOf(p.last('room')));
    }
    tick(44000);
    const back = fresh();
    back.post({...base, type: 'resume', ticket, rb: 1});
    assert.deepEqual([back.last('room').phase, back.last('room').slot, back.all('prepare').length], ['lobby', 1, 0]);
    // The next one can start.
    for (const p of [a, back, c]) p.post({type: 'ready', ready: true});
    a.post({type: 'start'});
    assert.equal(back.last('prepare').rollback, 1);
    assert.notEqual(back.last('prepare').game, g.game);
    // Whoever does not come back loses the seat as before.
    rooms.detach(c);
    tick(45000);
    assert.equal(room.members.length, 2);
  }
});

test('a player who is back before the old line is known to be dead ends the match for the others as well', () => {
  const {team: [a, b], room, fresh, begin} = apart([1, 1]);
  begin();
  const back = fresh();
  back.post({...base, type: 'resume', ticket: b.last('seat').ticket, rb: 1});
  assert.equal(b.last('left').type, 'left');
  assert.equal(a.last('ended').reason, '有玩家断线，本局已结束');
  assert.deepEqual(back.events.map(e => e.type), ['seat', 'room']);
  assert.deepEqual([room.phase, a.last('room').players[1].connected], ['lobby', true]);
});

test('nobody is told to start a match that has ended while the news went round', () => {
  const {team: [a, b, c], rooms, room, prepare} = apart([1, 1, 1]);
  // The line of the second player turns out to be dead when the relay writes to it.
  const {send} = b;
  b.send = m => { send(m); if (m.type === 'prepare') rooms.detach(b); };
  prepare();
  assert.equal(room.phase, 'lobby');
  assert.equal(c.all('prepare').length, 0);
  assert(a.events.indexOf(a.last('ended')) > a.events.indexOf(a.last('prepare')));
});

// Three players in a rollback match who keep it when their line is lost, unless `more` says otherwise.
const holding = (more = () => ({}), options = {}) => apart([1, 1, 1], {}, options, i => ({hold: 1, ...more(i)}));
const types = ({events}) => events.map(e => e.type);

test('whoever still has the match goes on with it after a lost line, and the others are not held up', () => {
  for (const ready of [true, false]) {
    for (const noticed of [true, false]) {
      const {team: [a, b, c], rooms, room, fresh, begin, prepare, tick} = holding();
      const g = ready ? begin() : prepare(), {phase} = room, {ticket} = b.last('seat');
      for (const p of [a, b, c]) p.events.length = 0;
      if (noticed) {
        rooms.detach(b);
        assert.deepEqual([types(a), types(c)], [['room'], ['room']]);
        assert.deepEqual([a.last('room').phase, a.last('room').players.map(p => p.connected)], [phase, [true, false, true]]);
        a.post({...g, type: 'dgram', out: [[1, 'AAAA'], [2, 'BBBB']]});
        assert.deepEqual(c.last('dgram').data, ['BBBB']);
        tick(44000);
      }
      const back = fresh();
      back.post({...base, type: 'resume', ticket, rb: 1, hold: 1, game: g.game});
      // The room comes first: a page shows it on the way in, and `go` puts it away again.
      assert.deepEqual(types(back), ready ? ['seat', 'room', 'go'] : ['seat', 'room']);
      if (ready) assert.deepEqual(back.last('go'), {type: 'go', ...g, frame: 0});
      assert.deepEqual(types(b), noticed ? [] : ['left']);
      const {phase: now, slot, players} = back.last('room');
      assert.deepEqual([now, slot, players.map(p => p.connected)], [phase, 1, [true, true, true]]);
      for (const p of [a, c]) for (const type of ['ended', 'prepare', 'go']) assert.equal(p.last(type), undefined, type);

      if (!ready) for (const p of [a, back, c]) p.post({...g, type: 'check', frame: 0, hash: 42});
      for (const p of [a, back, c]) assert.equal(p.all('go').length, p === back || !ready ? 1 : 0);
      back.post({...g, type: 'dgram', out: [[0, 'CCCC']]});
      a.post({...g, type: 'dgram', out: [[1, 'DDDD']]});
      assert.deepEqual([a.last('dgram').from, a.last('dgram').data, back.last('dgram').data], [1, ['CCCC'], ['DDDD']]);
      b.post({...g, type: 'abort'}); // The old line has no part in it any more.
      for (const p of [a, back, c]) p.post({...g, type: 'finish', frame: 900, hash: 7, result: 2});
      for (const p of [a, back, c]) assert.equal(p.last('ended').result, 2);
    }
  }
});

test('whoever comes back without the match ends it for all, before getting the seat', () => {
  for (const noticed of [true, false]) {
    for (const game of [undefined, 'other', null, 5]) {
      const {team: [a, b, c], rooms, room, fresh, begin} = holding(), g = begin(), {ticket} = b.last('seat');
      if (noticed) rooms.detach(b);
      const back = fresh();
      back.post({...base, type: 'resume', ticket, rb: 1, hold: 1, game});
      assert.deepEqual(types(back), ['seat', 'room'], 'as from an older relay');
      if (!noticed) assert.deepEqual(types(b).slice(-1), ['left'], 'nothing goes to the old line after that');
      assert.deepEqual([back.last('room').phase, back.last('room').slot], ['lobby', 1]);
      for (const p of [a, c]) {
        assert.equal(p.last('ended').reason, '有玩家断线，本局已结束');
        assert.deepEqual(p.last('room').players.map(p => p.connected), [true, true, true]);
      }
      for (const p of [a, back, c]) p.post({type: 'ready', ready: true});
      a.post({type: 'start'});
      assert.equal(room.phase, 'sync');
      assert.notEqual(back.last('prepare').game, g.game);
    }
  }
});

test('a client that does not keep a match ends it at once when its line is lost', () => {
  for (const hold of [undefined, 0, 256, -1, 1.5, '1', true, null]) {
    const {team: [a, b, c], rooms, room, begin} = holding(i => i === 1 ? {hold} : {});
    begin();
    rooms.detach(c);
    assert.equal(room.phase, 'playing');
    rooms.detach(b);
    assert.equal(a.last('ended')?.reason, '有玩家断线，本局已结束', String(hold));
    assert.equal(room.phase, 'lobby');
    // The others have no use for it.
    assert.deepEqual(Object.keys(a.last('room').players[0]), ['name', 'team', 'fighter', 'ready', 'connected', 'rb']);
  }
  // What counts is what the client has said last.
  const {team: [, b], rooms, room, fresh, begin} = holding(), g = begin(), back = fresh();
  back.post({...base, type: 'resume', ticket: b.last('seat').ticket, rb: 1, game: g.game});
  assert.equal(room.phase, 'playing');
  rooms.detach(back);
  assert.equal(room.phase, 'lobby');
});

test('a match can begin without somebody who has agreed and is away, but not without the agreement', () => {
  for (const agreed of [true, false]) {
    const {team: [a, b, c], rooms, room, fresh, prepare} = holding(), g = prepare(), {ticket} = b.last('seat');
    const check = p => p.post({...g, type: 'check', frame: 0, hash: 42});
    if (agreed) check(b);
    rooms.detach(b);
    check(a);
    check(c);
    assert.equal(room.phase, agreed ? 'playing' : 'sync');
    assert.equal(a.all('go').length, agreed ? 1 : 0);
    const back = fresh();
    back.post({...base, type: 'resume', ticket, rb: 1, hold: 1, game: g.game});
    assert.equal(back.all('go').length, agreed ? 1 : 0);
    check(back); // Clients do so in any case, because they cannot know whether the first one has arrived.
    for (const p of [a, back, c]) assert.equal(p.all('go').length, 1);
    assert.equal(room.phase, 'playing');
  }
});

test('a result that was told before the line was lost counts, and telling it again does no harm', () => {
  const done = {type: 'finish', frame: 900, hash: 7, result: 2};
  for (const arrived of [true, false]) {
    const {team: [a, b, c], rooms, room, fresh, begin} = holding(), g = begin(), {ticket} = b.last('seat');
    if (arrived) b.post({...g, ...done});
    rooms.detach(b);
    a.post({...g, ...done});
    const back = fresh();
    back.post({...base, type: 'resume', ticket, rb: 1, hold: 1, game: g.game});
    back.post({...g, ...done, hash: arrived ? 8 : 7});
    assert.equal(room.phase, 'playing');
    c.post({...g, ...done});
    for (const p of [a, back, c]) assert.deepEqual([p.last('ended').reason, p.last('ended').result], ['对局结束', 2]);
  }
});

test('whoever was away when the match ended hears how, before the room', () => {
  const done = {type: 'finish', frame: 900, hash: 7, result: 2};
  const off = '本局已取消，回到准备区';
  const ends = [
    ['对局结束', (g, [a, c]) => { for (const p of [a, c]) p.post({...g, ...done}); }],
    [off, (g, [a]) => a.post({...g, type: 'abort'})],
    [off, (g, [, c]) => c.post({...g, type: 'abort', away: true}), 2],
    ['第 60 帧状态不一致，本局已停止', (g, [a]) => a.post({...g, type: 'desync', frame: 60})],
  ];
  for (const [reason, end, from] of ends) {
    const {team: [a, b, c], rooms, room, fresh, begin} = holding(), g = begin();
    b.post({...g, ...done});
    let {ticket} = b.last('seat');
    rooms.detach(b);
    end(g, [a, c]);
    assert.equal(room.phase, 'lobby');
    const again = game => {
      const back = fresh();
      back.post({...base, type: 'resume', ticket, rb: 1, hold: 1, game});
      ({ticket} = back.last('seat'));
      return back;
    };
    const back = again(g.game);
    assert.deepEqual(types(back), ['seat', 'ended', 'room']);
    assert.deepEqual(back.last('ended'), {type: 'ended', reason, result: reason === '对局结束' ? 2 : undefined, from});
    assert.deepEqual(back.last('ended'), a.last('ended'));
    assert.equal(back.last('room').phase, 'lobby');
    // Only whoever still has that match has to know.
    for (const game of [undefined, 'other', null]) assert.deepEqual(types(again(game)), ['seat', 'room']);

    const last = again(g.game);
    for (const p of [a, last, c]) p.post({type: 'ready', ready: true});
    a.post({type: 'start'});
    a.post({game: a.last('prepare').game, epoch: 1, type: 'abort'});
    assert.deepEqual(types(again(g.game)), ['seat', 'room'], 'the one before is forgotten');
  }
});

test('a page that is closed says so, and the others hear whose it was', () => {
  // The words stay those of a cancelled match: an older client shows them as they are.
  const off = '本局已取消，回到准备区';
  for (const rollback of [true, false]) {
    const {team, room, begin} = rollback ? holding() : apart([0, 0, 0]), g = begin();
    team[1].post({...g, type: 'abort', away: true});
    for (const p of team) {
      assert.deepEqual(p.events.slice(-2).map(({type}) => type), ['ended', 'room']);
      assert.deepEqual(p.last('ended'), {type: 'ended', reason: off, result: undefined, from: 1});
    }
    // The seat is still there. Only the match is over.
    assert.deepEqual([room.phase, room.members.length, team[1].last('room').players.map(p => p.ready)], ['lobby', 3, [false, false, false]]);
  }
  // Only `true` means it. With everything else nobody is named.
  for (const away of [false, 1, 'true', null, {}]) {
    const {team, begin} = holding(), g = begin();
    team[2].post({...g, type: 'abort', away});
    for (const p of team) assert.deepEqual(p.last('ended'), {type: 'ended', reason: off, result: undefined, from: undefined});
  }
  // Nobody can say it for a match that is not the one being played.
  const {team, room, begin} = holding(), g = begin();
  team[0].post({...g, game: 'other', type: 'abort', away: true});
  team[0].post({...g, epoch: g.epoch + 1, type: 'abort', away: true});
  assert.deepEqual([room.phase, team[1].last('ended')], ['playing', undefined]);
});

test('nobody runs out of time while somebody is away, and then everybody has all of it again', () => {
  const talk = (team, g) => { for (const [i, p] of team.entries()) p.post({...g, type: 'dgram', out: [[(i + 1) % 3, 'AAAA']]}); };
  const lose = ({team, rooms, room, fresh, tick}, ms) => {
    const {ticket} = room.members[1], {game} = room;
    if (ms) {
      rooms.detach(team[1]);
      tick(ms);
      assert.equal(room.game, game, 'nothing has ended');
    }
    team[1] = fresh();
    team[1].post({...base, type: 'resume', ticket, rb: 1, hold: 1, game: game.id});
  };
  const lasts = ({room, tick, team}, ms) => {
    tick(ms);
    assert(room.game, `${ms} ms are allowed`);
    tick(1);
    assert.match(team[0].last('ended').reason, /等待玩家超时/);
  };
  // Nobody says anything, neither before nor after. The relay does not always notice that a line is gone.
  for (const [before, away] of [[19000, 44000], [0, 44000], [15000, 0]]) {
    const s = holding();
    s.begin();
    s.tick(before);
    lose(s, away);
    lasts(s, 20000);
  }
  // Whoever is still loading has more of it.
  for (const away of [44000, 0]) {
    const s = holding();
    s.prepare();
    s.tick(80000);
    lose(s, away);
    lasts(s, 90000);
  }
  // After that it is again a matter of who was heard of last.
  const later = holding(), game = later.begin();
  lose(later, 10000);
  for (let i = 0; i < 40; i++) {
    later.tick(1000);
    talk(later.team, game);
  }
  lasts(later, 20000);
  // Somebody is done, and the one who is away is not.
  const s = holding(), g = s.begin();
  s.team[0].post({...g, type: 'finish', frame: 500, hash: 1, result: 1});
  s.tick(19000);
  lose(s, 44000);
  talk(s.team, g);
  lasts(s, 20000);

  // Whoever does not come back loses the seat, and that ends the match.
  const {team: [a, b], room, rooms, begin, tick} = holding();
  begin();
  rooms.detach(b);
  tick(44999);
  assert.equal(room.phase, 'playing');
  tick(1);
  assert.equal(a.last('ended').reason, '玩家已离开，重新准备后可开局');
  assert.equal(room.members.length, 2);

  // The match takes two hours at most, whoever is away.
  const long = holding(undefined, {grace: 3 * 3600 * 1000});
  long.begin();
  long.rooms.detach(long.team[1]);
  long.tick(7200000);
  assert.equal(long.room.phase, 'playing');
  long.tick(1);
  assert.equal(long.team[0].last('ended').reason, '达到本局时长上限');
});

test('a match that the relay leads waits for a lost player as before, whatever the client could keep', () => {
  const {team: [a, b, c], rooms, room, fresh, prepare, tick} = apart([1, 1, 1], {rollback: false}, {}, () => ({hold: 1, rtc: 1}));
  const g = prepare(), {ticket} = b.last('seat');
  for (const p of [a, b, c]) p.post({...g, type: 'check', frame: 0, hash: 42});
  rooms.detach(b);
  assert.equal(room.phase, 'waiting');
  tick(44000);
  const back = fresh();
  back.post({...base, type: 'resume', ticket, rb: 1, hold: 1, game: g.game});
  assert.deepEqual(types(back), ['seat', 'room', 'prepare']);
  assert.equal(back.last('prepare').epoch, g.epoch + 1);
  tick(90000);
  assert.equal(room.phase, 'sync');
  tick(1);
  assert.equal(room.phase, 'lobby');
});

test('a ticket is good for a while after it was used, in case the new one has not arrived', () => {
  const {team: [a, b], rooms, room, fresh, tick} = apart([1, 1]);
  const first = b.last('seat').ticket;
  const resume = ticket => {
    const p = fresh();
    p.post({...base, type: 'resume', ticket});
    return p.last('seat')?.ticket ?? p.last('error').error;
  };
  const refused = '房间已过期，或当前游戏版本不一致';
  rooms.detach(b);
  const second = resume(first); // It breaks again before this arrives.
  rooms.detach(room.members[1].peer);
  tick(44000);
  const third = resume(first);
  assert.notEqual(third, second);
  assert.equal(resume(second), refused, 'nobody has ever got it');
  tick(44999);
  const fourth = resume(first); // On top of a line that is not known to be dead.
  assert(rooms.tickets.has(fourth) && !rooms.tickets.has(third));
  tick(45000);
  assert.equal(resume(first), refused);
  assert.equal(room.members[1].ticket, fourth);
  const fifth = resume(fourth);
  assert.equal(resume(first), refused);
  assert(rooms.tickets.has(fifth));
  // Whoever has left is not let in again with any of them.
  rooms.receive(room.members[1].peer, {type: 'leave'});
  for (const ticket of [fourth, fifth]) assert.equal(resume(ticket), refused);
  assert.equal(rooms.spares.size, 0);
  a.post({type: 'leave'});
  assert.deepEqual([rooms.tickets.size, rooms.rooms.size], [0, 0]);
});

test('nobody is left with old news when a line breaks while the news goes round', () => {
  const {team: [a, b, c, d], rooms} = apart([1, 1, 1, 1]);
  const {send} = b;
  b.send = m => { b.send = send; rooms.detach(b); };
  a.post({type: 'ready', ready: true});
  for (const [slot, p] of [[0, a], [2, c], [3, d]]) {
    assert.deepEqual([p.last('room').slot, p.last('room').players.map(p => p.connected)], [slot, [true, false, true, true]]);
    assert.equal(p.last('room').players[0].ready, true);
  }
});

test('cancelling and leaving end a rollback match as any other, and what comes late is ignored', () => {
  for (const [end, reason] of [[{type: 'abort'}, /已取消/], [{type: 'leave'}, /已离开/], [{type: 'desync', frame: 5}, /不一致/]]) {
    const {team: [a, b], room, begin} = apart([1, 1]), g = begin();
    b.post({...g, ...end});
    assert.equal(room.phase, 'lobby');
    assert.match(a.last('ended').reason, reason);
    const seen = a.events.length;
    a.post({...g, type: 'dgram', out: [[1, 'AAAA']]});
    a.post({...g, type: 'desync', frame: 9});
    a.post({...g, type: 'finish', frame: 9, hash: 1, result: 1});
    assert.equal(a.events.length, seen);
  }
});

test('datagrams are left out for a line that falls behind, and everything else is not', () => {
  const {team: [a, b, c], begin} = apart([1, 1, 1]), g = begin();
  let behind = true;
  b.behind = () => behind;
  const both = data => a.post({...g, type: 'dgram', out: [[1, data], [2, data]]});
  both('AAAA');
  assert.deepEqual([b.all('dgram').length, c.all('dgram').length], [0, 1]);
  behind = false;
  both('BBBB');
  assert.deepEqual([b.last('dgram').data, c.all('dgram').length], [['BBBB'], 2]);
  behind = true;
  c.post({...g, type: 'abort'});
  assert.match(b.last('ended').reason, /已取消/);
});

test('a line that falls behind misses datagrams but keeps the seat, and gets the later ones again', {timeout: 20000}, async t => {
  const {s, team, game, epoch, room} = await mixed(t);
  const peers = room.members.map(m => m.peer);
  for (const [to, c] of team.entries()) {
    const from = (to + 1) % 4, message = data => ({game, epoch, type: 'dgram', out: data.map(d => [to, d])});
    // Nothing can be taken in while this runs. What comes after the line is behind would be more than it is given.
    let sent = 0;
    const flood = () => { s.rooms.receive(peers[from], message(Array(9).fill(letters(400)))); sent += 9; };
    while (!peers[to].behind() && sent < 50000) flood();
    assert(peers[to].behind(), String(to));
    for (let n = 0; n < 250; n++) flood();
    while (peers[to].behind()) await new Promise(done => setTimeout(done, 5));
    team[from].send(message(['last']));
    const got = [];
    while (got.at(-1) !== 'last') got.push(...(await c.get('dgram')).data);
    assert(got.length > 9 && got.length <= sent - 9 * 250 + 1, `${to} got ${got.length} of ${sent}`);
  }
  assert(room.game?.id === game && room.members.every((m, i) => m.peer === peers[i]));
});

test('every transport knows that it is behind well before it gives the line up', {timeout: 20000}, async t => {
  const s = await listen({port: 0, tcpPort: 0, udpPort: 0});
  t.after(s.close);
  const team = [await client(t, 'ws', s.port), await client(t, 'http', s.port), await desktop(t, s.tcpPort), await client(t, 'udp', s.udpPort)];
  let code;
  for (const [i, c] of team.entries()) {
    c.send({...base, type: i ? 'join' : 'create', code, config: {...config, bots: []}});
    const seat = await c.get('seat');
    code ??= seat.code;
  }
  const peers = s.rooms.rooms.get(code).members.map(m => m.peer);
  // Nothing can be taken in while this runs, however fast the machine is. HTTP and UDP count the messages.
  for (const [i, count] of [[1, 96], [3, 48]]) {
    while (peers[i].behind()) await new Promise(done => setTimeout(done, 5));
    const kept = i === 1 ? count - 8 : count - 4; // Some of the news of the room may still be on the way.
    for (let n = 0; n < count; n++) {
      if (n < kept) assert.equal(peers[i].behind(), false, `${i} after ${n}`);
      peers[i].send({type: 'x', data: 'A'});
    }
    assert.equal(peers[i].behind(), true, String(i));
  }
  // WS and TCP count the bytes that the system has not taken yet. How many it takes is up to the system, and Windows takes
  // a single message whole however long it is. So they get messages of a usual size until enough of them are left.
  for (const i of [0, 2]) {
    const send = () => peers[i].send({type: 'x', data: letters(1000)});
    for (let n = 0; n < 50000 && !peers[i].behind(); n++) send();
    assert.equal(peers[i].behind(), true, String(i));
    for (let n = 0; n < 64; n++) send();
    assert.equal(s.rooms.rooms.get(code).members[i].peer, peers[i], `${i} given up too early`);
  }
  // All of them get over it and still have their seats.
  for (const [i, c] of team.entries()) {
    while (peers[i].behind()) await new Promise(done => setTimeout(done, 5));
    c.send({type: 'ping', time: i});
    assert.equal((await c.get('pong')).time, i);
  }
  assert(s.rooms.rooms.get(code).members.every((m, i) => m.peer === peers[i]));
});

test('the room tells who can send to others directly, and in which way', () => {
  const {team: [a, b, c], room, fresh} = apart([1, 1, 1], {}, {}, i => ({rtc: [1, 255, undefined][i]}));
  assert.deepEqual(a.last('room').players.map(p => p.rtc), [1, 255, undefined]);
  assert.deepEqual(Object.keys(a.last('room').players[2]), ['name', 'team', 'fighter', 'ready', 'connected', 'rb']);
  const again = rtc => {
    fresh().post({...base, type: 'resume', ticket: room.members[1].ticket, rb: 1, rtc});
    return a.last('room').players[1].rtc;
  };
  assert.equal(again(2), 2);
  for (const wrong of [0, 256, -1, 1.5, '1', true, null, undefined]) {
    assert.equal(again(wrong), undefined, String(wrong));
    assert(!('rtc' in a.last('room').players[1]));
    again(1);
  }
  assert(c.last('room'));
});

test('a signal goes to one player of a rollback match, and only between those who can use it', () => {
  const ways = [1, 1, 2, undefined];
  const {team, rooms, prepare, tick, now} = apart([1, 1, 1, 1], {}, {}, i => ({hold: 1, rtc: ways[i]}));
  const heard = () => team.map(p => p.events.splice(0).filter(e => e.type === 'signal' || e.type === 'error'));
  const [a, b, c, d] = team, hello = {type: 'signal', to: 1, data: 'AAAA'};
  a.post({...hello, game: 'none', epoch: 1});
  assert.deepEqual(heard(), [[], [], [], []], 'before the match');
  const g = prepare();
  for (const start of [false, true]) {
    if (start) for (const p of team) p.post({...g, type: 'check', frame: 0, hash: 1});
    heard();
    a.post({...g, ...hello, from: 3});
    b.post({...g, ...hello, to: 0, data: letters(900, '_')});
    assert.deepEqual(heard(), [[{type: 'signal', ...g, from: 1, data: letters(900, '_')}], [{type: 'signal', ...g, from: 0, data: 'AAAA'}], [], []]);
    for (const wrong of [{to: 0}, {to: 2}, {to: 3}, {to: 4}, {to: -1}, {to: '1'}, {to: 0.5}, {to: undefined}, {to: null}, {data: ''}, {data: letters(901)},
      {data: 'a b'}, {data: 'AAAA\n'}, {data: '霧'}, {data: 5}, {data: ['AAAA']}, {data: undefined}, {game: 'other'}, {epoch: 2}])
      a.post({...g, ...hello, ...wrong});
    for (const to of [0, 1, 2]) d.post({...g, ...hello, to});
    c.post({...g, ...hello, to: 3});
    assert.deepEqual(heard(), [[], [], [], []]);
  }
  // It does not pile up either.
  let behind = true;
  b.behind = () => behind;
  a.post({...g, ...hello});
  behind = false;
  a.post({...g, ...hello, data: 'BBBB'});
  assert.deepEqual(heard()[1].map(m => m.data), ['BBBB']);
  // Nobody is taken for a player because of it.
  const began = now();
  while (now() < began + 20000) {
    tick(1000);
    a.post({...g, ...hello});
    for (const [i, p] of [b, c, d].entries()) p.post({...g, type: 'dgram', out: [[0, 'AAAA']]});
  }
  tick(1);
  assert.match(a.last('ended').reason, /等待玩家超时/);
  heard();
  a.post({...g, ...hello});
  assert.deepEqual(heard(), [[], [], [], []], 'after the match');

  const next = prepare();
  rooms.detach(b);
  a.post({...next, ...hello});
  b.post({...next, ...hello, to: 0});
  assert(!heard().flat().some(e => e.type === 'signal'));

  for (const [rollback, rtc] of [[false, 1], [true, undefined]]) {
    const other = apart([1, 1], {rollback}, {}, () => ({rtc}));
    other.team[0].post({...other.prepare(), ...hello});
    assert.equal(other.team[1].last('signal'), undefined, rollback ? 'nobody can use it' : 'the relay leads');
  }

  // One about files goes by the number of the player instead, which begins with 1. Neither is taken for the other.
  const {team: [x, y], ...pair} = apart([1, 1], {}, {}, () => ({rtc: 1, files: 1})), match = pair.prepare();
  for (const message of [{...match, ...hello}, {...match, ...hello, to: 2}, {...hello, to: 2}, hello]) x.post(message);
  assert.deepEqual(y.events.filter(e => e.type === 'signal'),
    [{type: 'signal', ...match, from: 0, data: 'AAAA'}, {type: 'signal', from: 1, data: 'AAAA'}]);
});

test('a signal that names no match goes by the number of the player, between those who can get files', () => {
  const {team, rooms, room, fresh, mine, code} = hosting(1, [], {bots: []}, {files: 1, rtc: 1}), [a] = team;
  const more = also => {
    const p = fresh();
    p.post({...mine, type: 'join', code, ...also});
    team.push(p);
    return p;
  };
  const gone = more(), b = more(), c = more({rtc: 2}), [first, second, third, fourth] = [1, 2, 3, 4];
  gone.post({type: 'leave'});
  team.splice(1, 1);
  const d = more({files: undefined});
  assert.deepEqual(a.last('room').players.map(p => [p.id, p.rtc]), [[first, 1], [third, 1], [fourth, 2], [undefined, 1]]);
  const heard = () => team.map(p => p.events.splice(0).filter(e => e.type !== 'room'));
  const hello = {type: 'signal', to: third, data: 'AAAA'}, none = [[], [], [], []];
  heard();
  a.post({...hello, from: 5});
  b.post({...hello, to: first, data: letters(900, '_')});
  assert.deepEqual(heard(), [[{type: 'signal', from: third, data: letters(900, '_')}], [{type: 'signal', from: first, data: 'AAAA'}], [], []]);
  // To itself, to somebody who left, to one with another way or without files, by the seat, and nonsense.
  for (const wrong of [{to: first}, {to: second}, {to: fourth}, {to: 5}, {to: 0}, {to: -1}, {to: '3'}, {to: undefined}, {to: null}, {to: [3]},
    {data: ''}, {data: letters(901)}, {data: 'a b'}, {data: 5}, {data: undefined}]) a.post({...hello, ...wrong});
  c.post(hello);
  for (const to of [first, third, -1, undefined]) d.post({...hello, to});
  // Those of a match that is over.
  a.post({...hello, game: 'other', epoch: 1, to: 1});
  a.post({...hello, game: null});
  assert.deepEqual(heard(), none);
  b.behind = () => true;
  a.post(hello);
  b.behind = undefined;
  a.post({...hello, data: 'BBBB'});
  assert.deepEqual(heard()[1].map(m => m.data), ['BBBB']);

  // It may still be on its way when a match begins. Those of the match itself go by the seat, and only if it is a rollback
  // match.
  c.post({type: 'leave'});
  team.splice(2, 1);
  for (const p of team) p.post({type: 'ready', ready: true});
  a.post({type: 'start'});
  assert(room.game);
  const {id: game, epoch} = room.game;
  for (const start of [false, true]) {
    if (start) for (const p of team) p.post({type: 'check', game, epoch, frame: 0, hash: 1});
    assert.equal(room.phase, start ? 'playing' : 'sync');
    heard();
    a.post(hello);
    b.post({...hello, to: first});
    assert.deepEqual(heard(), [[{type: 'signal', from: third, data: 'AAAA'}], [{type: 'signal', from: first, data: 'AAAA'}], []]);
    a.post({...hello, to: 1});
    d.post({...hello, to: first});
    a.post({...hello, game, epoch, to: 1});
    assert.deepEqual(heard(), [[], [], []]);
  }
  b.post({type: 'abort', game, epoch});
  rooms.detach(b);
  heard();
  a.post(hello);
  assert.deepEqual(heard(), [[], [], []]);
});

test('the longest signal of both kinds goes from every transport to every other one', {timeout: 20000}, async t => {
  const {team, game, epoch} = await mixed(t, {rtc: 1, files: 1});
  for (const [from, c] of team.entries()) {
    for (const [to, other] of team.entries()) {
      if (to === from) continue;
      const data = letters(899, 'abcd'[from]) + to;
      // One of the match goes by the seat, and one about files by the number of the player, which begins with 1 here.
      c.send({type: 'signal', game, epoch, to, data});
      c.send({type: 'signal', to: to + 1, data});
      assert.deepEqual(await other.get('signal'), {type: 'signal', game, epoch, from, data});
      assert.deepEqual(await other.get('signal'), {type: 'signal', from: from + 1, data});
    }
  }
});

test('signals about files take both, a direct way and files, and those of a match only the former', () => {
  const able = [{rtc: 1, files: 1}, {rtc: 1}, {files: 1}, {rtc: 1, files: 1}];
  const {team, prepare} = apart([1, 1, 1, 1], {}, {}, i => able[i]);
  // Whoever has no files has no number, so nobody can even name him.
  assert.deepEqual(team[0].last('room').players.map(p => [p.rtc, p.id]), [[1, 1], [1, undefined], [undefined, 3], [1, 4]]);
  const reached = message => {
    const pairs = [];
    for (const [from, p] of team.entries()) {
      for (const to of team.keys()) {
        for (const q of team) q.events.length = 0;
        p.post({...message, type: 'signal', to: message.game ? to : to + 1, data: 'AAAA'});
        for (const [i, q] of team.entries()) {
          if (q.last('signal')) pairs.push([from, i]);
          assert.equal(q.last('error'), undefined, 'nobody is told');
        }
      }
    }
    return pairs;
  };
  assert.deepEqual(reached({}), [[0, 3], [3, 0]]);
  const g = prepare();
  assert.deepEqual(reached({}), [[0, 3], [3, 0]]);
  assert.deepEqual(reached(g), [[0, 1], [0, 3], [1, 0], [1, 3], [3, 0], [3, 1]]);
});

test('over every transport everybody hears who can send to others directly, also after coming back', {timeout: 10000}, async t => {
  const s = await listen({port: 0, tcpPort: 0, udpPort: 0});
  t.after(s.close);
  const open = transport => client(t, transport, {ws: s.port, http: s.port, tcp: s.tcpPort, udp: s.udpPort}[transport]);
  const hears = async (c, wanted) => {
    let room;
    do room = await c.get('room'); while (JSON.stringify(room.players.map(p => [p.rtc ?? 0, p.id ?? 0])) !== JSON.stringify(wanted));
  };
  for (const transport of ['tcp', 'udp']) {
    const [a, b] = [await open(transport), await open(transport)];
    a.send({...base, type: 'create', config, rtc: 1, files: 1});
    const {code} = await a.get('seat');
    b.send({...base, type: 'join', code, rtc: 1});
    const {ticket} = await b.get('seat'), page = await open('ws');
    page.send({...base, type: 'join', code, rtc: 1, files: 1});
    // Only those who can get files have a number.
    for (const c of [a, b, page]) await hears(c, [[1, 1], [1, 0], [1, 3]]);
    // What the last one says counts, and the number stays.
    const again = await open(transport);
    again.send({...base, type: 'resume', ticket, files: 1});
    for (const c of [a, again, page]) await hears(c, [[1, 1], [0, 2], [1, 3]]);
    const {ticket: next} = await again.get('seat'), last = await open(transport);
    last.send({...base, type: 'resume', ticket: next, rtc: 1, files: 1});
    for (const c of [a, last, page]) await hears(c, [[1, 1], [1, 2], [1, 3]]);
  }
});

test('a signal always fits into one packet over UDP, in both directions', () => {
  // Otherwise Ordered would give the line up, or the relay would never see the packet. The numbers are larger than any that
  // there can be.
  const most = Number.MAX_SAFE_INTEGER, match = {game: letters(12), epoch: most};
  for (const end of [{from: most}, {to: most}]) {
    const packet = {id: letters(24), seq: most, data: {type: 'signal', ...match, ...end, data: letters(900)}};
    assert(Buffer.byteLength(JSON.stringify(packet)) <= 1062, String(Buffer.byteLength(JSON.stringify(packet))));
  }
  assert(MAX_DATAGRAM - 1062 >= 170);
});

test('calls to everybody at once, and from everybody at once, get through over every transport', {timeout: 20000}, async t => {
  // A page takes up to ten texts for a description, and another message for every address, see web/direct.js.
  const {team, game, epoch, room} = await mixed(t, {rtc: 1, files: 1}), peers = room.members.map(m => m.peer);
  const text = (from, n) => from + String(n).padStart(2, '0') + letters(897);
  const call = (from, to, n) => team[from].send({type: 'signal', game, epoch, to, data: text(from, n)});
  const hears = async (to, all, count) => {
    const next = new Map(all.map(from => [from, 0]));
    for (let n = 0; n < count * all.length; n++) {
      const {from, data} = await team[to].get('signal');
      assert.equal(data, text(from, next.get(from)), `${to} from ${from}`);
      next.set(from, next.get(from) + 1);
    }
  };
  for (const me of team.keys()) {
    const others = [0, 1, 2, 3].filter(i => i !== me);
    for (let n = 0; n < 25; n++) for (const to of others) call(me, to, n);
    await Promise.all(others.map(to => hears(to, [me], 25)));
    // No more than 48 can be on their way to somebody over UDP.
    for (let n = 0; n < 14; n++) for (const from of others) call(from, me, n);
    await hears(me, others, 14);
  }
  assert(room.game?.id === game && room.members.every((m, i) => m.peer === peers[i]));
});

test('two hundred messages at once are fine, and far more cost the line', {timeout: 10000}, async t => {
  const s = await listen({port: 0, tcpPort: 0, udpPort: 0});
  t.after(s.close);
  for (const [transport, port] of [['tcp', s.tcpPort], ['ws', s.port]]) {
    const c = await client(t, transport, port);
    c.send({...base, type: 'create', config, rtc: 1});
    const {code} = await c.get('seat'), [member] = s.rooms.rooms.get(code).members;
    for (let n = 0; n < 190; n++) c.send({type: 'signal', to: 1, data: letters(900)});
    c.send({type: 'ping', time: 7});
    assert.equal((await c.get('pong')).time, 7);
    assert(member.peer, transport);
    for (let n = 0; n < 1000; n++) c.send({type: 'signal', to: 1, data: 'AAAA'});
    for (const end = Date.now() + 4000; member.peer && Date.now() < end;) await new Promise(done => setTimeout(done, 5));
    assert.equal(member.peer, null, transport);
  }
});

// Sends a packet and returns the answer, or null if there is none until another request is answered.
async function binding(socket, port, packet) {
  const ask = id => Buffer.concat([Buffer.from('000100002112a442', 'hex'), Buffer.alloc(12, id)]);
  const got = [];
  const done = new Promise(resolve => socket.on('message', function take(m) {
    if (m[0] === 0x7b) return; // That is not STUN.
    if (!m.subarray(8, 20).equals(Buffer.alloc(12, 0xee))) return void got.push(m);
    socket.off('message', take);
    resolve();
  }));
  socket.send(packet ?? ask(0x5a), port, '127.0.0.1');
  socket.send(ask(0xee), port, '127.0.0.1');
  await done;
  assert(got.length < 2);
  return got[0] ?? null;
}

test('the UDP port tells everybody who asks by STUN the own address', {timeout: 10000}, async t => {
  const s = await listen({port: 0, tcpPort: 0, udpPort: 0});
  t.after(s.close);
  const sockets = [dgram.createSocket('udp4'), dgram.createSocket('udp4')], [socket] = sockets;
  for (const one of sockets) {
    t.after(() => one.close());
    await new Promise(done => one.bind(0, '127.0.0.1', done));
    const answer = await binding(one, s.udpPort);
    assert.equal(answer.subarray(0, 20).toString('hex'), '0101000c2112a442' + '5a'.repeat(12));
    assert.equal(answer.subarray(20, 26).toString('hex'), '002000080001');
    assert.equal(answer.readUInt16BE(26) ^ 0x2112, one.address().port);
    assert.deepEqual([...answer.subarray(28)].map((byte, i) => byte ^ [0x21, 0x12, 0xa4, 0x42][i]), [127, 0, 0, 1]);
    assert.equal(answer.length, 32);
  }
  const request = (length, edit = () => {}) => {
    const packet = Buffer.alloc(length);
    packet.write('0001', 0, 'hex');
    if (length >= 4) packet.writeUInt16BE(Math.max(0, length - 20), 2);
    if (length >= 8) packet.write('2112a442', 4, 'hex');
    edit(packet);
    return packet;
  };
  for (const length of [20, 24, 548]) assert.equal((await binding(socket, s.udpPort, request(length)))?.length, 32, String(length));
  // A program that keeps one socket for everything asks again and again, and with what its library adds to a request: here a
  // name (RFC 5389, SOFTWARE) and a checksum (FINGERPRINT), which nobody checks.
  for (let n = 1; n < 20; n++) {
    const answer = await binding(socket, s.udpPort, request(40, p => {
      p.fill(n, 8, 20);
      p.write('80220006' + '6c66322d78780000' + '80280004' + 'deadbeef', 20, 'hex');
    }));
    assert(answer.subarray(8, 20).equals(Buffer.alloc(12, n)));
    assert.equal(answer.readUInt16BE(26) ^ 0x2112, socket.address().port);
  }
  // The same socket can have a line to the relay as well. Neither gets in the way of the other.
  const nonce = letters(24), hears = [], take = m => m[0] === 0x7b && hears.push(JSON.parse(m));
  socket.on('message', take);
  const says = async message => {
    hears.length = 0;
    socket.send(JSON.stringify(message), s.udpPort, '127.0.0.1');
    assert.equal((await binding(socket, s.udpPort)).readUInt16BE(26) ^ 0x2112, socket.address().port);
    return hears;
  };
  const [{challenge: id}] = await says({hello: nonce, pad: '.'.repeat(48)});
  assert.deepEqual(await says({open: nonce, id}), [{accepted: id}]);
  assert.deepEqual(await says({id, seq: 1, data: {type: 'ping', time: 5}}), [{id, ack: 1}, {id, seq: 1, data: {type: 'pong', time: 5}}]);
  for (const [what, packet] of Object.entries({
    'cut short': request(16), 'one byte': request(1).fill(0), 'odd length': request(22), 'too long': request(552),
    'an answer': request(20, p => p.write('0101', 0, 'hex')), 'an indication': request(20, p => p.write('0011', 0, 'hex')),
    'other cookie': request(20, p => p.write('2112a443', 4, 'hex')), 'other length': request(24, p => p.writeUInt16BE(0, 2)),
  })) assert.equal(await binding(socket, s.udpPort, packet), null, what);

  // Players use the same port, and everybody is told which it is.
  for (const [transport, port] of [['udp', s.udpPort], ['tcp', s.tcpPort], ['http', s.port], ['ws', s.port]]) {
    const c = await client(t, transport, port);
    c.send({...base, type: 'create', config});
    assert.equal((await c.get('seat')).stun, s.udpPort);
  }
});

// A room of ver3 in which the fighters of `guests` play along. The first player has a fighter of the edition itself.
function hosting(count, guests = ['ntsd'], rules = {bots: []}, also = {}) {
  const {rooms, fresh, tick} = players(1), team = Array.from({length: count}, fresh);
  const mine = {...base, edition: 'ver3', ...also};
  team[0].post({...mine, type: 'create', guests, config: {...config, ...rules}});
  const {code} = team[0].last('seat') ?? {}, room = rooms.rooms.get(code);
  for (const p of team.slice(1)) p.post({...mine, type: 'join', code, fighter: 2, home: guests[0]});
  const ready = () => { for (const p of team) p.post({type: 'ready', ready: true}); };
  return {rooms, fresh, tick, team, code, room, mine, ready};
}

test('the guests of a room are named when it is created, and everybody is told', () => {
  const {team: [a, b], rooms, room, code, fresh, mine} = hosting(2, ['ntsd', 'ver1']);
  const x = fresh();
  x.post({v: 1, type: 'lookup', code});
  assert.deepEqual(x.last('found'), {type: 'found', edition: 'ver3', code, guests: ['ntsd', 'ver1'], build: base.build});
  for (const p of [a, b]) assert.deepEqual(p.last('room').guests, ['ntsd', 'ver1']);
  a.post({type: 'config', guests: ['vanilla'], config: {...config, bots: [], guests: ['vanilla']}});
  assert.deepEqual([a.last('room').guests, 'guests' in a.last('room').config], [['ntsd', 'ver1'], false], 'they stay');

  const before = rooms.rooms.size;
  for (const guests of [['ver3'], ['ntsd', 'ntsd'], ['ver9'], [1], [null], 'ntsd', {length: 1}, 1]) {
    const y = fresh();
    y.post({...mine, type: 'create', guests, config});
    assert(y.last('error'), JSON.stringify(guests));
  }
  assert.equal(rooms.rooms.size, before);
  assert.equal(room.members.length, 2);
  x.post({...mine, type: 'join', code: '000000', home: 'ntsd'});
  assert.equal(x.last('error').error, '找不到这个房间');
});

test('a fighter comes from the edition of the room or from one of its guests', () => {
  const {team: [a, b], room, code, fresh, mine} = hosting(2, ['ntsd', 'ver1']);
  const seats = () => b.last('room').players.map(({fighter, home}) => [fighter, home]);
  assert.deepEqual(seats(), [[11, undefined], [2, 'ntsd']]);
  a.post({type: 'select', team: 1, fighter: 11, home: 'ver1'});
  assert.deepEqual(seats(), [[11, 'ver1'], [2, 'ntsd']]);
  a.post({type: 'select', team: 1, fighter: 11});
  assert.deepEqual(seats()[0], [11, undefined], 'one from here again');
  assert.deepEqual(Object.keys(b.last('room').players[0]), ['name', 'team', 'fighter', 'ready', 'connected']);

  const bots = [{fighter: 38, team: 2, home: 'ntsd'}, {fighter: 38, team: 3}];
  a.post({type: 'config', config: {...config, bots}});
  assert.deepEqual(b.last('room').config.bots, bots);
  a.post({type: 'config', config: {...config, mode: 1, map: 0, bots}});
  assert.deepEqual(b.last('room').config.bots, [{fighter: 38, home: 'ntsd', team: 1}, {fighter: 38, team: 1}]);

  // Not even the edition of the room is a home: there is one way to say it.
  for (const wrong of [{home: 'ver3'}, {home: 'vanilla'}, {home: ''}, {home: null}, {home: 1}, {home: ['ntsd']},
    {fighter: 0, home: 'ntsd'}, {fighter: 65536, home: 'ntsd'}, {fighter: 100002}]) {
    const who = {fighter: 5, team: 1, ...wrong}, name = JSON.stringify(wrong), was = JSON.stringify([room.config, seats()]);
    for (const message of [{type: 'select', ...who}, {type: 'config', config: {...config, bots: [who]}}]) {
      a.events.length = 0;
      a.post(message);
      assert(a.last('error'), message.type + ' ' + name);
    }
    const x = fresh();
    x.post({...mine, type: 'join', code, ...who});
    assert(x.last('error'), 'join ' + name);
    assert.equal(JSON.stringify([room.config, seats()]), was);
  }
});

test('a match tells the engine where each fighter comes from, and a seat keeps it over a lost line', () => {
  const {team: [a, b], rooms, room, fresh, mine, ready} = hosting(2, ['ntsd', 'ver1']);
  a.post({type: 'config', config: {...config, bots: [{fighter: 38, team: 2, home: 'ver1'}, {fighter: 38, team: 1}]}});
  ready();
  a.post({type: 'start'});
  const slots = [11 | 1 << 16, 2 | 2 << 16 | 1 << 25, 38 | 2 << 16 | 1 << 24 | 2 << 25, 38 | 1 << 16 | 1 << 24];
  for (const p of [a, b]) assert.deepEqual([p.last('prepare').slots, p.last('prepare').guests], [slots, ['ntsd', 'ver1']]);
  assert(slots.every(slot => slot >>> 28 === 0));

  const {ticket} = b.last('seat'), back = fresh();
  rooms.detach(b);
  back.post({...mine, type: 'resume', ticket});
  assert.deepEqual(back.events.map(({type}) => type), ['seat', 'room', 'prepare']);
  assert.deepEqual([back.last('room').players[1].home, back.last('prepare').slots], ['ntsd', slots]);
  assert.deepEqual([back.last('room').guests, back.last('prepare').guests], [['ntsd', 'ver1'], ['ntsd', 'ver1']]);
  assert.equal(room.members[1].home, 'ntsd');
});

test('a room without guests says nothing of them', () => {
  for (const guests of [undefined, []]) {
    const {team, code, fresh, ready} = hosting(1, [], {}), x = fresh(), b = fresh(), a = fresh();
    a.post({...base, type: 'create', config, ...(guests && {guests})});
    b.post({...base, type: 'join', code: a.last('seat').code});
    x.post({v: 1, type: 'lookup', code: a.last('seat').code});
    for (const p of [a, b]) p.post({type: 'ready', ready: true});
    a.post({type: 'start'});
    assert.equal(a.last('prepare').slots[2], 52 | 2 << 16 | 1 << 24);
    assert.doesNotMatch(JSON.stringify([a.events, b.events, x.events]), /guests|home/);
    assert.deepEqual(Object.keys(a.last('prepare')), ['type', 'epoch', 'game', 'seed', 'frame', 'config', 'slots', 'slot']);
    assert.deepEqual(Object.keys(a.last('room')), ['type', 'code', 'edition', 'build', 'config', 'phase', 'players', 'slot']);
    ready();
    assert.doesNotMatch(JSON.stringify([code, team[0].events]), /guests|home/);
  }
});

test('nobody is stuck when the fighter of a guest does not exist', () => {
  // The relay does not know who there is in an edition. The clients find out when the match is about to begin.
  const {team, room, ready} = hosting(3);
  team[1].post({type: 'select', team: 2, fighter: 999, home: 'ntsd'});
  for (let round = 0; round < 2; round++) {
    ready();
    team[0].post({type: 'start'});
    assert.equal(room.phase, 'sync');
    const {game, epoch} = team[0].last('prepare');
    // All of them have the same data, so all of them give up. The first one settles it.
    for (const p of round ? [...team].reverse() : team) p.post({type: 'abort', game, epoch});
    for (const p of team) {
      assert.deepEqual(p.events.slice(-2).map(({type}) => type), ['ended', 'room']);
      assert.equal(p.last('ended').reason, '本局已取消，回到准备区');
      assert(p.last('room').phase === 'lobby' && p.last('room').players.every(({ready}) => !ready));
      assert.equal(p.last('error'), undefined);
    }
  }
  team[1].post({type: 'select', team: 2, fighter: 38, home: 'ntsd'});
  ready();
  team[0].post({type: 'start'});
  assert.equal(room.phase, 'sync', 'with another one it goes on');
});

// What the clients of a room call their data: the rules, the edition and the engine come first.
const engine = '0404aa63e35d', data = digits => (engine + digits).padEnd(64, '0');
// Players who can get files. `away` says what one of them lacks.
const modern = (count, guests = ['ntsd'], rules = {bots: []}) =>
  hosting(count, guests, rules, {files: 1, build: data('11111111')});
const stale = p => p.last('room').players.map(player => player.stale);

test('whoever lacks the files sits down first and can be ready once they are there', () => {
  const {team: [a, b], room, rooms, code, fresh, mine, ready, tick} = modern(2);
  const c = fresh(), refused = {};
  // What the files do not make up for, and what is no description at all. Older clients have to have everything.
  for (const [name, hello] of Object.entries({engine: {build: data('').replace('aa63', 'aa64')}, short: {build: engine},
    none: {build: undefined}, letters: {build: data('').toUpperCase()}, list: {build: [data('')]}, old: {build: data(''), files: undefined},
    wrong: {build: data(''), files: '1'}, edition: {build: data(''), edition: 'ver2'}})) {
    const x = fresh();
    x.post({...mine, type: 'join', code, ...hello});
    refused[name] = [x.last('seat'), x.last('error')?.error.length > 0];
  }
  assert.deepEqual(Object.values(refused), Array(8).fill([undefined, true]));
  assert.equal(room.members.length, 2);

  for (const p of [a, b]) p.post({type: 'ready', ready: true});
  c.post({...mine, type: 'join', code, build: data('')});
  const {pass, ticket} = c.last('seat');
  assert.match(pass, /./);
  for (const p of [a, b, c]) assert.deepEqual(stale(p), [undefined, undefined, true]);
  const team = [a, b, c], all = () => { for (const p of team) p.post({type: 'ready', ready: true}); };
  all();
  assert.deepEqual(a.last('room').players.map(p => p.ready), [true, true, false]);
  assert.equal(c.last('error'), undefined);
  a.post({type: 'start'});
  assert.equal(a.last('error').error, '至少需要两名玩家，且所有人都要准备');
  // It has loaded something else, then nonsense, and then the right thing. The others stay ready.
  c.post({type: 'build', build: data('22222222')});
  assert(stale(a)[2] && !c.last('error'));
  for (const build of [data('11111111').replace('aa63', 'aa64'), 'x', undefined, null, 5]) {
    c.events.length = 0;
    c.post({type: 'build', build});
    assert(c.last('error') && !c.last('room'), String(build));
  }
  c.post({type: 'build', build: room.build});
  assert.deepEqual([stale(b), a.last('room').players.map(p => p.ready)], [[undefined, undefined, undefined], [true, true, false]]);
  // Whoever has something else again is no longer ready.
  all();
  c.post({type: 'build', build: data('')});
  assert.deepEqual([stale(b)[2], b.last('room').players[2].ready], [true, false]);
  c.post({type: 'build', build: room.build});
  all();
  a.post({type: 'start'});
  assert.equal(room.phase, 'sync');

  // Nobody can come in the middle of a match, whatever there is to get. That is the reason to be told.
  const late = fresh();
  late.post({...mine, type: 'join', code, build: data('')});
  assert.equal(late.last('error').error, '房间正在对局中');
  // Coming back to one takes the same data at once. The ticket is still good after that.
  rooms.detach(c);
  const back = fresh();
  for (const build of [data(''), engine, undefined, null, 5, [data('')]]) {
    back.events.length = 0;
    back.post({...mine, type: 'resume', ticket, build});
    assert.deepEqual(back.events, [{type: 'error', error: '房间已过期，或当前游戏版本不一致'}], String(build));
  }
  back.post({...mine, type: 'resume', ticket});
  assert.deepEqual([back.last('seat').pass, room.phase], [pass, 'sync']);
  const {game, epoch} = back.last('prepare');
  back.post({type: 'abort', game, epoch});

  // In the lobby there is time. A page that was loaded again does not have to load everything before it has its seat.
  ready();
  rooms.detach(back);
  tick(44000);
  const again = fresh();
  for (const build of [engine, undefined, null, 5, [data('')]]) {
    again.post({...mine, type: 'resume', ticket: back.last('seat').ticket, build});
    assert(again.last('error') && !again.last('seat'), String(build));
  }
  again.post({...mine, type: 'resume', ticket: back.last('seat').ticket, build: data('')});
  assert.deepEqual([stale(a), a.last('room').players.map(p => p.ready)], [[undefined, undefined, true], [true, true, false]]);
  // One who was ready before is not any more.
  rooms.detach(b);
  const other = fresh();
  other.post({...mine, type: 'resume', ticket: b.last('seat').ticket, build: data('3')});
  assert.deepEqual([stale(a), a.last('room').players[1].ready], [[undefined, true, true], false]);
  again.post({...mine, type: 'leave'});
  assert.deepEqual(stale(a), [undefined, true]);
});

test('an older client does not hear of files, and is turned away as before', () => {
  const {team: [a], rooms, room, fresh, mine, code} = hosting(1), b = fresh(), {ticket} = a.last('seat');
  b.post({...mine, type: 'join', code, build: data('')});
  assert.equal(b.last('error').error, '游戏版本、引擎或玩法资源不一致');
  for (const message of [{type: 'build', build: room.build}, {type: 'guests', guests: [], build: room.build, config, fighter: 1}]) {
    a.events.length = 0;
    a.post(message);
    assert.equal(a.last('error').error, '当前操作不可用');
  }
  rooms.detach(a);
  const back = fresh();
  back.post({...mine, type: 'resume', ticket, build: 'b'.repeat(64)});
  assert(back.last('error') && !back.last('seat'));
  back.post({...mine, type: 'resume', ticket});
  assert.doesNotMatch(JSON.stringify(back.events), /stale|share|pass|"id"/);
});

test('the host changes the guests in the lobby, and everybody has to catch up before being ready', () => {
  const bots = [{fighter: 38, home: 'ntsd', team: 2}, {fighter: 5, team: 3}];
  const {team: [a, b, c], room, code, fresh, mine, ready} = modern(3, [], {bots: []});
  for (const p of [b, c]) assert.equal(p.last('error')?.error, undefined);
  const change = (also, p = a) => p.post({type: 'guests', guests: ['ntsd'], build: data('22222222'), config: {...config, bots}, fighter: 7, ...also});
  ready();
  change();
  for (const p of [a, b, c]) {
    const {guests, build, players, config: rules} = p.last('room');
    assert.deepEqual([guests, build, rules.bots, stale(p)], [['ntsd'], data('22222222'), bots, [undefined, true, true]]);
    assert(players.every(player => !player.ready));
  }
  const x = fresh();
  x.post({v: 1, type: 'lookup', code});
  assert.deepEqual([x.last('found').guests, x.last('found').build], [['ntsd'], data('22222222')]);
  // One of them had it loaded for the guests before. What counts is what it is, and not when it was said.
  b.post({type: 'build', build: data('11111111')});
  assert(stale(a)[1]);
  for (const p of [b, c]) p.post({type: 'build', build: data('22222222')});
  assert.deepEqual(stale(a), [undefined, undefined, undefined]);
  b.post({type: 'select', fighter: 38, home: 'ntsd', team: 1});
  c.post({type: 'select', fighter: 38, team: 4});
  a.post({type: 'select', fighter: 9, home: 'ntsd', team: 2});

  // Another order is another room, since the numbers of the guests go by it.
  change({guests: ['ver1', 'ntsd'], build: data('33333333')});
  for (const p of [b, c]) p.post({type: 'build', build: data('33333333')});
  ready();
  a.post({type: 'start'});
  assert.deepEqual([b.last('prepare').guests, b.last('prepare').slots], [['ver1', 'ntsd'],
    [9 | 2 << 16 | 2 << 25, 38 | 1 << 16 | 2 << 25, 38 | 4 << 16, 38 | 2 << 16 | 1 << 24 | 2 << 25, 5 | 3 << 16 | 1 << 24]]);
  // Not during a match.
  const before = a.events.length;
  change();
  b.post({type: 'build', build: data('')});
  assert.deepEqual([a.events.length, room.guests], [before, ['ver1', 'ntsd']]);
  const {game, epoch} = b.last('prepare');
  b.post({type: 'abort', game, epoch});

  // Without them, whoever had chosen one of their fighters gets the one that the host names. Others keep theirs.
  change({guests: [], build: data('11111111')});
  const {players, config: rules} = c.last('room');
  assert(!('guests' in c.last('room')));
  assert.deepEqual(players.map(({fighter, home, team}) => [fighter, home, team]), [[7, undefined, 2], [7, undefined, 1], [38, undefined, 4]]);
  assert.deepEqual(rules.bots, [{fighter: 7, team: 2}, {fighter: 5, team: 3}]);
  assert.doesNotMatch(JSON.stringify([c.last('room'), room.members.map(m => m.home ?? 'none')]), /ntsd|ver1/);
  // The rules come with it, and with them the teams.
  change({config: {...config, mode: 1, map: 0, bots: []}});
  assert.deepEqual(c.last('room').players.map(({team}) => team), [1, 1, 1]);
  change({config: {...config, bots: []}});
  assert.deepEqual(c.last('room').players.map(({team}) => team), [1, 2, 3]);
  // Three and six are more than there are seats.
  const {guests} = room;
  change({guests: ['ver1'], config: {...config, bots: Array(6).fill({fighter: 5, team: 1})}});
  assert.deepEqual([a.last('error').error, room.guests], ['请检查地图和电脑席位', guests]);
});

test('a change of guests with anything wrong in it changes nothing', () => {
  const {team: [a, b], rooms, room, code, fresh, mine, ready} = modern(2), good = {type: 'guests', guests: ['ver1'],
    build: data('22222222'), config: {...config, bots: []}, fighter: 7};
  ready();
  const was = JSON.stringify(a.last('room'));
  const turned = (p, message, name) => {
    p.events.length = 0;
    p.post(message);
    assert.deepEqual(p.events.map(({type}) => type), ['error'], name);
  };
  turned(b, good, 'only the host');
  for (const wrong of [{guests: undefined}, {guests: ['ver3']}, {guests: ['ver1', 'ver1']}, {guests: 'ver1'}, {guests: [null]},
    {build: undefined}, {build: 'x'}, {build: data('2').replace('aa63', 'aa64')}, {build: [data('2')]},
    {fighter: undefined}, {fighter: 0}, {fighter: 65536}, {fighter: '7'}, {config: undefined}, {config: null}, {config: []}, {config: 'x'},
    {config: {...config, bots: undefined}}, {config: {...config, bots: 5}}, {config: {...config, bots: [null]}},
    {config: {...config, bots: [{fighter: 5, team: 1, home: 'ver2'}]}}, {config: {...config, bots: [{fighter: 0, team: 1, home: 'ver1'}]}},
    {config: {...config, bots: Array(7).fill({fighter: 5, team: 1})}}, {config: {...config, delay: 9, bots: []}}]) {
    turned(a, {...good, ...wrong}, JSON.stringify(wrong));
  }
  a.post({type: 'ready', ready: true});
  assert.equal(JSON.stringify(a.last('room')), was);

  // As long as there is an older client, even one that is away, it would be left behind.
  const old = fresh(), {files, ...older} = mine;
  old.post({...older, type: 'join', code});
  for (const gone of [false, true]) {
    if (gone) rooms.detach(old);
    turned(a, good);
    assert.match(a.last('error').error, /版本较旧/);
  }
  assert.deepEqual([room.guests, room.members[2].build === room.build], [['ntsd'], true]);
  const back = fresh();
  back.post({...older, type: 'resume', ticket: old.last('seat').ticket});
  back.post({type: 'leave'});
  a.post(good);
  assert.deepEqual([room.guests, stale(b)], [['ver1'], [undefined, true]]);
});

const everything = ['vanilla', 'ntsd', 'ver1', 'ver2', 'ver3'].flatMap(edition => [edition, 'guest:' + edition]);

test('everybody hears who lends which files, and a client that does not know about it leaves no trace', () => {
  const {team: [a, b], rooms, room, code, fresh, mine, tick} = hosting(2), c = fresh(), x = fresh();
  const shares = p => p.last('room').players.map(({id, share}) => [id, share]);
  const found = () => { x.post({v: 1, type: 'lookup', code}); return x.last('found').share; };
  assert.deepEqual([shares(a), found()], [[[undefined, undefined], [undefined, undefined]], undefined]);
  for (const p of [a, b]) assert(!('pass' in p.last('seat')));
  a.post({type: 'share', share: ['ver3']});
  assert(a.last('error') && !a.last('room').players[0].share, 'without `files` there is nothing to lend');

  c.post({...mine, type: 'join', code, files: 1, share: ['ver3', 'guest:ntsd']});
  assert.deepEqual(shares(a), [[undefined, undefined], [undefined, undefined], [3, ['ver3', 'guest:ntsd']]]);
  assert.deepEqual(found(), ['ver3', 'guest:ntsd']);
  for (const [share, heard] of [[['ntsd'], ['ntsd']], [everything, everything], [[], undefined], [undefined, undefined],
    [['ver3', 'ver3'], undefined], [['ver3', 'ver4'], undefined], [['guest:guest:ntsd'], undefined], ['ver3', undefined],
    [{length: 1, 0: 'ver3'}, undefined], [[null], undefined], [1, undefined]]) {
    c.post({type: 'share', share: ['ver1']});
    c.post({type: 'share', share});
    assert.deepEqual([shares(b)[2], found()], [[3, heard], heard], JSON.stringify(share));
  }
  assert.equal(c.last('error'), undefined);

  // Somebody who is away cannot give anything. The number is that of a person and not of a seat.
  c.post({type: 'share', share: ['ver1']});
  const d = fresh();
  d.post({...mine, type: 'join', code, files: 1, share: ['ver1', 'ver2']});
  assert.deepEqual(found(), ['ver1', 'ver2']);
  rooms.detach(d);
  assert.deepEqual([found(), shares(a)[3]], [['ver1'], [4, ['ver1', 'ver2']]]);
  b.post({type: 'leave'});
  assert.deepEqual(shares(a).map(([id]) => id), [undefined, 3, 4]);
  tick(46000);
  const e = fresh();
  e.post({...mine, type: 'join', code, files: 1});
  assert.deepEqual(shares(a), [[undefined, undefined], [3, ['ver1']], [5, undefined]]);
  assert.equal(room.members.length, 3);
});

test('a page hears what others lend only after the match, and the way back tells it anew', () => {
  const {team: [a, b], rooms, fresh, mine, ready} = hosting(2, ['ntsd'], {}, {files: 1, share: ['ver3']});
  ready();
  a.post({type: 'start'});
  const before = a.events.length, {game, epoch} = a.last('prepare');
  b.post({type: 'share', share: ['ver3', 'ntsd']});
  assert.equal(a.events.length, before);
  a.post({type: 'abort', game, epoch});
  assert.deepEqual(a.last('room').players[1].share, ['ver3', 'ntsd']);
  rooms.detach(b);
  const back = fresh();
  back.post({...mine, type: 'resume', ticket: b.last('seat').ticket, files: 1, share: ['ver1']});
  assert.deepEqual(a.last('room').players[1].share, ['ver1']);
});

test('a pass belongs to a seat, whatever happens to the line', () => {
  const {team: [a, b], rooms, fresh, mine, tick} = hosting(2, ['ntsd'], {}, {files: 1});
  const {pass, ticket} = b.last('seat');
  assert.match(pass, /^[\w-]{32}$/);
  assert.notEqual(pass, a.last('seat').pass);
  assert.doesNotMatch(JSON.stringify([a.events, b.events.slice(1)]), new RegExp(pass), 'only the owner hears it');
  const member = rooms.passes.get(pass);
  rooms.detach(b);
  const back = fresh();
  back.post({...mine, type: 'resume', ticket, files: 1});
  assert.equal(back.last('seat').pass, pass);
  assert.equal(rooms.passes.get(pass), member);
  rooms.detach(back);
  tick(46000);
  assert.deepEqual([...rooms.passes.keys()], [a.last('seat').pass]);
  a.post({type: 'leave'});
  assert.equal(rooms.passes.size, 0);
});

test('a relay that passes no files on treats everybody like an older client', () => {
  const rooms = new Rooms({files: false}), events = [], a = {send: m => events.push(m)};
  rooms.receive(a, {...base, type: 'create', config, files: 1, share: ['vanilla']});
  assert.deepEqual(Object.keys(events[0]), ['type', 'ticket', 'code', 'rev']);
  assert.doesNotMatch(JSON.stringify(events[1]), /share|"id"/);
  assert.equal(rooms.passes.size, 0);
});

test('over UDP a room does not say who lends what or what data it has, and everybody else hears it', {timeout: 10000}, async t => {
  const s = await listen({port: 0, tcpPort: 0, udpPort: 0});
  t.after(s.close);
  const mine = {...base, name: '霧'.repeat(16), files: 1, share: everything};
  const team = await Promise.all(['ws', 'http', 'tcp', 'udp'].map((k, i) => client(t, k, [s.port, s.port, s.tcpPort, s.udpPort][i])));
  team[0].send({...mine, type: 'create', config});
  const {code} = await team[0].get('seat');
  for (const c of team.slice(1)) {
    c.send({...mine, type: 'join', code});
    assert((await c.get('seat')).pass);
  }
  for (const [i, c] of team.entries()) {
    let room;
    do room = await c.get('room'); while (room.players.length < 4);
    assert.deepEqual(room.players.map(({share}) => share), Array(4).fill(i === 3 ? undefined : everything));
    assert.deepEqual([room.build, 'build' in room], i === 3 ? [undefined, false] : [base.build, true]);
    assert.deepEqual(room.players.map(({id}) => id), [1, 2, 3, 4]);
  }
});

test('a full room with guests fits into one packet over UDP', () => {
  // Ordered gives a line up that would have to carry more.
  const size = data => Buffer.byteLength(JSON.stringify({id: 'x'.repeat(24), seq: 99999, data}));
  const largest = (name, guests, people, computers) => {
    const {team, room, mine, fresh, ready} = hosting(1, guests, {map: 999, hp: 5000, auto: true, rollback: true});
    room.ids = 9999;
    while (team.length < people) {
      team.push(fresh());
      team.at(-1).channel = {}; // This is how the relay knows who is there over UDP.
      team.at(-1).post({...mine, type: 'join', code: room.code, name, fighter: 65535, home: guests[0], rb: 255, rtc: 255,
        files: 1, share: everything});
    }
    team[0].channel = {};
    Object.assign(room.members[0], {files: 1, id: 9999, share: everything});
    room.members[0].name = room.members[1].name;
    team[0].post({type: 'select', fighter: 65535, home: guests[0], team: 1});
    for (const p of team.slice(1)) p.post({type: 'select', fighter: 65535, home: guests[0], team: 4});
    room.members[0].rb = room.members[0].rtc = 255;
    room.config.bots = Array.from({length: computers}, () => ({fighter: 65535, home: guests[0], team: 4}));
    ready();
    team[0].post({type: 'start'});
    // Somebody who has to get files first. Nobody starts with all of them, so this is not the same moment as the rest.
    const waiting = {...team[0].last('room'), players: team[0].last('room').players.map(p => ({...p, stale: true}))};
    const told = team.flatMap(p => [p.last('room'), waiting, {...p.last('prepare'), epoch: 99999, seed: 0x7fffffff, frame: 216000}]);
    assert.equal(told[0].players.length + told[0].config.bots.length, people + computers);
    assert(told[2].slots.every(slot => slot >>> 25 === 1) && told[2].slots.length === people + computers);
    return Math.max(...told.map(size));
  };
  // Eight seats is all there are.
  for (const [people, computers] of [[4, 4], [2, 6]]) {
    for (const name of ['霧'.repeat(16), '"'.repeat(16), '🥷'.repeat(8), '\ud800'.repeat(16)]) {
      for (const guests of [['ntsd'], ['vanilla', 'ntsd', 'ver1', 'ver2']]) {
        const bytes = largest(name, guests, people, computers);
        assert(bytes <= MAX_DATAGRAM, `${JSON.stringify(name)}, ${guests}, ${people} + ${computers}: ${bytes}`);
      }
    }
  }
});
