// Looks for the objects of a match in a picture of it. The sprites come from the data files by the rules of the
// original (0x0040be70 and 0x0040ef70), so that a mistake in the port cannot hide in its own reference.
const {WIDTH, HEIGHT} = require('./page_checks.cjs');

const PANELS_BOTTOM = 128;
const NOT_DRAWN = 999;
// Points of a sprite that are compared, spread over all of it.
const SAMPLES = 160;

function parseObject(text) {
  const field = (source, name) => {
    const found = source.match(new RegExp(`(?:^|\\s)${name}:\\s*(\\S+)`));
    return found ? found[1] : undefined;
  };
  const number = (source, name) => Number.parseInt(field(source, name), 10) || 0;
  const header = text.slice(0, text.indexOf('<bmp_end>'));
  const sheets = [];
  let start = 0;
  // The range in the brackets is never read: numbers simply go on from one sheet to the next.
  for (const [, path, rest] of header.matchAll(/file\S*\s+(\S+)([^\n\r]*)/g)) {
    const sheet = {path, start, ...Object.fromEntries(['w', 'h', 'row', 'col'].map(name => [name, number(rest, name)]))};
    sheets.push(sheet);
    start += sheet.row * sheet.col;
  }
  const frames = new Map();
  for (const [, id, name, body] of text.matchAll(/<frame>\s+(\d+)\s+(\S+)([\s\S]*?)<frame_end>/g)) {
    frames.set(Number(id), {name, ...Object.fromEntries(['pic', 'state', 'centerx', 'centery', 'next'].map(key => [key, number(body, key)]))});
  }
  return {name: field(header, 'name') || '', small: field(header, 'small'), head: field(header, 'head'), sheets, frames, pictures: start};
}

// Whether a fighter has a move that makes it invisible for a while: a `next` from 1100 to 1299.
const canVanish = ({frames}) => [...frames.values()].some(({next}) => next >= 1100 && next < 1300);

// The visible points of a picture number: [x, y, colour] from the top left of its cell. Null if there is none.
function spritePoints(object, number, load) {
  const sheet = object.sheets.find(({start, row, col}) => number >= start && number < start + row * col);
  const image = sheet && load(sheet.path);
  if (!image) return null;
  const at = number - sheet.start;
  const [left, top] = [at % sheet.row * (sheet.w + 1), Math.floor(at / sheet.row) * (sheet.h + 1)];
  const points = [];
  for (let y = 0; y < sheet.h && top + y < image.height; y++) {
    for (let x = 0; x < sheet.w && left + x < image.width; x++) {
      const color = image.data[(top + y) * image.width + left + x];
      if (color > 0) points.push([x, y, color]);
    }
  }
  return {width: sheet.w, height: sheet.h, points};
}

// How many points of a sprite are on the screen below the panels at each of the places, and how many of those `right` accepts.
function* tries({width, points}, places, right) {
  const every = Math.max(1, Math.floor(points.length / SAMPLES));
  const some = points.filter((_, i) => i % every === 0);
  for (const place of places) {
    let inside = 0, count = 0;
    for (const [x, y, color] of some) {
      const px = place.x + (place.flip ? width - 1 - x : x), py = place.y + y;
      if (px < 0 || px >= WIDTH || py < PANELS_BOTTOM || py >= HEIGHT) continue;
      inside++;
      if (right(py * WIDTH + px, color)) count++;
    }
    yield {inside: inside / some.length, part: inside ? count / inside : 0, place};
  }
}

// How much of a sprite is in the picture with its cell at one of the given places: the best of them. `seen` is the part
// of the points with the right colour, `inside` how many of them are on the screen below the panels.
function findSprite(image, sprite, places) {
  let best = {seen: 0, inside: 0, place: null};
  for (const {inside, part, place} of tries(sprite, places, (at, color) => image.data[at] === color)) {
    if (part > best.seen || (!best.place && inside > best.inside)) best = {seen: part, inside, place};
  }
  return best;
}

// The largest part of a sprite's shape that shows something else than `empty`, pictures of the bare background, at one
// of the places. Null if at some of them less than `visible` of it would be on the screen.
function somethingThere(image, empty, sprite, places, visible) {
  let most = 0;
  for (const {inside, part} of tries(sprite, places, at => empty.every(({data}) => data[at] !== image.data[at]))) {
    if (inside < visible) return null;
    most = Math.max(most, part);
  }
  return most;
}

// Where one object of the state JSON can be drawn. Its depth and direction are not always known.
function possiblePlaces({x, y, z, facing}, frame, width, camera, {near = 200, far = HEIGHT, spread = 0} = {}) {
  const places = [];
  for (const flip of facing === undefined ? [false, true] : [facing !== 0]) {
    const left = x - camera - (flip ? width - frame.centerx : frame.centerx);
    for (let depth = z ?? near; depth <= (z ?? far); depth++) {
      for (let aside = -spread; aside <= spread; aside++) places.push({x: left + aside, y: y + depth - frame.centery, flip});
    }
  }
  return places;
}

// Frames with these states turn a fighter into somebody else (0x0040d620). NTSD has its own, from 4000 on.
const turnsInto = state => (state > 4000 && state < 5000 ? state - 4000 : state > 8000 && state < 9000 ? state - 8000
  : state === 9995 ? 50 : null);

// The others a fighter can turn into: their ids, each with a frame that does it. Some helpers of a move turn into
// something that is not a fighter, which is left to the check of the moves.
function changesOf(id, frames, isFighter) {
  const targets = new Map();
  for (const [frame, {state}] of frames) {
    const to = turnsInto(state);
    if (to !== null && to !== id && isFighter(to)) targets.set(to, frame);
  }
  return targets;
}

module.exports = {NOT_DRAWN, PANELS_BOTTOM, parseObject, canVanish, spritePoints, findSprite, somethingThere, possiblePlaces, changesOf};
