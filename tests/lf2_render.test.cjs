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

// Enlarges textures the way the shader does at whole-number scales, and counts what reaches the canvas.
function fakeWebGL2(canvas, options) {
  let bound = null;
  let target = null;
  let viewport = [0, 0];
  let size = [0, 0];
  const lost = () => canvas.lost;
  const gl = {
    canvas, uploads: 0, draws: 0,
    MAX_RENDERBUFFER_SIZE: 'limit', RENDERER: 'renderer', COMPILE_STATUS: 1, LINK_STATUS: 1,
    getParameter: name => (name === 'limit' ? 16384 : 'Fake GPU'),
    getExtension: () => null,
    getError: () => 0,
    createShader: () => ({}), shaderSource() {}, compileShader() {},
    getShaderParameter: () => !options.brokenShader && !lost(),
    getShaderInfoLog: () => 'syntax error',
    createProgram: () => ({}), attachShader() {}, linkProgram() {}, useProgram() {},
    getProgramParameter: () => !lost(),
    getProgramInfoLog: () => '',
    getUniformLocation: (_, name) => name,
    uniform2f(name, a, b) { if (name === 'u_size') size = [a, b]; },
    createTexture: () => ({ pixels: null }),
    deleteTexture() {},
    bindTexture(_, texture) { bound = texture; },
    texStorage2D(_, levels, format, width, height) { bound.size = [width, height]; },
    texParameteri() {},
    texSubImage2D(_, level, x, y, width, height, format, type, pixels) {
      if (options.uploadError) throw new Error(options.uploadError);
      bound.pixels = pixels.slice();
      if (pixels.length === FRAME_BYTES) gl.uploads++;
    },
    createFramebuffer: () => ({}), deleteFramebuffer() {},
    bindFramebuffer(_, framebuffer) { target = framebuffer; },
    framebufferTexture2D() {},
    viewport(x, y, width, height) { viewport = [width, height]; },
    drawArrays() {
      if (!target) { gl.draws++; canvas.shown = [viewport, bound.pixels && bound.pixels.slice(0, 4)]; return; }
      const [w, h] = size, [ow, oh] = viewport;
      const out = new Uint8Array(ow * oh * 4);
      for (let y = 0; y < oh; y++) for (let x = 0; x < ow; x++) {
        const from = (Math.floor((oh - 1 - y) * h / oh) * w + Math.floor(x * w / ow)) * 4;
        out.set(bound.pixels.subarray(from, from + 4), (y * ow + x) * 4);
      }
      if (options.wrongPixel) out[40] ^= 1;
      target.pixels = out;
    },
    readPixels(x, y, w, h, format, type, into) { into.set(target.pixels); },
  };
  return gl;
}

async function openPage({ search = '', renderMode, resizeObserver = true, ...gpu } = {}) {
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
        layer.gl = layer.gl || fakeWebGL2(layer, gpu);
        return layer.gl;
      },
    };
    page.layers.push(layer);
    return layer;
  };
  const memory = new WebAssembly.Memory({ initial: 40 });
  const exports = {
    memory, main: () => 0, lf2_frame_tick() { page.ticks = (page.ticks || 0) + 1; },
    lf2_frame_rgba_ptr: () => 1024, lf2_frame_serial: () => page.serial,
  };
  const sandbox = {
    console: { info() {}, error: console.error }, TextEncoder, TextDecoder,
    WebAssembly: { instantiate: async () => ({ instance: { exports } }) },
    performance: { now: () => 0 }, devicePixelRatio: 2, location: { search },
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
  assert.deepEqual([page.status().path, page.status().reason], ['gpu-scale', '']);
  const { uploads } = page.layers[0].gl;
  page.frame(16);
  assert.equal(page.layers[0].gl.uploads, uploads + 1, 'the new texture gets the current picture');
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
