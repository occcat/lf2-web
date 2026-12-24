'use strict';
// How web/lf2_loader.js picks a render path and falls back, against a WebGL2 stand-in. What a real
// GPU draws is checked by the loader's own self-check when the page starts.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const LOADER = fs.readFileSync(path.join(__dirname, '../web/lf2_loader.js'), 'utf8');
const FRAME_BYTES = 794 * 550 * 4;
// Where the stand-in for Wasm keeps the software picture, the test picture and its replies.
const SOFTWARE_AT = 1024, EXPECTED_AT = 1800000, REPLY_AT = 3600000, TEXTS_AT = 3700000;

// Enlarges textures the way the shader does at whole-number scales, and counts what reaches the canvas.
// The compose shader just produces the test picture.
function fakeWebGL2(canvas, options, page) {
  const units = {};
  let unit = 0;
  let program = null;
  let bound = null;
  let target = null;
  let viewport = [0, 0];
  let size = [0, 0];
  const lost = () => canvas.lost;
  const gl = {
    canvas, uploads: 0, draws: 0, composed: 0, pages: [], rows: [],
    TEXTURE0: 0, TEXTURE1: 1, TEXTURE_2D: '2d', TEXTURE_2D_ARRAY: 'array', RGBA8: 'rgba8',
    MAX_RENDERBUFFER_SIZE: 'limit', RENDERER: 'renderer', COMPILE_STATUS: 1, LINK_STATUS: 1,
    getParameter: name => (name === 'limit' ? 16384 : options.renderer || 'Fake GPU'),
    getExtension: name => (name === 'KHR_parallel_shader_compile' && 'compiling' in options
      ? { COMPLETION_STATUS_KHR: 'done' } : null),
    getError: () => 0,
    createShader: () => ({}), shaderSource(shader, source) { shader.source = source; }, compileShader() {},
    getShaderInfoLog: () => 'syntax error',
    createProgram: () => ({ source: '' }), linkProgram() {}, useProgram(next) { program = next; },
    attachShader(next, shader) { next.source += shader.source; },
    getProgramParameter(next, name) {
      if (name === 'done') return !next.source.includes('COMPOSE') || !options.compiling;
      return !lost() && !options.brokenShader && !(options.brokenComposer && next.source.includes('COMPOSE'));
    },
    getProgramInfoLog: () => '',
    uniform1i() {},
    getUniformLocation: (_, name) => name,
    uniform2f(name, a, b) { if (name === 'u_size') size = [a, b]; },
    createTexture: () => ({ pixels: null }),
    deleteTexture() {},
    activeTexture(next) { unit = next; },
    bindTexture(kind, texture) { units[unit + kind] = texture; if (kind === '2d') bound = texture; },
    texStorage3D() {},
    texSubImage3D(_, level, x, y, layer, width, height, depth, format, type, pixels) {
      gl.pages.push([layer, x, y, width, height, pixels[0]]);
    },
    texStorage2D(_, levels, format, width, height) { bound.size = [width, height]; },
    texParameteri() {},
    texSubImage2D(_, level, x, y, width, height, format, type, pixels) {
      if (options.uploadError) throw new Error(options.uploadError);
      if (unit) { gl.rows.push([unit, width, height, pixels.length, pixels[0]]); return; }
      bound.pixels = pixels.slice();
      if (pixels.length === FRAME_BYTES) gl.uploads++;
    },
    createFramebuffer: () => ({}), deleteFramebuffer() {},
    bindFramebuffer(_, framebuffer) { target = framebuffer; },
    framebufferTexture2D(_, attachment, kind, texture) { target.texture = texture; },
    viewport(x, y, width, height) { viewport = [width, height]; },
    drawArrays() {
      if (!target) { gl.draws++; canvas.shown = [viewport, bound.pixels && bound.pixels.slice(0, 4)]; return; }
      if (program.source.includes('COMPOSE')) {
        if (options.composeError) throw new Error(options.composeError);
        gl.composed++;
        target.texture.pixels = new Uint8Array(page.memory.buffer, EXPECTED_AT, FRAME_BYTES).slice();
        if (options.wrongComposed) target.texture.pixels[4000] ^= 1;
        return;
      }
      const [w, h] = size, [ow, oh] = viewport;
      const out = new Uint8Array(ow * oh * 4);
      for (let y = 0; y < oh; y++) for (let x = 0; x < ow; x++) {
        const from = (Math.floor((oh - 1 - y) * h / oh) * w + Math.floor(x * w / ow)) * 4;
        out.set(bound.pixels.subarray(from, from + 4), (y * ow + x) * 4);
      }
      if (options.wrongPixel) out[40] ^= 1;
      target.texture.pixels = out;
    },
    readPixels(x, y, w, h, format, type, into) { into.set(target.texture.pixels); },
  };
  return gl;
}

