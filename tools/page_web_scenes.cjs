// The scenes that belong to the page around the game: loading, layout, ways of drawing, online rooms.
const fs = require('node:fs');
const path = require('node:path');
const {pathToFileURL} = require('node:url');
const checks = require('./page_checks.cjs');
const {Browser, sleep, keyEvent, keyOf} = require('./page_browser.cjs');
const {
  SCENE, titleRow, option, inScene, toModes, toPlayers, lockIn, addComputers, lockstep, step, player,
} = require('./page_steps.cjs');
const {keyProblems, running} = require('./page_seat_scenes.cjs');

const {WIDTH, HEIGHT} = checks;

// Runs inside the page: what is cut off, covered or outside the window. `top` is the open dialog, if any.
function layoutProblems() {
  const found = [];
  const name = element => element.id ? '#' + element.id : (element.className?.baseVal ?? element.className ?? '') + ' ' + element.tagName.toLowerCase()
    + ' ' + (element.textContent || '').trim().slice(0, 20);
  const seen = element => element.checkVisibility({checkOpacity: true, checkVisibilityCSS: true});
  if (document.documentElement.scrollWidth > innerWidth + 1) found.push(`the page is ${document.documentElement.scrollWidth} wide in a window of ${innerWidth}`);
  const top = document.querySelector('dialog[open]') || document.body;
  const canvas = document.getElementById('canvas').getBoundingClientRect();
  if (Math.abs(canvas.width / canvas.height - 794 / 550) > 0.01) found.push(`the game is stretched to ${canvas.width}x${canvas.height}`);
  if (canvas.left < -1 || canvas.right > innerWidth + 1) found.push(`the game reaches outside the window: ${canvas.left}..${canvas.right}`);
  for (const element of top.querySelectorAll('button, select, input, output, summary')) {
    if (!seen(element) || element.inert || element.closest('[inert]')) continue;
    if (document.fullscreenElement && !document.fullscreenElement.contains(element)) continue;
    const box = element.getBoundingClientRect();
    if (!box.width || !box.height || box.bottom < 0 || box.top > innerHeight) continue;
    const scroller = element.closest('.nav-scroll, #charList, #drawerSheet, #drawerParsed, dialog, #devPanel, #sidebar, #functionPanel');
    if (scroller) {
      const inside = scroller.getBoundingClientRect();
      if (box.top + box.height / 2 < inside.top || box.top + box.height / 2 > inside.bottom) continue; // Scrolled away.
      if (inside.right <= 0 || inside.left >= innerWidth) continue; // A closed drawer.
    }
    if (box.left < -1 || box.right > innerWidth + 1) {
      found.push(`${name(element)} reaches outside the window: ${Math.round(box.left)}..${Math.round(box.right)}`);
      continue;
    }
    const at = document.elementFromPoint(box.left + box.width / 2, Math.min(innerHeight - 1, box.top + box.height / 2));
    const over = at?.closest('#scrim, #moveDrawer, #devPanel, #sidebar, #functionPanel, #audioSinkPopover');
    if (over && !over.contains(element)) continue; // Something the player has opened on top.
    if (at && at !== element && !element.contains(at) && !at.contains(element) && !at.closest('label')?.contains(element)) {
      found.push(`${name(element)} is covered by ${name(at)}`);
    }
  }
  const texts = document.createTreeWalker(top, NodeFilter.SHOW_TEXT);
  for (let node; (node = texts.nextNode());) {
    const element = node.parentElement;
    if (!node.data.trim() || !element || element.closest('svg, script, style, option, #charList') || !seen(element)) continue;
    const style = getComputedStyle(element);
    if (style.overflowX !== 'visible' && style.textOverflow !== 'ellipsis' && element.scrollWidth > element.clientWidth + 1 && element.clientWidth) {
      found.push(`the text "${node.data.trim().slice(0, 30)}" of ${name(element)} is cut off: ${element.scrollWidth} in ${element.clientWidth}`);
    }
  }
  return [...new Set(found)];
}

const pageShot = async (page, album, name, findings = [], notes = {}) => {
  await sleep(250); // Transitions of the page.
  album.add(name, await page.screenshot(), [...findings, ...await page.run(layoutProblems)], notes);
};

// Runs `task` in a browser of its own whose screen has `ratio` pixels for one of the page.
async function withRatio(browser, ratio, task) {
  const profile = fs.mkdtempSync(path.join(browser.profile, '..', '.profile-'));
  const own = await Browser.launch(profile, {args: ['--force-device-scale-factor=' + ratio]});
  try {
    await task(await own.open());
  } finally {
    await own.close();
    fs.rmSync(profile, {recursive: true, force: true, maxRetries: 5, retryDelay: 200});
  }
}

