'use strict';
// Movement between two ticks is on unless the player turned it off.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const PAGE = fs.readFileSync(path.resolve(__dirname, '..', 'web/index.html'), 'utf8');
const between = (from, to) => {
  const start = PAGE.indexOf(from), end = PAGE.indexOf(to, start);
  assert.ok(start >= 0 && end > start, from);
  return PAGE.slice(start, end);
};

// The button as the page writes it, and the code that reads, applies and stores the choice.
function pageWith(stored, {blocked = false} = {}) {
  const tag = PAGE.match(/<button id="btnSubtick"[^>]*>/)[0];
  const classes = new Set(tag.match(/class="([^"]*)"/)?.[1].split(' ')), attributes = {'aria-pressed': tag.match(/aria-pressed="(\w+)"/)[1]};
  const button = {
    classList: {
      contains: name => classes.has(name),
      toggle(name, on) { on ? classes.add(name) : classes.delete(name); },
    },
    setAttribute(name, value) { attributes[name] = value; },
    addEventListener(type, listener) { button[type] = listener; },
  };
  const store = new Map(stored === undefined ? [] : [['lf2_subtick', stored]]), calls = [];
  const fail = () => { throw new Error('storage is blocked'); };
  const context = vm.createContext({
    subtick: button, canvas: {focus() {}}, Module: {_lf2_web_set_subtick_interpolation: value => calls.push(value)},
    localStorage: blocked ? {getItem: fail, setItem: fail}
      : {getItem: name => store.get(name) ?? null, setItem: (name, value) => store.set(name, value)},
  });
  const shown = () => [classes.has('active'), attributes['aria-pressed']];
  const written = shown();
  vm.runInContext(between('function applySubtick(', '\n\n') + `\n{ ${between('let subtickEnabled', 'showRenderPath()')} }`, context);
  return {written, shown, calls, store, click: () => button.click()};
}

test('movement between ticks is on at first, and the button says so before the game has loaded', () => {
  for (const page of [pageWith(), pageWith('on'), pageWith(undefined, {blocked: true})]) {
    assert.deepEqual(page.written, [true, 'true']);
    assert.deepEqual(page.shown(), [true, 'true']);
    assert.deepEqual(page.calls, [1]);
  }
});

test('whoever turned it off keeps it off', () => {
  const page = pageWith('off');
  assert.deepEqual(page.shown(), [false, 'false']);
  assert.deepEqual(page.calls, [0]);
});

test('the button stores the choice for the next visit', () => {
  const page = pageWith();
  page.click();
  assert.deepEqual([page.store.get('lf2_subtick'), ...page.shown(), page.calls.at(-1)], ['off', false, 'false', 0]);
  page.click();
  assert.deepEqual([page.store.get('lf2_subtick'), ...page.shown(), page.calls.at(-1)], ['on', true, 'true', 1]);
});
