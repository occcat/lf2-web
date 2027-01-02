const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');
const zlib = require('node:zlib');
const checks = require('../tools/page_checks.cjs');
const {keyEvent, keyOf} = require('../tools/page_browser.cjs');
const {followers} = require('../tools/page_seat_scenes.cjs');
const {describeBuild} = require('../tools/page_shots.cjs');

const {picture, encodePng, decodePng, decodeBmp, blit, fill, parseBackground, composeBackground, compare} = checks;

function bitmap(width, height, colorAt) {
  const stride = (width * 3 + 3) & ~3;
  const bytes = Buffer.alloc(54 + stride * height);
  bytes.write('BM', 0, 'latin1');
  bytes.writeUInt32LE(54, 10);
  bytes.writeUInt32LE(40, 14);
  bytes.writeInt32LE(width, 18);
  bytes.writeInt32LE(height, 22);
  bytes.writeUInt16LE(24, 28);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) bytes.writeUIntLE(colorAt(x, y), 54 + (height - 1 - y) * stride + x * 3, 3);
  }
  return bytes;
}

test('PNG files survive a round trip, and every filter type can be read', () => {
  const image = picture(5, 4);
  for (let i = 0; i < image.data.length; i++) image.data[i] = i * 0x03070b;
  assert.deepEqual(decodePng(encodePng(image)), image);

  // Filters 1 to 4 on RGBA rows whose decoded values are known.
  const rows = [[1, [9, 8, 7, 255, 1, 1, 1, 0]], [2, [1, 1, 1, 0, 1, 1, 1, 0]], [3, [5, 4, 4, 128, 0, 0, 0, 0]],
    [4, [0, 0, 0, 0, 2, 2, 2, 0]]];
  const chunk = (type, body) => {
    const bytes = Buffer.alloc(body.length + 12);
    bytes.writeUInt32BE(body.length, 0);
    bytes.write(type, 4, 'latin1');
    body.copy(bytes, 8);
    return bytes;
  };
  const header = Buffer.from([0, 0, 0, 2, 0, 0, 0, 4, 8, 6, 0, 0, 0]);
  const png = Buffer.concat([encodePng(picture(1, 1)).subarray(0, 8), chunk('IHDR', header),
    chunk('IDAT', zlib.deflateSync(Buffer.from(rows.flatMap(([type, row]) => [type, ...row])))),
    chunk('IEND', Buffer.alloc(0))]);
  assert.deepEqual([...decodePng(png).data],
    [0x090807, 0x0a0908, 0x0a0908, 0x0b0a09, 0x0a0808, 0x0a0908, 0x0a0808, 0x0c0b0a]);
});

test('bitmaps are read bottom-up, and black is transparent only with a colour key', () => {
  const bytes = bitmap(3, 2, (x, y) => (x === 1 ? 0 : 0x100000 * (y + 1) + x));
  assert.deepEqual([...decodeBmp(bytes).data], [0x100000, 0, 0x100002, 0x200000, 0, 0x200002]);
  assert.deepEqual([...decodeBmp(bytes, true).data], [0x100000, -1, 0x100002, 0x200000, -1, 0x200002]);
});

test('drawing is clipped at every edge', () => {
  const target = picture(4, 4);
  blit(target, picture(3, 3, 7), -2, -2);
  blit(target, picture(3, 3, 9), 3, 3);
  fill(target, 2, -5, 100, 6, 5);
  assert.deepEqual([...target.data], [7, 0, 5, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9]);
});

test('data files are read with and without the key', () => {
  const text = 'name: Test\nlayer: a.bmp layer_end';
  const key = Buffer.from('odBearBecauseHeIsVeryGoodSiuHungIsAGo');
  const secret = Buffer.concat([Buffer.alloc(123), Buffer.from(text).map((byte, i) => byte + key[i % key.length])]);
  assert.equal(checks.decodeData(secret, 'layer:'), text);
  assert.equal(checks.decodeData(Buffer.from(text), 'layer:'), text);
});

const BACKGROUND = `name: Test_Ground width: 1294 zboundary: 300 400
layer: rect: 4706 x: 0 y: 300 width: 794 height: 100 layer_end
layer: far.bmp transparency: 1 width: 894 x: 10 y: 5 height: 1 layer_end
layer: near.bmp width: 1294 x: 0 y: 350 loop: 600 layer_end
layer: blink.bmp width: 1294 x: 40 y: 20 cc: 4 c1: 2 c2: 3 layer_end`;

test('backgrounds scroll, repeat, blink and fill like the original', () => {
  const background = parseBackground(BACKGROUND);
  assert.deepEqual([background.name, background.width, background.near, background.far], ['Test Ground', 1294, 300, 400]);
  assert.deepEqual(checks.animationTicks(background), [0, 2]);

  const load = path => picture(2, 1, {'far.bmp': 0x111111, 'near.bmp': 0x222222, 'blink.bmp': 0x333333}[path]);
  const at = (image, x, y) => image.data[y * image.width + x];
  const left = composeBackground(background, load, 0, 0);
  assert.equal(at(left, 400, 320), 0x104f10, 'the original replaces this ground colour');
  assert.equal(at(left, 10, 5), 0x111111);
  assert.deepEqual([0, 600].map(x => at(left, x, 350)), [0x222222, 0x222222]);
  assert.equal(at(left, 40, 20), 0);

  // At the right end a layer has moved by its own width beyond the screen.
  const right = composeBackground(background, load, 500, 2);
  assert.equal(at(right, 400, 320), 0x104f10, 'fills do not scroll');
  assert.notEqual(at(right, 10, 5), 0x111111);
  assert.deepEqual([100, 700].map(x => at(right, x, 350)), [0x222222, 0x222222]);
  assert.equal(at(right, 0, 20), 0);
  const middle = composeBackground(background, load, 20, 3);
  assert.equal(at(middle, 20, 20), 0x333333);
  assert.equal(at(middle, 6, 5), 0x111111);
});