async function boot({page, album, edition, url, browser}) {
  // A slow connection, from the first paint to the title.
  const heavy = name => name.startsWith('/cas/');
  let served = 0;
  await page.intercept(name => name.startsWith('/manifests/') ? {wait: 700} : heavy(name) ? {wait: 40 + served++ % 5 * 20} : undefined);
  await page.go(url);
  await page.until('document.getElementById("bootOverlay")', 'the page');
  for (let i = 0, last = ''; i < 60; i++) {
    const now = await page.run('[document.getElementById("bootTitle").textContent, document.getElementById("bootBar").style.width.slice(0, 1), window.__lf2KateWeb?.isReady()].join("|")').catch(() => last);
    if (now !== last && i % 2 === 0) await pageShot(page, album, `loading ${i}: ${now.split('|')[0]}`);
    last = now;
    if (now.endsWith('true')) break;
    await sleep(120);
  }
  await page.intercept(null);
  await page.until('window.__lf2KateWeb?.isReady()', 'the game to load', 180000);
  await pageShot(page, album, 'opened directly', [await page.wrongEdition()]);

  // Opened again: the browser has kept everything.
  await page.allFiles();
  await page.until('!window.__lf2KateWeb.getAssetCache().saving', 'the files to be kept');
  await page.start(url);
  const sent = await page.run(() => performance.getEntriesByType('resource').filter(entry => entry.name.includes('/cas/') && entry.transferSize).length);
  const {problem} = await page.run('window.__lf2KateWeb.getAssetCache()');
  await pageShot(page, album, 'opened again', [
    problem && `the files are not kept: ${problem}`,
    sent && `${sent} files were downloaded again`,
  ]);

  // A match whose files are still on their way. While the line is down it waits, and can be left.
  const early = await browser.open();
  await early.size(1280, 800);
  const online = on => early.send('Network.emulateNetworkConditions', {offline: !on, latency: 0, downloadThroughput: -1, uploadThroughput: -1});
  await early.intercept(name => heavy(name) ? {wait: 150} : undefined);
  await early.go(url);
  await early.until('window.__lf2KateWeb?.isReady()', 'the game to load', 180000);
  await online(false);
  const begin = async () => {
    await early.clickOn('#quickActionGroup button:nth-child(2)'); // The first one of ver3 goes to another edition.
    await early.until('window.__lf2KateWeb.getState().waitingForFiles', 'the match to wait for its files', 5000);
  };
  await begin();
  await early.key('F4');
  const left = await early.state();
  await begin();
  await sleep(3000);
  const held = await early.state();
  await pageShot(early, album, 'a match without its files', [
    left.waitingForFiles && 'F4 does not leave it',
    !held.waitingForFiles && `it goes on without ${held.missingFiles} files`,
  ], {text: await early.run('document.getElementById("toast").textContent')});
  await online(true);
  await early.until('window.__lf2KateWeb.getState().scene === 4', 'the match', 30000);
  const {missingFiles} = await early.state();
  await sleep(3500); // Everybody flickers at first.
  await pageShot(early, album, 'the same match with its files', [missingFiles && `${missingFiles} files are still missing`]);
  await early.close();

  // Another edition, over the title of this one.
  const other = edition === 'ntsd' ? 'vanilla' : 'ntsd';
  await page.intercept(name => heavy(name) ? {wait: 60} : undefined);
  await page.run(`document.querySelector('[data-family="${other}"]').click()`);
  await sleep(500);
  await pageShot(page, album, `changing to ${other}`);
  await page.intercept(null);
  await page.until('window.__lf2KateWeb?.isReady()', 'the other edition', 180000);
  await pageShot(page, album, `changed to ${other}`, [
    await page.run('window.__lf2KateWeb.getEdition()') !== other && 'another edition is shown',
    await page.wrongEdition(),
  ]);

  // Everything that can be missing.
  for (const [what, rule] of Object.entries({
    'the engine is missing': name => name.endsWith('.wasm') ? 404 : undefined,
    'the manifest is missing': name => name.startsWith('/manifests/') ? 404 : undefined,
    // The others are slow, so many are still under way when this one is given up.
    'one file is missing': (() => { let bad; return name => !heavy(name) ? undefined : (bad ??= name) === name ? 404 : {wait: 60}; })(),
    'no file arrives': name => heavy(name) ? 'fail' : undefined,
  })) {
    const broken = await browser.open();
    await broken.size(1280, 800);
    await broken.intercept(rule);
    await broken.go(url);
    const told = await broken.until('/出错|失败|error/i.test(document.getElementById("bootTitle")?.textContent + document.getElementById("bootSub")?.textContent) || window.__lf2KateWeb?.isReady()', 'a message', 15000).catch(() => false);
    await sleep(1000); // Nothing that is still under way may cover the reason.
    const text = await broken.run('document.getElementById("bootTitle").textContent + " / " + document.getElementById("bootSub").textContent');
    await pageShot(broken, album, what, [!told && `no message: ${text}`, !/刷新页面重试。$/.test(text) && `no advice: ${text}`], {text});
    await broken.close();
  }
}

const SIZES = [
  [1920, 1080], [2560, 1440], [1366, 768], [1121, 800], [1119, 800], [1024, 600], [846, 700], [844, 390, 'touch'],
  [768, 1024, 'touch'], [661, 900], [541, 900], [414, 896, 'touch'], [360, 640, 'touch'], [320, 568, 'touch'],
];

async function layout({page, album, edition, url, browser}) {
  await page.start(url);
  const close = () => page.run(() => {
    for (const dialog of document.querySelectorAll('dialog[open]')) dialog.close();
    document.body.click();
    if (!document.getElementById('functionPanel').hidden) document.getElementById('closeFunctions').click();
  });
  for (const [width, height, touch] of SIZES) {
    await page.size(width, height, {touch: !!touch});
    const place = `${width}x${height}${touch ? ' touch' : ''}`;
    await pageShot(page, album, place);
    for (const [what, open] of Object.entries({
      'function keys': '#functionToggle', 'online window': '#onlineToggle', 'moves': '#btnDrawer', 'menu': '#expandNav',
    })) {
      const shown = await page.run(`document.querySelector('${open}').checkVisibility()`);
      if (!shown) continue;
      try { await page.clickOn(open); } catch (error) { album.fail(`${place} ${what}`, error.message); continue; }
      await pageShot(page, album, `${place} ${what}`);
      await close();
      if (['#btnDrawer', '#expandNav'].includes(open)) {
        await page.run(() => {
          const shut = [...document.querySelectorAll('#closeDrawer, #collapseNav, #scrim')].find(button => {
            const box = button.getBoundingClientRect();
            return button.checkVisibility() && box.left >= 0 && box.right <= innerWidth && box.width;
          });
          shut?.click();
        });
      }
      await sleep(250);
    }
  }
  if (edition === 'vanilla') {
    await Promise.all([1.25, 1.5, 2, 3].map(ratio => withRatio(browser, ratio, async dense => {
      await dense.size(1280, 800, {ratio: 0});
      await dense.start(url);
      await sleep(300);
      const drawn = await dense.run('Module.renderStatus()');
      const box = await dense.run('document.getElementById("canvas").getBoundingClientRect().width');
      await pageShot(dense, album, `pixel ratio ${ratio}`, [
        Math.abs(drawn.size[0] - box * ratio) > 1 && `drawn ${drawn.size[0]} wide for ${box * ratio} pixels`,
      ]);
    })));
  }
}

