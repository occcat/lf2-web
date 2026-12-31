'use strict';
// Runs the loader and its real AudioWorklet source against scripted Wasm exports.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const LOADER = fs.readFileSync(path.resolve(__dirname, '../web/lf2_loader.js'), 'utf8');
const PLAY = 4, LOAD = 2, CLEAR = 3, RESET = 0;
const command = (op, ...args) => [op, ...args, ...Array(7 - args.length).fill(0)];
const tick = () => new Promise(resolve => setImmediate(resolve));

function portPair() {
  const make = () => ({ onmessage: null, peer: null, sent: [], postMessage(msg, transfer = []) {
    const data = structuredClone(msg, { transfer: [...transfer] });
    this.sent.push({ ...data, bufBytes: data.buf?.byteLength }); // `buf` may be transferred on
    if (this.peer.onmessage) this.peer.onmessage({ data });
  } });
  const a = make(), b = make();
  a.peer = b; b.peer = a;
  return [a, b];
}

/** Audio-thread Wasm: records what the worklet asks for and renders a constant. */
function fakeEngine(log, opts = {}) {
  const memory = { buffer: new ArrayBuffer(1 << 20) };
  const samples = new Map();
  return {
    memory, samples,
    lf2_audio_stream_abi: () => opts.abi ?? 2,
    lf2_audio_rt_scratch_len: () => 1000,
    lf2_audio_rt_scratch_ptr: () => 1024,
    lf2_audio_rt_active: () => 3,
    lf2_audio_rt_late_dropped: () => 5,
    lf2_audio_rt_sample_begin(id, rate, channels, values) {
      samples.set(id, []);
      log.push(['begin', id, rate, channels, values]);
      return opts.playing === id ? 1 : 0;
    },
    lf2_audio_rt_sample_append(id, count) {
      samples.get(id).push(...new Int16Array(memory.buffer, 1024, count));
      return 1;
    },
    lf2_audio_rt_command(...args) {
      const [op, id] = args;
      log.push(['cmd', ...args.slice(0, 8), op === PLAY ? samples.get(id)?.length : undefined, args[8]]);
      return 1;
    },
    lf2_audio_rt_render(frames) {
      if (opts.crash?.()) throw new Error('trap');
      new Float32Array(memory.buffer, 65536, frames * 2).fill(0.75);
      return 65536;
    },
  };
}

