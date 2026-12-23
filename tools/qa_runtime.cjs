// Load only the game data used for simulation, from a local Web asset build.
const fs = require('node:fs');
const path = require('node:path');


function resolveQaModule(skills) {
  const name = skills ? 'qa_skills.cjs' : 'qa.cjs';
  const primary = path.resolve(__dirname, '../target/qa', name);
  if (fs.existsSync(primary)) return primary;
  const legacy = path.resolve(__dirname, '../build_wasm_obj', name);
  if (fs.existsSync(legacy)) return legacy;
  throw new Error(`Missing QA Wasm runner (${primary}); run: python tools/build_engine.py --qa`);
}

exports.open = async function open(edition, skills = false) {
  const factory = require(resolveQaModule(skills));
  const idx = ['vanilla', 'ver1', 'ver2', 'ver3', 'ntsd'].indexOf(edition);
  if (idx < 0) throw new Error('Unknown edition ' + edition);
  const root = path.resolve(__dirname, '../dist');
  const manifest = JSON.parse(fs.readFileSync(path.join(root, 'manifests', edition + '.json')));
  const Module = await factory();
  globalThis.window ??= {}; // Optional music callbacks in the Web audio bridge.
  for (const [file, {url}] of Object.entries(manifest.files)) {
    if (!/\.(dat|txt)$/i.test(file)) continue;
    if (!/^cas\/[a-f0-9]+\.(dat|txt)$/i.test(url) || file.split('/').includes('..')) {
      throw new Error('Unexpected manifest entry ' + file);
    }
    Module.FS.mkdirTree('/' + path.posix.dirname(file));
    Module.FS.writeFile('/' + file, fs.readFileSync(path.join(root, url)));
  }
  if (!Module._qa_init(idx)) throw new Error('Failed to load game data for ' + edition);
  return { Module, manifest };
};