// The panels beside the game, the shortcuts and the full screen.
async function panels({page, album, edition, url}) {
  await page.start(url);
  await page.clickOn('#btnAudioSink');
  await pageShot(page, album, 'sound settings');
  await page.clickOn('#btnCloseSinkPopover');
  if (edition.startsWith('ver')) {
    await page.clickOn('#btnEasterEgg');
    await pageShot(page, album, 'about the editions');
    await page.clickOn('#btnCloseModal');
  }
  await page.run('document.getElementById("moveDrawer").getBoundingClientRect().right > innerWidth && document.getElementById("btnDrawer").click()');
  await page.clickOn('#tabSheet');
  await pageShot(page, album, 'edition guide');
  await page.clickOn('#tabParsed');

  // Every shortcut has to end up in a match.
  for (const id of await page.run('[...document.querySelectorAll("#quickActionGroup button")].map(button => button.id)')) {
    if (await page.run(`!document.getElementById(${JSON.stringify(id)})`)) continue; // The edition has changed.
    await page.clickOn('#' + id);
    const started = await page.until('window.__lf2KateWeb.getState().scene === 4', 'a match', 40000).catch(() => false);
    await sleep(3000); // The fighters blink for 75 ticks at first.
    await pageShot(page, album, `shortcut ${id}`, [!started && 'no match has started'], {shown: await page.run('window.__lf2KateWeb.getEdition()')});
  }
  await page.clickOn('#devToggle');
  await sleep(250); // The panel grows out of its button.
  await page.clickOn('#btnHitbox');
  await page.frames(10);
  await pageShot(page, album, 'hit boxes on');
  await page.clickOn('#btnHitbox');
  await page.clickOn('#closeDev');
  await page.clickOn('#fullscreen');
  await sleep(500);
  const full = await page.run('!!document.fullscreenElement || document.body.className');
  await pageShot(page, album, 'full screen', [!full && 'nothing has changed']);
}

// The page rounds the corners of the picture.
const CORNERS = [[0, 0, 16, 16], [WIDTH - 16, 0, WIDTH, 16], [0, HEIGHT - 16, 16, HEIGHT], [WIDTH - 16, HEIGHT - 16, WIDTH, HEIGHT]];

// The programs for the graphics card are built in the background and take over at a new picture.
async function onPath(page, wanted) {
  for (let i = 0; i < 60 && (await page.run('Module.renderStatus().path')) !== wanted; i++) {
    await page.run('window.__step?.(1)');
    await page.frames(3);
  }
  await page.frames(3);
}

// The three ways of putting a picture on the screen, on pictures that stand still.
async function paths({page, album, data, url, browser}) {
  const compareModes = async (page, name, enlarged = false) => {
    let engine = null;
    for (const [mode, wanted] of [['auto', 'gpu-compose'], ['scale', 'gpu-scale'], ['cpu', 'canvas2d']]) {
      await page.run(`Module.setRenderMode('${mode}')`);
      await onPath(page, wanted);
      const status = await page.run('Module.renderStatus()');
      const {wrong, image} = await page.picture();
      if (engine && checks.compare(image, engine).count) album.fail(`${name} ${mode}`, 'the picture has changed in between');
      engine = image;
      const shot = await page.canvasShot();
      const shown = checks.decodePng(shot);
      const {count, box} = enlarged ? checks.compareEnlarged(shown, engine, {ignore: CORNERS}) : checks.compare(shown, engine, {ignore: CORNERS});
      album.add(`${name} ${mode}`, shot, [
        status.path !== wanted && `drawn by ${status.path}: ${status.reason}`,
        mode === 'auto' && wrong !== 0 && `${wrong} pixels differ between GPU and CPU`,
        count && `${count} pixels differ from the picture of the engine, in ${box}`,
      ]);
    }
    await page.run('Module.setRenderMode("auto")');
  };
  // Four fighters who have already begun to fight, and their weapons.
  const fight = async (page, map) => {
    const ids = await page.run('JSON.parse(Module.UTF8ToString(Module._lf2_web_online_options())).fighters');
    await lockstep(page, map.id, ids.slice(0, 4).map((id, i) => player(id, 1 + i % 2)));
    for (let i = 0; i < 6; i++) await step(page, 25, [8, 16, 8 | 32, 4][i % 4], [32, 8, 4, 8][i % 4], 16, 32);
  };
  const busiest = [...data.backgrounds].sort((a, b) => b.layers.length - a.layers.length);

  // Of this height the page shows the game at exactly its own size.
  await page.size(1400, HEIGHT + 219);
  await page.start(url);
  const box = await page.run('(b => [b.left, b.top, b.width, b.height])(document.getElementById("canvas").getBoundingClientRect())');
  if (box[2] !== WIDTH || box[3] !== HEIGHT || box[0] % 1 || box[1] % 1) album.fail('size', `the game is at ${box}, not at 1:1`);
  await compareModes(page, 'title');
  for (const map of new Set([busiest[0], busiest[Math.floor(busiest.length / 2)], busiest.at(-1)])) {
    await fight(page, map);
    await compareModes(page, map.name);
  }

  await withRatio(browser, 2, async dense => {
    await dense.size(1400, HEIGHT + 219, {ratio: 0});
    await dense.start(url);
    await compareModes(dense, 'title at twice the size', true);
    await fight(dense, busiest[0]);
    const size = await dense.run('Module.renderStatus().size');
    if (size[0] !== 2 * WIDTH) album.fail('twice the size', `drawn ${size} instead of twice the size`);
    await compareModes(dense, 'at twice the size', true);
    for (const button of ['btnSmoothing', 'btnGroundBlend', 'btnSubtick']) {
      const before = checks.decodePng(await dense.canvasShot());
      await dense.run(`document.getElementById('${button}').click()`);
      await step(dense, 1);
      await dense.frames(3);
      const after = await dense.canvasShot();
      const changed = checks.compare(checks.decodePng(after), before).count;
      const {wrong} = await dense.picture();
      album.add(`${button} ${await dense.run(`document.getElementById('${button}').getAttribute('aria-pressed')`)}`, after,
        [wrong !== 0 && `${wrong} pixels differ between GPU and CPU`], {changed});
    }
    await compareModes(dense, 'with the switches the other way', true);
  });
}

