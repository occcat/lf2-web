// The scenes inside a match: panels, results, function keys, weapons, and every phase of every stage.
const checks = require('./page_checks.cjs');
const objects = require('./page_objects.cjs');

const {
  SCENE, MODES, inScene, modeRow, option, toModes, toPlayers, lockIn, addComputers, startBattle, player, lockstep, step, holdClock, play, inMatch,
} = require('./page_steps.cjs');
const {keyProblems, stopped} = require('./page_seat_scenes.cjs');

const {WIDTH, HEIGHT} = checks;
const COMPUTER = 1 << 24;
// How much of a sprite has to be on the screen to be looked for, and how much of that has to be there.
const VISIBLE = 0.3;
const FOUND = 0.35;
const LISTED = 25; // The most objects without a panel that the state JSON lists.
const PLACED_ELSEWHERE = 9997; // The state of messages that are drawn at the edge of the screen instead.
const F = number => 111 + number; // Win32 key codes of the function keys.
// Fighters strong enough to get through the stages by themselves.
const LEADERS = {vanilla: [52, 51, 50], ver1: [51, 54, 38], ver2: [52, 54, 51], ver3: [52, 54, 51], ntsd: [50, 9, 38]};
// The states of a weapon in its data file.
const WEAPON_STATES = {
  1000: 'in the air', 1001: 'held', 1002: 'thrown', 1003: 'landing', 1004: 'on the ground',
  2000: 'in the air', 2001: 'held', 2004: 'on the ground',
};
const DRINKING = 17;
const MUSIC_BOX = {ver3: 31};
const PANEL = {width: 198, height: 54, face: [9, 7], bar: 57, health: 16};

// Until the match is decided or left. Returns what is wrong if it never is.
// Computers can stand around a fighter who never moves without hitting, so `walk` takes a few steps now and then.
const playToEnd = (page, {walk = false} = {}) => page.run(async (scene, walk) => {
  for (let i = 0; i < 6000; i++) {
    const state = window.__lf2KateWeb.getState();
    if (state.roundEnding || state.scene !== scene) return '';
    const [[, , left, right]] = state.playerKeys, key = i % 200 < 100 ? right : left;
    if (walk && i % 100 === 90) Module._lf2_web_send_vk(key, 1);
    window.__play(10);
    if (walk && i % 100 === 92) Module._lf2_web_send_vk(key, 0);
    if (i % 100 === 99) await new Promise(done => setTimeout(done));
  }
  return 'the match does not end';
}, SCENE.battle, walk);
// The board of a match that is over.
const board = async (page, data) => {
  const {image, wrong} = await page.picture();
  const line = (await page.state()).fighters.sort((a, b) => seatOf(a) - seatOf(b)).map(({id}) => id);
  return {image, problems: [wrong !== 0 && `GPU and CPU differ: ${wrong}`, ...boardProblems(image, data, line)]};
};
// Which of the eight seats a fighter began in. Computers can be ten places further on.
const seatOf = ({slot}) => slot % 10;
const press = (page, ...keys) => page.run(keys => {
  for (const key of keys) {
    Module._lf2_web_send_vk(key, 1);
    window.__play(2);
    Module._lf2_web_send_vk(key, 0);
    window.__play(2);
  }
}, keys);

// Pictures of the background alone, one for every state of its animation.
function emptyScene({activeBgId, cameraX}, data) {
  const map = data.backgrounds.find(({id}) => id === activeBgId);
  if (!map) return [checks.composeDefaultArena(['back99_1.bmp', 'back99_2.bmp', 'back99_3.bmp'].map(name => data.image(name, true)), cameraX)];
  return checks.animationTicks(map).map(tick => checks.composeBackground(map, (name, keyed) => data.image(name, keyed), cameraX, tick));
}

