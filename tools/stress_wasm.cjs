// Usage: node tools/stress_wasm.cjs --plan plan.json --out DIR [--wasm FILE] [--label TEXT] [--threads N] [--cases 1,2] [--repeat N]
//                                   [--hz N [--loader FILE]]
// Plays a plan made by `lf2-stress plan` on the QA Wasm build and writes the same run format as `lf2-stress run`.
// With --hz it plays the way the web page does instead, see stress_page.cjs.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {Worker, isMainThread, parentPort, workerData} = require('node:worker_threads');
const {openPage, PagePlayer, PAGE_COLUMNS, summarize} = require('./stress_page.cjs');

const EDITIONS = ['vanilla', 'ver1', 'ver2', 'ver3', 'ntsd'];
const FRAMEBUFFER_BYTES = 794 * 550 * 4;
const AUDIO_FRAMES_PER_TICK = 1470;
// Order of `COLUMNS` in crates/lf2-stress/src/frames.rs. NaN marks what cannot be seen from outside Wasm.
const COLUMNS = ['step', 'render_first', 'render_again', 'mix', 'json', 'copy', 'raster_background',
  'raster_sprites', 'raster_overlay', 'sound_decode', 'new_textures', 'new_sounds', 'objects', 'stuck_objects'];

// Same sequence as `brawl_input` in crates/lf2-stress/src/drive.rs.
function brawlInput(seed, tick) {
  let x = (seed ^ Math.imul((tick >>> 3) + 1, 0x9E3779B9)) >>> 0;
  x = (x ^ (x << 13)) >>> 0;
  x = (x ^ (x >>> 17)) >>> 0;
  x = (x ^ (x << 5)) >>> 0;
  return x & 0xFE;
}

function timed(fn) {
  const start = performance.now();
  const value = fn();
  return [(performance.now() - start) * 1000, value];
}

class Player {
  constructor(Module, edition) {
    this.Module = Module;
    this.copyTarget = new Uint8ClampedArray(FRAMEBUFFER_BYTES);
    this.index = EDITIONS.indexOf(edition);
    if (!Module._qa_init(this.index)) throw new Error('Failed to load game data for ' + edition);
  }

  render() { this.Module._qa_render(); }

  state() {
    const {Module} = this;
    return JSON.parse(Module.UTF8ToString(Module._lf2_web_get_state_json()));
  }

  enter({kind, action}) {
    const {Module} = this;
    if (kind === 'skill') {
      const reply = JSON.parse(Module.ccall('qa_skill', 'string', action.args.map(v => typeof v), action.args));
      return reply.error;
    }
    if (kind === 'brawl') {
      return Module._lf2_web_online_begin(0, action.background, 1, action.seed, 0, ...action.slots) ? null : 'brawl';
    }
    return Module._lf2_qa_stage_start(action.character, action.stage, 1, action.seed, 1, 1, 0) ? null : 'stage';
  }

  buttons(seed, tick) { return brawlInput(seed, tick); }

  // `qa_skill` leaves a tap pending; pressing again turns it into a hold.
  hold({args, held}, tick) {
    if (held <= 1 || (tick !== 0 && tick !== held)) return;
    for (const key of args[14]) this.Module._lf2_web_send_vk(key.charCodeAt(0), Number(tick === 0));
  }

  // Returns false once the match is over.
  step({kind, action}, tick) {
    const {Module} = this;
    if (kind === 'skill') {
      this.hold(action, tick);
      Module._qa_ticks(1);
      return true;
    }
    if (kind === 'brawl') return Module._lf2_web_online_step(tick + 1, brawlInput(action.seed, tick), 0, 0, 0) === 1;
    this.stageReply = Module._lf2_qa_stage_advance(1, 0);
    return true;
  }

  // Must run right after `step`: the engine reuses the reply buffer for its state JSON.
  stageStatus() {
    return this.stageReply ? JSON.parse(this.Module.UTF8ToString(this.stageReply)).status : 'running';
  }

  copy() {
    const {Module} = this;
    const pointer = Module._lf2_frame_rgba_ptr() >>> 0;
    this.copyTarget.set(new Uint8ClampedArray(Module.memory.buffer, pointer, FRAMEBUFFER_BYTES));
  }

  run(index, plan) {
    const {Module} = this;
    // Reloading the edition is the only way to forget decoded sounds, as in a page that was just opened.
    Module._qa_init(this.index);
    this.stageReply = 0;
    const [enter, error] = timed(() => this.enter(plan));
    const log = {case: index, enter_us: enter, status: 'completed', rows: 0, decoded: []};
    if (error) return {log: {...log, status: 'rejected: ' + error}, rows: new Float32Array(0)};
    const rows = new Float32Array(plan.ticks * COLUMNS.length);
    let sounds = this.state().loadedSounds;
    let stage = 'running';
    for (let tick = 0; tick < plan.ticks; tick++) {
      if (stage !== 'running') { log.status = stage; break; }
      const [step, running] = timed(() => this.step(plan, tick));
      if (!running) { log.status = 'finished'; break; }
      stage = this.stageStatus();
      const [first] = timed(() => this.render());
      const [again] = timed(() => this.render());
      const [mix] = timed(() => Module._lf2_audio_mix_f32(AUDIO_FRAMES_PER_TICK));
      const [json, state] = timed(() => this.state());
      const [copy] = timed(() => this.copy());
      rows.set([step, first, again, mix, json, copy, NaN, NaN, NaN, NaN, NaN,
        state.loadedSounds - sounds, state.activeObjects, NaN], tick * COLUMNS.length);
      sounds = state.loadedSounds;
      log.rows++;
    }
    if (plan.kind === 'brawl') Module._lf2_web_online_end();
    return {log, rows: rows.subarray(0, log.rows * COLUMNS.length)};
  }
}