// `drawing` stands for a Wasm that can prepare pictures for the GPU.
async function openPage({ search = '', renderMode, resizeObserver = true, drawing = false, ...gpu } = {}) {
  const page = { puts: 0, paths: [], observers: [], layers: [], serial: 1, gpu };
  const listeners = () => {
    const map = new Map();
    return { map, addEventListener: (name, fn) => map.set(name, fn) };
  };
  const parent = {
    inserted: [], clientLeft: 0, clientTop: 0,
    getBoundingClientRect: () => ({ left: 10, top: 20, width: 800, height: 600 }),
    insertBefore(node, before) { this.inserted.push([node, before]); node.offsetParent = parent; },
  };
  const canvas = {
    ...listeners(), parentNode: parent, nextSibling: 'overlay', focus() {},
    getBoundingClientRect: () => ({ left: 13, top: 25, width: 397, height: 275 }),
    getContext: kind => (kind === '2d' ? {
      createImageData: (w, h) => ({ data: new Uint8ClampedArray(w * h * 4) }),
      putImageData() { page.puts++; },
    } : null),
  };
  const createElement = () => {
    const layer = {
      ...listeners(), style: {}, width: 300, height: 150, setAttribute() {},
      getContext(kind, attributes) {
        page.attributes = attributes;
        if (kind !== 'webgl2' || gpu.unavailable) return null;
        layer.gl = layer.gl || fakeWebGL2(layer, gpu, page);
        return layer.gl;
      },
    };
    page.layers.push(layer);
    return layer;
  };
  const memory = page.memory = new WebAssembly.Memory({ initial: 60 });
  const exports = {
    memory, main: () => 0, lf2_frame_tick() { page.ticks = (page.ticks || 0) + 1; },
    lf2_frame_rgba_ptr: () => SOFTWARE_AT, lf2_frame_serial: () => page.serial,
  };
  if (drawing) {
    const text = (at, value) => {
      new Uint8Array(memory.buffer).set(new TextEncoder().encode(`${value}\0`), at);
      return at;
    };
    const reply = words => {
      new Uint32Array(memory.buffer).set(words, REPLY_AT / 4);
      return REPLY_AT;
    };
    new Uint8Array(memory.buffer).fill(7, EXPECTED_AT, EXPECTED_AT + FRAME_BYTES);
    Object.assign(page, { switches: [], due: 0, tooComplex: false });
    Object.assign(exports, {
      lf2_gpu_abi: () => (drawing === 'other version' ? 99 : 1),
      lf2_gpu_shader: () => text(TEXTS_AT, '#version 300 es COMPOSE'),
      lf2_gpu_set_enabled(on) { page.switches.push(on); page.due = on ? 2 : 0; },
      lf2_gpu_self_test() { page.due = 1; return EXPECTED_AT; },
      lf2_gpu_picture: () => (page.tooComplex ? 0 : reply([SOFTWARE_AT, 2, SOFTWARE_AT, 3])),
      lf2_gpu_next_page: () => (page.due-- > 0 ? reply([3, 128, 256, 128, 64, SOFTWARE_AT]) : 0),
      lf2_gpu_status_json: () => text(TEXTS_AT, `{"problem":"${page.tooComplex ? 'too many' : ''}"}`),
    });
  }
  const sandbox = {
    console: { info() {}, error: console.error }, TextEncoder, TextDecoder,
    WebAssembly: { instantiate: async () => ({ instance: { exports } }) },
    performance: { now: () => 0 }, devicePixelRatio: 2, location: { search },
    navigator: { userAgent: 'Fake Browser' },
    requestAnimationFrame(callback) { page.frame = callback; return 1; },
    addEventListener() {},
    document: { hidden: false, currentScript: null, getElementById: () => canvas, addEventListener() {}, createElement },
    Module: {
      canvas, noInitialRun: true, wasmBinary: new Uint8Array(8), renderMode,
      onRenderPath: status => page.paths.push(status.path),
    },
  };
  if (resizeObserver) {
    sandbox.ResizeObserver = class {
      constructor(callback) { this.callback = callback; page.observers.push(this); }
      observe(node, options) { this.node = node; this.options = options; }
    };
  }
  sandbox.window = sandbox;
  vm.runInNewContext(LOADER, sandbox, { filename: 'web/lf2_loader.js' });
  page.Module = await sandbox.Module.ready;
  page.Module.callMain([]);
  // Runs one display frame showing a new picture.
  page.show = () => { page.serial++; page.frame(16); };
  page.status = () => page.Module.renderStatus();
  page.lose = () => {
    const [layer] = page.layers;
    layer.lost = true;
    layer.map.get('webglcontextlost')({ preventDefault() { page.prevented = true; } });
  };
  page.restore = () => {
    const [layer] = page.layers;
    layer.lost = false;
    layer.map.get('webglcontextrestored')();
  };
  return page;
}

