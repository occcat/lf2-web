import { randomBytes, randomInt } from 'node:crypto';

export const PROTOCOL = 1;
// What the relay can do beyond that, for clients that behave differently with an older one. 2: a check does not hold the
// match up, and a result may come from a client that plays the frames later than it receives them. 3: rollback matches.
// 4: fighters of other editions. 5: a rollback match goes on while somebody is away, and clients can find a direct way to
// each other. 6: players get files from each other, and the guests of a room can change.
const REVISION = 6;
const editions = new Set(['vanilla', 'ntsd', 'ver1', 'ver2', 'ver3']);
const matchTypes = new Set(['input', 'check', 'finish', 'replay', 'abort', 'dgram', 'desync', 'signal']);
const token = () => randomBytes(24).toString('base64url');
const integer = (n, lo, hi) => Number.isInteger(n) && n >= lo && n <= hi;
const uint = n => integer(n, 0, 0xffffffff);
// What can be lent: all files of an edition, or only those that it needs as a guest.
export const loans = new Set([...editions].flatMap(edition => [edition, 'guest:' + edition]));
const lending = share => Array.isArray(share) && new Set(share).size === share.length && share.every(of => loans.has(of)) ?
  share : [];
// Whoever has all of an edition also has what it needs as a guest.
export const lends = ({share}, of) => share.includes(of) || of.startsWith('guest:') && share.includes(of.slice(6));
// What a client says it can do, each as the version of the rules for it, or 0 if it cannot: play on its own and correct
// itself, send to others directly, keep a rollback match in memory when its line is lost, to go on with it later, and get
// files from others in the room. Then it also says which ones it lends.
const version = n => integer(n, 1, 255) ? n : 0;
const abilities = ({rb, rtc, hold, files, share}) => ({rb: version(rb), rtc: version(rtc), hold: version(hold),
  files: version(files), share: version(files) ? lending(share) : []});
const input = n => integer(n, 0, 254) && !(n & 1);
// Who plays: the number of a fighter in the edition it comes from. `home` names that edition if it is not the one of the
// room but one of its guests. Which fighters there are only the clients know.
const validFighter = ({fighter, home}, guests) => integer(fighter, 1, 65535) && (home === undefined || guests.includes(home));
const cast = ({fighter, home}) => ({fighter, ...(home && {home})});
// The guests of a room: the other editions whose fighters play along, in the order in which everybody loads them.
const validGuests = (guests, edition) => Array.isArray(guests) && new Set(guests).size === guests.length &&
  guests.every(guest => editions.has(guest) && guest !== edition);
// Rooms without guests say nothing about them, as before there were any.
const company = ({guests}) => guests.length ? {guests} : {};
const validName = s => typeof s === 'string' && s.trim().length && s.length <= 16 && !/[\x00-\x1f\x7f]/.test(s);
const validBuild = s => typeof s === 'string' && /^[a-f0-9]{64}$/.test(s);
// The first letters stand for the rules, the edition and the engine, and the others for the data. No files make up for a
// difference in the first ones.
const related = (a, b) => a.slice(0, 12) === b.slice(0, 12);
const reject = (peer, error) => peer.send({type: 'error', error});
const everyone = (room, message) => room.members.forEach(p => p.peer?.send(message));
function publish(room) {
  const news = room.news = {
    type: 'room', code: room.code, edition: room.edition, build: room.build, ...company(room), config: room.config,
    phase: room.phase, players: room.members.map(m => ({name: m.name, team: m.team, ...cast(m), ready: m.ready,
      connected: !!m.peer, ...(m.rb && {rb: m.rb}), ...(m.rtc && {rtc: m.rtc}), ...(m.files && {id: m.id}),
      ...(m.share.length && {share: m.share}), ...(m.build !== room.build && {stale: true})})),
  };
  // What everybody lends would not fit in a packet, and `build` hardly. Whoever is there over UDP has no way to get files
  // anyway.
  const {build, ...short} = {...news, players: news.players.map(({share, ...player}) => player)};
  // A line can turn out to be dead when it is written to. By then everybody has been told, and this is old.
  room.members.forEach((member, slot) => {
    if (room.news === news) member.peer?.send({...(member.peer.channel ? short : news), slot});
  });
}
// Gives a room other rules. Everybody has to look at them before being ready.
function rule(room, config) {
  for (const [i, m] of room.members.entries()) {
    m.ready = false;
    if (config.mode) m.team = 1;
    else if (room.config.mode) m.team = i + 1;
  }
  room.config = config;
}
const go = g => ({type: 'go', game: g.id, epoch: g.epoch, frame: g.n});