// The controls around the game: move list, function keys, key presets, and what can happen to the graphics card.
async function controls({page, album, edition, url}) {
  await page.start(url);
  const game = () => page.state();

  // Every fighter in the list of moves, opened.
  await page.size(1280, 1600);
  const list = await page.run(async () => {
    const all = [...document.querySelectorAll('#charList > details')];
    for (const entry of all) entry.open = true;
    await new Promise(done => setTimeout(done, 1500));
    for (const image of document.images) image.loading = 'eager';
    await Promise.all([...document.images].filter(image => image.checkVisibility()).map(image => image.decode().catch(() => {})));
    return {
      fighters: all.length,
      broken: [...document.querySelectorAll('#charList img')].filter(image => !image.naturalWidth).map(image => image.getAttribute('src')),
      empty: all.filter(entry => entry.innerText.trim().split('\n').length < 3).map(entry => entry.innerText.trim().slice(0, 30)),
    };
  });
  await pageShot(page, album, 'all moves', [!list.fighters && 'no fighter is listed', list.broken.length && `broken pictures: ${list.broken}`,
    list.empty.length && `nothing listed for ${list.empty}`], {fighters: list.fighters});
  for (const [name, text] of [['found', edition === 'ntsd' ? '鸣人' : '跳'], ['not found', '没有这个角色']]) {
    await page.run(text => {
      const search = document.getElementById('charSearch');
      search.value = text;
      search.dispatchEvent(new Event('input', {bubbles: true}));
    }, text);
    await pageShot(page, album, `search ${name}`);
  }
  await page.run('document.getElementById("charSearch").value = ""; document.getElementById("charSearch").dispatchEvent(new Event("input", {bubbles: true}))');
  await page.size(1280, 800);

  // From the menus into a match, with the loading screen, and the function keys there.
  await toPlayers(page, edition, 'vs');
  await lockIn(page, 'vs');
  await addComputers(page, 3, 'vs');
  // The loading screen may be gone after a few frames, so the page itself has to catch it.
  await page.run(loading => {
    window.__loading = [];
    const canvas = document.createElement('canvas');
    [canvas.width, canvas.height] = [794, 550];
    const look = () => {
      const {scene} = window.__lf2KateWeb.getState();
      if (scene === loading) {
        const bytes = new Uint8ClampedArray(Module.memory.buffer, Module._lf2_frame_rgba_ptr(), 794 * 550 * 4).slice();
        for (let i = 3; i < bytes.length; i += 4) bytes[i] = 255;
        canvas.getContext('2d').putImageData(new ImageData(bytes, 794), 0, 0);
        window.__loading.push(canvas.toDataURL('image/png').split(',')[1]);
      }
      if (scene !== 4) requestAnimationFrame(look);
    };
    look();
  }, SCENE.loading);
  await page.click(...option('fight'));
  await inScene(page, 'battle');
  const caught = await page.run('__loading.filter((_, i, all) => i === 0 || i === all.length >> 1 || i === all.length - 1)');
  if (!caught.length) album.fail('loading', 'the loading screen was never there');
  caught.forEach((data, i) => album.add(`loading ${i}`, Buffer.from(data, 'base64')));
  await sleep(3000);
  await album.game(page, 'match from the menus');
  await pageShot(page, album, 'chosen players');
  await page.clickOn('#btnScopeSelected');
  await pageShot(page, album, 'moves of the chosen players');
  await page.clickOn('#functionToggle');
  await pageShot(page, album, 'function keys in a match');
  const press = n => page.run(n => document.querySelectorAll('#functionGrid button')[n - 1].click(), n);
  await press(1);
  await sleep(200);
  await pageShot(page, album, 'function keys while paused', [!(await game()).paused && 'the match is not paused']);
  for (const n of [3, 4]) {
    await press(n);
    await pageShot(page, album, `F${n} asks again`);
    await sleep(100);
  }
  await press(1);
  await page.key('Escape');

  // The keys of every preset do what the page says.
  const [someone] = await page.run('JSON.parse(Module.UTF8ToString(Module._lf2_web_online_options())).fighters');
  for (let preset = 0; preset < 3; preset++) {
    const wrong = [];
    let keys;
    for (const [i, [name, from, to]] of [['walk', 5, 11], ['attack', 60, 89], ['jump', 210, 213], ['defend', 110, 111]].entries()) {
      // A new match every time: for its first 75 ticks nobody can be hurt.
      await page.run((id, preset) => {
        const select = document.getElementById('keyPresetSelect');
        select.value = preset;
        select.dispatchEvent(new Event('change', {bubbles: true}));
        window.__lf2KateWeb.quickVs(id, id, 0);
      }, someone, preset);
      await sleep(250);
      await inScene(page, 'battle');
      if (!keys) {
        // Up, down, left, right, attack, jump, defend. The page shows left before down.
        const all = (await game()).playerKeys[0].map(keyOf);
        keys = all.slice(3);
        const shown = await page.run('Array.from(document.querySelectorAll("#keyGuide kbd"), key => key.textContent)');
        const plain = key => /^(?:Key|Digit|Numpad)(.)$/.exec(key)?.[1];
        const order = [0, 2, 1, 3, 4, 5, 6].map(which => all[which]);
        if (shown.length !== 7 || order.some((key, place) => plain(key) && !shown[place].endsWith(plain(key)))) wrong.push(`the page shows ${shown} for ${order}`);
      }
      let seen = false;
      for (let attempt = 0; attempt < 8 && !seen; attempt++) {
        await page.send('Input.dispatchKeyEvent', {type: 'rawKeyDown', ...keyEvent(keys[i])});
        for (let look = 0; look < 4 && !seen; look++) {
          await sleep(35);
          const {frame} = (await game()).fighters[0];
          seen = frame >= from && frame <= to;
        }
        await page.send('Input.dispatchKeyEvent', {type: 'keyUp', ...keyEvent(keys[i])});
        await sleep(120);
      }
      if (!seen) wrong.push(`${keys[i]} does not ${name}`);
    }
    await pageShot(page, album, `keys of preset ${preset}`, wrong);
  }
  for (const key of ['F11', 'F12']) {
    await page.key(key);
    await album.game(page, `volume after ${key}`);
    await pageShot(page, album, `page after ${key}`);
  }
}

