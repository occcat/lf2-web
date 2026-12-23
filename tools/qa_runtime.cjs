// Load only the game data used for simulation, from a local Web asset build.
const fs = require('node:fs');
const path = require('node:path');


exports.open = async function open(edition, skills = false) {
  const factory = skills ? require('../build_wasm_obj/qa_skills.cjs') : require('../build_wasm_obj/qa.cjs');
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