// In milliseconds: how long a frame lasts, and how often server.mjs calls `tick`.
const FRAME = 33, TICK = 6;
// In frames: how often everybody's state is compared during a match, and how far a client may be behind the frames it
// has received, on top of the input it has sent ahead, when it tells the result.
const AUDIT = 60, BEHIND = 16;
// How long a match waits for somebody who is silent, and how long a rollback match may take, in milliseconds.
const SILENCE = 20000, LONGEST = 2 * 60 * 60 * 1000;
// A datagram that is passed on, in base64. Its content is up to the clients. These letters take one byte each in JSON.
const DATAGRAM = /^[\w+/=-]{1,400}$/;
// The same for what two clients tell each other to find a direct way. It fits in a packet as well.
const SIGNAL = /^[\w+/=-]{1,900}$/;
// How many bytes of datagrams go into one message over UDP, where it has to fit in a packet with all that is around them.
const PACKET = 1050;
function packets(data) {
  const parts = [[]];
  let size = 0;
  for (const d of data) {
    size += d.length + 3; // Two quotes and a comma.
    if (size > PACKET) {
      parts.push([]);
      size = d.length + 3;
    }
    parts.at(-1).push(d);
  }
  return parts;
}

// The health that the fighters of a versus match can start with. The first is what a client
// means that does not name any, because it is older than the choice.
const HEALTH = [500, 1000, 2000, 5000];

function configuration(value, guests) {
  if (!value || !integer(value.mode, 0, 2) || !integer(value.difficulty, -1, 2) ||
      !integer(value.map, 0, 999) || !integer(value.delay, 1, 8) ||
      (value.mode === 2 && value.map !== 50) || !Array.isArray(value.bots) || value.bots.length > 6) return;
  const hp = value.hp ?? HEALTH[0], auto = value.auto ?? false, rollback = value.rollback ?? false;
  if (!HEALTH.includes(hp) || typeof auto !== 'boolean' || typeof rollback !== 'boolean') return;
  const bots = [];
  for (const bot of value.bots) {
    if (!bot || !validFighter(bot, guests) || !integer(bot.team, 1, 4)) return;
    bots.push({...cast(bot), team: value.mode ? 1 : bot.team});
  }
  return {mode: value.mode, map: value.map, difficulty: value.difficulty, delay: value.delay, auto, hp, bots,
    ...(rollback && {rollback})};
}

// The input buffer in frames that the slowest player needs, with some time to spare. Clients that are older than this
// do not tell their round trip. If nobody does, the buffer stays as it is.
function buffer(room) {
  const known = room.members.map(m => m.rtt).filter(rtt => rtt !== undefined);
  if (!known.length) return room.config.delay;
  return Math.min(8, Math.max(2, Math.ceil((Math.max(...known) + 15) / FRAME)));
}

// `from` is the seat of whoever gave the match up by going away, so that the others can be told who it was.
function reset(room, reason, result, from) {
  // For somebody who is away and still has the match in memory.
  if (room.game) room.past = {id: room.game.id, reason, result, from};
  room.game = null;
  room.phase = 'lobby';
  for (const member of room.members) member.ready = false;
  everyone(room, {type: 'ended', reason, result, from});
  publish(room);
}

const diverged = (room, frame) => reset(room, `第 ` + frame + ' 帧状态不一致，本局已停止');
const LOST = '有玩家断线，本局已结束';

// The relay owns the input timeline, except in a rollback match, where every client has its own. World state and game
// assets stay on the clients.
export class Rooms {
  rooms = new Map();
  tickets = new Map();
  spares = new Map(); // Tickets that have been replaced but are still good for a while, see seat().
  passes = new Map(); // Whoever shows one may get files from the others in the room, see files.mjs.
  stun = 0; // The port at which clients learn their own address, see server.mjs.
  constructor({now = Date.now, grace = 45000, maxRooms = 128, maxFrames = 216000, files = true} = {}) {
    this.now = now;
    this.files = files;
    this.grace = grace;
    this.maxRooms = maxRooms;
    this.maxFrames = maxFrames;
  }