// A match that only moves when told to, and everything that can happen to the picture meanwhile.
async function accidents({page, album, url, browser}) {
  // At its own size the picture has to be the same to the last pixel.
  await page.size(1400, HEIGHT + 219);
  await page.start(url);
  const layerFits = () => page.run(() => {
    const [canvas, layer] = [document.getElementById('canvas'), document.getElementById('canvas').nextElementSibling]
      .map(element => element.getBoundingClientRect());
    const apart = Math.max(...['left', 'top', 'width', 'height'].map(side => Math.abs(canvas[side] - layer[side])));
    return apart > 1 && `the picture is ${apart} pixels away from its frame`;
  });
  const [fighter] = await page.run('JSON.parse(Module.UTF8ToString(Module._lf2_web_online_options())).fighters');
  await lockstep(page, 99, [player(fighter, 1), player(fighter, 2)]);
  await step(page, 120, 8, 4);
  const intact = async (name, wanted) => {
    await onPath(page, wanted);
    const shot = await page.canvasShot();
    const {count, box} = checks.compare(checks.decodePng(shot), (await page.picture()).image, {ignore: CORNERS});
    const path = await page.run('Module.renderStatus().path');
    album.add(name, shot, [path !== wanted && `drawn by ${path} instead of ${wanted}`,
      count && `${count} pixels differ from the picture of the engine, in ${box}`, wanted !== 'canvas2d' && await layerFits()]);
  };
  await intact('before the accidents', 'gpu-compose');
  for (let i = 0; i < 20; i++) {
    await page.run('document.getElementById("btnGpu").click()');
    await page.frames(1 + i % 3);
  }
  await intact('switched 20 times', 'gpu-compose');
  for (let i = 0; i < 2; i++) {
    await page.run('document.getElementById("btnSmoothing").click()');
    await page.frames(1);
    const {wrong} = await page.picture();
    if (wrong) album.fail(`smoothing switched ${i + 1} times`, `${wrong} pixels differ between GPU and CPU`);
  }
  await intact('smoothing switched off and on', 'gpu-compose');
  await page.run('window.__gone = document.getElementById("canvas").nextElementSibling.getContext("webgl2").getExtension("WEBGL_lose_context"); __gone.loseContext()');
  await sleep(300);
  await intact('graphics card gone', 'canvas2d');
  await page.run('__gone.restoreContext()');
  await intact('graphics card back', 'gpu-compose');
  const other = await browser.open({context: page.context});
  const visible = () => page.run('document.visibilityState');
  await sleep(1500);
  const hidden = await visible();
  await other.close();
  await browser.send('Target.activateTarget', {targetId: page.target});
  await page.until('document.visibilityState === "visible"', 'the first tab', 5000);
  if (hidden !== 'hidden') album.fail('another tab', `the page is ${hidden} behind another tab, so nothing was tested`);
  await intact('back from another tab', 'gpu-compose');
  for (let width = 1600; width >= 700; width -= 60) {
    await page.size(width, 500 + Math.round(width / 4));
    const apart = await page.frames(2).then(layerFits);
    if (apart) album.fail(`window ${width} wide`, apart);
  }
  await page.size(1400, HEIGHT + 219);
  await sleep(300);
  await intact('after changing the size of the window', 'gpu-compose');
}

const textOf = (who, selector) => who.run(`document.querySelector('${selector}')?.textContent.trim() || ''`);
const inLobby = who => who.until('document.getElementById("netReady")', 'the room', 60000);
async function startRelay(options) {
  const {listen} = await import(pathToFileURL(path.resolve(__dirname, '../relay/server.mjs')));
  return listen({port: 0, tcpPort: 0, udpPort: 0, ...options});
}
// Creates a room, or joins one by its number.
async function enterRoom(who, relay, name, code) {
  await who.run((name, server, code) => {
    if (!document.getElementById('onlineModal').open) window.__lf2OpenOnline();
    document.getElementById('netName').value = name;
    document.getElementById('netServer').value = server;
    document.getElementById('netCode').value = code || '';
  }, name, `ws://127.0.0.1:${relay.port}/ws`, code);
  await who.clickOn(code ? '#netJoin' : '#netCreate');
}

async function online({page, album, edition, url, browser}) {
  const relay = await startRelay();
  const others = [];
  const enter = (who, name, code) => enterRoom(who, relay, name, code);
  try {
    await page.start(url);
    await page.clickOn('#onlineToggle');
    await pageShot(page, album, 'first window');
    await page.clickOn('#netJoin');
    await pageShot(page, album, 'no room number');
    await enter(page, '房主', '000000');
    await page.until('document.getElementById("netNotice").dataset.error === "true"', 'an answer', 15000);
    await pageShot(page, album, 'unknown room');
    await page.run('document.getElementById("netServer").value = "http://nowhere"; document.getElementById("netCreate").click()');
    await pageShot(page, album, 'wrong address');
    await enter(page, '名字最长的房主一二三四五六七八九');
    await inLobby(page);
    await pageShot(page, album, 'room of one');
    const code = await textOf(page, '#netCopy strong');

    const outdated = await browser.open();
    others.push(outdated);
    await outdated.start(url);
    await outdated.run(() => {
      const read = Module.UTF8ToString;
      Module._lf2_web_online_build = () => 'older';
      Module.UTF8ToString = text => text === 'older' ? '0'.repeat(64) : read(text);
    });
    await enter(outdated, '旧版本', code);
    await outdated.until('document.getElementById("netNotice").dataset.error === "true"', 'an answer', 30000);
    await pageShot(outdated, album, 'another version', [await textOf(outdated, '#netReady') && 'let in all the same'], {text: await textOf(outdated, '#netNotice')});

    const guest = await browser.open();
    others.push(guest);
    await guest.size(390, 844, {touch: true});
    let release, wait = 100;
    await guest.intercept(name => name.startsWith('/cas/') ? {wait} : undefined);
    await guest.go(url);
    await guest.until('window.__lf2KateWeb?.isReady()', 'the game to load', 180000);
    wait = new Promise(done => { release = done; });
    await enter(guest, '手机上的客人', code);
    await inLobby(guest);
    await pageShot(guest, album, 'room of two on a phone');
    // Not ready before the files of the match are there.
    await guest.clickOn('#netReady');
    await sleep(300);
    const told = () => page.run('document.querySelectorAll(".seat")[1].innerText.includes("已准备")');
    const progress = await textOf(guest, '#netReady');
    await pageShot(guest, album, 'ready as soon as the files are here', [
      !/^正在下载 \d+%$/.test(progress) && `the button says ${progress}`,
      await told() && 'the host is told that the guest is ready',
    ]);
    wait = 0;
    release();
    await guest.until('document.getElementById("netReady").textContent === "取消准备"', 'the guest to be ready', 30000);
    await sleep(200);
    await pageShot(page, album, 'the guest is ready by now', [!await told() && 'the host is not told']);
    await guest.intercept(null);
    await guest.allFiles();
    for (let i = 0; i < 6; i++) {
      await page.clickOn('#netBot');
      await page.until(`document.querySelectorAll('.seat').length === ${3 + i}`, 'the computer player', 5000);
    }
    await pageShot(page, album, 'full room');
    await pageShot(guest, album, 'full room on a phone');
    for (let mode = 1; mode <= 2; mode++) {
      await page.run(mode => {
        const select = document.getElementById('net-mode');
        select.value = mode;
        select.dispatchEvent(new Event('change'));
      }, mode);
      await page.until(`document.getElementById('net-mode').value === '${mode}'`, 'the rules', 5000);
      await sleep(300);
      await pageShot(page, album, `rules of mode ${mode}`);
    }
    await page.run(`const select = document.getElementById('net-mode'); select.value = 0; select.dispatchEvent(new Event('change'))`);
    await sleep(400);
    await guest.clickOn('#netReady');
    await page.clickOn('#netReady');
    await page.until('!document.getElementById("netStart").disabled', 'everybody to be ready', 8000);
    await pageShot(page, album, 'everybody is ready');
    await page.clickOn('#netStart');
    for (const who of [page, guest]) await who.until('!document.getElementById("onlineModal").open && window.__lf2KateWeb.getState().scene === 4', 'the match', 60000);
    await sleep(1500);
    await pageShot(page, album, 'online match');
    await pageShot(guest, album, 'online match on a phone');
    const now = () => Promise.all([page, guest].map(who => who.run(() => {
      const {masterVol, onlineFrame, paused} = window.__lf2KateWeb.getState();
      return {volume: masterVol, slider: Number(document.getElementById('volSlider').value), onlineFrame, paused};
    })));
    const [before, other] = await now();
    for (const key of ['F11', 'F11', 'F11', 'F12', 'F1', 'F5']) await page.key(key);
    const [after, same] = await now();
    await pageShot(page, album, 'volume keys during the match', [
      after.volume !== before.volume - 10 && `the volume went from ${before.volume} to ${after.volume}`,
      after.slider !== after.volume && `the slider shows ${after.slider} at a volume of ${after.volume}`,
      same.volume !== other.volume && 'the other player hears it too',
      (after.paused || after.onlineFrame <= before.onlineFrame) && 'the match does not go on',
      await page.run('!document.getElementById("functionPanel").hidden') && 'the function keys cover the match',
    ]);
    await page.clickOn('#functionToggle');
    await pageShot(page, album, 'function keys during the match');
    await page.clickOn('#closeFunctions');
    await page.clickOn('#onlineToggle');
    await pageShot(page, album, 'window during the match');
    await page.clickOn('#netBack');
    await guest.close();
    others.splice(others.indexOf(guest), 1);
    await page.until('/断线/.test(document.getElementById("netNotice").textContent)', 'the end of the match', 30000);
    await pageShot(page, album, 'the other one is gone', [], {text: await textOf(page, '#netNotice')});
    await relay.close();
    await page.until('/重试|重连|无法/.test(document.getElementById("netNotice").textContent)', 'the reconnection', 20000);
    await pageShot(page, album, 'the relay is gone', [], {text: await textOf(page, '#netNotice')});
  } finally {
    for (const other of others) await other.close();
    await Promise.race([relay.close().catch(() => {}), sleep(1000)]);
  }
}