async function start(opts = {}) {
  const engineLog = [], calls = [], info = [];
  const memory = { buffer: new ArrayBuffer(1 << 20) };
  const pcm = new Map(Object.entries(opts.pcm || {}).map(([id, data]) => [Number(id), data]));
  let words = [], frame = null, mixed = 0;
  const exports = {
    memory,
    lf2_frame_tick() {},
    lf2_web_test_sound: () => 1,
    lf2_audio_mix_f32(frames) {
      mixed += frames;
      new Float32Array(memory.buffer, 4096, frames * 2).fill(0.25);
      return frames;
    },
    lf2_audio_buf_ptr: () => 4096,
    lf2_audio_skip: frames => calls.push(['skip', Math.round(frames)]),
  };
  if (!opts.oldWasm) Object.assign(exports, {
    lf2_audio_stream_abi: () => opts.abi ?? 2,
    lf2_audio_stream_begin() { calls.push(['begin', mixed]); words = [...command(RESET), ...(opts.snapshot || [])]; },
    lf2_audio_stream_end() { calls.push(['end']); },
    lf2_audio_stream_advance: n => calls.push(['advance', n]),
    lf2_audio_stream_drain() {
      if (opts.drainFails) throw new Error('page trap');
      new Int32Array(memory.buffer, 65536, words.length).set(words);
      const n = words.length;
      words = [];
      return n;
    },
    lf2_audio_stream_ptr: () => 65536,
    lf2_audio_stream_sample_len: id => pcm.get(id)?.length ?? 0,
    lf2_audio_stream_sample_ptr(id) {
      new Int16Array(memory.buffer, 131072, pcm.get(id).length).set(pcm.get(id));
      return 131072;
    },
    lf2_audio_stream_sample_release: id => pcm.delete(id),
  });

  const nodes = [], scripts = [];
  let now = 5000;
  class AudioContext {
    constructor(o) {
      this.sampleRate = o.sampleRate; this.state = 'running'; this.currentTime = 0; this.destination = {};
      if (!opts.noWorklet) this.audioWorklet = { addModule: async url => { this.source = url; } };
    }
    createScriptProcessor(size) {
      const sp = { size, connect() {}, disconnect() { this.gone = true; } };
      scripts.push(sp);
      return sp;
    }
  }
  class AudioWorkletNode {
    constructor(ctx) {
      const [here, there] = portPair();
      this.port = here; this.context = ctx; nodes.push(this);
      let Processor;
      const inits = [];
      vm.runInNewContext(ctx.source, {
        sampleRate: 44100, Date, Math, Float32Array, Int16Array, Error, String,
        AudioWorkletProcessor: class { constructor() { this.port = there; } },
        registerProcessor: (_name, cls) => { Processor = cls; },
        WebAssembly: {
          Module: Object.assign(function (bytes) { this.fromBytes = bytes.byteLength; }, {
            imports: () => [{ module: 'env', name: 'js_now_ms', kind: 'function' }],
          }),
          Instance: function (module, imports) {
            assert.equal(typeof imports.env.js_now_ms, 'function');
            inits.push(module.fromBytes ? 'bytes' : 'module');
            if (opts.initFails?.includes(inits.at(-1))) throw new Error('cannot instantiate');
            this.exports = fakeEngine(engineLog, opts);
          },
        },
      });
      this.processor = new Processor();
      this.inits = inits;
    }
    connect() {}
    disconnect() { this.gone = true; }
    render(quanta = 1) {
      let last;
      for (let i = 0; i < quanta; i++) {
        last = [new Float32Array(128), new Float32Array(128)];
        this.processor.process([], [last]);
        this.context.currentTime += 128 / 44100;
      }
      return last[0][127];
    }
  }
  const sandbox = {
    TextEncoder, TextDecoder, Date,
    setTimeout: opts.setTimeout ?? setTimeout, clearTimeout: opts.clearTimeout ?? clearTimeout,
    AudioContext, AudioWorkletNode,
    Blob: class { constructor(parts) { this.text = parts.join(''); } },
    URL: { createObjectURL: blob => blob.text, revokeObjectURL() {} },
    console: { info: line => info.push(line) },
    location: { search: opts.search || '' },
    performance: { now: () => now },
    requestAnimationFrame(cb) { frame = cb; return 1; },
    addEventListener() {},
    fetch: async () => ({ ok: true, arrayBuffer: async () => new ArrayBuffer(16) }),
    WebAssembly: { instantiateStreaming: async () => ({ module: { compiled: true }, instance: { exports } }) },
    Module: {},
  };
  sandbox.window = sandbox;
  sandbox.globalThis = sandbox;
  vm.runInNewContext(LOADER, sandbox);
  const Module = await sandbox.Module.ready;
  Module._lf2_web_test_sound();
  for (let i = 0; i < 4; i++) await tick();
  return {
    Module, nodes, scripts, calls, info, engineLog,
    get node() { return nodes[0]; },
    path: () => Module.audioStatus().path,
    mixed: () => mixed,
    emit(...commands) { words.push(...commands.flat()); },
    frame(ms = 16) { now += ms; frame(now); },
  };
}