test('uses the GPU by default, at the resolution of the screen and exactly over the canvas', async () => {
  const page = await openPage();
  assert.equal(page.status().path, 'gpu-scale');
  assert.equal(page.status().gpu, 'Fake GPU');
  assert.deepEqual([...page.status().size], [794, 550], '397x275 CSS pixels at a device pixel ratio of 2');
  assert.ok(!page.attributes.preserveDrawingBuffer);
  const [layer] = page.layers;
  assert.deepEqual([layer.style.left, layer.style.top, layer.style.width], ['3px', '5px', '397px']);

  page.show();
  page.show();
  page.frame(16);
  assert.equal(layer.gl.uploads, 2, 'one upload per new picture');
  assert.equal(page.puts, 0);

  const sizes = page.observers.find(observer => observer.node === layer);
  const draws = layer.gl.draws;
  sizes.callback([{ devicePixelContentBoxSize: [{ inlineSize: 1501, blockSize: 1040 }] }]);
  assert.deepEqual([layer.width, layer.height], [1501, 1040]);
  assert.equal(layer.gl.draws, draws + 1, 'resizing blanks the canvas, so it is drawn again at once');
  assert.equal(layer.gl.uploads, 2);
});

for (const [name, options, reason] of [
  ['WebGL2 is missing', { unavailable: true }, /unavailable/],
  ['the shader does not compile', { brokenShader: true }, /syntax error/],
  ['the self-check reads back a wrong pixel', { wrongPixel: true }, /self-check/],
  ['the page cannot observe sizes', { resizeObserver: false }, /stack/],
  ['Windows emulates the graphics card', {
    renderer: 'ANGLE (Microsoft, Microsoft Basic Render Driver (0x0000008C) Direct3D11 vs_5_0 ps_5_0, D3D11)',
  }, /without a graphics card/],
  ['Chrome emulates the graphics card', {
    renderer: 'ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero) (0x0000C0DE)), SwiftShader driver)',
  }, /without a graphics card/],
  ['Firefox emulates the graphics card', { renderer: 'llvmpipe, or similar' }, /without a graphics card/],
]) {
  test(`draws with Canvas2D when ${name}`, async () => {
    const page = await openPage(options);
    assert.equal(page.status().path, 'canvas2d');
    assert.match(page.status().reason, reason);
    page.show();
    assert.equal(page.puts, 1);
  });
}

