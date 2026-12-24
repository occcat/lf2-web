#!/usr/bin/env node
// Has the original code built by draw.py draw the battles written by `lf2-visual run --cases` and
// compares every picture: which sheet and cell, where, mirrored or not, and in which order.
//
//     node tools/original_parity/draw.cjs <draw/original.wasm> <cases>...
'use strict';
const fs = require('fs'), readline = require('readline');

const FRAMES = 0x7a4, FRAME = 0x178, FILE = FRAMES + 400 * FRAME, SHEETS = 10;
const OBJECT = 0x420, KINDS = ['shadow', 'body', 'body', 'blood', 'spark'];
const RECORD = 7;

function sparkCell(kind) {
  const big = (column, y) => [column * 102, y, 102, 80], small = (column, y) => [column * 61, y, 61, 48];
  // Numbers as handed to the drawing call: sheets of five cells, two sizes and two sets.
  if (kind < 5) return big(kind, 0);
  if (kind < 10) return small(kind - 5, 80);
  return kind < 15 ? big(kind - 10, 128) : small(kind - 15, 208);
}

class Original {
  constructor(wasm) {
    this.x = new WebAssembly.Instance(new WebAssembly.Module(fs.readFileSync(wasm)), {}).exports;
    this.heap = (this.x.__heap_base.value + 63) & ~63;
    this.files = [];
    this.at = new Map();
    this.look();
  }
  look() { this.view = new DataView(this.x.memory.buffer); }
  allocate(size) {
    const base = this.heap;
    this.heap = (base + size + 15) & ~15;
    const need = this.heap - this.x.memory.buffer.byteLength;
    if (need > 0) { this.x.memory.grow(Math.ceil(need / 65536) + 256); this.look(); }
    return base;
  }
  set(at, value) { this.view.setInt32(at, value, true); }
  file([index, id, type, ...sheets]) {
    const base = this.allocate(FILE);
    // The original loader (0x0040ef70) numbers the cells through, whatever the file declares.
    let start = 0;
    const list = sheets.map(sheet => {
      const [row, col, w, h, ...path] = sheet.split(',');
      const one = { start, row: +row, col: +col, w: +w, h: +h, path: path.join(',') };
      start += one.row * one.col;
      return one;
    });
    if (list.length > SHEETS) throw new Error(`object ${id} has ${list.length} sheets`);
    this.files[index] = { base, id: +id, sheets: list };
    this.at.set(base, this.files[index]);
    this.last = base;
    this.set(base + 0x6f4, +id); this.set(base + 0x6f8, +type); this.set(base + 0x498, list.length);
    list.forEach((sheet, i) => {
      const cells = sheet.row * sheet.col, widths = this.allocate(cells * 4);
      this.set(base + 0x62c + i * 4, sheet.start);
      this.set(base + 0x6a4 + i * 4, sheet.row); this.set(base + 0x6cc + i * 4, sheet.col);
      this.set(base + 0x754 + i * 4, widths - 0xfb0);
      for (let c = 0; c < cells; c++) this.set(widths + c * 4, sheet.w);
    });
  }
  frame([id, pic, state, cx, cy, bx, by]) {
    const at = this.last + FRAMES + id * FRAME;
    this.view.setUint8(at, 1);
    for (const [offset, value] of [[4, pic], [8, state], [0x50, cx], [0x54, cy], [0x80, bx], [0x84, by]])
      this.set(at + offset, +value);
  }
  draw([shake, camera, w, h, objects]) {
    const { x, view } = this, exists = x.exists(), pool = x.objects();
    x.clear();
    const about = new Map();
    for (const text of objects ? objects.split(';') : []) {
      const [slot, file, px, y, z, blink, weapon, frame, facing, shaking, pic, hp, most, sparks, ...list] =
        text.split(',').map(Number);
      const o = pool + slot * OBJECT;
      view.setUint8(exists + slot, 1); view.setUint8(o + 0x80, facing);
      for (const [offset, value] of [[8, blink], [0x10, px], [0x14, y], [0x18, z], [0x70, frame],
        [0x98, weapon], [0xb4, shaking], [0x2fc, hp], [0x304, most], [0x318, pic], [0x364, 1],
        [0x368, this.files[file].base], [0x36c, sparks]]) this.set(o + offset, value);
      for (let i = 0; i < sparks; i++) {
        this.set(o + 0x3c0 + i * 4, list[i * 3]);
        this.set(o + 0x370 + i * 4, list[i * 3 + 1]); this.set(o + 0x398 + i * 4, list[i * 3 + 2]);
      }
      about.set(slot, `${this.files[file].id}:${frame}`);
    }
    const count = x.draw(+shake, +camera, +w, +h), out = [];
    for (let i = 0, at = x.records(); i < count; i++, at += RECORD * 4) {
      const [kind, slot, file, sheet, px, y, cell] =
        Array.from({ length: RECORD }, (_, k) => view.getInt32(at + k * 4, true));
      let what = KINDS[kind], rect = '';
      if (what === 'body') {
        const s = this.at.get(file).sheets[sheet];
        what = s.path;
        rect = [cell % s.row * (s.w + 1), Math.floor(cell / s.row) * (s.h + 1), s.w, s.h].join(',');
      } else if (what === 'spark') rect = sparkCell(cell).join(',');
      else if (what === 'blood') rect = '0,20,1,3';
      out.push({ slot, body: kind === 1 || kind === 2, text: `${what},${px},${y},${+(kind === 2)},${rect}` });
    }
    return { out, about };
  }
}