  // Where no files are passed on, everybody is like a client that does not know about it.
  abilities(msg) {
    return abilities(this.files ? msg : {...msg, files: 0});
  }

  // Whether somebody with this `build` can have a seat. Whoever can get files may do so after sitting down.
  fits(room, {build, files}) {
    return build === room.build || validBuild(build) && related(build, room.build) && !!this.abilities({files}).files;
  }

  detach(peer) {
    const p = peer.member;
    if (!p || p.peer !== peer) return;
    peer.member = null;
    p.peer = null;
    p.until = this.now() + this.grace;
    const room = p.room;
    // The relay has no record of a rollback match from which a client could catch up. It takes one that has kept the match.
    if (room.game?.rollback && !p.hold) return reset(room, LOST);
    if (room.game && !room.game.rollback) room.phase = 'waiting';
    publish(room);
  }

  remove(p) {
    const room = p.room;
    this.tickets.delete(p.ticket);
    this.spares.delete(p.spare);
    this.passes.delete(p.pass);
    if (p.peer) {
      p.peer.member = null;
      p.peer.send({type: 'left'});
    }
    room.members.splice(room.members.indexOf(p), 1);
    if (!room.members.length) return void this.rooms.delete(room.code);
    reset(room, '玩家已离开，重新准备后可开局');
  }

  // `used` is the ticket of somebody who comes back, and `game` the rollback match that the client still has in memory.
  seat(peer, p, used, game) {
    const {room} = p;
    // A reconnect always rotates the private credential, including on a stale socket.
    this.tickets.delete(p.ticket);
    if (p.peer) {
      // The line had broken without the relay noticing.
      p.peer.member = null;
      p.peer.send({type: 'left'});
      p.peer = null;
    }
    // Whoever comes back without the match cannot go on with it, so it ends for the others as well.
    if (room.game?.rollback && room.game.id !== game) reset(room, LOST);
    p.ticket = token();
    this.tickets.set(p.ticket, p);
    // The line can break again before the new ticket has arrived. Then the client only has the one that it has just used.
    this.spares.delete(p.spare);
    p.spare = used;
    if (used) this.spares.set(used, {member: p, until: this.now() + this.grace});
    p.peer = peer;
    peer.member = p;
    // It stays the same for as long as there is the seat. What is being fetched goes on while the line is made anew.
    if (p.files) this.passes.set(p.pass ??= token(), p);
    peer.send({type: 'seat', ticket: p.ticket, code: room.code, rev: REVISION, ...(this.stun && {stun: this.stun}),
      ...(p.files && {pass: p.pass})});
    const g = room.game;
    if (g && !g.rollback && room.members.every(m => m.peer)) return this.prepare(room);
    if (g?.rollback) g.resumed = this.now();
    else if (!g && game && room.past?.id === game) {
      // It ended in the meantime.
      const {reason, result, from} = room.past;
      peer.send({type: 'ended', reason, result, from});
    }
    publish(room);
    // Perhaps the match began while this player was away. Whoever has begun already pays no attention.
    if (g?.rollback && room.phase === 'playing') peer.send(go(g));
  }

  prepare(room) {
    const g = room.game;
    // A fresh epoch fences off inputs sent before a disconnection or pause.
    g.epoch++;
    g.pending = new Map();
    g.replayed = new Map();
    // Nobody plays on before everybody has the same state. A comparison that was under way is of no use any more.
    g.barrier = {frame: g.n, votes: new Map()};
    g.audit = null;
    g.activity = this.now();
    room.phase = 'sync';
    publish(room);
    const message = {type: 'prepare', epoch: g.epoch, game: g.id, seed: g.seed,
      frame: g.n, ...company(room), config: room.config, slots: g.slots, ...(g.rollback && {rollback: g.rollback})};
    // A line that turns out to be dead can end a rollback match at once. Nobody may be told to start it after that.
    room.members.forEach((member, slot) => { if (room.game === g) member.peer?.send({...message, slot}); });
  }

