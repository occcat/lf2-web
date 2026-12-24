// Plays stress cases the way the web page does: web/lf2_loader.js draws one display frame at a time and
// the engine decides when to advance, redraw and decode. Used by `stress_wasm.cjs --hz N`.
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const TICK_MS = 33;
const LONGEST_LOAD_MS = 60000;
// `scene` in the engine's state JSON.
const LOADING_SCENE = 3;
// One row per display frame: main-thread microseconds, pictures put on the canvas, and whether the player
// is waiting: up to the first picture of the match, and whenever the Loading screen comes back.
const PAGE_COLUMNS = ['busy', 'pictures', 'waiting'];
// P1 keys of the default preset, from bit 7 (up) to bit 1 (defend) of a packed input.
const KEYS = 'WSADJKL';

// Runs a loader against a canvas that only counts pictures. The browser's own compositing is not included.
async function openPage(loader, wasm) {
  const page = {pictures: 0, frame: null};
  const context = {
    createImageData: (width, height) => ({width, height, data: new Uint8ClampedArray(width * height * 4)}),
    putImageData() { page.pictures++; },
  };
  const canvas = {addEventListener() {}, getContext: kind => (kind === '2d' ? context : null)};
  const sandbox = {
    console, performance, TextEncoder, TextDecoder, WebAssembly,
    addEventListener() {},
    document: {hidden: false, currentScript: null, getElementById: () => null, addEventListener() {}},
    requestAnimationFrame(callback) { page.frame = callback; return 1; },
    Module: {canvas, noInitialRun: true, wasmBinary: fs.readFileSync(wasm), print() {}},
  };
  sandbox.window = sandbox;
  vm.runInNewContext(fs.readFileSync(loader, 'utf8'), sandbox, {filename: loader});
  page.Module = await sandbox.Module.ready;
  page.Module.callMain([]);
  return page;
}

class PagePlayer {
  // `player` sets the match up and drives skills and brawls; see stress_wasm.cjs.
  constructor(player, page, hz, clock = () => performance.now()) {
    Object.assign(this, {player, page, hz, clock, now: 0});
  }

  press(bits) {
    for (let i = 0; i < KEYS.length; i++) {
      const bit = 0x80 >> i;
      if ((bits ^ this.held) & bit) this.player.Module._lf2_web_send_vk(KEYS.charCodeAt(i), Number((bits & bit) !== 0));
    }
    this.held = bits;
  }

  run(index, plan) {
    const {player, page} = this;
    const {Module} = player;
    Module._lf2_web_set_edition_index(player.index);
    Module._lf2_web_reload_edition();
    Module._lf2_web_set_p1_preset(0);
    this.held = 0;
    const start = this.clock();
    const error = player.enter(plan);
    const enter = (this.clock() - start) * 1000;
    const log = {case: index, enter_us: enter, status: 'completed', rows: 0, decoded: []};
    // A stage that has to load first reports failure although it is set up behind the Loading screen.
    if (error && error !== 'stage') {
      return {log: {...log, status: 'rejected: ' + error}, rows: new Float32Array(0)};
    }

    const interval = 1000 / this.hz;
    const rows = [];
    let fighting = false;
    let begun = this.now;
    let ticks = 0;
    while (this.now - begun < (fighting ? plan.ticks * TICK_MS : LONGEST_LOAD_MS)) {
      const due = Math.floor((this.now - begun) / TICK_MS) + 1;
      const before = page.pictures;
      const frameStart = this.clock();
      if (plan.kind === 'brawl') {
        // Online ticks arrive on the server's schedule, whether or not the page keeps up.
        while (ticks < due && player.step(plan, ticks)) ticks++;
      } else if (fighting) {
        for (; ticks < due; ticks++) this.control(plan, ticks);
      }
      page.frame(this.now);
      const busy = this.clock() - frameStart;
      const {inBattle, scene} = player.state();
      rows.push(busy * 1000, page.pictures - before, Number(!fighting || !inBattle));
      // As with vsync, a frame that takes too long also delays the next one.
      this.now += interval * Math.max(1, Math.ceil(busy / interval));
      if ((!inBattle && scene !== LOADING_SCENE) || (plan.kind === 'brawl' && ticks < due)) { log.status = 'finished'; break; }
      if (!fighting && inBattle) {
        fighting = true;
        if (plan.kind !== 'brawl') begun = this.now;
      }
    }
    if (plan.kind === 'brawl') Module._lf2_web_online_end();
    log.rows = rows.length / PAGE_COLUMNS.length;
    return {log, rows: Float32Array.from(rows)};
  }

  control({kind, action}, tick) {
    const {player} = this;
    if (kind === 'skill') player.hold(action, tick);
    else {
      if (tick % 8 === 0) player.Module._qa_set_hp(0, 500); // Keep the match going.
      this.press(player.buttons(action.seed, tick));
    }
  }
}

function percentile(sorted, p) {
  return sorted.length ? sorted[Math.max(0, Math.ceil(sorted.length * p / 100) - 1)] : 0;
}

// Totals over every case of a run directory. Durations are milliseconds.
function summarize(directory, hz) {
  const width = PAGE_COLUMNS.length;
  const interval = 1000 / hz;
  const busy = [];
  const waits = [];
  const freezes = [];
  let total = 0, elapsed = 0, pictures = 0, missed = 0;
  for (let worker = 0; fs.existsSync(path.join(directory, worker + '.jsonl')); worker++) {
    const bytes = fs.readFileSync(path.join(directory, worker + '.f32'));
    const rows = new Float32Array(bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.length));
    let at = 0;
    for (const line of fs.readFileSync(path.join(directory, worker + '.jsonl'), 'utf8').split('\n')) {
      if (!line) continue;
      const log = JSON.parse(line);
      let wait = log.enter_us / 1000;
      let freeze = wait;
      for (const end = at + log.rows * width; at < end; at += width) {
        const ms = rows[at] / 1000;
        const refreshes = Math.max(1, Math.ceil(ms / interval));
        if (rows[at + 2]) {
          wait += refreshes * interval;
          freeze = Math.max(freeze, ms);
          continue;
        }
        busy.push(ms);
        total += ms;
        elapsed += refreshes * interval;
        pictures += rows[at + 1];
        missed += refreshes - 1;
      }
      if (log.rows) { waits.push(wait); freezes.push(freeze); }
    }
  }
  busy.sort((a, b) => a - b);
  waits.sort((a, b) => a - b);
  freezes.sort((a, b) => a - b);
  const seconds = elapsed / 1000 || 1;
  return {
    cases: waits.length,
    frames: busy.length,
    busy_per_second: total / seconds,
    pictures_per_second: pictures / seconds,
    frame_p50: percentile(busy, 50),
    frame_p99: percentile(busy, 99),
    frame_max: percentile(busy, 100),
    missed_refreshes: missed,
    wait_p50: percentile(waits, 50),
    wait_max: percentile(waits, 100),
    wait_freeze_max: percentile(freezes, 100),
  };
}

module.exports = {openPage, PagePlayer, PAGE_COLUMNS, summarize};