function mount(edition, Module) {
  const root = path.resolve(process.env.LF2_DIST_DIR || path.join(__dirname, '../dist'));
  const {files} = JSON.parse(fs.readFileSync(path.join(root, 'manifests', edition + '.json')));
  for (const [file, {url}] of Object.entries(files)) {
    if (!/\.(dat|txt|bmp|wav)$/i.test(file)) continue;
    if (!/^cas\/[\w.-]+$/.test(url) || file.split('/').includes('..')) throw new Error('Unexpected manifest entry ' + file);
    Module.FS.mkdirTree('/' + path.posix.dirname(file));
    Module.FS.writeFile('/' + file, fs.readFileSync(path.join(root, url)));
  }
}

async function work() {
  const {worker, options, selected, counters} = workerData;
  globalThis.window ??= {}; // Optional music callbacks in the Web audio bridge.
  const {cases} = JSON.parse(fs.readFileSync(options.plan, 'utf8'));
  const rowsFile = fs.openSync(path.join(options.out, worker + '.f32'), 'wx');
  const logFile = fs.openSync(path.join(options.out, worker + '.jsonl'), 'wx');
  for (const [slot, edition] of EDITIONS.entries()) {
    const jobs = selected.filter(index => cases[index].edition === edition);
    let player = null;
    for (let next; (next = Atomics.add(counters, slot, 1)) < jobs.length;) {
      if (!player) {
        const page = options.hz && await openPage(options.loader, options.wasm);
        const Module = page ? page.Module : await require('../target/qa/qa.cjs')({wasmPath: options.wasm});
        mount(edition, Module);
        player = new Player(Module, edition);
        if (page) player = new PagePlayer(player, page, options.hz);
      }
      const {log, rows} = player.run(jobs[next], cases[jobs[next]]);
      fs.writeSync(rowsFile, new Uint8Array(rows.buffer, rows.byteOffset, rows.byteLength));
      fs.writeSync(logFile, JSON.stringify(log) + '\n');
    }
  }
  fs.closeSync(rowsFile);
  fs.closeSync(logFile);
  parentPort.postMessage('done');
}

async function main() {
  const options = {wasm: path.join(__dirname, '../target/qa/qa.wasm'), loader: path.join(__dirname, '../web/lf2_loader.js'), label: 'wasm', threads: os.availableParallelism(), repeat: 1};
  const argv = process.argv.slice(2);
  while (argv.length) {
    const name = argv.shift();
    if (!name.startsWith('--') || !argv.length) throw new Error('Unexpected argument ' + name);
    options[name.slice(2)] = argv.shift();
  }
  if (!options.plan || !options.out) throw new Error('--plan and --out are required');
  options.threads = Number(options.threads);
  if (options.hz !== undefined && !((options.hz = Number(options.hz)) > 0)) throw new Error('--hz must be a refresh rate');
  fs.mkdirSync(options.out, {recursive: true});
  const {cases} = JSON.parse(fs.readFileSync(options.plan, 'utf8'));
  const picked = options.cases ? options.cases.split(',').map(Number) : cases.map((_, index) => index);
  if (picked.some(index => !cases[index])) throw new Error('--cases names a case that is not in the plan');
  const selected = Array.from({length: Number(options.repeat)}, () => picked).flat();
  const counters = new Int32Array(new SharedArrayBuffer(4 * EDITIONS.length));
  const start = performance.now();
  await Promise.all(Array.from({length: options.threads}, (_, worker) => new Promise((resolve, reject) => {
    const thread = new Worker(__filename, {workerData: {worker, options, selected, counters}});
    thread.on('error', reject);
    thread.on('exit', code => (code ? reject(new Error('worker exited with ' + code)) : resolve()));
  })));
  const seconds = (performance.now() - start) / 1000;
  const run = {label: options.label, target: 'wasm32-node-' + process.version, threads: options.threads,
    cores: os.availableParallelism(), seconds, columns: COLUMNS};
  if (options.hz) Object.assign(run, {columns: PAGE_COLUMNS, hz: options.hz, summary: summarize(options.out, options.hz)});
  fs.writeFileSync(path.join(options.out, 'run.json'), JSON.stringify(run));
  console.log(`${selected.length} cases, ${seconds.toFixed(1)}s`);
  if (options.hz) console.table(run.summary);
}

module.exports = {brawlInput, COLUMNS};
if (!isMainThread) work();
else if (require.main === module) main().catch(error => { console.error(error); process.exitCode = 1; });