// The objects that should be in a picture but are not. One that is hidden behind others counts neither as seen nor as missing.
function missingObjects(image, state, data) {
  const map = data.backgrounds.find(({id}) => id === state.activeBgId);
  // Things that fall can come to rest a little outside of the ground.
  const depths = {near: (map?.near ?? 300) - 4, far: (map?.far ?? 520) + 4};
  const sample = state.spawnedSample || [];
  // A computer that began the match can be in both lists.
  const others = sample.filter(({slot}) => !state.fighters.some(fighter => fighter.slot === slot));
  // Some scenes are hidden behind a curtain, a picture larger than the screen.
  if (others.some(({id, frame}) => {
    const {pic, state: kind} = data.object(id)?.frames.get(frame) || {};
    const curtain = kind === PLACED_ELSEWHERE && pic !== objects.NOT_DRAWN && data.sprite(id, pic);
    return curtain && curtain.width >= WIDTH && curtain.points.length > WIDTH * HEIGHT / 2;
  })) return {looked: 0, hidden: state.fighters.length + others.length, missing: new Map()};
  const isText = ({id, frame}) => data.object(id)?.frames.get(frame)?.state === PLACED_ELSEWHERE;
  const all = [...state.fighters, ...others].flatMap(thing => {
    const frame = data.object(thing.id)?.frames.get(thing.frame);
    if (!frame || frame.pic === objects.NOT_DRAWN || frame.state === PLACED_ELSEWHERE) return [];
    // Fighters that were copied or changed use the same pictures again in other colours, further on.
    const sprites = [0, 140, 280, 420].map(offset => data.sprite(thing.id, frame.pic + offset)).filter(sprite => sprite?.points.length >= 30);
    if (!sprites.length) return [];
    const x = thing.x - state.cameraX, reach = Math.max(frame.centerx, sprites[0].width - frame.centerx);
    return [{thing, frame, sprites, x, reach}];
  });
  const seen = ({thing, frame, sprites}) => sprites.some(sprite => [0, 8].some(spread =>
    objects.findSprite(image, sprite, objects.possiblePlaces(thing, frame, sprite.width, state.cameraX, {...depths, spread})).seen > FOUND));
  const missing = new Map();
  let looked = 0, hidden = 0, empty;
  for (const one of all) {
    if (seen(one)) {
      looked++;
      continue;
    }
    const {thing, frame, sprites: [sprite], x, reach} = one;
    empty ??= emptyScene(state, data);
    const part = objects.somethingThere(image, empty, sprite, objects.possiblePlaces(thing, frame, sprite.width, state.cameraX, depths), VISIBLE);
    if (part === null) continue;
    // The state lists a limited number of objects, and texts are drawn over everything.
    const alone = sample.length < LISTED && !others.some(isText) && all.every(other => other === one || Math.abs(other.x - x) > other.reach + reach);
    if (part < FOUND ? objects.canVanish(data.object(thing.id)) : !alone) {
      hidden++;
      continue;
    }
    looked++;
    const {name} = data.object(thing.id);
    missing.set(`${thing.slot}:${thing.id}`, `${name && name !== 'none' ? `${name}, ` : ''}object ${thing.id}, frame ${thing.frame} ${frame.name}, at x ${x}: `
      + (part < FOUND ? 'nothing is drawn there' : 'something else is drawn there'));
  }
  return {looked, hidden, missing};
}

const black = ({image}) => checks.flatness(image, [0, 130, WIDTH, 520]) > 0.97;

// Takes a picture of the match as it stands. Who blinks is hidden for two ticks, and for some more while a hit stops it,
// so whatever is missing is looked for again.
async function watch(page, data, advance) {
  const look = async () => ({...await page.picture(), state: await page.state()});
  let first = await look();
  // One stage gives way to the next behind a black screen, which is only wrong if it stays.
  for (let i = 0; i < 30 && black(first); i++) {
    await advance(3);
    first = await look();
  }
  // The board with the results hides everything.
  let {looked, hidden, missing} = first.state.roundEnding || first.state.scene !== SCENE.battle ? {looked: 0, hidden: 0, missing: new Map()} : missingObjects(first.image, first.state, data);
  for (let i = 0; missing.size && i < 4; i++) {
    await advance(2);
    const state = await page.state();
    const again = missingObjects((await page.picture()).image, state, data).missing;
    const there = new Set([...state.fighters, ...(state.spawnedSample || [])].map(({slot, id}) => `${slot}:${id}`));
    // What was missing twice and is gone after that has never been seen.
    missing = new Map([...missing].filter(([key]) => again.has(key) || i > 0 && !there.has(key)));
  }
  const findings = [
    first.wrong !== 0 && `GPU and CPU differ: ${first.wrong}`,
    black(first) && 'nothing is to be seen',
    ...missing.values(),
  ].filter(Boolean);
  const {cameraX, activeBgId, fighters, spawnedSample} = first.state;
  return {...first, looked, findings, notes: {looked, hidden, ...findings.length && {cameraX, activeBgId, fighters, spawnedSample}}};
}

