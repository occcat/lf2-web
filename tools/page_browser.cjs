// Drives the real page in a real Chrome over the DevTools protocol, without any package to install.
const fs = require('node:fs');
const http = require('node:http');
const path = require('node:path');
const zlib = require('node:zlib');
const {spawn} = require('node:child_process');
const {WIDTH, HEIGHT, picture} = require('./page_checks.cjs');

// In the order in which the engine numbers them.
const EDITIONS = ['vanilla', 'ver1', 'ver2', 'ver3', 'ntsd'];
const TYPES = {
  '.html': 'text/html; charset=utf-8', '.js': 'application/javascript', '.json': 'application/json',
  '.wasm': 'application/wasm', '.bmp': 'image/bmp', '.png': 'image/png', '.jpg': 'image/jpeg', '.wav': 'audio/wav',
  '.mp3': 'audio/mpeg',
};
const CHROME_PATHS = [
  process.env.CHROME_PATH,
  'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
  'C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe',
  '/usr/bin/google-chrome',
];
// Win32 key codes of the keys that have no single-character code.
const KEY_CODES = {
  Enter: 13, Escape: 27, Space: 32, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, Tab: 9, Backspace: 8,
  NumpadAdd: 107, Insert: 45, Home: 36, Delete: 46,
};
// Chrome refuses to open these (net/base/port_util.cc), and the system can hand one of them out.
const BLOCKED_PORTS = new Set([1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566, 6665, 6666, 6667, 6668, 6669, 6679, 6697, 10080]);
const sleep = ms => new Promise(done => setTimeout(done, ms));

function keyEvent(code) {
  const letter = /^(?:Key|Digit)(\w)$/.exec(code);
  const pad = /^Numpad(\d)$/.exec(code);
  const fkey = /^F(\d+)$/.exec(code);
  const windowsVirtualKeyCode = letter ? letter[1].charCodeAt(0) : pad ? 96 + Number(pad[1])
    : fkey ? 111 + Number(fkey[1]) : KEY_CODES[code];
  if (!windowsVirtualKeyCode) throw new Error('Unknown key ' + code);
  const key = letter ? letter[1].toLowerCase() : pad ? pad[1] : code === 'Space' ? ' ' : code;
  return {code, key, windowsVirtualKeyCode, ...(pad ? {location: 3, isKeypad: true} : {})};
}

// The key with this Win32 key code: the engine and the page tell keys apart by that.
function keyOf(code) {
  if ((code >= 65 && code <= 90) || (code >= 48 && code <= 57)) return (code >= 65 ? 'Key' : 'Digit') + String.fromCharCode(code);
  if (code >= 96 && code <= 105) return 'Numpad' + (code - 96);
  const found = Object.entries(KEY_CODES).find(([, value]) => value === code);
  if (!found) throw new Error('Unknown key code ' + code);
  return found[0];
}

// Serves the first of `roots` that has the file. `replace` maps a served path to another file.
function serve(roots, replace = {}) {
  const server = http.createServer((request, response) => {
    let name = decodeURIComponent(new URL(request.url, 'http://localhost').pathname);
    if (name.endsWith('/')) name += 'index.html';
    const inside = root => {
      const file = path.resolve(root, '.' + name);
      return file.startsWith(path.resolve(root) + path.sep) ? file : '';
    };
    const file = replace[name] || roots.map(inside).find(f => f && fs.existsSync(f) && fs.statSync(f).isFile());
    if (!file) return response.writeHead(404).end();
    response.writeHead(200, {
      'Content-Type': TYPES[path.extname(name).toLowerCase()] || 'application/octet-stream',
      'Content-Length': fs.statSync(file).size,
      'Cache-Control': name.startsWith('/cas/') ? 'max-age=31536000, immutable' : 'no-store',
    });
    fs.createReadStream(file).pipe(response);
  });
  return new Promise(done => {
    server.on('listening', () => {
      const {port} = server.address();
      if (BLOCKED_PORTS.has(port)) return server.close(() => server.listen(0, '127.0.0.1'));
      done({url: `http://127.0.0.1:${port}/`, close: () => { server.closeAllConnections(); server.close(); }});
    });
    server.listen(0, '127.0.0.1');
  });
}