test('the player and the address can keep the GPU out', async () => {
  for (const options of [{ search: '?ed=ver1&render=cpu' }, { renderMode: 'cpu' }]) {
    const page = await openPage(options);
    assert.deepEqual([page.status().path, page.status().mode, page.layers.length], ['canvas2d', 'cpu', 0]);
    page.show();
    page.Module.setRenderMode('auto');
    assert.equal(page.status().path, 'gpu-scale');
    assert.equal(page.layers[0].gl.uploads, 1, 'the current picture moves over at once');
    page.Module.setRenderMode('cpu');
    assert.equal(page.status().path, 'canvas2d');
    assert.equal(page.layers[0].style.display, 'none');
    page.Module.setRenderMode('nonsense');
    assert.equal(page.status().mode, 'cpu');
  }
  const page = await openPage({ search: '?render=auto', renderMode: 'cpu' });
  assert.equal(page.status().path, 'gpu-scale', 'the address wins over the stored choice');
});

test('a lost context moves the running game to Canvas2D and back', async () => {
  const page = await openPage();
  page.show();
  page.lose();
  assert.ok(page.prevented, 'otherwise the browser never restores it');
  assert.deepEqual([page.status().path, page.puts], ['canvas2d', 1], 'the picture is back before the next frame');
  page.show();
  assert.equal(page.puts, 2);
  page.Module.setRenderMode('cpu');
  page.Module.setRenderMode('auto');
  assert.equal(page.status().path, 'canvas2d', 'still lost');

  page.restore();
  assert.equal(page.status().path, 'gpu-scale');
  const { uploads } = page.layers[0].gl;
  page.frame(16);
  assert.equal(page.layers[0].gl.uploads, uploads + 1, 'the new texture gets the current picture');
});

test('one report tells what happened, even after the GPU is gone', async () => {
  const page = await openPage({ drawing: true });
  page.show();
  assert.equal(page.Module.renderDiagnostics().wrongPixels, 794 * 550, 'the software picture here is black');
  page.lose();
  const report = page.Module.renderDiagnostics();
  assert.deepEqual([report.path, report.reason, report.gpu], ['canvas2d', 'GPU context lost', 'Fake GPU']);
  assert.deepEqual([report.browser, report.pixelRatio, report.wrongPixels], ['Fake Browser', 2, null]);
  assert.deepEqual(Array.from(report.history, change => change.path), ['gpu-scale', 'gpu-compose', 'canvas2d']);
});

test('stops returning to a GPU that keeps failing until the player asks', async () => {
  const page = await openPage();
  for (let i = 0; i < 3; i++) { page.lose(); page.restore(); }
  assert.equal(page.status().path, 'canvas2d');
  assert.match(page.status().reason, /3 times/);
  page.Module.setRenderMode('cpu');
  page.Module.setRenderMode('auto');
  assert.equal(page.status().path, 'gpu-scale');
});

test('an exception while presenting falls back within the same frame', async () => {
  const page = await openPage();
  page.show();
  page.gpu.uploadError = 'out of memory';
  page.show();
  assert.deepEqual([page.status().path, page.status().reason, page.puts], ['canvas2d', 'out of memory', 1]);
});