  // Two things are voted on. The `barrier` holds the match up: at the start, after a reconnection, and for the result.
  // The `audit` compares the states every so often while the match goes on.
  vote(room, p, msg) {
    const g = room.game;
    if (!uint(msg.hash) || room.phase === 'waiting') return;
    if (msg.type === 'finish') {
      // Several future inputs may already be in flight when the result is drawn.
      if (room.phase !== 'playing' || !integer(msg.result, -1, 4) ||
          !integer(msg.frame, Math.max(1, g.n - room.config.delay - BEHIND), g.n)) return;
      if (!g.barrier) {
        // Whoever sees the end on the frame of an audit sends the result instead of a check. Others who have checked
        // that frame do not agree that it is over, so their votes count here.
        const same = g.audit?.frame === msg.frame;
        g.barrier = same ? g.audit : {frame: msg.frame, votes: new Map()};
        if (same) g.audit = null;
      }
    }
    const poll = msg.type === 'check' && g.audit?.frame === msg.frame ? g.audit : g.barrier;
    // Without a poll there is nothing to vote on, whatever frame the message names or fails to name.
    if (!poll || poll.frame !== msg.frame || poll.votes.has(p)) return;
    const vote = {hash: msg.hash, result: msg.type === 'finish' ? msg.result : null};
    poll.votes.set(p, vote);
    if (poll.votes.size < room.members.length) return;
    for (const v of poll.votes.values()) {
      if (v.hash !== vote.hash || v.result !== vote.result) {
        return diverged(room, poll.frame);
      }
    }
    if (poll === g.audit) {
      g.audit = null;
      return this.advance(room); // The next audit may have been waiting for this one.
    }
    if (vote.result !== null) return reset(room, '对局结束', vote.result);
    g.barrier = null;
    g.activity = this.now();
    if (room.phase === 'sync') {
      room.phase = 'playing';
      if (g.rollback) {
        g.began = this.now();
        g.heard = new Map(room.members.map(m => [m, g.began]));
      }
      publish(room);
      everyone(room, go(g));
    }
    g.next = this.now() + FRAME;
  }