// Runs inside the page: the current picture as the software rasterizer draws it, deflated and in base64,
// and how many pixels the GPU drew differently.
async function readPicture(length) {
  const wrong = Module.countWrongPixels();
  const start = Module._lf2_frame_rgba_ptr();
  const pixels = new Uint8Array(Module.memory.buffer, start, length).slice();
  const packed = new Blob([pixels]).stream().pipeThrough(new CompressionStream('deflate'));
  const url = await new Promise(async done => {
    const reader = new FileReader();
    reader.onload = () => done(reader.result);
    reader.readAsDataURL(await new Response(packed).blob());
  });
  return {wrong, pixels: url.slice(url.indexOf(',') + 1)};
}

function unpackPicture(encoded) {
  const bytes = zlib.inflateSync(Buffer.from(encoded, 'base64'));
  const out = picture(WIDTH, HEIGHT);
  for (let i = 0; i < out.data.length; i++) out.data[i] = bytes[i * 4] << 16 | bytes[i * 4 + 1] << 8 | bytes[i * 4 + 2];
  return out;
}

class Browser {
  static async launch(profile, {chrome = CHROME_PATHS.find(file => file && fs.existsSync(file)), args = []} = {}) {
    if (!chrome) throw new Error('Chrome not found; set CHROME_PATH');
    fs.mkdirSync(profile, {recursive: true});
    const portFile = path.join(profile, 'DevToolsActivePort');
    fs.rmSync(portFile, {force: true});
    const child = spawn(chrome, [
      '--headless=new', '--remote-debugging-port=0', '--user-data-dir=' + profile, '--no-first-run', '--mute-audio',
      '--no-default-browser-check', '--disable-background-timer-throttling', '--disable-renderer-backgrounding',
      '--disable-backgrounding-occluded-windows', '--autoplay-policy=no-user-gesture-required', ...args, 'about:blank',
    ], {stdio: 'ignore'});
    const self = new Browser();
    self.child = child;
    self.profile = profile;
    self.exited = new Promise(done => child.once('exit', done));
    for (let i = 0; ; i++) {
      const [port, route] = fs.existsSync(portFile) ? fs.readFileSync(portFile, 'utf8').split('\n') : [];
      if (route) { self.address = `ws://127.0.0.1:${port}${route}`; break; }
      if (i > 150 || child.exitCode !== null) throw new Error('Chrome did not start');
      await sleep(100);
    }
    self.waiting = new Map();
    self.listeners = new Map();
    self.next = 0;
    self.socket = new WebSocket(self.address);
    await new Promise((done, fail) => { self.socket.onopen = done; self.socket.onerror = () => fail(new Error('No DevTools')); });
    self.socket.onmessage = ({data}) => {
      const message = JSON.parse(data);
      if (message.id) {
        const {done, fail} = self.waiting.get(message.id);
        self.waiting.delete(message.id);
        if (message.error) fail(new Error(message.error.message));
        else done(message.result);
      } else self.listeners.get(message.sessionId)?.(message.method, message.params);
    };
    return self;
  }

  send(method, params = {}, sessionId = undefined) {
    const id = ++this.next;
    return new Promise((done, fail) => {
      this.waiting.set(id, {done, fail});
      this.socket.send(JSON.stringify({id, method, params, sessionId}));
    });
  }

  // Every page gets a context of its own, so that nothing is remembered from another one.
  async open({context} = {}) {
    const browserContextId = context || (await this.send('Target.createBrowserContext')).browserContextId;
    const {targetId} = await this.send('Target.createTarget', {url: 'about:blank', browserContextId});
    const {sessionId} = await this.send('Target.attachToTarget', {targetId, flatten: true});
    const page = new Page(this, sessionId, browserContextId, targetId);
    this.listeners.set(sessionId, (method, params) => page.receive(method, params));
    await Promise.all(['Page.enable', 'Runtime.enable', 'Network.enable', 'Log.enable'].map(name => page.send(name)));
    // The pictures show whole ticks. `smooth` and `paths` turn the movement in between on by themselves.
    await page.send('Page.addScriptToEvaluateOnNewDocument', {source: "try { localStorage.lf2_subtick ??= 'off'; } catch {}"});
    return page;
  }