test('a narrow layer stops repeating at its own width', () => {
  const background = parseBackground('width: 750 layer: a.bmp width: 750 x: 0 y: 0 loop: 380 layer_end');
  const image = composeBackground(background, () => picture(384, 1, 5), 0, 0);
  assert.equal(image.data[763], 5);
  assert.equal(image.data[764], 0);
});

test('comparing pictures skips ignored areas and finds where they differ', () => {
  const a = picture(10, 10, 0x101010);
  const b = picture(10, 10, 0x101010);
  a.data[23] = 0x121110;
  a.data[57] = 0;
  assert.deepEqual(compare(a, b), {count: 2, compared: 100, box: [3, 2, 8, 6]});
  assert.deepEqual(compare(a, b, {tolerance: 2}), {count: 1, compared: 100, box: [7, 5, 8, 6]});
  assert.deepEqual(compare(a, b, {ignore: [[6, 5, 9, 7], [3, 0, 4, 3]]}), {count: 0, compared: 91, box: null});
  assert.throws(() => compare(a, picture(9, 10)), /Sizes differ/);
});

test('an enlarged picture may soften outlines but not lose anything', () => {
  const original = picture(12, 10, 0x204060);
  for (const at of [40, 41, 52, 53]) original.data[at] = 0xf0f0f0;
  const enlarge = change => {
    const shown = picture(24, 20);
    for (let i = 0; i < shown.data.length; i++) shown.data[i] = original.data[(i / 48 | 0) * 12 + (i % 24 / 2 | 0)];
    change?.(shown.data);
    return checks.compareEnlarged(shown, original);
  };
  assert.deepEqual(enlarge(), {count: 0, compared: 480, box: null});
  assert.equal(enlarge(data => { data[6 * 24 + 7] = 0x8898a8; }).count, 0); // Half way between both colours, at the edge.
  assert.deepEqual(enlarge(data => { data[16 * 24 + 21] = 0xf0f0f0; }), {count: 1, compared: 480, box: [10, 8, 11, 9]});
});

test('flat areas are recognised', () => {
  const image = picture(4, 4);
  image.data[5] = 1;
  assert.equal(checks.flatness(image, [2, 2, 4, 4]), 1);
  assert.equal(checks.flatness(image, [0, 0, 2, 2]), 0.75);
  assert.deepEqual([...checks.crop(image, [1, 1, 3, 2]).data], [1, 0]);
});

test('a key found by its code is pressed with that code', () => {
  for (const code of [8, 13, 32, 36, 37, 38, 39, 40, 45, 46, 48, 57, 65, 90, 96, 105, 107]) {
    assert.equal(keyEvent(keyOf(code)).windowsVirtualKeyCode, code);
  }
  assert.throws(() => keyOf(1000), /1000/);
});

test('only who turns with every press follows the keys', () => {
  const presses = ['left', 'right', 'left'];
  assert.deepEqual(followers(presses, [[1, 0, 1, 1], [0, 1, 0, 1], [1, 0, 0, 1]]), [0]);
  assert.deepEqual(followers(presses, [[1, 1], [0, 0], [1, 1]]), [0, 1]);
  assert.deepEqual(followers(presses, [[0], [0], [0]]), []);
  assert.deepEqual(followers(presses, [[], [], []]), []);
});

test('the commit is only named for files that are still as they were built', t => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'lf2-build-'));
  t.after(() => fs.rmSync(root, {recursive: true, force: true}));
  const [dist, qa] = [path.join(root, 'dist'), path.join(root, 'target/qa/qa.wasm')];
  fs.mkdirSync(dist);
  fs.mkdirSync(path.dirname(qa), {recursive: true});
  const [commit, main] = ['a'.repeat(40), 'b'.repeat(40)];
  const notes = {};
  const build = (file, source) => {
    fs.writeFileSync(file, file + JSON.stringify(source));
    notes[path.basename(file)] = {sha256: crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex'), ...source};
    fs.writeFileSync(path.join(root, 'target/builds.json'), JSON.stringify(notes));
  };
  for (const name of ['index.html', 'app.webmanifest', 'assets.js', 'share.js', 'direct.js', 'online.js', 'gamepads.js', 'lf2_kate.js', 'lf2_kate.wasm']) build(path.join(dist, name), {commit, main: commit, changed: false});
  assert.equal(describeBuild(dist).text, 'aaaaaaa (on main)');

  build(qa, {commit, main, changed: true});
  assert.equal(describeBuild(dist, qa).text, 'index.html, app.webmanifest, assets.js, share.js, direct.js, online.js, gamepads.js, lf2_kate.js from aaaaaaa (on main); ' +
    'qa.wasm from aaaaaaa (not on main, which it leaves at bbbbbbb, with uncommitted changes)');

  fs.appendFileSync(path.join(dist, 'index.html'), 'edited');
  assert.equal(describeBuild(dist).text, 'index.html from an unknown commit; app.webmanifest, assets.js, share.js, direct.js, online.js, gamepads.js, lf2_kate.js, lf2_kate.wasm from aaaaaaa (on main)');
  fs.rmSync(path.join(root, 'target/builds.json'));
  assert.equal(describeBuild(dist).text, 'an unknown commit');
});
