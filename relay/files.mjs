import {randomBytes} from 'node:crypto';
import {lends, loans} from './rooms.mjs';

// Passes files on between people in the same room, see docs/online.md. Nothing is looked at, and nothing is kept: what one
// of them sends goes on to the other as fast as that one takes it.

const KB = 1024, MB = 1024 * KB, HOUR = 60 * 60 * 1000;
export const LIMITS = {
  // In bytes a second: a room, a room with a match, where the input has to get through as well, and all rooms together. This
  // is for a server with a line of 4 Mbps, and leaves half of it to the matches.
  rate: 256 * KB, playing: 96 * KB, total: 256 * KB,
  // In bytes: a room in an hour and all rooms together in a day, where 0 is no limit. Then one answer, and what an answer
  // counts at least.
  hour: 500 * MB, day: 0, most: 8 * MB, least: 64 * KB,
  // How many answers can be on their way at once in a room and in all rooms, and how many one player can ask for. One of
  // those is on its way, and the others wait.
  room: 2, all: 8, each: 4,
  // In milliseconds: the wait for a turn, for somebody to ask what to give, for the first byte of it after that, and for
  // all of this together. Then how long nothing may move.
  queue: 25000, list: 5000, begin: 10000, answer: 50000, stall: 10000,
  // For so long somebody who did not ask what to give is only asked again if there is nobody else.
  deaf: 5 * 60 * 1000,
};
// What can be changed from outside, and in which unit.
const SETTINGS = {FILES_RATE: ['rate', KB], FILES_RATE_PLAYING: ['playing', KB], FILES_RATE_ALL: ['total', KB],
  FILES_PER_HOUR: ['hour', MB], FILES_PER_DAY: ['day', MB]};
export function settings(env) {
  if (env.FILES === '0') return false;
  const limits = {};
  for (const [name, [limit, unit]] of Object.entries(SETTINGS)) {
    if (!env[name]) continue;
    const value = Number(env[name]), none = value === 0 && unit === MB;
    if (!none && !(value > 0 && value < Infinity)) throw new Error(name + ' has to be a number above 0');
    limits[limit] = value * unit;
  }
  return limits;
}

// How long a request can be, how many files it can name, and how much goes out at once. More than that would hold up the
// frames of a match on the same line.
const REQUEST = 32 * KB, NAMES = 256, SLICE = 8 * KB;
// How far behind the pace may be made up for, in milliseconds.
const SLACK = 30;

// What comes with a request, or nothing if it is longer than `most` bytes. Whoever has not sent all of it after `patience`
// milliseconds gets no answer.
export async function body(req, most, patience) {
  const parts = [];
  let bytes = 0;
  const timer = setTimeout(() => req.destroy(), patience);
  try {
    for await (const chunk of req.iterator({destroyOnReturn: false})) {
      if ((bytes += chunk.length) > most) return;
      parts.push(chunk);
    }
  } finally { clearTimeout(timer); }
  return Buffer.concat(parts);
}

// What somebody asks for, or nothing if anything about it is wrong: the list of files of an edition, the list of those that
// it needs as a guest, or files by their checksums. `except` names those who have been of no help before.
function request(text) {
  let data;
  try { data = JSON.parse(text); } catch { return; }
  const {want, of, sha, except = []} = data ?? {};
  const blobs = want === 'blobs';
  if (!blobs && want !== 'manifest' && want !== 'guests' || !loans.has(of)) return;
  if (!Array.isArray(except) || except.length > 16 || !except.every(Number.isSafeInteger)) return;
  if (blobs ? !Array.isArray(sha) || !sha.length || sha.length > NAMES || new Set(sha).size !== sha.length ||
    !sha.every(name => typeof name === 'string' && /^[a-f0-9]{64}$/.test(name)) : sha !== undefined) return;
  return {want, of, ...(blobs && {sha}), except};
}

// So many bytes in so many milliseconds, or as many as there are if the limit is 0.
class Budget {
  used = 0;
  since = Date.now();
  constructor(limit, span) { Object.assign(this, {limit, span}); }
  left() {
    if (Date.now() - this.since >= this.span) Object.assign(this, {used: 0, since: Date.now()});
    return this.limit ? this.limit - this.used : Infinity;
  }
  // In seconds, until there is all of it again.
  wait() { return Math.max(1, Math.ceil((this.since + this.span - Date.now()) / 1000)); }
}

// Waits for `event`, or for the end of the line if that comes first.
const either = (res, event) => new Promise(resolve => {
  const done = () => {
    res.off(event, done).off('close', done);
    resolve();
  };
  res.on(event, done).on('close', done);
});
const sleep = time => new Promise(resolve => setTimeout(resolve, time));