// What the eight panels have to show: a frame each, and the face and health of whoever sits there.
function panelProblems(image, data, seats) {
  const found = [];
  const frame = data.image('FRAME.bmp');
  const bars = data.image('BARS.bmp');
  for (let i = 0; i < 8; i++) {
    const [left, top] = [i % 4 * PANEL.width, (i >> 2) * PANEL.height];
    const expected = checks.crop(frame, [0, 0, Math.min(frame.width, PANEL.width), Math.min(frame.height, PANEL.height)]);
    const seat = seats[i];
    const face = seat && data.image(data.object(seat.id).small);
    if (seat && !face) found.push(`panel ${i + 1}: no small picture for ${seat.id}`);
    if (face) checks.blit(expected, face, ...PANEL.face);
    const shown = checks.crop(image, [left, top, left + expected.width, top + expected.height]);
    const {count, box} = checks.compare(shown, expected, {ignore: seat ? [[PANEL.bar, 0, PANEL.width, PANEL.height]] : []});
    if (count) found.push(`panel ${i + 1}: ${count} pixels are not as expected, in ${box}`);
    if (!seat || seat.hp <= 0) continue;
    const full = Math.min(124, Math.trunc(seat.hp * 31 / 125));
    let length = 0;
    const row = top + PANEL.health + 5;
    const color = (x, line) => bars.data[line * bars.width + x];
    while (length < 124 && [25, 45].some(line => image.data[row * WIDTH + left + PANEL.bar + length] === color(length, line))) length++;
    // The bar has a slanted edge at the left that is the same whether it is full or empty.
    let edge = 0;
    while (edge < 124 && color(edge, 25) === color(edge, 35)) edge++;
    if (length !== Math.max(full, edge)) found.push(`panel ${i + 1}: the bar is ${length} long instead of ${full} for ${seat.hp} health`);
  }
  return found;
}

// Matches of one to eight fighters until their results, and the panel of every fighter there is.
async function fights({page, album, data, url}) {
  await page.start(url);
  await page.run('Module._lf2_web_unlock_lf2net()');
  const {fighters} = await page.run('JSON.parse(Module.UTF8ToString(Module._lf2_web_online_options()))');
  const seatsOf = (line, {fighters: shown, spawnedSample}) => {
    return line.map((id, seat) => [...shown, ...(spawnedSample || [])].find(thing => thing.id === id && thing.slot < 18 && seatOf(thing) === seat) || {id, hp: 0});
  };
  const begin = (line, teams) => lockstep(page, 99, line.map((id, i) => player(id, teams[i]) | (i ? COMPUTER : 0)));
  for (let i = 0; i < fighters.length; i += 8) {
    const line = fighters.slice(i, i + 8);
    if (line.length < 2) line.push(fighters[0]);
    await begin(line, line.map((_, seat) => 1 + seat % 2));
    await step(page, 80);
    const {image, wrong} = await page.picture();
    album.add(`panels of ${line.join(' ')}`, image, [wrong !== 0 && `GPU and CPU differ: ${wrong}`, ...panelProblems(image, data, seatsOf(line, await page.state()))],
      {crop: [0, 0, WIDTH, 300]});
  }
  const cases = [
    ['two', [1, 2]], ['three teams', [1, 2, 3]], ['four teams', [1, 2, 3, 4]], ['two against three', [1, 1, 2, 2, 2]],
    ['six', [1, 2, 1, 2, 1, 2]], ['seven', [1, 2, 3, 4, 1, 2, 3]], ['four against four', [1, 1, 1, 1, 2, 2, 2, 2]], ['one against seven', [1, 2, 2, 2, 2, 2, 2, 2]],
  ];
  for (const [which, [name, teams]] of cases.entries()) {
    const line = teams.map((_, i) => fighters[(which * 5 + i * 3) % fighters.length]);
    await begin(line, teams);
    await step(page, 80);
    for (const ticks of [0, 120, 300]) {
      await step(page, ticks);
      const now = await watch(page, data, count => step(page, count));
      if (now.state.roundEnding) break;
      album.add(`${name} after ${ticks} more`, now.image, [...now.findings, ...panelProblems(now.image, data, seatsOf(line, now.state))], now.notes);
    }
    const result = await page.run(() => {
      Module._lf2_web_online_catchup(1);
      let result = 1;
      for (let i = 0; i < 40000 && result === 1; i++) result = Module._lf2_web_online_step(++window.__tick, 0, 0, 0, 0);
      Module._lf2_web_online_catchup(0);
      return result === 2 || window.__lf2KateWeb.getState().roundEnding;
    });
    const {image, wrong} = await page.picture();
    album.add(`${name}: results`, image, [!result && 'the match did not end', wrong !== 0 && `GPU and CPU differ: ${wrong}`,
      ...boardProblems(image, data, line)]);
    await page.run('Module._lf2_web_online_end()');
  }

  // The function keys, in a match on this computer.
  await page.run((a, b) => window.__lf2KateWeb.quickVs(a, b, 0), fighters[0], fighters[1]);
  await inScene(page, 'battle');
  await holdClock(page);
  await play(page, 90);
  const look = async (name, ...findings) => {
    const now = await watch(page, data, count => play(page, count));
    album.add(name, now.image, [...findings, ...now.findings]);
    return now.state;
  };
  for (const [name, key, test] of [
    ['F1 pauses', 1, state => state.paused], ['F2 one step', 2, () => true], ['F1 goes on', 1, state => !state.paused],
    ['F6 endless power', 6, state => state.unlimitedMp], ['F7 heals', 7, () => true], ['F8 drops weapons', 8, state => state.activeObjects > 2],
    ['F9 clears weapons', 9, () => true], ['F10 shows boxes', 10, state => state.hitboxDebug], ['F10 hides boxes', 10, state => !state.hitboxDebug],
    ['F5 fast', 5, state => state.fastForward], ['F5 normal', 5, state => !state.fastForward], ['F3 locks', 3, state => state.functionLocked],
    ['F8 while locked', 8, () => true],
  ]) {
    if (key === 10) await page.run('Module._lf2_web_toggle_hitbox_debug()'); // The page handles this key.
    else await press(page, F(key));
    if (key === 8) await play(page, 25);
    const state = await page.state();
    await look(name, !test(state) && 'the key has no effect');
  }
  await press(page, F(4));
  await play(page, 30);
  album.add('after F4', (await page.picture()).image, [(await page.state()).scene === SCENE.battle && 'F4 does not leave the match']);
}