test('audio thread takes over after the ring drains, then only receives commands', async () => {
  const samples = Int16Array.from({ length: 2500 }, (_, i) => i);
  const t = await start({
    pcm: { 7: samples, 9: samples },
    snapshot: [command(LOAD, 7, 44100, 2, 2500), command(PLAY, 7, 0, 128, 100, 100, 0, 0)].flat(),
  });
  assert.equal(t.path(), 'worklet-wasm');
  assert.deepEqual(t.node.inits, ['module']);
  assert.ok(t.info.some(line => line.includes('worklet-wasm')));
  assert.equal(t.node.render(), 0.75);
  // The snapshot starts where local mixing stopped, and the voice has PCM before it starts.
  assert.deepEqual(t.calls.find(c => c[0] === 'begin'), ['begin', t.mixed()]);
  assert.deepEqual(t.engineLog[0].slice(0, 2), ['cmd', RESET]);
  assert.deepEqual(t.engineLog[1], ['begin', 7, 44100, 2, 2500]);
  assert.equal(t.engineLog[2][1], PLAY);
  assert.ok(t.engineLog[2][9] >= 1000, 'PCM is there before the voice starts');

  const mixedBefore = t.mixed();
  t.emit(command(LOAD, 9, 44100, 2, 2500), command(LOAD, 55, 44100, 2, 20), command(PLAY, 9, 0, 1, 2, 3, 4, 5));
  t.frame();
  assert.equal(t.node.render(50), 0.75);
  assert.equal(t.mixed(), mixedBefore, 'the main thread no longer mixes');
  assert.deepEqual(t.engineLog.at(-1).slice(1, 9), [PLAY, 9, 0, 1, 2, 3, 4, 5]);
  t.frame();
  assert.ok(t.calls.some(c => c[0] === 'advance' && c[1] > 128 * 45));

  t.Module.audioStatus();
  const { stats } = t.Module.audioStatus();
  assert.deepEqual([stats.live, stats.activeVoices, stats.lateDropped], [true, 3, 5]);
});

test('a blocked main thread does not interrupt the audio thread', async () => {
  const t = await start();
  t.node.render();
  for (let i = 0; i < 172; i++) assert.equal(t.node.render(), 0.75); // 500 ms without any message
});

test('queued uploads of a cleared edition are dropped and replaced samples load at once', async () => {
  const big = new Int16Array(9000).fill(3);
  const t = await start({ pcm: { 5: big, 32778: big }, playing: 32778 });
  t.node.render();
  t.emit(command(LOAD, 5, 44100, 2, 9000), command(CLEAR), command(LOAD, 32778, 44100, 2, 9000));
  t.frame();
  t.node.render();
  const { samples } = t.node.processor.engine;
  assert.equal(samples.get(32778).length, 9000, 'a sample in use is complete before the next render');
  t.node.render(20);
  assert.equal(samples.get(5).length, 0, 'nothing is copied for a cleared sound');
});

test('a long sound starts with enough PCM ahead of its position, whatever its rate', async () => {
  // One second in, a voice needs the values up to there and half a second more before it starts.
  for (const [rate, channels] of [[8000, 1], [22050, 2], [44100, 1]]) {
    const pcm = new Int16Array(rate * channels * 3);
    const t = await start({ pcm: { 7: pcm } });
    t.node.render();
    t.emit(command(LOAD, 7, rate, channels, pcm.length), command(PLAY, 7, 0, 128, 100, 100, 0, 44100));
    t.frame();
    t.node.render();
    const loaded = t.engineLog.find(entry => entry[1] === PLAY && entry[2] === 7)[9];
    const seconds = loaded / rate / channels;
    assert.ok(seconds >= 1.5 && seconds < 1.7, `${rate} Hz x${channels}: ${seconds} s loaded`);
  }
});

test('refused modules are offered again as bytes, then local mixing stays in charge', async () => {
  const viaBytes = await start({ initFails: ['module'] });
  assert.deepEqual(viaBytes.node.inits, ['module', 'bytes']);
  assert.equal(viaBytes.path(), 'worklet-wasm');

  const timers = new Map();
  const refused = await start({
    initFails: ['module', 'bytes'],
    setTimeout: (fn) => { timers.set(timers.size + 1, fn); return timers.size; },
    clearTimeout: (id) => timers.delete(id),
  });
  assert.equal(refused.path(), 'worklet-ring');
  assert.equal(timers.size, 0, 'a late timeout must not replace the real reason');
  assert.match(refused.Module.audioStatus().reason, /cannot instantiate/);
  refused.node.render(2);
  assert.equal(refused.node.render(), 0.25);
});

