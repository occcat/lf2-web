'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const ROOT = path.resolve(__dirname, '..');
const LOADER_SRC = fs.readFileSync(path.join(ROOT, 'web/lf2_loader.js'), 'utf8');

// Minimal WebAssembly binary encoder for testing real Wasm instantiation, imports, and memory.grow.
function uleb(n) {
  const out = [];
  do {
    let b = n & 0x7f;
    n >>>= 7;
    if (n) b |= 0x80;
    out.push(b);
  } while (n);
  return out;
}
function strBytes(s) {
  const b = [...Buffer.from(s, 'utf8')];
  return [...uleb(b.length), ...b];
}
function section(id, body) {
  return [id, ...uleb(body.length), ...body];
}

function buildTestWasm({ frameSerial = false } = {}) {
  // Types:
  // 0: () -> ()
  // 1: (i32) -> ()
  // 2: (i32, i32, i32, i32) -> ()
  // 3: () -> f64
  // 4: (i32) -> i32
  // 5: (i32, i32) -> ()
  // 6: (i32, i32) -> i32
  // 7: (i32, i32, i32, i32) -> i32
  // 8: () -> i32
  // 9: (f64) -> ()
  // 10: (i32, i32, i32) -> ()
  // 11: 13*i32 -> i32 (lf2_web_online_begin)
  // 12: 5*i32 -> i32 (lf2_web_online_step)
  // 13: (i32, i32, i32) -> i32
  const I32 = 0x7f, F64 = 0x7c;
  const funcType = (params, results) => [0x60, ...uleb(params.length), ...params, ...uleb(results.length), ...results];
  const types = [
    funcType([], []),
    funcType([I32], []),
    funcType([I32, I32, I32, I32], []),
    funcType([], [F64]),
    funcType([I32], [I32]),
    funcType([I32, I32], []),
    funcType([I32, I32], [I32]),
    funcType([I32, I32, I32, I32], [I32]),
    funcType([], [I32]),
    funcType([F64], []),
    funcType([I32, I32, I32], []),
    funcType(Array(13).fill(I32), [I32]),
    funcType(Array(5).fill(I32), [I32]),
    funcType([I32, I32, I32], [I32]),
  ];

  // Imports (indices 0..8): all 9 env.js_* callbacks
  const imports = [
    ['env', 'js_bgm_play', 2],
    ['env', 'js_bgm_stop', 0],
    ['env', 'js_bgm_pause', 1],
    ['env', 'js_bgm_volume', 1],
    ['env', 'js_show_kate_modal', 0],
    ['env', 'js_open_online', 0],
    ['env', 'js_toggle_fullscreen', 0],
    ['env', 'js_now_ms', 3],
    ['env', 'js_controls_saved', 13],
  ];

  // Globals:
  // 0: bump ptr (starts at 1024)
  // 1: alloc count
  // 2: free count
  // 3: last vk
  // 4: last vk down
  // 5: last mouse x
  // 6: last mouse y
  // 7: last mouse buttons
  // 8: last file ptr
  // 9: last file len
  // 10: tick count
  // 11: last online sum
  const initGlob = v => [I32, 0x01, 0x41, ...uleb(v), 0x0b];
  const globals = [
    initGlob(1024), initGlob(0), initGlob(0), initGlob(0), initGlob(0),
    initGlob(0), initGlob(0), initGlob(0), initGlob(0), initGlob(0),
    initGlob(0), initGlob(0),
  ];

  // Defined functions (indices 9+):
  // Helper opcodes
  const END = 0x0b;
  const localGet = i => [0x20, ...uleb(i)];
  const globalGet = i => [0x23, ...uleb(i)];
  const globalSet = i => [0x24, ...uleb(i)];
  const i32Const = n => {
    // signed LEB128
    const out = [0x41];
    let more = true;
    while (more) {
      let b = n & 0x7f;
      n >>= 7;
      if ((n === 0 && (b & 0x40) === 0) || (n === -1 && (b & 0x40) !== 0)) more = false;
      else b |= 0x80;
      out.push(b);
    }
    return out;
  };
  const body = (locals, code) => {
    const raw = [...uleb(locals.length), ...locals.flat(), ...code, END];
    return [...uleb(raw.length), ...raw];
  };

  const defs = [];
  const addFn = (name, typeIdx, locals, code) => {
    const fnIdx = imports.length + defs.length;
    defs.push({ name, typeIdx, body: body(locals, code), fnIdx });
    return fnIdx;
  };

  // lf2_vfs_alloc(size) -> ptr: grows memory by 1 page on first large alloc (or whenever bump+size > mem_size)
  // Actually grow by 1 page if bump + size + 16 > current_pages * 65536
  addFn('lf2_vfs_alloc', 4, [[1, I32]], [
    // alloc_count++
    ...globalGet(1), ...i32Const(1), 0x6a, ...globalSet(1),
    // local1 = bump
    ...globalGet(0), 0x21, 1,
    // if (bump + size > memory.size * 65536) { memory.grow(1); drop }
    ...localGet(1), ...localGet(0), 0x6a,
    0x3f, 0x00, ...i32Const(16), 0x74, // memory.size << 16
    0x4b, // i32.gt_u
    0x04, 0x40, // if void
      ...i32Const(1), 0x40, 0x00, 0x1a, // memory.grow(1); drop
    0x0b,
    // bump = (bump + size + 7) & ~7
    ...localGet(1), ...localGet(0), 0x6a, ...i32Const(7), 0x6a, ...i32Const(-8), 0x71, ...globalSet(0),
    ...localGet(1),
  ]);

  // lf2_vfs_free(ptr, size): free_count++
  addFn('lf2_vfs_free', 5, [], [
    ...globalGet(2), ...i32Const(1), 0x6a, ...globalSet(2),
  ]);

  // lf2_vfs_mkdir(p, n) -> 0
  addFn('lf2_vfs_mkdir', 6, [], [...i32Const(0)]);

  // lf2_vfs_write(pp, pn, dp, dn) -> 0: store data at fixed offset 2048? Just copy to bump!
  // Copy dn bytes from dp into a dedicated buffer at 4096 and save global8=4096, global9=dn
  addFn('lf2_vfs_write', 7, [[1, I32]], [
    // local4 = 0
    ...i32Const(0), 0x21, 4,
    0x03, 0x40, // loop
      ...localGet(4), ...localGet(3), 0x49, // i < dn
      0x04, 0x40,
        // mem[4096 + i] = mem[dp + i]
        ...i32Const(4096), ...localGet(4), 0x6a,
        ...localGet(2), ...localGet(4), 0x6a,
        0x2d, 0x00, 0x00, // i32.load8_u
        0x3a, 0x00, 0x00, // i32.store8
        ...localGet(4), ...i32Const(1), 0x6a, 0x21, 4,
        0x0c, 0x01, // br loop
      0x0b,
    0x0b,
    ...i32Const(4096), ...globalSet(8),
    ...localGet(3), ...globalSet(9),
    ...i32Const(0),
  ]);

  // lf2_vfs_read_len(pp, pn) -> global9 (or -2 if 0)
  addFn('lf2_vfs_read_len', 6, [], [...globalGet(9)]);
  // lf2_vfs_read_ptr(pp, pn) -> global8
  addFn('lf2_vfs_read_ptr', 6, [], [...globalGet(8)]);
  // lf2_vfs_unlink(pp, pn) -> 0 and set global9 = -2
  addFn('lf2_vfs_unlink', 6, [], [...i32Const(-2), ...globalSet(9), ...i32Const(0)]);

  // main(argc, argv) -> 0
  addFn('main', 6, [], [...i32Const(0)]);
  // lf2_frame_tick(now_ms)
  addFn('lf2_frame_tick', 9, [], [...globalGet(10), ...i32Const(1), 0x6a, ...globalSet(10)]);
  // lf2_frame_serial() -> ticks >> 1: every second display frame brings a new picture
  if (frameSerial) addFn('lf2_frame_serial', 8, [], [...globalGet(10), ...i32Const(1), 0x76]);
  // lf2_frame_rgba_ptr() -> 65536 (safe after growing memory to cover 794*550*4 = 1,746,800 bytes)
  addFn('lf2_frame_rgba_ptr', 8, [], [
    // Ensure memory has at least 30 pages (~1.96 MiB)
    0x3f, 0x00, ...i32Const(30), 0x49, // memory.size < 30
    0x04, 0x40,
      ...i32Const(30), 0x3f, 0x00, 0x6b, 0x40, 0x00, 0x1a,
    0x0b,
    // Write recognizable pixel (RGBA = 0x11, 0x22, 0x33, 0xFF) at offset 65536
    ...i32Const(65536), ...i32Const(0xff332211 | 0), 0x36, 0x02, 0x00,
    ...i32Const(65536),
  ]);
  // lf2_audio_mix_f32(frames) -> frames (writes 0.5f into offset 512)
  addFn('lf2_audio_mix_f32', 4, [], [
    ...i32Const(512), ...i32Const(0x3f000000), 0x36, 0x02, 0x00, // 0.5f L
    ...i32Const(516), ...i32Const(0xbf000000 | 0), 0x36, 0x02, 0x00, // -0.5f R
    ...localGet(0),
  ]);
  addFn('lf2_audio_buf_ptr', 8, [], [...i32Const(512)]);

  // All 24 lf2_web_* + lf2_web_set_mouse
  addFn('lf2_web_unlock_lf2net', 0, [], []);
  addFn('lf2_web_toggle_hitbox_debug', 0, [], []);
  addFn('lf2_web_set_sprite_smoothing', 1, [], []);
  addFn('lf2_web_set_ground_blend', 1, [], []);
  addFn('lf2_web_set_subtick_interpolation', 1, [], []);
  addFn('lf2_web_set_clean_bgm', 1, [], []);
  addFn('lf2_web_set_edition_index', 1, [], []);
  addFn('lf2_web_reload_edition', 8, [], [...i32Const(1)]);
  addFn('lf2_web_set_p1_preset', 1, [], []);
  addFn('lf2_web_set_master_volume', 1, [], []);
  addFn('lf2_web_set_random_seed', 1, [], []);
  addFn('lf2_web_test_sound', 8, [], [...i32Const(42)]);
  addFn('lf2_web_refill_mp', 0, [], []);
  addFn('lf2_web_trigger_p1_frame', 6, [], [...i32Const(1)]);
  addFn('lf2_web_send_vk', 5, [], [
    ...localGet(0), ...globalSet(3),
    ...localGet(1), ...globalSet(4),
  ]);
  addFn('lf2_web_quick_vs', 10, [], []);
  addFn('lf2_web_quick_stage', 5, [], []);
  // lf2_web_get_state_json() -> ptr to "{\"ok\":true}\0" at offset 256
  addFn('lf2_web_get_state_json', 8, [], [...i32Const(256)]);
  addFn('lf2_web_online_options', 8, [], [...i32Const(256)]);
  addFn('lf2_web_asset_layers', 8, [], [...i32Const(256)]);
  // lf2_web_battle_assets(ids, len, arena, stage, wave): an answer only for "11,7", 2, -1, 3
  addFn('lf2_web_battle_assets', 12, [], [
    ...i32Const(256), ...i32Const(0),
    ...localGet(1), ...i32Const(4), 0x46,
    ...localGet(0), 0x28, 0x00, 0x00, ...i32Const(0x372c3131), 0x46, 0x71, // i32.load; "11,7"
    ...localGet(2), ...i32Const(2), 0x46, 0x71,
    ...localGet(3), ...i32Const(-1), 0x46, 0x71,
    ...localGet(4), ...i32Const(3), 0x46, 0x71,
    0x1b, // select
  ]);
  // lf2_web_expect_files(paths, len) -> len, only for "a\nb" and what follows
  addFn('lf2_web_expect_files', 6, [], [
    ...localGet(1), ...i32Const(0),
    ...localGet(0), 0x2f, 0x00, 0x00, ...i32Const(0x0a61), 0x46, // i32.load16_u; "a\n"
    0x1b, // select
  ]);
  addFn('lf2_web_wanted_files', 8, [], [...i32Const(256)]);
  addFn('lf2_web_online_build', 8, [], [...i32Const(256)]);
  // lf2_web_online_start_hp(hp) -> 1
  addFn('lf2_web_online_start_hp', 4, [], [...i32Const(1)]);
  // lf2_web_online_begin(13 args) -> stores s0+s1+s7 in global11 and returns 1
  addFn('lf2_web_online_begin', 11, [], [
    ...localGet(5), ...localGet(6), 0x6a, ...localGet(12), 0x6a, ...globalSet(11),
    ...i32Const(1),
  ]);
  addFn('lf2_web_online_step', 12, [], [...i32Const(1)]);
  addFn('lf2_web_online_input', 8, [], [...i32Const(0)]);
  addFn('lf2_web_online_clear_input', 0, [], []);
  addFn('lf2_web_online_catchup', 1, [], []);
  addFn('lf2_web_online_hash', 8, [], [...i32Const(0x1234)]);
  addFn('lf2_web_online_end', 0, [], []);
  addFn('lf2_web_set_mouse', 10, [], [
    ...localGet(0), ...globalSet(5),
    ...localGet(1), ...globalSet(6),
    ...localGet(2), ...globalSet(7),
  ]);

  // Echo C-string length helper for testing ccall('test_echo', 'string', ['string'], [...])
  // Returns the same pointer (still valid before finally frees? No, return static 256 after checking first byte!)
  addFn('test_cstr_first_byte', 4, [], [
    ...localGet(0), 0x2d, 0x00, 0x00, // load8_u(ptr)
  ]);

  // Inspection getters for tests
  addFn('test_get_allocs', 8, [], [...globalGet(1)]);
  addFn('test_get_frees', 8, [], [...globalGet(2)]);
  addFn('test_get_last_vk', 8, [], [...globalGet(3)]);
  addFn('test_get_last_vk_down', 8, [], [...globalGet(4)]);
  addFn('test_get_mouse_x', 8, [], [...globalGet(5)]);
  addFn('test_get_mouse_y', 8, [], [...globalGet(6)]);
  addFn('test_get_mouse_btn', 8, [], [...globalGet(7)]);
  addFn('test_get_ticks', 8, [], [...globalGet(10)]);
  addFn('test_get_online_sum', 8, [], [...globalGet(11)]);
  addFn('test_force_grow', 8, [], [...i32Const(1), 0x40, 0x00]); // memory.grow(1)

  // lf2_web_restore_controls(ptr, len) -> len
  addFn('lf2_web_restore_controls', 6, [], [...localGet(1)]);
  addFn('test_save_controls', 8, [], [
    ...i32Const(4), ...i32Const(300), ...i32Const(11), 0x10, 8, // js_controls_saved(4, "bgm/top.wma")
  ]);

  // Trigger the other 8 env.js_* imports
  addFn('test_fire_imports', 8, [], [
    ...i32Const(300), ...i32Const(11), ...i32Const(80), ...i32Const(1), 0x10, 0, // js_bgm_play("bgm/a.wma", 80, 1)
    0x10, 1, // js_bgm_stop
    ...i32Const(1), 0x10, 2, // js_bgm_pause(1)
    ...i32Const(65), 0x10, 3, // js_bgm_volume(65)
    0x10, 4, // js_show_kate_modal
    0x10, 5, // js_open_online
    0x10, 6, // js_toggle_fullscreen
    0x10, 7, 0xaa, // i32.trunc_f64_s(js_now_ms())
  ]);

  const typeSec = section(1, [...uleb(types.length), ...types.flat()]);
  const importSec = section(2, [
    ...uleb(imports.length),
    ...imports.flatMap(([mod, nm, tid]) => [...strBytes(mod), ...strBytes(nm), 0x00, ...uleb(tid)]),
  ]);
  const funcSec = section(3, [...uleb(defs.length), ...defs.flatMap(d => uleb(d.typeIdx))]);
  const memSec = section(5, [0x01, 0x00, ...uleb(1)]); // 1 initial page, unbounded
  const globSec = section(6, [...uleb(globals.length), ...globals.flat()]);
  const exportEntries = [
    [...strBytes('memory'), 0x02, 0x00],
    ...defs.map(d => [...strBytes(d.name), 0x00, ...uleb(d.fnIdx)]),
  ];
  const exportSec = section(7, [...uleb(exportEntries.length), ...exportEntries.flat()]);
  const codeSec = section(10, [...uleb(defs.length), ...defs.flatMap(d => d.body)]);

  // Data segments: offset 256 -> "{\"ok\":true}\0", offset 300 -> "bgm/top.wma"
  const jsonBytes = [...Buffer.from('{"ok":true}\0', 'utf8')];
  const bgmBytes = [...Buffer.from('bgm/top.wma', 'utf8')];
  const dataSec = section(11, [
    0x02,
    0x00, ...i32Const(256), END, ...uleb(jsonBytes.length), ...jsonBytes,
    0x00, ...i32Const(300), END, ...uleb(bgmBytes.length), ...bgmBytes,
  ]);

  return new Uint8Array([
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
    ...typeSec, ...importSec, ...funcSec, ...memSec, ...globSec, ...exportSec, ...codeSec, ...dataSec,
  ]);
}