// A job is one answer to one player. At first it is `waiting` for its turn. Then somebody is `asked`, has the list and is
// `listed`, and is `giving`. At any time it can be `over`.
export class Files {
  jobs = new Set(); // In the order in which they were asked for.
  gives = new Map(); // What somebody is asked to give. Only that one knows the key.
  ledgers = new WeakMap();
  people = new WeakMap();
  turn = 0;
  clock = {at: 0};
  constructor(rooms, limits) {
    this.passes = rooms.passes;
    this.limits = {...LIMITS, ...limits};
    // How many bytes a second an answer has to reach at least: half of what it gets when as many as there can be share the
    // pace. Whoever sends or takes a byte now and then does not keep a place for long.
    const {rate, playing, total, room, all} = this.limits;
    this.limits.crawl ??= Math.min(rate / room, playing / room, total / all) / 2;
    this.day = new Budget(this.limits.day, 24 * HOUR);
  }

  // What is known about a room or a player besides what the room itself says.
  ledger(room) {
    if (!this.ledgers.has(room)) this.ledgers.set(room, {at: 0, hour: new Budget(this.limits.hour, HOUR)});
    return this.ledgers.get(room);
  }
  person(member) {
    if (!this.people.has(member)) this.people.set(member, {turn: 0, deaf: 0});
    return this.people.get(member);
  }

  // How long an answer with so many bytes can take, in milliseconds.
  longest(bytes) { return this.limits.stall + bytes / this.limits.crawl * 1000; }

  // `reply` ends a request with a status and a few words. Requests are told apart by what they show: the pass of somebody in
  // a room, or the key of what is to be given.
  async handle(req, res, reply) {
    const path = req.url.slice('/files'.length), key = req.headers.authorization?.match(/^Bearer (\S+)$/)?.[1];
    if (!['', '/want', '/offer', '/give'].includes(path)) return reply(404, {error: 'not-found'});
    if (req.method !== (path ? 'POST' : 'GET')) return reply(405, {error: 'method'});
    if (!path) return reply(200, {files: 1, most: this.limits.most});
    if (path === '/want') {
      const member = this.passes.get(key);
      if (!member) return reply(401, {error: 'pass'});
      let text;
      try { text = await body(req, REQUEST, this.limits.stall); } catch { return; }
      if (!text) return reply(413, {error: 'size'});
      const asked = request(text);
      return asked ? this.want(member, asked, res, reply) : reply(400, {error: 'body'});
    }
    const job = this.gives.get(key);
    if (path === '/give') return this.give(job, req, reply);
    // Asked for again, it is the same, since the first answer may have been lost.
    if (job?.step !== 'asked' && job?.step !== 'listed') return reply(410, {error: 'gone'});
    if (job.step === 'asked') Object.assign(job, {step: 'listed', until: Date.now() + this.limits.begin});
    this.person(job.giver).deaf = 0;
    reply(200, {want: job.want, of: job.of, ...(job.sha && {sha: job.sha})});
  }

  want(member, asked, res, reply) {
    const {room} = member, mine = [...this.jobs].filter(job => job.member === member);
    if (mine.length >= this.limits.each) return reply(429, {error: 'busy'}, {'Retry-After': 1});
    const spent = this.spent(room, 1);
    if (spent) return reply(429, {error: spent.error}, {'Retry-After': spent.wait});
    const since = Date.now();
    const job = {...asked, member, room, res, reply, since, step: 'waiting', until: since + this.limits.queue,
      tried: new Set(), sent: 0, paid: 0};
    this.jobs.add(job);
    // Whoever asked does not want it any more.
    res.on('close', () => { if (!res.writableFinished) this.cut(job); });
  }

  // Which limit does not allow so many bytes more.
  spent(room, bytes) {
    for (const [error, budget] of [['hour', this.ledger(room).hour], ['day', this.day]])
      if (budget.left() < bytes) return {error, wait: budget.wait()};
  }
  pay(job) {
    const due = Math.max(job.sent, this.limits.least) - job.paid;
    job.paid += due;
    for (const budget of [this.ledger(job.room).hour, this.day]) budget.used += due;
  }

  // Ends a job. Whoever asked hears why if the answer has not begun, and otherwise sees that the line breaks.
  over(job) {
    job.step = 'over';
    this.jobs.delete(job);
    this.gives.delete(job.key);
  }
  fail(job, code, error, wait) {
    this.over(job);
    job.reply(code, {error}, wait && {'Retry-After': wait});
  }
  cut(job) {
    if (job.step === 'over') return;
    this.over(job);
    job.req?.destroy();
    job.res.destroy();
  }

