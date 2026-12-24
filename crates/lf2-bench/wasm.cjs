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
  console.error('usage: node wasm.cjs <a.wasm> [b.wasm ...] [--edition NAME] [FILTER]');
  console.error('       node wasm.cjs <a.wasm> --trace [--edition NAME]');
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

/**
 * Times one case in every module. They take turns, one short sample each, so changes of the clock
 * frequency and load from other programs affect all of them alike.
 */
function measure(hosts, index, filter) {
  const name = hosts[0].readShared(hosts[0].ex.bench_case_name(index));
  if (!name.includes(filter)) return;
  const timeRuns = ({ ex }, runs) => {
    const start = performance.now();
    ex.bench_run(index, runs);
    return performance.now() - start;
  };
  const series = hosts.map((host) => {
    // Long enough for V8 to replace its baseline code with optimised code.
    for (const start = performance.now(); performance.now() - start < 300;) timeRuns(host, 1);
    let runs = 1;
    while (timeRuns(host, runs) < SAMPLE_TARGET_MS) runs *= 2;
    return { host, runs, samples: [] };
  });
  const started = performance.now();
  for (let n = 0; n < SAMPLES && (n < 9 || performance.now() - started < CASE_BUDGET_MS * hosts.length); n++) {
    for (const { host, runs, samples } of series) samples.push((timeRuns(host, runs) * 1000) / runs);
  }
  const medians = series.map(({ samples }) => samples.sort((a, b) => a - b)[samples.length >> 1]);
  const cells = medians.map((us) => `${us.toFixed(2)} ${`${(medians[0] / us).toFixed(2)}x`.padStart(8)}`.padStart(22));
  console.log(name.padEnd(34) + cells.join(''));
}

/** Runs all cases of one edition, or the synthetic ones if `edition` is undefined. */
async function measureAll(modules, dist, edition, filter) {
  const hosts = await Promise.all(modules.map(instantiate));
  if (edition) for (const { ex } of hosts) addEdition(ex, dist, edition);
  const counts = hosts.map(({ ex }) => ex.bench_load_cases(EDITIONS.indexOf(edition)));
  if (new Set(counts).size > 1) usage('the modules contain different cases');
  for (let i = 0; i < counts[0]; i++) measure(hosts, i, filter);
}

async function main() {
  const args = process.argv.slice(2);
  const modules = [];
  let trace = false;
  let filter = '';
  const editions = [];
  while (args.length) {
    const arg = args.shift();
    if (arg.endsWith('.wasm')) modules.push(arg);
    else if (arg === '--trace') trace = true;
    else if (arg === '--edition') editions.push(args.shift());
    else filter = arg;
  }
  if (!modules.length) usage('missing the path of a module');
  for (const edition of editions) if (!EDITIONS.includes(edition)) usage(`unknown edition ${edition}`);
  const dist = findDist();

  if (trace) {
    if (!dist) usage('no dist/ with cas/ and manifests/ (set LF2_DIST_DIR)');
    for (const edition of editions.length ? editions : EDITIONS) {
      const { ex, readShared } = await instantiate(modules[0]);
      addEdition(ex, dist, edition);
      process.stdout.write(readShared(ex.bench_trace(EDITIONS.indexOf(edition), 3)));
    }
    return;
  }

  console.log('median us'.padEnd(34) + modules.map((file) => path.basename(file, '.wasm').slice(-21).padStart(22)).join(''));
  await measureAll(modules, dist, undefined, filter);
  if (!dist) {
    console.log('no dist/ on this machine, skipping the cases with real frames');
    return;
  }
  for (const edition of editions.length ? editions : ['vanilla']) await measureAll(modules, dist, edition, filter);
}

main().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