test('web/lf2_loader.js is classic IIFE, bridges VFS, memory.grow, 29 exports, input, audio, canvas2d, and env imports', async () => {
  const wasmBytes = buildTestWasm();
  const listeners = new Map();
  const canvasListeners = new Map();
  const events = [];
  let rafCallback = null;
  let putImageCalls = 0;
  let lastFirstPixel = null;

  const fakeCanvas = {
    width: 0,
    height: 0,
    focus() { events.push('canvas.focus'); },
    getBoundingClientRect() { return { left: 100, top: 50, width: 397, height: 275 }; },
    addEventListener(evt, fn, capture) {
      assert.equal(capture, false);
      canvasListeners.set(evt, fn);
    },
    getContext(kind) {
      if (kind !== '2d') return null;
      return {
        createImageData(w, h) { return { width: w, height: h, data: new Uint8ClampedArray(w * h * 4) }; },
        putImageData(img) {
          putImageCalls++;
          lastFirstPixel = [img.data[0], img.data[1], img.data[2], img.data[3]];
        },
      };
    },
  };

  let expanded = false;
  const fakeFrame = {
    classList: { contains: cls => cls === 'expanded' && expanded },
  };
  const fakeElements = {
    canvas: fakeCanvas,
    canvasFrame: fakeFrame,
    fullscreen: { click() { expanded = true; events.push('fullscreen.click'); } },
    exitFull: { click() { expanded = false; events.push('exitFull.click'); } },
  };

  class FakeAudioContext {
    constructor(opts) {
      this.opts = opts;
      this.state = 'suspended';
      this.destination = { kind: 'destination' };
    }
    resume() { this.state = 'running'; return Promise.resolve(); }
    createScriptProcessor(size, ins, outs) {
      assert.equal(size, 256);
      assert.equal(ins, 0);
      assert.equal(outs, 2);
      const node = {
        connectedTo: null,
        onaudioprocess: null,
        connect(dest) { this.connectedTo = dest; events.push('audio.connect'); },
      };
      this.lastSp = node;
      return node;
    }
  }

  let runtimeInitCalled = false;
  const sandbox = {
    console,
    TextEncoder,
    TextDecoder,
    Uint8Array,
    Uint8ClampedArray,
    Float32Array,
    Set,
    Map,
    Promise,
    WebAssembly,
    Math,
    Number,
    String,
    Boolean,
    Array,
    Object,
    Error,
    PointerEvent: function () {},
    AudioContext: FakeAudioContext,
    performance: { now: () => 1234.5 },
    requestAnimationFrame(cb) { rafCallback = cb; return 1; },
    addEventListener(evt, fn, capture) {
      assert.equal(capture, false, 'loader listeners must use bubble phase');
      listeners.set(evt, fn);
    },
    document: {
      hidden: false,
      currentScript: { src: 'http://127.0.0.1:18765/lf2_kate.js?v=1' },
      getElementById: id => fakeElements[id] || null,
      addEventListener(evt, fn, capture) {
        assert.equal(capture, false);
        listeners.set('doc:' + evt, fn);
      },
    },
    __lf2BgmPlay: (...a) => events.push(['bgmPlay', ...a]),
    __lf2BgmStop: () => events.push(['bgmStop']),
    __lf2BgmPause: p => events.push(['bgmPause', p]),
    __lf2BgmVolume: v => events.push(['bgmVol', v]),
    __lf2ShowKateModal: () => events.push(['kateModal']),
    __lf2OpenOnline: () => events.push(['openOnline']),
    Module: {
      canvas: fakeCanvas,
      noInitialRun: true,
      wasmBinary: wasmBytes,
      onRuntimeInitialized() { runtimeInitCalled = true; },
    },
  };
  sandbox.window = sandbox;
  sandbox.globalThis = sandbox;

  // Execute classic IIFE script in isolated VM context
  vm.runInNewContext(LOADER_SRC, sandbox, { filename: 'web/lf2_loader.js' });

  // Pre-init VFS staging before Wasm promise resolves
  sandbox.Module.FS.mkdirTree('/data/ui');
  sandbox.Module.FS.writeFile('/data/staged.txt', 'staged-ok');
  assert.equal(Buffer.from(sandbox.Module.FS.readFile('/data/staged.txt')).toString('utf8'), 'staged-ok');

  const Module = await sandbox.Module.ready;
  assert.equal(runtimeInitCalled, true);

  // Staged file was flushed to Wasm VFS
  assert.equal(Buffer.from(Module.FS.readFile('/data/staged.txt')).toString('utf8'), 'staged-ok');

  // Verify all 29 _lf2_web_* + _main + _lf2_web_set_mouse are bound
  const expectedExports = [
    '_main', '_lf2_web_set_mouse',
    '_lf2_web_unlock_lf2net', '_lf2_web_toggle_hitbox_debug', '_lf2_web_set_sprite_smoothing',
    '_lf2_web_set_ground_blend', '_lf2_web_set_subtick_interpolation',
    '_lf2_web_set_clean_bgm', '_lf2_web_set_edition_index', '_lf2_web_reload_edition',
    '_lf2_web_set_p1_preset', '_lf2_web_set_master_volume', '_lf2_web_set_random_seed', '_lf2_web_test_sound',
    '_lf2_web_refill_mp', '_lf2_web_trigger_p1_frame', '_lf2_web_send_vk',
    '_lf2_web_quick_vs', '_lf2_web_quick_stage', '_lf2_web_get_state_json',
    '_lf2_web_asset_layers', '_lf2_web_battle_assets', '_lf2_web_expect_files', '_lf2_web_wanted_files', '_lf2_web_online_options', '_lf2_web_online_build', '_lf2_web_online_start_hp', '_lf2_web_online_begin', '_lf2_web_online_step',
    '_lf2_web_online_input', '_lf2_web_online_clear_input', '_lf2_web_online_catchup',
    '_lf2_web_online_hash', '_lf2_web_online_end',
  ];
  for (const sym of expectedExports) {
    assert.equal(typeof Module[sym], 'function', 'Missing bound export ' + sym);
  }

  // Test memory.grow safety + UTF8ToString + ccall string marshaling & guaranteed free
  const beforeAllocs = Module._test_get_allocs();
  const beforeFrees = Module._test_get_frees();
  Module._test_force_grow();
  assert.deepEqual(JSON.parse(Module.UTF8ToString(Module._lf2_web_get_state_json())), { ok: true });
  const firstByte = Module.ccall('test_cstr_first_byte', 'number', ['string'], ['Zeta']);
  assert.equal(firstByte, 'Z'.charCodeAt(0));
  assert.equal(Module._test_get_allocs() - beforeAllocs, Module._test_get_frees() - beforeFrees);

  assert.deepEqual(JSON.parse(JSON.stringify(Module.assetLayers())), { ok: true });
  assert.deepEqual(JSON.parse(JSON.stringify(Module.battleAssets([11, 7], 2, -1, 3))), { ok: true });
  assert.equal(Module.expectFiles(['a', 'bg/2.bmp']), 10);
  assert.deepEqual(JSON.parse(JSON.stringify(Module.wantedFiles())), { ok: true });

  // Test _lf2_web_online_begin with 7 args (omitted slots default to 0)
  assert.equal(Module._lf2_web_online_begin(0, 2, 1, 99, 0, 7, 11), 1);
  assert.equal(Module._test_get_online_sum(), 18);

  // Test callMain -> frame loop -> Canvas2D putImageData (794x550)
  Module.callMain([]);
  assert.equal(typeof rafCallback, 'function');
  rafCallback(1000.0);
  assert.equal(Module._test_get_ticks(), 1);
  assert.equal(putImageCalls, 1);
  assert.deepEqual(lastFirstPixel, [0x11, 0x22, 0x33, 0xff]);

  // Test bubble-phase keyboard mapping + blur release
  const vkCalls = [];
  const origSendVk = Module.asm.lf2_web_send_vk;
  listeners.get('keydown')({ code: 'Numpad8' });
  assert.equal(Module._test_get_last_vk(), 0x68);
  assert.equal(Module._test_get_last_vk_down(), 1);
  listeners.get('keydown')({ code: 'Insert' });
  assert.equal(Module._test_get_last_vk(), 0x2D);
  assert.equal(Module._test_get_last_vk_down(), 1);
  listeners.get('blur')();
  assert.equal(Module._test_get_last_vk_down(), 0);
  assert.ok(origSendVk);
  assert.ok(vkCalls);

  // Test canvas mouse coordinate scaling (397x275 rect -> 794x550 logical)
  canvasListeners.get('pointerdown')({ clientX: 200, clientY: 100, buttons: 1 });
  assert.equal(Module._test_get_mouse_x(), 200);
  assert.equal(Module._test_get_mouse_y(), 100);
  assert.equal(Module._test_get_mouse_btn(), 1);

  // Test WebAudio bridge + Module.audioContext + Module.SDL2 alias + ScriptProcessor fallback
  assert.equal(Module._lf2_web_test_sound(), 42);
  assert.ok(Module.audioContext instanceof FakeAudioContext);
  assert.equal(Module.SDL2.audioContext, Module.audioContext);
  assert.ok(events.includes('audio.connect'));
  const outL = new Float32Array(256);
  const outR = new Float32Array(256);
  Module.audioContext.lastSp.onaudioprocess({
    outputBuffer: { numberOfChannels: 2, getChannelData: ch => (ch === 0 ? outL : outR) },
  });
  assert.equal(outL[0], 0.5);
  assert.equal(outR[0], -0.5);

  // Test all 8 env.js_* imports
  const nowInt = Module._test_fire_imports();
  assert.equal(nowInt, 1234);
  assert.deepEqual(events.find(e => Array.isArray(e) && e[0] === 'bgmPlay'), ['bgmPlay', 'bgm/top.wma', 80, true]);
  assert.ok(events.some(e => Array.isArray(e) && e[0] === 'bgmStop'));
  assert.deepEqual(events.find(e => Array.isArray(e) && e[0] === 'bgmPause'), ['bgmPause', true]);
  assert.deepEqual(events.find(e => Array.isArray(e) && e[0] === 'bgmVol'), ['bgmVol', 65]);
  assert.ok(events.some(e => Array.isArray(e) && e[0] === 'kateModal'));
  assert.ok(events.some(e => Array.isArray(e) && e[0] === 'openOnline'));
  assert.ok(events.includes('fullscreen.click'));
  // Toggle fullscreen again while expanded -> clicks exitFull
  Module._test_fire_imports();
  assert.ok(events.includes('exitFull.click'));

  // The engine learns whether the page kept the controls, and the page whether they were usable.
  assert.equal(Module._test_save_controls(), 0, 'no page to keep them');
  for (const kept of [true, false]) {
    let saved;
    sandbox.__lf2ControlsSaved = (...call) => { saved = call; return kept; };
    assert.equal(Module._test_save_controls(), Number(kept));
    assert.deepEqual(saved, [4, 'bgm/top.wma']);
  }
  assert.equal(Module.restoreControls('0 104'), true);
  assert.equal(Module.restoreControls(''), false);
});

