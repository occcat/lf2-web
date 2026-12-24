// Picture checks for tools/page_shots.cjs. Nothing here runs the engine: backgrounds are composed from
// the data files by the rules of the original drawing code (0x0041a250 and 0x0041a050), so that a mistake
// in the port cannot hide in its own reference.
const zlib = require('node:zlib');

const WIDTH = 794;
const HEIGHT = 550;
const PNG_SIGNATURE = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
const DATA_KEY = Buffer.from('odBearBecauseHeIsVeryGoodSiuHungIsAGo');
const DATA_HEADER = 123;
// Ground fills the original replaces with the colour of the tiles next to them.
const REPLACED_FILLS = new Map([
  [0x175317, 0x104f10], [0x575347, 0x5a4e4b], [0x977757, 0x9a6e5a], [0x473f1f, 0x423818],
]);

// A picture is {width, height, data}, with one 0xRRGGBB number per pixel and -1 where nothing is drawn.
function picture(width, height, color = 0) {
  return {width, height, data: new Int32Array(width * height).fill(color)};
}

function encodePng({width, height, data}) {
  const rows = Buffer.alloc((width * 3 + 1) * height);
  let at = 0;
  for (let i = 0; i < data.length; i++) {
    if (i % width === 0) at++; // Filter type 0.
    const color = Math.max(0, data[i]);
    rows[at++] = color >> 16;
    rows[at++] = color >> 8 & 255;
    rows[at++] = color & 255;
  }
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header[8] = 8;
  header[9] = 2;
  const chunk = (type, body) => {
    const bytes = Buffer.alloc(body.length + 12);
    bytes.writeUInt32BE(body.length, 0);
    bytes.write(type, 4, 'latin1');
    body.copy(bytes, 8);
    bytes.writeUInt32BE(zlib.crc32(bytes.subarray(4, body.length + 8)), body.length + 8);
    return bytes;
  };
  return Buffer.concat([PNG_SIGNATURE, chunk('IHDR', header),
    chunk('IDAT', zlib.deflateSync(rows, {level: 6})), chunk('IEND', Buffer.alloc(0))]);
}

// Reads the 8-bit RGB and RGBA files that Chrome's screenshots come in.
function decodePng(bytes) {
  if (!bytes.subarray(0, 8).equals(PNG_SIGNATURE)) throw new Error('Not a PNG file');
  let width = 0, height = 0, channels = 0;
  const parts = [];
  for (let at = 8; at < bytes.length;) {
    const length = bytes.readUInt32BE(at);
    const type = bytes.toString('latin1', at + 4, at + 8);
    const body = bytes.subarray(at + 8, at + 8 + length);
    if (type === 'IHDR') {
      width = body.readUInt32BE(0);
      height = body.readUInt32BE(4);
      channels = {2: 3, 6: 4}[body[9]];
      if (body[8] !== 8 || !channels || body[12]) throw new Error('Unsupported PNG format');
    } else if (type === 'IDAT') parts.push(body);
    at += length + 12;
  }
  const raw = zlib.inflateSync(Buffer.concat(parts));
  const stride = width * channels;
  const out = picture(width, height);
  let above = Buffer.alloc(stride);
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (stride + 1)];
    const row = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1));
    for (let i = 0; i < stride; i++) {
      const a = i >= channels ? row[i - channels] : 0;
      const b = above[i];
      const c = i >= channels ? above[i - channels] : 0;
      if (filter === 1) row[i] += a;
      else if (filter === 2) row[i] += b;
      else if (filter === 3) row[i] += (a + b) >> 1;
      else if (filter === 4) {
        const p = a + b - c;
        const pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c);
        row[i] += pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
      }
    }
    for (let x = 0; x < width; x++) {
      const i = x * channels;
      out.data[y * width + x] = row[i] << 16 | row[i + 1] << 8 | row[i + 2];
    }
    above = row;
  }
  return out;
}

// Uncompressed 4, 8 and 24-bit bitmaps, which is all the game uses. With `keyed`, black is transparent.
function decodeBmp(bytes, keyed = false) {
  if (bytes.toString('latin1', 0, 2) !== 'BM') throw new Error('Not a BMP file');
  const start = bytes.readUInt32LE(10);
  const palette = 14 + bytes.readUInt32LE(14);
  const width = bytes.readInt32LE(18);
  const signedHeight = bytes.readInt32LE(22);
  const height = Math.abs(signedHeight);
  const depth = bytes.readUInt16LE(28);
  if (![4, 8, 24].includes(depth) || bytes.readUInt32LE(30)) throw new Error('Unsupported BMP format');
  const stride = (width * depth + 31 >> 5) * 4;
  const out = picture(width, height);
  for (let y = 0; y < height; y++) {
    const row = start + (signedHeight > 0 ? height - 1 - y : y) * stride;
    for (let x = 0; x < width; x++) {
      let at;
      if (depth === 24) at = row + x * 3;
      else {
        const packed = bytes[row + (depth === 8 ? x : x >> 1)];
        at = palette + 4 * (depth === 8 ? packed : x & 1 ? packed & 15 : packed >> 4);
      }
      const color = at + 2 < bytes.length ? bytes[at + 2] << 16 | bytes[at + 1] << 8 | bytes[at] : 0;
      out.data[y * width + x] = keyed && !color ? -1 : color;
    }
  }
  return out;
}

