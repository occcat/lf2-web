// Load only the game data used for simulation, from a local Web asset build.
const fs = require('node:fs');
const path = require('node:path');


function resolveQaModule(skills) {
  const name = skills ? 'qa_skills.cjs' : 'qa.cjs';
  const primary = path.resolve(__dirname, '../target/qa', name);
  if (fs.existsSync(primary)) return primary;
  throw new Error(`Missing QA Wasm runner (${primary}); run: python tools/build_engine.py --qa`);
}

// Copies the files of an edition whose names match `types` into the memory of the engine, which unpacks the compressed
// ones itself. Returns the manifest.
exports.mount = function mount(Module, dist, edition, types) {
  const manifest = JSON.parse(fs.readFileSync(path.join(dist, 'manifests', edition + '.json')));
  for (const [file, {url}] of Object.entries(manifest.files)) {
    if (!types.test(file)) continue;
    // cas/<content>.dat, or cas/<content>-<bytes>.dat.zst if it is compressed.
    if (!/^cas\/[a-f0-9-]+\.[a-z]+(\.zst)?$/i.test(url) || file.split('/').includes('..')) {
      throw new Error('Unexpected manifest entry ' + file);
    }
    Module.FS.mkdirTree('/' + path.posix.dirname(file));
    Module.FS.writeFile('/' + file, fs.readFileSync(path.join(dist, url)));
  }
  return manifest;
};

exports.open = async function open(edition, skills = false) {
  const factory = require(resolveQaModule(skills));
  const idx = ['vanilla', 'ver1', 'ver2', 'ver3', 'ntsd'].indexOf(edition);
  if (idx < 0) throw new Error('Unknown edition ' + edition);
  // A worktree has no game files of its own. LF2_DIST_DIR names those of the main checkout.
  const root = process.env.LF2_DIST_DIR || path.resolve(__dirname, '../dist');
  const Module = await factory();
  globalThis.window ??= {}; // Optional music callbacks in the Web audio bridge.
  const manifest = exports.mount(Module, root, edition, /\.(dat|txt)$/i);
  if (!Module._qa_init(idx)) throw new Error('Failed to load game data for ' + edition);
  return { Module, manifest };
};