test('mismatched versions and forced paths use local mixing', async () => {
  for (const opts of [{ oldWasm: true }, { abi: 1 }, { search: '?audio=ring' }]) {
    const t = await start(opts);
    assert.equal(t.path(), 'worklet-ring');
    assert.deepEqual(t.node.inits, []);
    t.node.render(2);
    assert.equal(t.node.render(), 0.25);
    t.frame();
  }
  for (const opts of [{ noWorklet: true }, { search: '?audio=script' }]) {
    const t = await start(opts);
    assert.equal(t.path(), 'script-processor');
    assert.equal(t.nodes.length, 0);
  }
});

test('a crash while rendering returns to local mixing without losing the node', async () => {
  let crash = false;
  const t = await start({ crash: () => crash });
  assert.equal(t.node.render(), 0.75);
  crash = true;
  t.node.render();
  assert.equal(t.path(), 'worklet-ring');
  assert.match(t.Module.audioStatus().reason, /trap/);
  assert.equal(t.calls.at(-1)[0], 'end');
  t.node.render(2);
  assert.equal(t.node.render(), 0.25);
  t.frame();

  const page = await start({ drainFails: true });
  assert.equal(page.path(), 'worklet-ring');
  page.node.render(2);
  assert.equal(page.node.render(), 0.25);
});

test('a dead worklet processor falls back to ScriptProcessorNode', async () => {
  const t = await start();
  t.node.render();
  t.node.onprocessorerror();
  assert.equal(t.path(), 'script-processor');
  assert.equal(t.node.gone, true);
  const out = new Float32Array(256);
  t.scripts[0].onaudioprocess({ outputBuffer: { numberOfChannels: 1, getChannelData: () => out } });
  assert.equal(out[255], 0.25);
});

test('the ring recycles buffers, deepens after a stall and relaxes when calm', async () => {
  const t = await start({ oldWasm: true });
  const p = t.node.processor;
  t.node.render(400);
  const requests = p.port.sent.filter(m => m.type === 'need');
  assert.ok(requests.slice(4).every(m => m.bufBytes === 16384), 'consumed buffers travel back');
  assert.equal(p.low, 640);

  const answer = t.node.port.onmessage;
  const held = [];
  t.node.port.onmessage = ev => held.push(ev);
  t.node.render(100);
  assert.equal(p.underruns, 1, 'one stall counts once');
  assert.equal(p.low, 1280);
  t.node.port.onmessage = answer;
  held.forEach(ev => answer(ev));
  t.node.render(10);
  assert.ok(p.avail >= 1024, 'the deeper target is filled');
  t.node.render(Math.ceil(44100 * 41 / 128));
  assert.equal(p.low, 640);
  assert.equal(p.underruns, 1);
});

test('ScriptProcessorNode grows its buffer when callbacks are skipped', async () => {
  const t = await start({ noWorklet: true });
  const play = (sp, time) => sp.onaudioprocess({
    playbackTime: time,
    outputBuffer: { numberOfChannels: 1, getChannelData: () => new Float32Array(sp.size) },
  });
  play(t.scripts[0], 1);
  play(t.scripts[0], 1 + 256 / 44100);
  assert.equal(t.scripts.length, 1);
  play(t.scripts[0], 1.5);
  assert.deepEqual(t.scripts.map(sp => [sp.size, !!sp.gone]), [[256, true], [512, false]]);
  for (let i = 0; i <= Math.ceil(11 * 44100 / 512) && t.scripts.length === 2; i++) play(t.scripts[1], 2 + i * 512 / 44100);
  assert.deepEqual(t.scripts.map(sp => sp.size), [256, 512, 256]);
});

test('sounds that nobody could hear are skipped when audio starts', async () => {
  const t = await start();
  assert.deepEqual(t.calls.find(c => c[0] === 'skip'), undefined, 'a running context keeps them');
  t.Module.audioContext.state = 'closed';
  t.frame(10_000);
  t.Module._lf2_web_test_sound();
  assert.equal(t.calls.filter(c => c[0] === 'end').length, 1, 'the old stream is closed first');
});