function blit(target, source, left, top) {
  for (let y = Math.max(0, -top); y < source.height && y + top < target.height; y++) {
    for (let x = Math.max(0, -left); x < source.width && x + left < target.width; x++) {
      const color = source.data[y * source.width + x];
      if (color >= 0) target.data[(y + top) * target.width + x + left] = color;
    }
  }
}

function fill(target, left, top, width, height, color) {
  const right = Math.min(target.width, left + width);
  for (let y = Math.max(0, top); y < Math.min(target.height, top + height); y++) {
    if (right > Math.max(0, left)) target.data.fill(color, y * target.width + Math.max(0, left), y * target.width + right);
  }
}

// Data files are either plain text or shifted by a repeating key.
function decodeData(bytes, marker) {
  if (bytes.includes(marker)) return bytes.toString('latin1');
  const out = Buffer.alloc(Math.max(0, bytes.length - DATA_HEADER));
  for (let i = 0; i < out.length; i++) out[i] = bytes[i + DATA_HEADER] - DATA_KEY[i % DATA_KEY.length];
  return out.toString('latin1');
}

// A 16-bit fill colour as the original converts it, before `REPLACED_FILLS`.
function fillColor(packed) {
  return ((packed >> 11 & 31) << 19 | (packed >> 5 & 63) << 10 | (packed & 31) << 3) + 0x070707;
}

function parseBackground(text) {
  const tokens = text.split(/\s+/).filter(Boolean);
  const number = token => Number.parseInt(token, 10) || 0;
  const background = {name: '', width: WIDTH, near: 370, far: 510, layers: []};
  for (let i = 0; i < tokens.length; i++) {
    const token = tokens[i];
    if (token === 'name:') background.name = tokens[++i].replaceAll('_', ' ');
    else if (token === 'width:') background.width = number(tokens[++i]);
    else if (token === 'zboundary:') {
      background.near = number(tokens[++i]);
      background.far = number(tokens[++i]);
    } else if (token === 'layer:') {
      const layer = {path: tokens[++i], transparency: 0, width: 0, height: 0, x: 0, y: 0, loop: 0, cc: 0, c1: 0, c2: 0};
      if (layer.path === 'rect:') layer.rect = fillColor(number(tokens[i + 1]));
      for (i++; i < tokens.length && tokens[i] !== 'layer_end'; i++) {
        const key = tokens[i].slice(0, -1);
        if (key === 'rect') layer.rect = fillColor(number(tokens[++i]));
        else if (key === 'rect32') layer.rect = number(tokens[++i]);
        else if (tokens[i].endsWith(':') && Object.hasOwn(layer, key)) layer[key] = number(tokens[++i]);
      }
      background.layers.push(layer);
    }
  }
  return background;
}

const shownAt = (layer, tick) => layer.cc <= 0 || (tick % layer.cc >= layer.c1 && tick % layer.cc <= layer.c2);

// `load(path, keyed)` returns a decoded bitmap, or null if the file does not exist.
function composeBackground(background, load, camera, tick) {
  const out = picture(WIDTH, HEIGHT);
  const scroll = background.width > WIDTH
    ? layer => -Math.trunc((layer.width - WIDTH) * camera / (background.width - WIDTH))
    : () => 0;
  for (const layer of background.layers) {
    if (layer.rect !== undefined) {
      fill(out, layer.x, layer.y, layer.width, layer.height, REPLACED_FILLS.get(layer.rect) ?? layer.rect);
      continue;
    }
    if (!shownAt(layer, tick)) continue;
    const image = load(layer.path, layer.transparency !== 0);
    if (!image) continue;
    let x = layer.x;
    do blit(out, image, x + scroll(layer), layer.y);
    while (layer.loop > 0 && (x += layer.loop) < layer.width);
  }
  return out;
}

// The arena that is built into the game: a sky, buildings, a fence and a road.
function composeDefaultArena([sky, buildings, road], camera) {
  const out = picture(WIDTH, HEIGHT);
  if (sky) blit(out, sky, 250 - Math.trunc(camera / 100), 120);
  for (let x = 0; buildings && x < 4000; x += 500) blit(out, buildings, x - Math.trunc(camera * 7 / 10) + 30, 175);
  fill(out, 0, 326, WIDTH, 20, 0x3f3f3f);
  fill(out, 0, 345, WIDTH, 156, 0x575757);
  fill(out, 0, 471, WIDTH, 30, 0x3f3f3f);
  fill(out, 0, 328, WIDTH, 2, 0x373737);
  for (let x = (900 - camera) % 70; x < 793; x += 70) {
    fill(out, x, 292, 1, 37, 0x577fa7);
    fill(out, x + 1, 292, 1, 37, 0x2f4357);
  }
  for (const [y, color] of [[310, 0x577fa7], [311, 0x2f4357], [290, 0x577fa7], [291, 0x2f4357]]) {
    fill(out, 0, y, WIDTH, 1, color);
  }
  for (let x = 0; road && x < 3200; x += 320) blit(out, road, x - camera + 10, 390);
  return out;
}