  async close() {
    this.send('Browser.close').catch(() => {});
    await Promise.race([this.exited, sleep(5000)]);
    if (this.child.exitCode === null) this.child.kill();
  }
}

class Page {
  constructor(browser, session, context, target) {
    Object.assign(this, {browser, session, context, target, problems: [], loaded: [], blocked: null});
  }

  send(method, params) { return this.browser.send(method, params, this.session); }

  receive(method, params) {
    if (method === 'Runtime.exceptionThrown') {
      this.problems.push('exception: ' + (params.exceptionDetails.exception?.description || params.exceptionDetails.text));
    } else if (method === 'Runtime.consoleAPICalled' && ['error', 'warning'].includes(params.type)) {
      this.problems.push(params.type + ': ' + params.args.map(arg => arg.value ?? arg.description).join(' '));
    } else if (method === 'Network.responseReceived' && params.response.status >= 400) {
      this.problems.push(`HTTP ${params.response.status} ${new URL(params.response.url).pathname}`);
    } else if (method === 'Fetch.requestPaused') this.answer(params);
  }

  // `rule(path)` returns undefined to let a request pass, 'fail', a status code, or a delay like {wait: 500}.
  // `wait` can also be a promise.
  async intercept(rule) {
    this.rule = rule;
    await this.send(rule ? 'Fetch.enable' : 'Fetch.disable', rule ? {patterns: [{urlPattern: '*'}]} : {});
  }

  async answer({requestId, request}) {
    const what = this.rule?.(new URL(request.url).pathname);
    if (what?.wait) await (typeof what.wait === 'number' ? sleep(what.wait) : what.wait);
    const reply = what === 'fail' ? this.send('Fetch.failRequest', {requestId, errorReason: 'ConnectionFailed'})
      : typeof what === 'number' ? this.send('Fetch.fulfillRequest', {requestId, responseCode: what})
      : this.send('Fetch.continueRequest', {requestId});
    await reply.catch(() => {}); // The page may have moved on.
  }