// Fighters that turn into somebody else: the panel has to follow.
async function changes({page, album, data, url}) {
  await page.start(url);
  await page.run('Module._lf2_web_unlock_lf2net()');
  const {fighters} = await page.run('JSON.parse(Module.UTF8ToString(Module._lf2_web_online_options()))');
  await holdClock(page);
  for (const id of fighters) {
    const targets = objects.changesOf(id, data.object(id).frames, other => data.objects.some(object => object.id === other && object.type === 0));
    for (const [to, frame] of targets) {
      const turn = async () => {
        await page.run((id, other) => window.__lf2KateWeb.quickVs(id, other, 0), id, fighters.find(other => other !== id));
        await inMatch(page);
        await play(page, 80);
        await page.run(frame => window.__lf2KateWeb.triggerP1Frame(frame), frame);
        await play(page, 12);
      };
      await turn();
      const now = await watch(page, data, count => play(page, count));
      let keys = await keyProblems(page, {0: null}, stopped(page));
      // The computer can keep somebody on the ground, and some never let go of who they have caught.
      for (let i = 0; i < 3 && keys.length; i++) {
        await turn();
        keys = await keyProblems(page, {0: null}, stopped(page));
      }
      const [first, second] = now.state.fighters;
      album.add(`${data.object(id).name} ${id} turns into ${to}`, now.image, [first?.id !== to && `it is ${first?.id}`, ...now.findings,
        ...panelProblems(now.image, data, [first, second]), ...keys], now.notes);
    }
  }
}

// Between two ticks the picture shows everybody on the way from one place to the next, and at rest it does not change.
const JUMP = 96; // Whoever gets further than this in one tick is not moved smoothly (VisualInterpState).
async function smooth({page, album, data, edition, url}) {
  await page.start(url);
  await toModes(page, edition);
  await page.click(...modeRow(MODES.demo));
  await inScene(page, 'battle');
  await holdClock(page);
  await play(page, 90);
  // To the very beginning of a tick: without the option a new picture means a new tick.
  await page.run(() => {
    Module._lf2_web_set_subtick_interpolation(0);
    Module._lf2_frame_tick(window.__clock);
    const serial = Module._lf2_frame_serial();
    for (let i = 0; i < 66 && Module._lf2_frame_serial() === serial; i++) Module._lf2_frame_tick(window.__clock += 0.5);
    Module._lf2_web_set_subtick_interpolation(1);
  });
  const share = 0.5, taken = {moves: 0, jumps: 0, scrolls: 0};
  let checked = 0;
  for (let i = 0; i < 200 && taken.moves + taken.jumps + taken.scrolls < 24; i++) {
    const [before, after, kind] = await page.run((JUMP, taken) => {
      const get = () => window.__lf2KateWeb.getState();
      let before = get();
      for (let tick = 0; tick < 600; tick++) {
        window.__play(1);
        const after = get();
        if (after.roundEnding || after.scene !== before.scene) return [before, after, null];
        const far = Math.max(0, ...after.fighters.map(({slot, x, hp}) => {
          const old = before.fighters.find(other => other.slot === slot);
          return old && hp > 0 && x - after.cameraX > 60 && x - after.cameraX < 730 ? Math.abs(old.x - x) : 0;
        }));
        const kind = far > JUMP ? 'jumps' : far > 9 ? 'moves' : Math.abs(after.cameraX - before.cameraX) > 6 ? 'scrolls' : null;
        if (kind && taken[kind] < 8) return [before, after, kind];
        before = after;
      }
      return [before, before, null];
    }, JUMP, taken);
    if (!kind) break;
    taken[kind]++;
    await page.run(share => Module._lf2_frame_tick(window.__clock += 33 * share), share);
    const {image, wrong} = await page.picture();
    await page.run(share => { Module._lf2_frame_tick(window.__clock += 33 * (1 - share)); }, share);
    const camera = before.cameraX + (after.cameraX - before.cameraX) * share;
    const findings = [wrong !== 0 && `GPU and CPU differ: ${wrong}`];
    for (const thing of after.fighters) {
      const old = before.fighters.find(({slot}) => slot === thing.slot);
      const frame = data.object(thing.id)?.frames.get(thing.frame);
      const sprite = frame && data.sprite(thing.id, frame.pic);
      if (!old || !sprite || sprite.points.length < 100) continue;
      const jumps = Math.abs(thing.x - old.x) > JUMP;
      const between = key => Math.round(jumps ? thing[key] : old[key] + (thing[key] - old[key]) * share);
      const at = {...thing, x: between('x'), y: between('y'), z: between('z')};
      const look = spread => objects.findSprite(image, sprite,
        [-spread, 0, spread].flatMap(dy => objects.possiblePlaces({...at, y: at.y + dy}, frame, sprite.width, Math.round(camera), {spread})));
      const near = look(2);
      if (near.inside < VISIBLE) continue;
      if (near.seen > FOUND) { checked++; continue; }
      const far = objects.findSprite(image, sprite, objects.possiblePlaces(at, frame, sprite.width, Math.round(camera), {spread: 200}));
      // Whoever is being hit shakes a little.
      if (far.seen > 0.6 && Math.abs(far.place.x - near.place.x) > 5) findings.push(`fighter ${thing.slot} is ${far.place.x - near.place.x} pixels away from where it should be`);
    }
    album.add(`${kind} ${taken[kind]}`, image, findings);
  }
  if (!checked) album.fail('fighters', 'none was seen between two ticks');
  album.note('fighters', `${checked} seen between two ticks`);
  await press(page, F(1));
  await play(page, 3);
  const still = [];
  for (let i = 0; i < 4; i++) {
    await page.run('Module._lf2_frame_tick(window.__clock += 8)');
    still.push((await page.picture()).image);
  }
  const changed = still.slice(1).map(image => checks.compare(image, still[0]).count);
  album.add('at rest', still[3], [Math.max(...changed) > 0 && `the picture changes: ${changed}`]);
}