async function compare(wasm, path) {
  const original = new Original(wasm);
  const total = { battles: 0, pictures: 0, different: 0, departures: {} }, shown = new Map();
  for await (const line of readline.createInterface({ input: fs.createReadStream(path) })) {
    const [type, ...fields] = line.split('\t');
    if (type === 'F') original.file(fields);
    else if (type === 'f') original.frame(fields);
    else if (type === 'C') {
      const { out, about } = original.draw(fields);
      // Places where the port differs on purpose: it says which, and those are left out.
      const apart = new Map((fields[5] ? fields[5].split(';') : []).map(d => d.split(':')).map(([s, d]) => [+s, d]));
      for (const name of apart.values()) total.departures[name] = (total.departures[name] || 0) + 1;
      const own = (fields[6] ? fields[6].split(';') : []).map(d => {
        const at = d.indexOf(','), text = d.slice(at + 1);
        return { slot: +d.slice(0, at), body: !/^(shadow|spark|blood),/.test(text), text };
      });
      const keep = d => !(d.body && ['HiddenHeldItem', 'PlainColours'].includes(apart.get(d.slot)));
      const [a, b] = [out, own].map(list => list.filter(keep));
      if ([...apart.values()].includes('Backdrop'))
        for (const list of [a, b]) list.sort((p, q) => (p.text < q.text ? -1 : +(p.text > q.text)));
      total.battles++; total.pictures += a.length;
      const n = Math.max(a.length, b.length);
      let at = 0;
      while (at < n && a[at] && b[at] && a[at].text === b[at].text) at++;
      if (at === n) continue;
      total.different++;
      const slot = (a[at] || b[at]).slot, key = about.get(slot);
      if (!shown.has(key)) shown.set(key, `${key}: original ${a[at] && a[at].text} | port ${b[at] && b[at].text}`);
    }
  }
  console.log(path, JSON.stringify(total));
  for (const text of [...shown.values()].slice(0, 40)) console.log('  ' + text);
  return total.different;
}

(async () => {
  const [wasm, ...cases] = process.argv.slice(2);
  if (!cases.length) { console.error('usage: draw.cjs <draw/original.wasm> <cases>...'); process.exit(2); }
  let different = 0;
  for (const path of cases) different += await compare(wasm, path);
  process.exit(different ? 1 : 0);
})();