  receive(peer, msg) {
    if (!msg || typeof msg.type !== 'string') return reject(peer, '无效消息');
    const p = peer.member;
    if (msg.type === 'ping') {
      const pong = {type: 'pong', time: uint(msg.time) ? msg.time : 0};
      if (p) {
        // Goes back with the pong only. A page draws the whole room anew for every `room`.
        if (integer(msg.rtt, 0, 9999)) p.rtt = msg.rtt;
        pong.rtts = p.room.members.map(m => m.rtt ?? null);
      }
      return peer.send(pong);
    }
    if (!p) {
      if (msg.v !== PROTOCOL) return reject(peer, '联机协议不匹配，请更新游戏');
      if (msg.type === 'resume') {
        const spare = this.spares.get(msg.ticket);
        const old = this.tickets.get(msg.ticket) ?? (spare?.until > this.now() ? spare.member : null);
        // A match goes on at once, so there is no time to get anything.
        if (!old || (!old.peer && old.until <= this.now()) || !this.fits(old.room, msg) ||
          old.room.game && msg.build !== old.room.build)
          return reject(peer, '房间已过期，或当前游戏版本不一致');
        Object.assign(old, this.abilities(msg), {build: msg.build});
        if (old.build !== old.room.build) old.ready = false;
        return this.seat(peer, old, msg.ticket, msg.game);
      }
      let room = this.rooms.get(msg.code);
      if (msg.type === 'lookup') {
        if (!room) return reject(peer, '找不到这个房间');
        // Whoever is about to join can see whether there is anything to fetch, and whether anybody has it.
        const share = [...new Set(room.members.flatMap(m => m.peer ? m.share : []))];
        return peer.send({type: 'found', edition: room.edition, code: room.code, ...company(room), build: room.build,
          ...(share.length && {share})});
      }
      const creating = msg.type === 'create';
      // Where there is no room, that is what the player has to hear, and not that it has no such guest.
      const guests = creating ? msg.guests ?? [] : room ? room.guests : [msg.home];
      if (!validName(msg.name) || !validBuild(msg.build) || !editions.has(msg.edition) ||
          creating && !validGuests(guests, msg.edition) || !validFighter(msg, guests))
        return reject(peer, '请检查昵称、角色和版本');
      if (creating) {
        const config = configuration(msg.config, guests);
        if (!config) return reject(peer, '房间规则无效');
        if (this.rooms.size >= this.maxRooms) return reject(peer, '房间已满，请稍后重试');
        let code;
        do code = String(randomInt(100000, 1000000)); while (this.rooms.has(code));
        // `build` covers the data of the guests as well, so the two only change together.
        room = {code, config, guests, build: msg.build, edition: msg.edition, phase: 'lobby', members: [], ids: 0,
          game: null};
        this.rooms.set(code, room);
      } else if (msg.type !== 'join' || !room) return reject(peer, '找不到这个房间');
      if (!this.fits(room, msg) || msg.edition !== room.edition) return reject(peer, '游戏版本、引擎或玩法资源不一致');
      if (room.game) return reject(peer, '房间正在对局中');
      if (room.members.length >= 4 || room.members.length + room.config.bots.length >= 8)
        return reject(peer, '房间没有空位');
      // Half of a character that takes two would go out as six letters, and sixteen of them would not fit in a packet.
      const member = {room, name: msg.name.trim().toWellFormed(), ...cast(msg), ready: false, build: msg.build,
        ...this.abilities(msg),
        id: ++room.ids, // Unlike the seat it never changes, and nobody else gets it.
        team: room.config.mode ? 1 : room.members.length + 1};
      for (const m of room.members) m.ready = false;
      room.members.push(member);
      return this.seat(peer, member);
    }

    const room = p.room;
    const host = room.members[0] === p;
    if (msg.type === 'leave') return this.remove(p);
    if (msg.type === 'share' && p.files) {
      // Files may arrive during a match. A page draws the whole room anew for every `room`, so that has time until the end.
      p.share = lending(msg.share);
      return room.game ? undefined : publish(room);
    }
    if (msg.type === 'signal' && msg.game === undefined) return this.signal(room, p, msg);
    if (!room.game) {
      // Sent before the news that the match is over. An error would replace the reason on the player's screen.
      if (matchTypes.has(msg.type)) return;
      if (msg.type === 'select') {
        if (!integer(msg.team, 1, 4) || !validFighter(msg, room.guests)) return reject(peer, '选角或队伍无效');
        p.fighter = msg.fighter;
        p.home = msg.home;
        p.team = room.config.mode ? 1 : msg.team;
        p.ready = false;
      } else if (msg.type === 'ready') {
        // The guests may have changed while this was on its way, so it is not worth an error.
        p.ready = msg.ready === true && p.build === room.build;
      } else if (msg.type === 'build' && p.files) {
        if (!validBuild(msg.build) || !related(msg.build, room.build)) return reject(peer, '游戏版本、引擎或玩法资源不一致');
        p.build = msg.build;
        if (p.build !== room.build) p.ready = false;
      } else if (msg.type === 'guests' && host && p.files) {
        if (!room.members.every(m => m.files)) return reject(peer, '有人的游戏版本较旧，不能在准备区更换客方');
        const {guests, build, config: rules, fighter} = msg;
        if (!validGuests(guests, room.edition) || !validBuild(build) || !related(build, room.build) ||
          !validFighter({fighter}, [])) return reject(peer, '房间规则无效');
        // Those who have chosen somebody from an edition that is no longer a guest get the fighter that the host names.
        const settle = who => room.guests.includes(who?.home) && !guests.includes(who.home) ?
          {...who, fighter, home: undefined} : who;
        const bots = Array.isArray(rules?.bots) ? rules.bots.map(settle) : undefined;
        const config = configuration({...rules, bots}, guests);
        if (!config || room.members.length + config.bots.length > 8) return reject(peer, '请检查地图和电脑席位');
        for (const m of room.members) Object.assign(m, settle({fighter: m.fighter, home: m.home}));
        Object.assign(room, {guests, build});
        p.build = build;
        rule(room, config);
      } else if (msg.type === 'config' && host) {
        const config = configuration(msg.config, room.guests);
        if (!config || room.members.length + config.bots.length > 8) return reject(peer, '请检查地图和电脑席位');
        rule(room, config);
      } else if (msg.type === 'start' && host) {
        if (room.members.length < 2 || !room.members.every(m => m.peer && m.ready))
          return reject(peer, '至少需要两名玩家，且所有人都要准备');
        const seats = [...room.members, ...room.config.bots];
        if (!room.config.mode && new Set(seats.map(s => s.team)).size < 2) return reject(peer, '对战至少需要两支队伍');
        // Everybody has to correct the same way. If somebody cannot, the relay sets the pace for all.
        const alike = room.members.every(m => m.rb === p.rb);
        const rollback = room.config.rollback && !room.config.mode && alike ? p.rb : 0;
        if (room.config.auto && !rollback) room.config = {...room.config, delay: buffer(room)};
        // The engine reads a seat as one number, from the right: the fighter (16 bits), the team (8), whether a computer
        // plays (1), and where the fighter comes from (3). There 0 stands for the edition of the room and n for guests[n - 1].
        const slots = seats.map((s, i) => s.fighter | s.team << 16 | (i >= room.members.length ? 1 << 24 : 0) |
          room.guests.indexOf(s.home) + 1 << 25);
        room.game = {id: token().slice(0, 12), seed: randomInt(1, 0x7fffffff), slots, rollback,
          n: 0, epoch: 0, history: rollback ? null : Buffer.alloc(4 * this.maxFrames)};
        return this.prepare(room);
      } else return reject(peer, '当前操作不可用');
      return publish(room);
    }

    const g = room.game;
    if (msg.game !== g.id || msg.epoch !== g.epoch) return;
    // A page that is closed or loaded again says so. Its seat stays, it is the match that it cannot come back to. The
    // words are those of any cancelled match, for the clients that do not know about the seat.
    if (msg.type === 'abort')
      return reset(room, '本局已取消，回到准备区', undefined, msg.away === true ? room.members.indexOf(p) : undefined);
    if (g.rollback) return this.apart(room, p, msg);
    if (msg.type === 'replay' && room.phase === 'sync' && integer(msg.from, 1, g.n)) {
      const to = Math.min(g.n, msg.from + (peer.channel ? 180 : 2048) - 1);
      if (msg.from > (g.replayed.get(p) || 0)) {
        g.activity = this.now();
        g.replayed.set(p, msg.from);
      }
      return peer.send({type: 'history', game: g.id, epoch: g.epoch, from: msg.from,
        data: g.history.subarray(4 * (msg.from - 1), 4 * to).toString('base64')});
    }
    if (msg.type === 'check' || msg.type === 'finish') return this.vote(room, p, msg);
    if (room.phase !== 'playing' || msg.type !== 'input') return;
    if (!integer(msg.frame, g.n + 1, g.n + room.config.delay) || !input(msg.keys)) return;
    const values = g.pending.get(msg.frame) ?? new Map();
    if (!values.has(p)) values.set(p, msg.keys);
    g.pending.set(msg.frame, values);
    this.advance(room);
  }