// The board with the results has a row for everybody, with a face at the left.
function boardProblems(image, data, line) {
  const rows = line.length * 45;
  const top = Math.trunc((530 - rows - 93) / 2) + 16;
  return line.flatMap((id, i) => {
    const face = data.image(data.object(id).small);
    if (!face) return [`no small picture for ${id}`];
    const [x, y] = [165, top + 45 * (i + 1)];
    const height = Math.min(face.height, 45);
    const {count} = checks.compare(checks.crop(image, [x, y, x + face.width, y + height]), checks.crop(face, [0, 0, face.width, height]));
    return count ? [`row ${i + 1} does not show the face of ${id}`] : [];
  });
}

// Every weapon in every state, while computers fight for them.
async function items({page, album, data, edition, url, qa}) {
  if (!qa) return album.fail('weapons', 'needs --qa');
  await page.start(url);
  const weapons = data.objects.filter(({type}) => [1, 2, 4, 6].includes(type));
  // For every weapon the frames that belong to a state worth a picture.
  const wanted = Object.fromEntries(weapons.map(({id}) => [id, Object.fromEntries([...data.object(id).frames]
    .filter(([, {state}]) => WEAPON_STATES[state]).map(([frame, {state}]) => [frame, WEAPON_STATES[state]]))]));
  // And of every fighter those in which it drinks.
  for (const {id} of data.objects.filter(({type}) => type === 0)) {
    wanted[id] = Object.fromEntries([...data.object(id).frames].filter(([, {state}]) => state === DRINKING).map(([frame]) => [frame, 'drinking']));
  }
  const taken = {};
  for (let match = 0; match < 6; match++) {
    await page.start(url);
    await toPlayers(page, edition, 'vs');
    await lockIn(page, 'vs');
    await addComputers(page, 7, 'vs');
    await page.click(...option('fight'));
    await inScene(page, 'battle');
    await holdClock(page);
    for (let round = 0; round < 40; round++) {
      const hits = await page.run((wanted, taken, keys) => {
        const tap = key => { Module._lf2_web_send_vk(key, 1); Module._qa_ticks(1); Module._lf2_web_send_vk(key, 0); Module._qa_ticks(1); };
        for (let tick = 0; tick < 3000; tick++) {
          if (tick % 90 === 0) tap(keys[0]);
          if (tick % 60 === 30) tap(keys[1]);
          Module._qa_ticks(1);
          const state = JSON.parse(Module.UTF8ToString(Module._lf2_web_get_state_json()));
          if (state.scene !== 4 || state.roundEnding) return null;
          const hits = [...state.fighters, ...(state.spawnedSample || [])].filter(({id, frame, x, y}) => wanted[id]?.[frame]
            && !taken[id + ' ' + wanted[id][frame]] && x - state.cameraX > 60 && x - state.cameraX < 734 && y > -130);
          if (hits.length) {
            Module._qa_render();
            return hits.map(({id, frame, slot}) => ({id, frame, slot, name: wanted[id][frame]}));
          }
        }
        return [];
      }, wanted, taken, [F(8), F(7)]);
      if (!hits?.length) break;
      const {image, wrong} = await page.picture();
      const state = await page.state();
      const {missing} = missingObjects(image, state, data);
      for (const hit of hits) {
        const thing = [...state.fighters, ...state.spawnedSample].find(({slot}) => slot === hit.slot);
        const problem = missing.get(`${hit.slot}:${hit.id}`);
        const key = hit.id + ' ' + hit.name;
        // Something may be in front of it, so a weapon gets three chances to be seen.
        if (problem && (taken['tries ' + key] = (taken['tries ' + key] || 0) + 1) < 3) continue;
        taken[key] = 1;
        const x = Math.max(0, Math.min(WIDTH - 200, thing.x - state.cameraX - 100));
        album.add(`${data.object(hit.id).name || hit.id} ${key}`, image, [problem, wrong !== 0 && `GPU and CPU differ: ${wrong}`],
          {crop: [x, 200, x + 200, 540]});
      }
    }
  }
  for (const {id} of weapons) {
    const never = [...new Set(Object.values(wanted[id]))].filter(name => !taken[id + ' ' + name]);
    if (never.length) album.note(`${data.object(id).name || id} ${id}`, 'not seen ' + never.join(', '));
  }
}

