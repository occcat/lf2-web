const assert = require('node:assert/strict');
const test = require('node:test');
const {picture, blit, WIDTH, HEIGHT} = require('../tools/page_checks.cjs');
const {parseObject, canVanish, spritePoints, findSprite, somethingThere, possiblePlaces, changesOf} = require('../tools/page_objects.cjs');

const TEXT = `<bmp_begin>
name: Stone
head: s\\stone_f.bmp
small: s\\stone_s.bmp
file(0-5): s\\a.bmp  w: 3  h: 2  row: 3  col: 2
file(50-55): s\\b.bmp  w: 2  h: 2  row: 2  col: 1
<bmp_end>
<frame> 0 in_the_sky
   pic: 4  state: 1000  wait: 3  next: 1  centerx: 1  centery: 2  hit_a: 0
   itr:
      kind: 0  x: 9  y: 9
   itr_end:
<frame_end>
<frame> 64 on_ground
   pic: 7 state: 1004 centerx: 0 centery: 0
<frame_end>`;
const stone = parseObject(TEXT);

// Every cell of a sheet has its own colours, with a gap of one pixel between the cells.
function sheet(row, col, w, h, base) {
  const image = picture(row * (w + 1), col * (h + 1), -1);
  for (let y = 0; y < image.height; y++) {
    for (let x = 0; x < image.width; x++) {
      if (x % (w + 1) < w && y % (h + 1) < h) image.data[y * image.width + x] = base + y * image.width + x;
    }
  }
  return image;
}
const sheets = {'s\\a.bmp': sheet(3, 2, 3, 2, 0x100000), 's\\b.bmp': sheet(2, 1, 2, 2, 0x200000)};
const load = path => sheets[path];

test('object files are read, and pictures are numbered from sheet to sheet', () => {
  assert.deepEqual([stone.name, stone.small, stone.pictures], ['Stone', 's\\stone_s.bmp', 8]);
  assert.deepEqual(stone.sheets.map(({start}) => start), [0, 6]);
  assert.deepEqual(stone.frames.get(0), {name: 'in_the_sky', pic: 4, state: 1000, centerx: 1, centery: 2, next: 1});
  assert.equal(stone.frames.get(64).state, 1004);
});

test('a picture number leads to its cell', () => {
  const first = spritePoints(stone, 4, load);
  assert.equal(first.points.length, 6);
  assert.deepEqual(first.points[0], [0, 0, 0x100000 + 3 * 12 + 4]);
  assert.deepEqual(spritePoints(stone, 7, load).points[0], [0, 0, 0x200000 + 3]);
  assert.equal(spritePoints(stone, 8, load), null);
});

test('a sprite is found where it was drawn, in both directions, and nowhere else', () => {
  const frame = stone.frames.get(0);
  const sprite = spritePoints(stone, 4, load);
  const cell = picture(3, 2);
  for (const [x, y, color] of sprite.points) cell.data[y * 3 + x] = color;
  for (const flip of [false, true]) {
    const image = picture(WIDTH, HEIGHT, 0x445566);
    const shown = picture(3, 2);
    for (let i = 0; i < 6; i++) shown.data[i] = cell.data[flip ? i - i % 3 + 2 - i % 3 : i];
    const left = 500 - 100 - (flip ? 3 - 1 : 1);
    blit(image, shown, left, 300 - 2);
    const places = possiblePlaces({x: 500, y: 0}, frame, 3, 100);
    const found = findSprite(image, sprite, places);
    assert.deepEqual(found, {seen: 1, inside: 1, place: {x: left, y: 298, flip}});
    assert.equal(findSprite(image, sprite, possiblePlaces({x: 520, y: 0}, frame, 3, 100)).seen, 0);
    assert.equal(findSprite(image, sprite, possiblePlaces({x: 520, y: 0}, frame, 3, 100, {spread: 20})).seen, 1);
  }
});

test('what is outside the screen or behind the panels does not count', () => {
  const sprite = spritePoints(stone, 4, load);
  const image = picture(WIDTH, HEIGHT);
  assert.equal(findSprite(image, sprite, [{x: -10, y: 300, flip: false}]).inside, 0);
  assert.equal(findSprite(image, sprite, [{x: 10, y: 100, flip: false}]).inside, 0);
  assert.equal(findSprite(image, sprite, [{x: -1, y: 300, flip: false}]).inside, 4 / 6);
});

test('an empty place, something else in it, and a place at the edge of the screen are told apart', () => {
  const sprite = spritePoints(stone, 4, load);
  const place = {x: 20, y: 300, flip: false};
  const [day, night] = [picture(WIDTH, HEIGHT, 0x445566), picture(WIDTH, HEIGHT, 0x112233)];
  const image = picture(WIDTH, HEIGHT, 0x445566);
  image.data.fill(0x112233, 301 * WIDTH);
  assert.equal(somethingThere(image, [day, night], sprite, [place], 0.5), 0);
  assert.equal(somethingThere(image, [day], sprite, [place], 0.5), 3 / 6);
  assert.equal(somethingThere(image, [day, night], sprite, [place, {...place, x: -2}], 0.5), null);
  image.data[300 * WIDTH + 20] = 0x999999;
  assert.equal(somethingThere(image, [day, night], sprite, [{...place, y: 310}, place], 0.5), 1 / 6);
});

test('fighters with a move that hides them are known by its frames', () => {
  assert.equal(canVanish(stone), false);
  assert.equal(canVanish(parseObject('<bmp_begin>\n<bmp_end>\n<frame> 257 disappear\n next: 1280 \n<frame_end>')), true);
});

test('fighters that turn into another fighter are found in every edition', () => {
  const frames = new Map([[10, {state: 0}], [128, {state: 4038}], [145, {state: 8009}], [340, {state: 4038}],
    [346, {state: 4223}], [350, {state: 9995}], [360, {state: 8011}], [399, {state: 9997}]]);
  // 223 is a snake and no fighter, and nobody turns into himself.
  assert.deepEqual([...changesOf(11, frames, id => id !== 223)], [[38, 340], [9, 145], [50, 350]]);
});
