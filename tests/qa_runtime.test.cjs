const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');
const {mount} = require('../tools/qa_runtime.cjs');

// Mounts an edition whose manifest lists `files`, a table of names and addresses. A file in cas/ holds its address as text.
function load(t, files, types = /\.(dat|txt)$/i) {
  const dist = fs.mkdtempSync(path.join(os.tmpdir(), 'lf2-mount-'));
  t.after(() => fs.rmSync(dist, {recursive: true}));
  for (const folder of ['cas', 'manifests']) fs.mkdirSync(path.join(dist, folder));
  const manifest = {files: Object.fromEntries(Object.entries(files).map(([name, url]) => [name, {url}]))};
  // A name with a line break cannot be a file on Windows. Such an address has to be refused anyway.
  for (const url of Object.values(files).filter(url => /^cas\/\w[^/\n]*$/.test(url))) fs.writeFileSync(path.join(dist, url), url);
  fs.writeFileSync(path.join(dist, 'manifests/ntsd.json'), JSON.stringify(manifest));
  const [folders, written] = [[], {}];
  const FS = {mkdirTree: name => folders.push(name), writeFile: (name, bytes) => { written[name] = String(bytes); }};
  assert.deepEqual(mount({FS}, dist, 'ntsd', types), manifest);
  return {folders, written};
}

test('files are mounted as they are, compressed or not', t => {
  const {folders, written} = load(t, {
    'data/data.txt': 'cas/0123456789abcdef0123.txt',
    'data/naruto.dat': 'cas/0123456789abcdef0123-89abcdef.dat.zst',
    'sprite/naruto_0.bmp': 'cas/0123456789abcdef0124-89abcdef.bmp.zst',
  });
  assert.deepEqual(written, {
    '/data/data.txt': 'cas/0123456789abcdef0123.txt',
    '/data/naruto.dat': 'cas/0123456789abcdef0123-89abcdef.dat.zst',
  });
  assert.deepEqual(folders, ['/data', '/data']);
});

test('nothing outside cas/ is read, and nothing is written outside the folders of the game', t => {
  for (const url of ['cas/../secret.dat', 'cas/..', 'cas/a/../../b.dat', '../cas/1.dat', '/cas/1.dat', 'bgm/1.dat',
    'cas/1.dat.zst/../2.dat', 'cas/a\\..\\b.dat', 'https://here/cas/1.dat', 'cas/1.dat\n']) {
    assert.throws(() => load(t, {'data/a.dat': url}), /Unexpected manifest entry data\/a\.dat/, url);
  }
  assert.throws(() => load(t, {'data/../../a.dat': 'cas/1.dat'}), /Unexpected manifest entry/);
});