test('tools/build_engine.py QA CommonJS shim (qa.cjs / qa_skills.cjs) executes cleanly with multi-instance isolation', async () => {
  const os = require('node:os');
  const { execFileSync, spawnSync } = require('node:child_process');
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'lf2-qa-shim-'));
  try {
    // Being on PATH proves nothing: python3 on Windows may be a stub that only opens the Microsoft Store.
    const py = [path.join(ROOT, '.venv/bin/python'), path.join(ROOT, '.venv/Scripts/python.exe'), 'python3', 'python']
      .find((command) => spawnSync(command, ['--version']).status === 0);
    assert.ok(py, 'no working Python interpreter');
    execFileSync(py, [
      '-c',
      'import sys, pathlib; sys.path.insert(0, sys.argv[1]); import build_engine; build_engine.generate_qa_shims(pathlib.Path(sys.argv[2]))',
      path.join(ROOT, 'tools'),
      tmpDir,
    ]);
    const factory = require(path.join(tmpDir, 'qa.cjs'));
    const skillsFactory = require(path.join(tmpDir, 'qa_skills.cjs'));
    assert.equal(factory, skillsFactory);
    assert.equal(factory.createModule, factory);

    const wasmBinary = buildTestWasm();
    const a = await factory({ wasmBinary });
    const b = await factory({ wasmBinary });
    assert.notEqual(a, b);
    assert.notEqual(a.memory, b.memory);

    // Independent VFS & memory.grow safety across two instances
    a.FS.mkdirTree('/data/ui');
    a.FS.writeFile('/data/a.txt', 'alpha');
    b.FS.writeFile('/data/b.txt', 'beta-2');
    a._test_force_grow();
    assert.equal(Buffer.from(a.FS.readFile('/data/a.txt')).toString('utf8'), 'alpha');
    assert.equal(Buffer.from(b.FS.readFile('/data/b.txt')).toString('utf8'), 'beta-2');
    a.FS.unlink('/data/a.txt');
    assert.throws(() => a.FS.readFile('/data/a.txt'), /ENOENT/);

    // ccall string marshaling & guaranteed free
    const beforeA = a._test_get_allocs();
    const beforeF = a._test_get_frees();
    assert.equal(a.ccall('test_cstr_first_byte', 'number', ['string'], ['Omega']), 'O'.charCodeAt(0));
    assert.equal(a._test_get_allocs() - beforeA, a._test_get_frees() - beforeF);
    assert.deepEqual(JSON.parse(a.UTF8ToString(a._lf2_web_get_state_json())), { ok: true });
    assert.equal(a._lf2_web_online_begin(0, 2, 1, 7, 0, 5, 9), 1);
    assert.equal(a._test_get_online_sum(), 14);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test('tells the page when the engine cannot be downloaded', async () => {
  const failures = [];
  const load = (fetch) => {
    const sandbox = {
      console, TextEncoder, TextDecoder, WebAssembly, fetch, addEventListener() {},
      document: { currentScript: { src: 'http://127.0.0.1/lf2_kate.js' }, getElementById: () => null, addEventListener() {} },
      Module: { noInitialRun: true, printErr() {}, onAbort: (err) => failures.push(err.message) },
    };
    sandbox.window = sandbox;
    vm.runInNewContext(LOADER_SRC, sandbox, { filename: 'web/lf2_loader.js' });
    return sandbox.Module.ready;
  };
  await assert.rejects(load(async () => ({ ok: false, status: 404 })), /HTTP 404/);
  await assert.rejects(load(async () => { throw new TypeError('Failed to fetch'); }), /Failed to fetch/);
  assert.deepEqual(failures, ['HTTP 404 loading http://127.0.0.1/lf2_kate.wasm', 'Failed to fetch']);
});

async function startFrameLoop(wasmOptions) {
  const listeners = new Map();
  const canvasListeners = new Map();
  let rafCallback = null;
  let presents = 0;
  const canvas = {
    focus() {},
    getBoundingClientRect: () => ({ left: 0, top: 0, width: 794, height: 550 }),
    addEventListener: (evt, fn) => canvasListeners.set(evt, fn),
    getContext: kind => (kind === '2d' ? {
      createImageData: (w, h) => ({ width: w, height: h, data: new Uint8ClampedArray(w * h * 4) }),
      putImageData() { presents++; },
    } : null),
  };
  const document = {
    hidden: false,
    currentScript: { src: 'http://127.0.0.1/lf2_kate.js' },
    getElementById: id => (id === 'canvas' ? canvas : null),
    addEventListener: (evt, fn) => listeners.set(evt, fn),
  };
  const sandbox = {
    console, TextEncoder, TextDecoder, WebAssembly,
    performance: { now: () => 0 },
    requestAnimationFrame(cb) { rafCallback = cb; return 1; },
    addEventListener() {},
    document,
    Module: { canvas, noInitialRun: true, wasmBinary: buildTestWasm(wasmOptions) },
  };
  sandbox.window = sandbox;
  vm.runInNewContext(LOADER_SRC, sandbox, { filename: 'web/lf2_loader.js' });
  const Module = await sandbox.Module.ready;
  Module.callMain([]);
  return {
    // Runs one display frame and returns how many pictures it put on the canvas.
    frame() {
      const before = presents;
      rafCallback(16);
      return presents - before;
    },
    setHidden(hidden) {
      document.hidden = hidden;
      listeners.get('visibilitychange')();
    },
    restoreContext: () => canvasListeners.get('contextrestored')(),
    hold: Module.holdFrames,
    before(work) { Module.beforeFrame = work; },
    ticks: Module._test_get_ticks,
  };
}

test('presents only new pictures, and repaints after the canvas may have been lost', async () => {
  const page = await startFrameLoop({ frameSerial: true });
  assert.deepEqual(Array.from({ length: 7 }, page.frame), [1, 1, 0, 1, 0, 1, 0]);

  // Serial changes on even frames; the odd ones below repaint for another reason.
  assert.equal(page.frame(), 1);
  page.setHidden(true);
  page.setHidden(false);
  assert.equal(page.frame(), 1);
  assert.equal(page.frame(), 1);
  page.restoreContext();
  assert.equal(page.frame(), 1);
});

test('the game stands still while the page holds it', async () => {
  const page = await startFrameLoop({ frameSerial: false });
  page.frame();
  page.hold(true);
  assert.deepEqual([page.frame(), page.frame(), page.ticks()], [0, 0, 1]);
  page.hold(false);
  assert.deepEqual([page.frame(), page.ticks()], [1, 2]);
});

test('a page with an engine that has no rollback for rooms says so', async () => {
  const sandbox = {
    console, TextEncoder, TextDecoder, WebAssembly, addEventListener() {},
    document: { currentScript: { src: 'http://127.0.0.1/lf2_kate.js' }, getElementById: () => null, addEventListener() {} },
    Module: { noInitialRun: true, wasmBinary: buildTestWasm() },
  };
  sandbox.window = sandbox;
  vm.runInNewContext(LOADER_SRC, sandbox, { filename: 'web/lf2_loader.js' });
  const { rollback } = sandbox.Module;
  const check = () => {
    assert.equal(rollback.rules(), 0);
    assert.equal(rollback.beginRoom({ mode: 0, map: 0, difficulty: 1, hp: 500, seed: 1, slot: 0, slots: Array(8).fill(0) }), false);
    assert.equal(rollback.startHash(), 0);
    assert.equal(rollback.start(), false);
    assert.equal(rollback.advance(16), false);
    assert.equal(rollback.receive(0, new Uint8Array(48)), false);
    assert.equal(rollback.takeDatagrams().length, 0);
    assert.equal(rollback.phase(), 'none');
    assert.equal(rollback.outcome(), null);
    rollback.clearInput();
  };
  check(); // Before the engine is there.
  await sandbox.Module.ready;
  check();
});

test('what a page does before each frame is in the picture of that frame', async () => {
  const page = await startFrameLoop({ frameSerial: false });
  const seen = [];
  page.before(time => seen.push([time, page.ticks()]));
  page.frame();
  page.hold(true);
  page.frame();
  assert.equal(seen.length, 1);
  assert.equal(typeof seen[0][0], 'number');
  assert.equal(seen[0][1], 0, 'the frame has not run yet');
});

test('wasm without lf2_frame_serial is presented every frame', async () => {
  const page = await startFrameLoop({ frameSerial: false });
  assert.deepEqual(Array.from({ length: 4 }, page.frame), [1, 1, 1, 1]);
});