// Plays a stage on, by itself, until something changes or `limit` ticks are over.
const playStage = (page, limit, untilGo = false) => page.run((limit, untilGo) => {
  let now, played = 0;
  // One tick at a time, because some phases of the data last no longer.
  do {
    now = JSON.parse(Module.UTF8ToString(Module._lf2_qa_stage_advance(1, 0)));
    played++;
  } while (played < limit && now.status === 'running' && !now.events.length && !(untilGo && now.go));
  Module._qa_render();
  return now;
}, limit, untilGo);

// The assets of a stage arrive over a few frames, and only then the start counts.
async function startStage(page, leader, stage, seed, goal = 0) {
  const start = () => page.run((...all) => Module._lf2_qa_stage_start(...all), leader, stage, 1, seed, 1, 1, goal);
  const started = await start();
  if (started) return started === 1;
  await inMatch(page);
  return await start() === 1;
}

// Every phase of every stage, from its first moments, and the way on to the next one.
async function stages({page, album, data, edition, url, qa, only}) {
  if (!qa) return album.fail('stages', 'needs --qa');
  await page.start(url);
  await holdClock(page);
  const all = await page.run(() => Array.from({length: 60}, (_, stage) => [stage, Module._lf2_qa_stage_phase_count(stage)]).filter(([stage, count]) => count > 0 && stage !== 50));
  const wanted = only?.split(',').map(Number);
  const tries = [1, 2, 3].flatMap(seed => LEADERS[edition].map(leader => [leader, seed]));
  for (const [stage, count] of all) {
    if (wanted && !wanted.includes(stage)) continue;
    const label = `stage ${Math.floor(stage / 10) + 1}-${stage % 10 + 1}`;
    const seen = new Set();
    let over = false;
    for (const [leader, seed] of tries) {
      if (over) break;
      if (!await startStage(page, leader, stage, seed)) {
        album.fail(label, `cannot be started with ${leader}`);
        break;
      }
      let went = seen.has('go');
      for (let now = await playStage(page, 1); ;) {
        if (now.stage !== stage) {
          const next = await watch(page, data, ticks => playStage(page, ticks));
          album.add(`${label} leads on`, next.image, next.findings, {...next.notes, to: now.stage});
          over = true;
          break;
        }
        if (now.status !== 'running') {
          if (now.status === 'cleared' || now.status === 'finale') {
            over = true;
            await ending(page, album, data, label);
          }
          break;
        }
        const phase = now.phase;
        // The clock runs on while pictures are taken, so the next phase can begin without an event being seen.
        const inPhase = () => now.phase === phase && now.stage === stage && now.status === 'running';
        if (!seen.has(phase)) {
          seen.add(phase);
          // A phase without enemies is over within a few ticks, and then its first one is all there is to see.
          const first = await page.picture();
          let best = null;
          const findings = new Set();
          for (const wait of [6, 60, 90, 180]) {
            now = await playStage(page, wait);
            if (now.events.length || !inPhase()) break;
            const shot = await watch(page, data, ticks => playStage(page, ticks));
            // Neither enemies nor allies have a panel.
            shot.findings.push(...panelProblems(shot.image, data, shot.state.fighters.filter(({slot}) => slot === 0)));
            shot.findings.forEach(text => findings.add(text));
            if (shot.findings.length) album.add(`${label} phase ${phase} tick ${wait}`, shot.image, shot.findings, shot.notes);
            if (!best || shot.looked >= best.looked) best = shot;
          }
          if (best) album.add(`${label} phase ${phase}`, best.image, [], {looked: best.looked, hidden: best.notes.hidden, doubts: findings.size});
          else if (black(first)) album.note(`${label} phase ${phase}`, 'over behind the black screen');
          else album.add(`${label} phase ${phase}`, first.image, [first.wrong !== 0 && `GPU and CPU differ: ${first.wrong}`], {tick: 0});
          if (now.events.length || !inPhase()) continue;
        }
        now = await playStage(page, 30000, !went);
        if (now.go && !went && now.stage === stage && now.status === 'running' && !now.events.length) {
          went = true;
          seen.add('go');
          for (let i = 0; i < 2; i++) {
            const shot = await watch(page, data, ticks => playStage(page, ticks));
            album.add(`${label} go on ${i}`, shot.image, shot.findings, shot.notes);
            now = await playStage(page, 9);
          }
          if (!inPhase()) continue;
          now = await playStage(page, 30000);
        }
        if (now.status === 'running' && !now.events.length && now.stage === stage) {
          album.note(label, `phase ${now.phase} does not end with ${leader}, seed ${seed}`);
          break;
        }
      }
    }
    const missed = Array.from({length: count}, (_, phase) => phase).filter(phase => !seen.has(phase));
    if (!over && MUSIC_BOX[edition] === stage) album.note(label, 'the room with the music boxes has no end');
    else if (!over) album.fail(label, `not finished, ${missed.length ? `phases ${missed} not seen` : 'but every phase seen'}`);
    else if (missed.length) album.note(label, `phases ${missed} not seen`);
  }
}

