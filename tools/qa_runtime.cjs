// Load only the game data used for simulation, from a local Web asset build.
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const EDITIONS = ['vanilla', 'ver1', 'ver2', 'ver3', 'ntsd'];

function resolveQaModule(skills) {
  const name = skills ? 'qa_skills.cjs' : 'qa.cjs';
  const primary = path.resolve(__dirname, '../target/qa', name);
  if (fs.existsSync(primary)) return primary;
  throw new Error(`Missing QA Wasm runner (${primary}); run: python tools/build_engine.py --qa`);
}

// Copies the files of an edition whose names match `types` into the memory of the engine, which unpacks the compressed
// ones itself. They go into `folder`, which starts and ends with a slash. Returns the manifest.
exports.mount = function mount(Module, dist, edition, types, folder = '/') {
  const manifest = JSON.parse(fs.readFileSync(path.join(dist, 'manifests', edition + '.json')));
  for (const [file, {url}] of Object.entries(manifest.files)) {
    if (!types.test(file)) continue;
    // cas/<content>.dat, or cas/<content>-<bytes>.dat.zst if it is compressed.
    if (!/^cas\/[a-f0-9-]+\.[a-z]+(\.zst)?$/i.test(url) || file.split('/').includes('..')) {
      throw new Error('Unexpected manifest entry ' + file);
    }
    Module.FS.mkdirTree(folder + path.posix.dirname(file));
    Module.FS.writeFile(folder + file, fs.readFileSync(path.join(dist, url)));
  }
  return manifest;
};

exports.open = async function open(edition, skills = false) {
  const factory = require(resolveQaModule(skills));
  const idx = EDITIONS.indexOf(edition);
  if (idx < 0) throw new Error('Unknown edition ' + edition);
  // A worktree has no game files of its own. LF2_DIST_DIR names those of the main checkout.
  const root = process.env.LF2_DIST_DIR || path.resolve(__dirname, '../dist');
  const Module = await factory();
  globalThis.window ??= {}; // Optional music callbacks in the Web audio bridge.
  const manifest = exports.mount(Module, root, edition, /\.(dat|txt)$/i);
  if (!Module._qa_init(idx)) throw new Error('Failed to load game data for ' + edition);
  return { Module, manifest };
};

// The same engine behind the loader of the page, which has what qa.cjs lacks, such as Module.rollback. There is nothing
// to draw on. The fighters of `guests`, which are other editions, play along.
exports.openPage = async function openPage(edition, guests = []) {
  const web = path.resolve(__dirname, '../web/lf2_loader.js');
  const element = () => null;
  const page = {
    console, TextEncoder, TextDecoder, WebAssembly, performance, addEventListener() {},
    document: {currentScript: {src: 'http://127.0.0.1/lf2_kate.js'}, getElementById: element, addEventListener() {}},
    Module: {noInitialRun: true, wasmBinary: fs.readFileSync(path.resolve(__dirname, '../target/qa/qa.wasm'))},
  };
  page.window = page;
  vm.runInNewContext(fs.readFileSync(web, 'utf8'), page, {filename: web});
  const Module = await page.Module.ready;
  const root = process.env.LF2_DIST_DIR || path.resolve(__dirname, '../dist');
  const types = /\.(dat|txt)$/i;
  const manifest = exports.mount(Module, root, edition, types);
  for (const guest of guests) exports.mount(Module, root, guest, types, `/guest/${guest}/`);
  if (Module.setGuests(guests).length !== guests.length) throw new Error('The engine does not know all of ' + guests);
  if (!Module._qa_init(EDITIONS.indexOf(edition))) throw new Error('Failed to load game data for ' + edition);
  return {Module, manifest};
};