  // In a rollback match nobody waits for the input of the others, and the relay has no part in it.
  apart(room, p, msg) {
    if (msg.type === 'check') this.vote(room, p, msg); // There is only the start to vote on.
    else if (msg.type === 'dgram') this.forward(room, p, msg.out);
    else if (msg.type === 'signal') this.signal(room, p, msg);
    else if (msg.type === 'finish') this.finish(room, p, msg);
    else if (msg.type === 'desync' && uint(msg.frame)) diverged(room, msg.frame);
  }

  // Everybody tells the result once they know the input of all others up to there. Until then datagrams still pass.
  finish(room, p, {frame, hash, result}) {
    const g = room.game;
    if (room.phase !== 'playing' || !integer(frame, 1, this.maxFrames) || !uint(hash) || !integer(result, -1, 4)) return;
    g.result ??= {since: this.now(), votes: new Map()};
    const {votes} = g.result;
    if (!votes.has(p)) votes.set(p, {frame, hash, result});
    if (votes.size < room.members.length) return;
    const all = [...votes.values()];
    if (all.every(v => v.frame === frame && v.hash === hash && v.result === result)) reset(room, '对局结束', result);
    else diverged(room, Math.min(...all.map(v => v.frame)));
  }

  // `out` lists pairs of a seat and a datagram. All for the same seat go out together.
  forward(room, p, out) {
    const {members, game: g} = room, from = members.indexOf(p);
    if (!Array.isArray(out) || !integer(out.length, 1, 16)) return;
    const parts = members.map(() => []);
    for (const item of out) {
      if (!Array.isArray(item) || item.length !== 2) return;
      const [to, data] = item;
      if (!integer(to, 0, members.length - 1) || to === from || typeof data !== 'string' || !DATAGRAM.test(data)) return;
      parts[to].push(data);
    }
    g.heard?.set(p, this.now());
    for (const [to, all] of parts.entries()) {
      const {peer} = members[to];
      // What piles up for a slow line would cost the seat in the end. Clients send again what has not arrived.
      if (!peer || !all.length || peer.behind?.()) continue;
      for (const data of peer.channel ? packets(all) : [all]) peer.send({type: 'dgram', game: g.id, epoch: g.epoch, from, data});
    }
  }