  // Finds the next one who may have it. Those who are not busy come first, and then those who have not been asked for long.
  ask(job) {
    const now = Date.now();
    const busy = member => [...this.jobs].filter(({giver, step}) => giver === member && step !== 'waiting').length;
    const order = member => [this.person(member).deaf > now ? 1 : 0, busy(member), this.person(member).turn];
    this.gives.delete(job.key);
    const [giver] = job.room.members.filter(m => m !== job.member && m.peer && lends(m, job.of) && !job.tried.has(m) &&
      !job.except.includes(m.id)).map(m => [m, order(m)])
      .sort(([, a], [, b]) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2])[0] ?? [];
    if (!giver) return this.fail(job, 404, 'nobody');
    job.tried.add(giver);
    this.person(giver).turn = ++this.turn;
    Object.assign(job, {giver, req: null, step: 'asked', until: now + this.limits.list,
      key: randomBytes(24).toString('base64url')});
    this.gives.set(job.key, job);
    giver.peer.send({type: 'give', id: job.key});
  }

  async give(job, req, reply) {
    if (job?.step !== 'listed') return reply(410, {error: 'gone'});
    // The length tells how much there is left to expect, and whether it is more than there may be.
    if (req.headers['transfer-encoding']) return reply(411, {error: 'length'});
    const length = Number(req.headers['content-length'] ?? 0);
    if (!length || length > this.limits.most) {
      reply(length ? 413 : 200, length ? {error: 'size'} : {});
      return this.ask(job);
    }
    const spent = this.spent(job.room, length);
    if (spent) {
      reply(410, {error: 'gone'});
      return this.fail(job, 429, spent.error, spent.wait);
    }
    Object.assign(job, {step: 'giving', req, length});
    try {
      for await (const chunk of req)
        for (let at = 0; at < chunk.length; at += SLICE) await this.carry(job, chunk.subarray(at, at + SLICE));
      const {res} = job;
      const gone = either(res, 'finish');
      res.end();
      await gone;
      if (!res.writableFinished) return;
      this.over(job);
      return reply(200, {});
    } catch {}
    // Somebody else can only take over as long as nothing has arrived. Two halves do not make a whole.
    if (job.step === 'over') return;
    if (job.sent) this.cut(job);
    else this.ask(job);
  }

  async carry(job, part) {
    const {res} = job, here = () => { if (job.step === 'over') throw new Error('over'); };
    const wait = Math.max(0, Math.ceil(this.pace(job.room, part.length)));
    job.until = Date.now() + wait + this.limits.stall;
    if (wait) await sleep(wait);
    here();
    if (!job.sent) {
      job.end = Date.now() + this.longest(job.length);
      res.writeHead(200, {'Content-Type': 'application/octet-stream', 'Cache-Control': 'no-store',
        'Content-Length': job.length, 'X-From': job.giver.id});
    }
    job.sent += part.length;
    if (job.sent > job.paid) this.pay(job);
    if (!res.write(part)) await either(res, 'drain');
    here();
  }

  // In how many milliseconds so many bytes more may go out. Those who share a room or the relay take turns.
  pace(room, bytes) {
    const now = performance.now(), {rate, playing, total} = this.limits;
    const at = [[this.ledger(room), room.game ? playing : rate], [this.clock, total]].map(([clock, speed]) =>
      clock.at = Math.max(clock.at, now - SLACK) + bytes / speed * 1000);
    return Math.max(...at) - now;
  }

  tick() {
    const now = Date.now(), {limits} = this;
    for (const job of this.jobs) {
      const {step, member, giver, sent} = job;
      if (this.passes.get(member.pass) !== member) this.cut(job); // No longer in the room.
      else if (sent) {
        if (now >= job.until || now >= job.end) this.cut(job);
      } else if (now >= job.since + limits.answer || step === 'waiting' && now >= job.until) {
        job.req?.destroy();
        this.fail(job, 503, 'busy', 5);
      } else if (step === 'waiting') {
        const going = [...this.jobs].filter(other => other.step !== 'waiting');
        if (going.length < limits.all && going.filter(({room}) => room === job.room).length < limits.room &&
          !going.some(other => other.member === member)) this.ask(job);
      } else if (now >= job.until || step === 'asked' && !giver.peer) {
        if (step === 'asked' && giver.peer) this.person(giver).deaf = now + limits.deaf;
        if (step === 'giving') job.req.destroy(); // give() goes on from there.
        else this.ask(job);
      }
    }
  }
}