// Plays with a gamepad that the page is made to believe in: the menus, a match, buttons of its own, and a room.
async function gamepad({page, album, edition, url, browser}) {
  const A = 0, X = 2, BACK = 8, START = 9, RIGHT = 15;
  const hold = (button, down) => page.run((button, down) => { window.__pad.buttons[button].pressed = down; }, button, down);
  const tap = async button => {
    await hold(button, true);
    await sleep(70);
    await hold(button, false);
    await sleep(90);
  };
  const push = x => page.run(x => { window.__pad.axes[0] = x; }, x);
  const where = async () => (await page.state()).fighters.find(({owner}) => owner === 0)?.x;
  // How far the first player goes in half a second.
  const moved = async () => {
    const from = await where();
    await sleep(500);
    return Math.abs(await where() - from);
  };
  const walks = async (name, wanted) => {
    const way = await moved();
    await album.game(page, name, [way > 5 !== wanted && `the fighter moved by ${way}`]);
  };
  const plugIn = () => page.run(() => {
    const buttons = Array.from({length: 17}, () => ({pressed: false, touched: false, value: 0}));
    window.__pad = {index: 0, id: 'made up', connected: true, mapping: 'standard', axes: [0, 0, 0, 0], buttons};
    navigator.getGamepads = () => [window.__pad, null, null, null];
  });
  const guide = () => page.run(`document.getElementById('keyGuide').innerText.replace(/\\s+/g, '')`);

  await page.start(url);
  await plugIn();
  await tap(X);
  await inScene(page, 'modes');
  await pageShot(page, album, 'plugged in', [await textOf(page, '#toast') !== '手柄已接上' && 'the page does not say so']);
  await tap(X);
  await inScene(page, 'players');
  for (const button of [X, X, RIGHT, X, A, A, A, A, A]) await tap(button);
  await addComputers(page, 1, 'vs');
  await page.click(...option('fight', true));
  await inScene(page, 'battle');
  await sleep(1000);
  await push(1);
  await sleep(200);
  await walks('the stick is pushed', true);
  await push(0);
  await tap(START);
  await album.game(page, 'Start pauses', [!(await page.state()).paused && 'the match goes on']);
  await page.run('window.__lf2ShowKateModal()');
  await tap(START);
  await pageShot(page, album, 'the page covers the match', [!(await page.state()).paused && 'the match goes on']);
  await tap(BACK);
  await pageShot(page, album, 'Back closes what covers it', [await page.run('!!document.querySelector("dialog[open]")') && 'it is still open',
    !(await page.state()).inBattle && 'it ends the match as well']);
  await tap(BACK);
  await page.until('!window.__lf2KateWeb.getState().inBattle', 'the end of the match', 8000);

  await page.start(url);
  await plugIn();
  await tap(RIGHT);
  const keyboard = await guide();
  await page.click(...titleRow(edition, 2));
  await inScene(page, 'options');
  await page.click(200, 148); // The right half of what player 1 plays with.
  await album.game(page, 'player 1 takes the gamepad');
  await page.click(597, 456);
  await sleep(400);
  const own = await guide();
  await pageShot(page, album, 'the keys of the gamepad', [keyboard !== '移动WASD攻击J跳跃K防御L' && `the keys were ${keyboard}`,
    own !== '手柄1移动↑←↓→攻击X跳跃A防御B' && `the keys are ${own}`]);

  const relay = await startRelay(), guest = await browser.open();
  try {
    await guest.start(url);
    for (const sync of ['rollback', 'lockstep']) {
      await page.start(url);
      await plugIn();
      await enterRoom(page, relay, '手柄');
      await inLobby(page);
      if (sync === 'lockstep') {
        await page.run(`const sync = document.getElementById('net-sync'); sync.value = 0; sync.dispatchEvent(new Event('change'))`);
        await page.until(`document.getElementById('net-sync').value === '0'`, 'the rules', 5000);
      }
      await enterRoom(guest, relay, '客人', await textOf(page, '#netCopy strong'));
      await inLobby(guest);
      await sleep(400);
      for (const who of [guest, page]) await who.clickOn('#netReady');
      await page.until('!document.getElementById("netStart").disabled', 'everybody to be ready', 30000);
      await page.send('Page.bringToFront');
      await page.clickOn('#netStart');
      await page.until('!document.getElementById("onlineModal").open && window.__lf2KateWeb.getState().scene === 4', 'the match', 60000);
      await sleep(1000);
      await push(-0.6); // All the way is running, which goes on by itself.
      await sleep(300);
      await walks(`${sync}: the stick is pushed`, true);
      await tap(BACK);
      await sleep(700);
      const stopped = await moved();
      await pageShot(page, album, `${sync}: Back opens the room`, [!await page.run('document.getElementById("onlineModal").open') && 'it does not',
        stopped > 5 && `the fighter moved by ${stopped} behind it`]);
      await tap(BACK);
      await sleep(300);
      await walks(`${sync}: Back again, and it goes on walking`, true);
      await push(0);
      await page.clickOn('#onlineToggle');
      await page.clickOn('#netLeave');
      for (const who of [page, guest]) await who.until('document.getElementById("netCreate") || document.getElementById("netLeave")', 'the end of the match', 10000);
      await guest.run('document.getElementById("netLeave")?.click()');
      await guest.until('document.getElementById("netCreate")', 'the first window', 10000);
    }
  } finally {
    await guest.close();
    await Promise.race([relay.close().catch(() => {}), sleep(1000)]);
  }
}