// What comes after the last stage of a chapter: every page of the ending, turned with the attack key, until the menu is back.
async function ending(page, album, data, label) {
  const ticks = (count, attack = false) => page.run((count, attack) => {
    const key = window.__lf2KateWeb.getState().playerKeys[0][4];
    if (attack) { Module._lf2_web_send_vk(key, 1); Module._qa_ticks(3); }
    Module._lf2_web_send_vk(key, 0);
    Module._qa_ticks(count);
    Module._qa_render();
  }, count, attack);
  // The special stages of ver3 strike everybody down and show the results, which computers cannot leave.
  await ticks(1);
  if ((await page.state()).fighters.every(({hp}) => hp <= 0)) {
    await ticks(150);
    const {image, problems} = await board(page, data);
    return album.add(`${label} results`, image, problems);
  }
  let last = null;
  const look = async name => {
    const {scene} = await page.state();
    const {image, wrong} = await page.picture();
    const lit = image.data.subarray(2 * PANEL.height * WIDTH + WIDTH, (HEIGHT - 30) * WIDTH).reduce((sum, color) => sum + Number((color & 0xffffff) !== 0), 0);
    // The arrow that blinks is no new picture.
    if (!last || checks.compare(image, last).count > 1000) {
      album.add(`${label} ending ${name}`, image, [wrong !== 0 && `GPU and CPU differ: ${wrong}`, lit < 500 && 'the screen is black'], {scene});
    }
    last = image;
    return scene === SCENE.battle;
  };
  for (let i = 0; i < 16; i++) {
    await ticks(40); // A page takes 13 ticks to open.
    if (!await look(i)) return;
    await ticks(4, true);
    if (!await look(`${i}, attack`)) return;
  }
  album.fail(`${label} ending`, 'does not lead back to the menu');
}

