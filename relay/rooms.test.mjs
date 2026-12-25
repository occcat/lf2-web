import test from 'node:test';
import assert from 'node:assert/strict';
import {once, EventEmitter} from 'node:events';
import {WebSocket} from 'ws';
import {listen} from './server.mjs';
import {openLink} from './link.mjs';
import {Rooms} from './rooms.mjs';
import {Ordered} from './ordered.mjs';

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
  return {rooms, team, room, code, fresh, start, tick: ms => { time += ms; rooms.tick(); }};
}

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

test('different round trips keep the input stream ordered through checkpoint barriers', () => {
  for (const rtt of [20, 50, 100, 150, 250]) {
    const {team, start, room, tick} = players(2);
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
    let seen = 0;
    while (seen < 180 && ++time < 12000) {
      for (const job of queue.get(time) || []) job();
      tick(1);
      if (room.game.n === seen) continue;
      const frame = ++seen;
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