// Ticks at which a background shows a new combination of layers, up to `limit` of them.
function animationTicks(background, limit = 24) {
  const animated = background.layers.filter(layer => layer.cc > 0);
  const seen = new Map();
  const longest = Math.max(1, ...animated.map(layer => layer.cc));
  for (let tick = 0; tick < longest * 2 && seen.size < limit; tick++) {
    const key = animated.map(layer => Number(shownAt(layer, tick))).join('');
    if (!seen.has(key)) seen.set(key, tick);
  }
  return [...seen.values()];
}

// Counts the pixels outside `ignore`, a list of [left, top, right, bottom], that differ by more than
// `tolerance` in any channel, and finds the rectangle around them.
function compare(actual, expected, {ignore = [], tolerance = 0} = {}) {
  if (actual.width !== expected.width || actual.height !== expected.height) {
    throw new Error(`Sizes differ: ${actual.width}x${actual.height} and ${expected.width}x${expected.height}`);
  }
  const {width, height} = actual;
  let count = 0, compared = 0, box = null;
  for (let y = 0; y < height; y++) {
    const skip = ignore.filter(([, top, , bottom]) => y >= top && y < bottom);
    for (let x = 0; x < width; x++) {
      const hidden = skip.find(([left, , right]) => x >= left && x < right);
      if (hidden) { x = Math.ceil(hidden[2]) - 1; continue; }
      compared++;
      const a = actual.data[y * width + x], b = expected.data[y * width + x];
      if (a === b || (tolerance && [16, 8, 0].every(s => Math.abs((a >> s & 255) - (b >> s & 255)) <= tolerance))) continue;
      count++;
      if (!box) box = [x, y, x + 1, y + 1];
      else box = [Math.min(box[0], x), box[1], Math.max(box[2], x + 1), y + 1];
    }
  }
  return {count, compared, box};
}

// How many pixels of an enlarged picture have a colour that the original does not have around that place.
// Sharp, soft and smoothed outlines all pass; anything missing, added or moved does not.
function compareEnlarged(shown, original, {ignore = [], tolerance = 24} = {}) {
  const {width, height, data} = original;
  const ranges = [16, 8, 0].map(shift => {
    let low = Uint8Array.from(data, color => color >> shift & 255), high = low.slice();
    for (const offset of [1, width]) {
      const lower = low.slice(), higher = high.slice();
      for (let i = 0; i < data.length; i++) {
        for (const j of [i - offset, i + offset]) {
          if (j < 0 || j >= data.length || (offset === 1 && Math.floor(j / width) !== Math.floor(i / width))) continue;
          lower[i] = Math.min(lower[i], low[j]);
          higher[i] = Math.max(higher[i], high[j]);
        }
      }
      low = lower;
      high = higher;
    }
    return {shift, low, high};
  });
  let count = 0, box = null;
  for (let y = 0; y < shown.height; y++) {
    const row = Math.floor((y + 0.5) * height / shown.height);
    for (let x = 0; x < shown.width; x++) {
      const column = Math.floor((x + 0.5) * width / shown.width);
      if (ignore.some(([left, top, right, bottom]) => column >= left && column < right && row >= top && row < bottom)) continue;
      const color = shown.data[y * shown.width + x], at = row * width + column;
      if (ranges.every(({shift, low, high}) => {
        const value = color >> shift & 255;
        return value >= low[at] - tolerance && value <= high[at] + tolerance;
      })) continue;
      count++;
      box = box ? [Math.min(box[0], column), box[1], Math.max(box[2], column + 1), row + 1] : [column, row, column + 1, row + 1];
    }
  }
  return {count, compared: shown.width * shown.height, box};
}

// How much of a rectangle has its most common colour. 1 means that nothing is visible there.
function flatness({width, data}, [left, top, right, bottom]) {
  const counts = new Map();
  for (let y = top; y < bottom; y++) {
    for (let x = left; x < right; x++) {
      const color = data[y * width + x];
      counts.set(color, (counts.get(color) || 0) + 1);
    }
  }
  return Math.max(...counts.values()) / ((right - left) * (bottom - top));
}

function crop({width, data}, [left, top, right, bottom]) {
  const out = picture(right - left, bottom - top);
  for (let y = top; y < bottom; y++) {
    out.data.set(data.subarray(y * width + left, y * width + right), (y - top) * out.width);
  }
  return out;
}

module.exports = {
  WIDTH, HEIGHT, picture, encodePng, decodePng, decodeBmp, blit, fill, decodeData, fillColor, parseBackground,
  composeBackground, composeDefaultArena, animationTicks, compare, compareEnlarged, flatness, crop,
};
