'use strict';
// Runs lf2-bench inside Node's WebAssembly engine. See README.md next to this file.
const fs = require('node:fs');
const path = require('node:path');

const EDITIONS = ['vanilla', 'ver1', 'ver2', 'ver3', 'ntsd'];
const SAMPLE_TARGET_MS = 0.5;
const SAMPLES = 401;
const CASE_BUDGET_MS = 3000;

function usage(message) {
  console.error(message);
  console.error('usage: node wasm.cjs <lf2-bench.wasm> [--trace] [--edition NAME] [FILTER]');
  process.exit(2);
}

function findDist() {
  if (process.env.LF2_DIST_DIR) return process.env.LF2_DIST_DIR;
  for (let dir = __dirname; ; dir = path.dirname(dir)) {
    const dist = path.join(dir, 'dist');
    if (fs.existsSync(path.join(dist, 'manifests')) && fs.existsSync(path.join(dist, 'cas'))) return dist;
    if (dir === path.dirname(dir)) return null;
  }
}

async function instantiate(wasmPath) {
  const { instance } = await WebAssembly.instantiate(fs.readFileSync(wasmPath), {});
  const ex = instance.exports;
  const readShared = (ptr) =>
    Buffer.from(new Uint8Array(ex.memory.buffer, ptr >>> 0, ex.bench_buffer_len())).toString('utf8');
  return { ex, readShared };
}

function addEdition(ex, dist, edition) {
  const manifest = JSON.parse(fs.readFileSync(path.join(dist, 'manifests', `${edition}.json`), 'utf8'));
  for (const [logical, { url }] of Object.entries(manifest.files)) {
    if (!/\.(dat|txt|bmp)$/i.test(logical)) continue;
    const name = Buffer.from(logical, 'utf8');
    const data = fs.readFileSync(path.join(dist, url));
    const ptr = ex.bench_buffer(name.length + data.length) >>> 0;
    const memory = new Uint8Array(ex.memory.buffer);
    memory.set(name, ptr);
    memory.set(data, ptr + name.length);
    ex.bench_add_file(name.length);
  }
}

function measure({ ex, readShared }, index, filter) {
  const name = readShared(ex.bench_case_name(index));
  if (!name.includes(filter)) return;
  const timeRuns = (runs) => {
    const start = performance.now();
    ex.bench_run(index, runs);
    return performance.now() - start;
  };
  // Long enough for V8 to replace its baseline code with optimised code.
  for (const start = performance.now(); performance.now() - start < 300;) timeRuns(1);
  let runs = 1;
  while (timeRuns(runs) < SAMPLE_TARGET_MS) runs *= 2;
  const samples = [];
  const started = performance.now();
  while (samples.length < SAMPLES && (samples.length < 9 || performance.now() - started < CASE_BUDGET_MS)) {
    samples.push((timeRuns(runs) * 1000) / runs);
  }
  samples.sort((a, b) => a - b);
  const cell = (value) => value.toFixed(2).padStart(12);
  console.log(name.padEnd(34) + cell(samples[samples.length >> 1]) + cell(samples[0]) + String(samples.length).padStart(9));
}

async function main() {
  const args = process.argv.slice(2);
  const wasmPath = args.shift();
  if (!wasmPath) usage('missing the path of the module');
  let trace = false;
  let filter = '';
  const editions = [];
  while (args.length) {
    const arg = args.shift();
    if (arg === '--trace') trace = true;
    else if (arg === '--edition') editions.push(args.shift());
    else filter = arg;
  }
  for (const edition of editions) if (!EDITIONS.includes(edition)) usage(`unknown edition ${edition}`);
  const dist = findDist();

  if (trace) {
    if (!dist) usage('no dist/ with cas/ and manifests/ (set LF2_DIST_DIR)');
    for (const edition of editions.length ? editions : EDITIONS) {
      const { ex, readShared } = await instantiate(wasmPath);
      addEdition(ex, dist, edition);
      process.stdout.write(readShared(ex.bench_trace(EDITIONS.indexOf(edition), 3)));
    }
    return;
  }

  console.log('case'.padEnd(34) + 'median us'.padStart(12) + 'min us'.padStart(12) + 'samples'.padStart(9));
  const synthetic = await instantiate(wasmPath);
  const count = synthetic.ex.bench_load_cases(-1);
  for (let i = 0; i < count; i++) measure(synthetic, i, filter);
  if (!dist) {
    console.log('no dist/ on this machine, skipping the cases with real frames');
    return;
  }
  for (const edition of editions.length ? editions : ['vanilla']) {
    const host = await instantiate(wasmPath);
    addEdition(host.ex, dist, edition);
    const n = host.ex.bench_load_cases(EDITIONS.indexOf(edition));
    for (let i = 0; i < n; i++) measure(host, i, filter);
  }
}

main().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