  // Calls `source`, a function or an expression, in the page.
  async run(source, ...args) {
    const expression = typeof source === 'function' ? `(${source})(${args.map(arg => JSON.stringify(arg)).join(',')})` : source;
    const {result, exceptionDetails} = await this.send('Runtime.evaluate', {
      expression, awaitPromise: true, returnByValue: true, userGesture: true,
    });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description || exceptionDetails.text);
    return result.value;
  }

  async until(source, what, timeout = 60000) {
    for (const end = Date.now() + timeout; ;) {
      const value = await this.run(source).catch(() => undefined);
      if (value) return value;
      if (Date.now() > end) throw new Error('Timed out waiting for ' + what);
      await sleep(40);
    }
  }

  // `ratio` 0 keeps the pixel ratio of the browser. An emulated one never reaches the size in device pixels that the
  // page reads, so a real one needs a browser started with --force-device-scale-factor.
  async size(width, height, {ratio = 1, touch = false} = {}) {
    await this.send('Emulation.setDeviceMetricsOverride', {width, height, deviceScaleFactor: ratio, mobile: touch});
    await this.send('Emulation.setTouchEmulationEnabled', {enabled: touch, maxTouchPoints: touch ? 5 : 1});
  }

  async go(url) {
    const {errorText} = await this.send('Page.navigate', {url});
    if (errorText) throw new Error(`${url} cannot be opened: ${errorText}`);
  }

  async start(url) {
    await this.go(url);
    await this.until('window.__lf2KateWeb?.isReady()', 'the game to load', 180000);
    await this.allFiles();
    const wrong = await this.wrongEdition();
    if (wrong) throw new Error(wrong);
    await this.frames(3);
  }

  // The title is there long before the pictures and sounds of the fighters. A match lacks what has not come yet.
  allFiles() {
    return this.until('(({here, total}) => here.files === total.files)(window.__lf2KateWeb.getLoading())', 'the rest of the files', 180000);
  }

  // The engine plays by the rules of the edition whose data it has loaded, whatever the page shows.
  // `loaded` keeps the editions that were seen here, for the report.
  async wrongEdition() {
    const [shown, loaded] = await this.run('[window.__lf2KateWeb.getEdition(), window.__lf2KateWeb.getState().editionIdx]');
    if (!this.loaded.includes(EDITIONS[loaded])) this.loaded.push(EDITIONS[loaded]);
    return shown !== EDITIONS[loaded] && `the page shows ${shown}, but the engine has loaded ${EDITIONS[loaded]}`;
  }

  state() { return this.run('window.__lf2KateWeb.getState()'); }

  frames(count) {
    return this.run(n => new Promise(done => {
      const step = () => (n-- > 0 ? requestAnimationFrame(step) : done());
      step();
    }), count);
  }

  async key(code, {hold = 70, after = 90} = {}) {
    const event = keyEvent(code);
    await this.send('Input.dispatchKeyEvent', {type: 'rawKeyDown', ...event});
    await sleep(hold);
    await this.send('Input.dispatchKeyEvent', {type: 'keyUp', ...event});
    await sleep(after);
  }

  // Where a point of the 794x550 picture is on the page.
  async spot(x, y) {
    const [left, top, width, height] = await this.run(() => {
      const box = document.getElementById('canvas').getBoundingClientRect();
      return [box.left, box.top, box.width, box.height];
    });
    return [left + (x + 0.5) * width / WIDTH, top + (y + 0.5) * height / HEIGHT];
  }

  async mouse(type, x, y, buttons = 0) {
    await this.send('Input.dispatchMouseEvent', {
      type, x, y, buttons, button: type === 'mouseMoved' ? 'none' : 'left', clickCount: type === 'mouseMoved' ? 0 : 1,
    });
  }

  async hover(x, y) { await this.mouse('mouseMoved', ...await this.spot(x, y)); await sleep(110); }

  async press(px, py) {
    await this.mouse('mouseMoved', px, py);
    await sleep(60);
    await this.mouse('mousePressed', px, py, 1);
    await sleep(60);
    await this.mouse('mouseReleased', px, py);
    await sleep(120);
  }

  async click(x, y) { await this.press(...await this.spot(x, y)); }

  // Clicks the middle of a page element, after checking that nothing covers it.
  async clickOn(selector) {
    const at = await this.run(query => {
      const element = document.querySelector(query);
      if (!element) return 'missing';
      element.scrollIntoView({block: 'nearest'});
      const box = element.getBoundingClientRect();
      if (!box.width || !box.height) return 'hidden';
      const [x, y] = [box.left + box.width / 2, box.top + box.height / 2];
      const top = document.elementFromPoint(x, y);
      return top && (element.contains(top) || top.contains(element)) ? [x, y] : 'covered by ' + (top?.id || top?.className || 'nothing');
    }, selector);
    if (!Array.isArray(at)) throw new Error(`${selector} is ${at}`);
    await this.press(...at);
  }

  // The picture of the game itself, 794x550, and the number of pixels the GPU got wrong.
  async picture() {
    await this.frames(2);
    const {wrong, pixels} = await this.run(readPicture, WIDTH * HEIGHT * 4);
    return {wrong, image: unpackPicture(pixels)};
  }

  // A screenshot of the page as the compositor shows it.
  async screenshot({clip, format = 'png', full = false} = {}) {
    const {data} = await this.send('Page.captureScreenshot', {
      format, ...(format === 'jpeg' ? {quality: 85} : {}), captureBeyondViewport: full,
      ...(clip ? {clip: {x: clip[0], y: clip[1], width: clip[2], height: clip[3], scale: 1}} : {}),
    });
    return Buffer.from(data, 'base64');
  }

  // The canvas as the compositor shows it, at the size it has on the page.
  async canvasShot() {
    const [left, top] = await this.spot(-0.5, -0.5);
    const [right, bottom] = await this.spot(WIDTH - 0.5, HEIGHT - 0.5);
    return this.screenshot({clip: [left, top, right - left, bottom - top]});
  }

  async close() {
    await this.browser.send('Target.closeTarget', {targetId: this.target}).catch(() => {});
    this.browser.listeners.delete(this.session);
  }
}

module.exports = {Browser, EDITIONS, serve, sleep, keyEvent, keyOf};
