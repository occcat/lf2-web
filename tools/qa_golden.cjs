'use strict';

// Runs the scenarios of crates/lf2-golden inside the QA Wasm and compares every checkpoint with
// the golden files that the native tests use. Needs no game data.
//
//   python tools/build_engine.py --release --qa --no-web
//   node tools/qa_golden.cjs [suite ...]

const fs = require('node:fs');
const path = require('node:path');

const goldenDir = path.resolve(__dirname, '../crates/lf2-golden/golden');
const qaDir = path.resolve(__dirname, '../target/qa');
// Recorded with real game data, which this script does not load.
const nativeOnly = ['real-assets'];

/** Groups the lines of a golden file by scene. Skips `#` comments. */
function parse(text) {
  const scenes = new Map();
  for (const line of text.split(/\r?\n/)) {
    if (!line || line.startsWith('#')) continue;
    const [scene, frame, ...values] = line.split(' ');
    if (!scenes.has(scene)) scenes.set(scene, []);
    scenes.get(scene).push({frame, values});
  }
  return scenes;
}

/** Describes the first mismatch of every scene that differs. */
function compare(expected, actual) {
  const want = parse(expected);
  const got = parse(actual);
  const problems = [];
  for (const [scene, checkpoints] of want) {
    const others = got.get(scene) ?? [];
    for (const [i, {frame, values}] of checkpoints.entries()) {
      const other = others[i];
      if (!other || other.frame !== frame) {
        problems.push(`${scene}: checkpoint at frame ${frame} is missing`);
        break;
      }
      const changed = values.filter((value, k) => value !== other.values[k]);
      if (changed.length || values.length !== other.values.length) {
        const names = changed.map(value => value.split('=')[0]).join(', ');
        problems.push(`${scene}: first mismatch at frame ${frame} in ${names}\n` +
          `  native ${values.join(' ')}\n  wasm   ${other.values.join(' ')}`);
        break;
      }
    }
    if (others.length > checkpoints.length) {
      problems.push(`${scene}: ${others.length - checkpoints.length} checkpoints are not recorded`);
    }
  }
  for (const scene of got.keys()) {
    if (!want.has(scene)) problems.push(`${scene}: produced, but not recorded`);
  }
  return problems;
}

function recordedSuites() {
  return fs.readdirSync(goldenDir)
    .filter(file => file.endsWith('.txt'))
    .map(file => path.basename(file, '.txt'))
    .filter(suite => !nativeOnly.includes(suite));
}

async function main(args) {
  const known = recordedSuites();
  const unknown = args.filter(suite => !known.includes(suite));
  if (unknown.length) throw new Error(`Unknown suite ${unknown.join(', ')}, choose from ${known.join(', ')}`);

  const shim = path.join(qaDir, 'qa.cjs');
  if (!fs.existsSync(shim)) {
    throw new Error(`Missing ${shim}; run: python tools/build_engine.py --release --qa --no-web`);
  }
  const Module = await require(shim)();
  if (!Module._qa_golden) throw new Error('This QA Wasm predates qa_golden, build it again');

  let failed = false;
  for (const suite of args.length ? args : known) {
    const expected = fs.readFileSync(path.join(goldenDir, `${suite}.txt`), 'utf8');
    const start = performance.now();
    const actual = Module.ccall('qa_golden', 'string', ['string'], [suite]);
    const seconds = ((performance.now() - start) / 1000).toFixed(1);
    const problems = compare(expected, actual);
    const checkpoints = [...parse(actual).values()].reduce((sum, list) => sum + list.length, 0);
    if (!checkpoints) problems.push(`${suite}: the QA Wasm produced nothing`);
    console.log(`${problems.length ? 'FAIL' : 'ok'} ${suite}: ${checkpoints} checkpoints, ${seconds}s`);
    if (problems.length) {
      failed = true;
      console.log(problems.join('\n'));
    }
  }
  if (failed) process.exitCode = 1;
}

module.exports = {compare, parse, recordedSuites};

if (require.main === module) {
  main(process.argv.slice(2)).catch(error => {
    console.error(error.message);
    process.exitCode = 1;
  });
}