// How online matches end, for both sides: decided, lost, after a break in the connection, and because somebody is gone.
async function netplay({page, album, url, browser}) {
  // The clock of the relay sets the pace of the matches, so this can hurry them or hold them.
  let speed = 3, time = 0, last = performance.now();
  const relay = await startRelay({now: () => {
    const now = performance.now();
    time += (now - last) * speed;
    last = now;
    return time;
  }});
  const guest = await browser.open();
  const both = [['host', page], ['guest', guest]];
  const choose = async (who, id, value) => {
    await who.run((id, value) => {
      const select = document.getElementById(id);
      select.value = value;
      select.dispatchEvent(new Event('change'));
    }, id, value);
    await who.until(`document.getElementById('${id}')?.value === '${value}'`, 'the choice', 5000);
  };
  // What `who` sends from now on arrives late, in the same order.
  const slowLine = (who, delay) => who.run(delay => {
    const send = WebSocket.prototype.sendNow ??= WebSocket.prototype.send;
    WebSocket.prototype.send = delay ? function (data) {
      setTimeout(() => this.readyState === WebSocket.OPEN && send.call(this, data), delay);
    } : send;
  }, delay);
  const begin = async () => {
    for (const [, who] of both) await who.clickOn('#netReady');
    await page.until('!document.getElementById("netStart").disabled', 'everybody to be ready', 8000);
    await page.clickOn('#netStart');
    for (const [, who] of both) await who.until('!document.getElementById("onlineModal").open && window.__lf2KateWeb.getState().scene === 4', 'the match', 60000);
  };
  // Computers can stand around somebody who never moves without hitting, so the host walks.
  const over = async limit => {
    const [left, right] = (await page.state()).playerKeys[0].slice(2).map(keyOf);
    const shown = () => page.run('document.getElementById("onlineModal").open');
    for (const end = Date.now() + limit; Date.now() < end && !await shown(); await sleep(500)) {
      for (const key of [right, left]) await page.key(key, {hold: 400});
    }
    for (const [, who] of both) await who.until('document.getElementById("onlineModal").open', 'the end', 10000);
  };
  // Every side is told the same, and is back in the room.
  const told = async (name, expected) => {
    for (const [side, who] of both) {
      await inLobby(who);
      const said = await textOf(who, '#netNotice');
      await pageShot(who, album, `${name}, ${side}`, [!expected.test(said) && `the notice is: ${said}`], {text: said});
    }
  };
  try {
    await page.start(url);
    await enterRoom(page, relay, '房主');
    await inLobby(page);
    // A seed of their own. Only that of the room may count.
    await guest.start(url + '0');
    await enterRoom(guest, relay, '客人', await textOf(page, '#netCopy strong'));
    await inLobby(guest);

    // Both go on before the relay has answered what they have just done.
    const DELAY = 600, GREEN = 3;
    for (const [, who] of both) await slowLine(who, DELAY);
    const [first, wanted] = await guest.run(team => {
      const change = (id, value) => {
        const select = document.getElementById(id);
        select.value = value;
        select.dispatchEvent(new Event('change'));
      };
      const {value, options} = document.getElementById('net-fighter-1');
      const [other] = [...options].filter(option => option.value !== value).slice(-1);
      change('net-fighter-1', other.value);
      change('net-team-1', team);
      return [value, {value: other.value, name: other.text}];
    }, GREEN);
    for (let i = 0; i < 2; i++) await page.clickOn('#netBot');
    await sleep(2 * DELAY);
    const chosen = await guest.run('["net-fighter-1", "net-team-1"].map(id => Number(document.getElementById(id).value)).join()');
    const seats = await page.run('[...document.querySelectorAll(".seat")].map(seat => seat.innerText.replace(/\\s+/g, " "))');
    await pageShot(guest, album, 'two changes at once, guest', [chosen !== `${wanted.value},${GREEN}` && `the guest has ${chosen} instead of ${wanted.value},${GREEN}`]);
    await pageShot(page, album, 'two changes at once, host', [
      seats.length !== 4 && `two clicks have added ${seats.length - 2} computers`,
      !(seats[1].includes(wanted.name) && seats[1].includes('绿队')) && `the guest is shown as ${seats[1]}`,
    ]);
    for (const [, who] of both) await slowLine(who, 0);
    for (let left = seats.length - 3; left >= 0; left--) {
      await page.run('document.querySelector("[data-remove]").click()');
      await page.until(`document.querySelectorAll('[data-remove]').length === ${left}`, 'one computer less', 5000);
    }

    await choose(guest, 'net-fighter-1', first);
    await choose(guest, 'net-team-1', 1);
    for (let i = 0; i < 6; i++) {
      await page.clickOn('#netBot');
      await page.until(`document.querySelectorAll('.seat').length === ${3 + i}`, 'the computer player', 5000);
    }
    // In lockstep the relay sets the pace, and waits for whoever has lost the connection.
    await choose(page, 'net-sync', 0);
    await begin();
    await sleep(2000);
    speed = 0;
    await sleep(500);
    await sameSight('eight fighters');
    // One of them loses the connection for a moment, and has to catch up.
    speed = 3;
    relay.rooms.rooms.values().next().value.members[1].peer.close();
    await guest.until('/重试/.test(document.getElementById("netNotice").textContent)', 'the lost connection', 8000);
    await pageShot(guest, album, 'connection lost, guest');
    await pageShot(page, album, 'connection lost, host');
    for (const [, who] of both) await who.until('!document.getElementById("onlineModal").open', 'the match to go on', 30000);
    await sleep(1000);
    speed = 0;
    await sleep(500);
    await sameSight('after the break');
    speed = 3;
    await over(90000);
    await told('two lose to six', /获胜/);

    // With rollback every page has its own clock, and nobody leaves the match while somebody has lost the connection.
    speed = 1;
    const going = async (name, texts) => {
      for (const [i, [, who]] of both.entries()) {
        await who.until(`${texts[i]}.test(document.querySelector("#onlineToggle span").textContent)`, name, 30000);
      }
      for (const [side, who] of both) {
        const phase = await who.run('document.getElementById("onlineModal").open ? "hidden by the panel" : Module.rollback.phase()');
        await pageShot(who, album, `${name}, ${side}`, [phase !== 'running' && `the rollback match is ${phase}`]);
      }
    };
    await choose(page, 'net-sync', 1);
    await begin();
    await sleep(4000); // The fighters flicker for the first 75 frames.
    await going('rollback', [/房间/, /房间/]);
    relay.rooms.rooms.values().next().value.members[1].peer.close();
    await slowLine(guest, 4000); // Time enough to look at both.
    await going('connection lost with rollback', [/P2 掉线/, /重连中/]);
    await slowLine(guest, 0);
    await going('connection back with rollback', [/房间/, /房间/]);
    await over(120000);
    await told('rollback decided', /获胜/);
    await choose(page, 'net-sync', 0);
    speed = 3;

    for (let left = 5; left >= 0; left--) {
      await page.run('document.querySelector("[data-remove]").click()');
      await page.until(`document.querySelectorAll('[data-remove]').length === ${left}`, 'one computer less', 5000);
    }
    // The second stage kills who does nothing within a minute in every edition. The first is slow in ntsd, and never does in ver3.
    await choose(page, 'net-mode', 1);
    await choose(page, 'net-map', 10);
    await choose(page, 'net-difficulty', -1);
    await begin();
    await over(120000);
    await told('challenge lost', /挑战结束/);

    // Both use the keys of the first player on their own machine. They need fighters that can be told apart, and nobody to disturb them.
    await choose(page, 'net-mode', 0);
    await guest.until('document.getElementById("net-team-1")', 'the choice of teams', 5000);
    await choose(guest, 'net-team-1', 2);
    const ids = await page.run('[0, 1].map(i => Number(document.getElementById("net-fighter-0").options[i].value))');
    await choose(page, 'net-fighter-0', ids[0]);
    await choose(guest, 'net-fighter-1', ids[1]);
    await begin();
    await sleep(500);
    speed = 1;
    for (const [seat, [side, who]] of both.entries()) {
      await pageShot(who, album, `keys of the ${side}`, await keyProblems(who, {0: ids[seat]}, running));
    }
    speed = 3;
    const volume = () => page.run('window.__lf2KateWeb.getState().masterVol');
    const before = await volume();
    await page.key('F11');
    await album.game(page, 'volume changed in the match', [await volume() === before && `F11 leaves the volume at ${before}`]);
    // Some keys of the host arrive when the match is already over.
    await slowLine(page, 150);
    await sleep(500);
    await guest.run('window.__lf2OpenOnline()');
    await guest.clickOn('#netLeave');
    await page.until('/离开/.test(document.getElementById("netNotice").textContent)', 'the news', 10000);
    await sleep(500); // Those keys must not change what it says.
    const news = await textOf(page, '#netNotice');
    await pageShot(page, album, 'the guest has left, host', [!/离开/.test(news) && `the notice is: ${news}`], {text: news});
    await guest.until('document.getElementById("netCreate")', 'the first window', 10000);
    await pageShot(guest, album, 'the guest has left, guest');

    // The host does not get back into the room in time.
    await relay.close();
    await page.until('/重试/.test(document.getElementById("netNotice").textContent)', 'the lost connection', 15000);
    await page.run('const real = Date.now; Date.now = () => real() + 60000');
    await page.until('/超时/.test(document.getElementById("netNotice").textContent)', 'the end of the attempts', 15000);
    await pageShot(page, album, 'too late to come back');
  } finally {
    await guest.close();
    await Promise.race([relay.close().catch(() => {}), sleep(1000)]);
  }

  // With the clock of the relay held both have come to the same moment.
  async function sameSight(name) {
    const [ours, theirs] = [await page.picture(), await guest.picture()];
    const [here, there] = [await page.state(), await guest.state()];
    const {count, box} = here.cameraX === there.cameraX ? checks.compare(ours.image, theirs.image) : {count: 0};
    album.add(`${name}, host`, ours.image, [ours.wrong !== 0 && `GPU and CPU differ: ${ours.wrong}`,
      count && `${count} pixels differ between the two sides, in ${box}`], {camera: here.cameraX});
    album.add(`${name}, guest`, theirs.image, [theirs.wrong !== 0 && `GPU and CPU differ: ${theirs.wrong}`,
      ['fighters', 'spawnedSample'].some(list => JSON.stringify(here[list]) !== JSON.stringify(there[list])) && 'the two sides are not in the same state'], {camera: there.cameraX});
  }
}

module.exports = {boot, layout, panels, paths, controls, accidents, online, netplay, gamepad};