  // Helps two clients to find a direct way to each other. It may be lost like a datagram, so clients have to ask again.
  // Unlike a datagram it does not tell that somebody is playing.
  signal(room, p, {game, to, data}) {
    // One that names no match is about files. In the lobby somebody may get another seat at any moment, so there the number
    // of the player counts.
    const {members} = room, g = game === undefined ? null : room.game;
    const name = m => g ? members.indexOf(m) : m.files ? m.id : -1;
    const other = members.find(m => name(m) === to), from = name(p);
    if (!other || other === p || to < 0 || from < 0 || typeof data !== 'string' || !SIGNAL.test(data)) return;
    const {peer, rtc} = other;
    if (!p.rtc || rtc !== p.rtc || !peer || peer.behind?.()) return;
    peer.send({type: 'signal', ...(g && {game: g.id, epoch: g.epoch}), from, data});
  }

  // Sends the next frame if it is due and everybody's input for it is here.
  advance(room) {
    const g = room.game, now = this.now();
    if (room.phase !== 'playing' || g.barrier || now < g.next) return;
    const values = g.pending.get(g.n + 1);
    if (values?.size !== room.members.length) return;
    if (g.n >= this.maxFrames) return reset(room, '达到本局时长上限');
    const audit = (g.n + 1) % AUDIT === 0;
    if (audit && g.audit) return; // Somebody has not even checked the last one.
    const keys = room.members.map(p => values.get(p));
    g.history.set(keys, g.n * 4);
    g.pending.delete(++g.n);
    g.activity = now;
    // The time lost while an input was missing is not made up for: a burst of frames looks worse than the pause.
    // Only what the timer adds to every frame is, or else the whole match would run slow.
    g.next = now + FRAME - Math.min(now - g.next, TICK);
    if (audit) g.audit = {frame: g.n, votes: new Map()};
    everyone(room, {type: 'frame', frame: g.n, keys, epoch: g.epoch, game: g.id});
  }

  tick() {
    const now = this.now();
    for (const room of this.rooms.values()) {
      for (const p of [...room.members]) if (!p.peer && now >= p.until) this.remove(p);
      const g = room.game;
      if (!g || room.phase === 'waiting') continue;
      // While somebody is away from a rollback match, nobody runs out of time. Then everybody has all of it again.
      if (g.rollback && room.members.some(m => !m.peer)) g.resumed = now;
      // A frame tells that everybody is there. In a rollback match everybody has to be heard of. Whoever is done may be
      // silent, and the others have to be done soon.
      const active = Math.max(g.resumed ?? 0, g.result?.since ?? (g.heard ? Math.min(...g.heard.values()) : g.activity));
      if (now - active > (room.phase === 'sync' ? 90000 : SILENCE)) {
        reset(room, '等待玩家超时，请重新准备');
        continue;
      }
      if (!g.rollback) this.advance(room);
      else if (now - g.began > LONGEST) reset(room, '达到本局时长上限');
    }
  }
}