test('draws on the GPU when the engine can prepare pictures for it', async () => {
  const page = await openPage({ drawing: true });
  assert.equal(page.status().path, 'gpu-scale', 'until the first picture is due');
  page.show();
  const { gl } = page.layers[0];
  assert.deepEqual([page.status().path, page.status().reason], ['gpu-compose', '']);
  assert.deepEqual(page.paths, ['gpu-scale', 'gpu-compose']);
  assert.deepEqual(page.switches, [1]);
  assert.equal(gl.uploads, 0, 'the software picture is not needed');
  assert.equal(gl.composed, 2, 'the self test and the picture');
  assert.deepEqual(gl.pages, Array(3).fill([3, 128, 256, 128, 64, 0]));
  assert.deepEqual(gl.rows.slice(-2), [[2, 256, 2, 2048, 0], [3, 1024, 3, 3072, 0]]);
  assert.deepEqual([...page.layers[0].shown[1]], [7, 7, 7, 7], 'the composed picture is enlarged');
  assert.equal(page.Module.countWrongPixels(), 794 * 550, 'the software picture here is black');

  page.frame(16);
  assert.equal(gl.composed, 2, 'nothing to do without a new picture');

  page.tooComplex = true;
  page.show();
  assert.deepEqual([gl.uploads, gl.composed, page.status().path], [1, 2, 'gpu-compose']);
  assert.equal(page.status().drawing.problem, 'too many');
  page.tooComplex = false;
  page.show();
  assert.deepEqual([gl.uploads, gl.composed], [1, 3], 'the next picture may fit again');
});

for (const [name, options, reason] of [
  ['the compose shader does not compile', { brokenComposer: true }, /syntax error/],
  ['the test picture has a wrong pixel', { wrongComposed: true }, /self-check: 1 wrong/],
  ['drawing throws', { composeError: 'no memory' }, /no memory/],
  ['the engine belongs to another version', { drawing: 'other version' }, /different versions/],
  ['the engine is older', { drawing: false }, /without GPU drawing/],
]) {
  test(`uploads software pictures when ${name}`, async () => {
    const page = await openPage({ drawing: true, ...options });
    page.show();
    page.show();
    assert.equal(page.status().path, 'gpu-scale');
    assert.match(page.status().reason, reason);
    assert.equal(page.layers[0].gl.uploads, 2);
    assert.ok(!page.switches || page.switches.at(-1) !== 1, 'the engine draws by itself');
  });
}

test('an exception while drawing moves the same picture to the software path', async () => {
  const page = await openPage({ drawing: true });
  page.show();
  page.gpu.composeError = 'no memory';
  page.show();
  assert.deepEqual([page.status().path, page.status().reason], ['gpu-scale', 'no memory']);
  assert.equal(page.layers[0].gl.uploads, 1);
  assert.deepEqual(page.switches, [1, 0]);
});

test('uploads software pictures while the shader compiles', async () => {
  const page = await openPage({ drawing: true, compiling: true });
  page.show();
  assert.deepEqual([page.status().path, page.layers[0].gl.uploads], ['gpu-scale', 1]);
  page.gpu.compiling = false;
  page.show();
  assert.deepEqual([page.status().path, page.layers[0].gl.uploads], ['gpu-compose', 1]);
});

test('every way back to the CPU returns drawing to the engine', async () => {
  const page = await openPage({ drawing: true });
  page.show();
  page.Module.setRenderMode('scale');
  assert.deepEqual([page.status().path, page.switches], ['gpu-scale', [1, 0]]);
  page.show();
  assert.equal(page.status().path, 'gpu-scale', 'chosen, so it stays');
  page.Module.setRenderMode('auto');
  assert.deepEqual([page.status().path, page.switches], ['gpu-compose', [1, 0, 1]]);
  page.Module.setRenderMode('cpu');
  assert.deepEqual([page.status().path, page.switches], ['canvas2d', [1, 0, 1, 0]]);

  page.Module.setRenderMode('auto');
  page.lose();
  assert.deepEqual([page.status().path, page.switches.at(-1)], ['canvas2d', 0]);
  page.restore();
  page.show();
  assert.deepEqual([page.status().path, page.switches.at(-1)], ['gpu-compose', 1], 'with an empty atlas');
});