// Survival, a lost stage, and the modes that only computers or special rules make different.
async function others({page, album, data, edition, url, qa}) {
  const look = async (name, advance, ...findings) => {
    const now = await watch(page, data, advance);
    album.add(name, now.image, [...findings, ...now.findings], now.notes);
    return now.state;
  };
  if (qa) {
    await page.start(url);
    await holdClock(page);
    const [leader] = LEADERS[edition];
    if (!await startStage(page, leader, 50, 1, 101)) album.fail('survival', 'cannot be started');
    let now = await playStage(page, 60);
    for (let wave = 0; now.status === 'running' && now.wave <= 100;) {
      if ([1, 2, 5, 10, 25, 26, 36, 50, 56, 66, 75, 100].includes(now.wave) && now.wave !== wave) {
        wave = now.wave;
        now = await playStage(page, 60);
        await look(`survival wave ${wave}`, ticks => playStage(page, ticks));
      }
      const before = now.wave;
      now = await playStage(page, 20000);
      if (now.status !== 'running') album.note('survival', `${now.status} at wave ${now.wave}`);
      if (now.wave === before && !now.events.length) { album.note('survival', `wave ${now.wave} does not end`); break; }
    }
  }

  // A stage that is lost, because nobody fights. In the first one of ver3 the enemies do not attack.
  await page.start(url);
  await holdClock(page);
  const {fighters} = await page.run('JSON.parse(Module.UTF8ToString(Module._lf2_web_online_options()))');
  await page.run((id, choice) => window.__lf2KateWeb.quickStage(id, choice), fighters[0], edition === 'ver3' ? 110 : 100);
  await inMatch(page);
  const lost = await playToEnd(page, {walk: true});
  let later = 0;
  for (const ticks of [20, 100, 240]) {
    await play(page, ticks);
    later += ticks;
    const {image, problems} = await board(page, data);
    const alive = (await page.state()).fighters.some(({hp}) => hp > 0);
    album.add(`stage lost, ${later} later`, image, [lost, !lost && alive && 'it was not lost', ...(later > 100 ? problems : problems.slice(0, 1))]);
  }

  // From the menus: the demonstration, the tournaments and the battle.
  await page.start(url);
  await toModes(page, edition);
  await page.click(...modeRow(MODES.demo));
  await inScene(page, 'battle');
  await holdClock(page);
  for (const ticks of [90, 200, 400]) {
    await play(page, ticks);
    await look(`demonstration after ${ticks}`, count => play(page, count));
  }
  const over = await playToEnd(page);
  await play(page, 110);
  await look('demonstration over', count => play(page, count), over);
  // Nobody presses anything, so the next one begins. In the original Attack leaves only from the results (0x0041e0b0).
  await play(page, 400);
  await page.frames(20);
  await play(page, 60);
  await look('after the demonstration', count => play(page, count), (await page.state()).scene !== SCENE.battle && 'the next demonstration does not begin');
  await page.start(url);
  await toModes(page, edition);
  await page.click(...modeRow(MODES.demo));
  await inScene(page, 'battle');
  await holdClock(page);
  await playToEnd(page);
  await play(page, 150);
  await press(page, 'J'.charCodeAt(0));
  await play(page, 10);
  album.add('demonstration left', (await page.picture()).image, [(await page.state()).scene === SCENE.battle && 'attack does not leave the results of the demonstration']);

  for (const mode of ['one', 'two']) {
    await page.start(url);
    await toModes(page, edition);
    await page.click(...modeRow(MODES[mode]));
    await inScene(page, 'tournament');
    await page.click(397, 477);
    for (let i = 0; i < 10 && ![SCENE.battle, SCENE.loading].includes((await page.state()).scene); i++) await page.key('KeyJ', {after: 200});
    if (![SCENE.battle, SCENE.loading].includes((await page.state()).scene)) { album.fail(mode, 'no match has started'); continue; }
    await inScene(page, 'battle');
    await holdClock(page);
    await play(page, 90);
    await look(`tournament ${mode}`, count => play(page, count));
    const over = await playToEnd(page, {walk: true});
    await play(page, 110);
    const {image, problems} = await board(page, data);
    album.add(`tournament ${mode} over`, image, [over, ...problems]);
    let later = 0;
    for (const ticks of [60, 200]) {
      await play(page, ticks);
      later += ticks;
      album.add(`tournament ${mode} over, ${later} later`, (await page.picture()).image, [], {scene: (await page.state()).scene});
    }
  }

  await page.start(url);
  await toPlayers(page, edition, 'battle');
  await lockIn(page, 'battle');
  await addComputers(page, 3, 'battle');
  await inScene(page, 'army');
  await startBattle(page);
  await holdClock(page);
  await play(page, 90);
  await look('battle', count => play(page, count));
  await playToEnd(page, {walk: true});
  await play(page, 110);
  album.add('battle: results', (await page.picture()).image, [!(await page.state()).roundEnding && 'the match did not end']);

  // The two rooms with music boxes, from one end to the other.
  if (edition === 'ver3') for (const [room, stage] of [[1, 130], [2, 131]]) {
    await page.start(url);
    await page.run(stage => window.__lf2KateWeb.quickStage(1, stage), stage);
    await inScene(page, 'battle');
    await holdClock(page);
    await play(page, 90);
    await look(`music room ${room} at first`, count => play(page, count));
    await page.run('Module._lf2_web_send_vk(68, 1)'); // Walks to the right.
    const {stageId} = await page.state();
    let camera = -1;
    for (let i = 0; i < 30; i++) {
      await play(page, 100);
      const state = await page.state();
      // The first room leads into the second.
      if (state.cameraX === camera || state.stageId !== stageId) break;
      camera = state.cameraX;
      await look(`music room ${room} at ${camera}`, count => play(page, count));
    }
    if (camera < 4000) album.fail(`music room ${room}`, `nobody gets past ${Math.round((await page.state()).fighters[0].x)}`);
  }
}

module.exports = {fights, changes, items, stages, others, smooth};
