// The scenes tools/page_shots.cjs takes pictures of. Each suite drives one page in one edition.
const checks = require('./page_checks.cjs');
const {sleep, keyOf} = require('./page_browser.cjs');
const {
  KATE, SCENE, MODES, PHASE, OPTIONS, inScene, titleRow, modeRow, option, countBox, toModes, toPlayers, phase, reachPhase,
  lockIn, addComputers, player, lockstep, step,
} = require('./page_steps.cjs');
const {championships, matches} = require('./page_match_scenes.cjs');

const {WIDTH, HEIGHT} = checks;
// Bits of a packed input.
const LEFT = 32, RIGHT = 16, DOWN = 64;

async function menus({page, album, edition, url}) {
  await page.start(url);
  for (let row = 0; row < 5; row++) {
    await page.hover(...titleRow(edition, row));
    await album.game(page, `title row ${row}`);
  }
  await page.hover(20, 540);
  await page.key('ArrowDown');
  await album.game(page, 'title by keyboard');

  await page.click(...titleRow(edition, 3));
  await album.game(page, 'recording info', [], {scene: (await page.state()).scene});
  await page.key('Escape');
  await sleep(200);
  if ((await page.state()).scene !== SCENE.title) await page.key('Escape');

  await page.click(...titleRow(edition, 4));
  await sleep(300);
  const about = await page.run(`(() => {
    const parts = [...document.querySelectorAll('#kateModal [data-about]')].filter(part => part.offsetHeight);
    return parts.map(part => part.dataset.about).join();
  })()`);
  const family = KATE.has(edition) ? 'kate' : edition;
  album.add('official website', await page.screenshot(), [about !== family && `the page's window tells about "${about}"`]);
  if (about) await page.clickOn('#btnCloseModal');

  await page.click(...titleRow(edition, 1));
  await sleep(300);
  const online = await page.run('document.getElementById("onlineModal").open');
  album.add('network game', await page.screenshot(), [!online && 'the online window did not open']);
  if (online) await page.clickOn('#netClose');

  await toModes(page, edition);
  for (let row = 0; row < 7; row++) {
    await page.hover(...modeRow(row));
    await album.game(page, `mode row ${row}`);
  }
  await page.click(...modeRow(MODES.quit));
  await sleep(300);
  await album.game(page, 'after quit', [(await page.state()).scene !== SCENE.title && 'quit does not return to the title']);
}

async function options({page, album, edition, url}) {
  const open = async () => {
    await page.click(...titleRow(edition, 2));
    await inScene(page, 'options');
  };
  // A click has to change something besides the pointer, which is already there.
  const click = async (name, x, y) => {
    await page.hover(x, y);
    const before = (await page.picture()).image;
    await page.click(x, y);
    const {count} = checks.compare(before, (await page.picture()).image);
    await album.game(page, name, [!count && 'the click changes nothing']);
  };
  const column = player => 70 + 175 * player + 60;
  const key = (player, row) => [column(player) + 47, 193 + 32 * row];
  await page.start(url);
  await open();
  await page.hover(20, 540);
  await album.game(page, 'as opened');
  for (let player = 0; player < 4; player++) {
    await page.hover(column(player), 122);
    await album.game(page, `player ${player + 1} name hovered`);
  }
  for (let row = 0; row < 7; row++) {
    await page.hover(...key(0, row));
    await album.game(page, `key ${row} hovered`);
  }
  await click('waiting for a key', ...key(0, 0));
  await page.key('KeyT');
  await album.game(page, 'key changed to T');
  await click('editing a name', column(0), 122);
  for (const letter of 'WWWWWWWWWWWW') await page.key('Key' + letter, {hold: 40, after: 45});
  await album.game(page, 'longest name typed');
  await page.key('Enter');
  for (const [name, x] of [['defaults', 125], ['fullscreen', 280], ['save', 597], ['cancel', 707]]) {
    await page.hover(x, 456);
    await album.game(page, `${name} hovered`);
  }
  await click('defaults restored', 125, 456);
  const left = async (name, up) => {
    await sleep(200);
    const {scene, playerKeys} = await page.state();
    await album.game(page, name, [scene !== SCENE.title && 'this does not return to the title',
      playerKeys[0][0] !== up && `up is ${playerKeys[0][0]} instead of ${up}`]);
  };
  const [[up]] = (await page.state()).playerKeys;
  await page.click(707, 456);
  await left('after cancel', up);
  await open();
  await page.click(...key(0, 0));
  await page.key('KeyT');
  await page.click(597, 456);
  await left('after save', 84);
  await page.click(...titleRow(edition, 3));
  await inScene(page, 'options');
  await album.game(page, 'recording info');
  await page.click(395, 456);
  await left('after going back', 84);

  // The next visit starts with the saved keys, unless they were damaged or a preset was chosen since.
  await page.start(url);
  await left('visited again', 84);
  await page.run(name => localStorage.setItem(name, '0 104 98'), 'lf2_controls_' + edition);
  await page.start(url);
  await left('visited again with damaged keys', 87);
  await page.start(url);
  await left('visited again after that', 87);
}

// Goes all the way through the character selection with real keys.
async function players({page, album, edition, url}) {
  await page.start(url);
  await toPlayers(page, edition, 'vs');
  await page.hover(20, 540);
  await album.game(page, 'nobody joined');
  const {playerKeys} = await page.state();
  const [ATTACK, JUMP] = [4, 5];
  for (let player = 0; player < 4; player++) {
    await page.key(keyOf(playerKeys[player][ATTACK]));
    const joined = (await page.state()).humanPlayers.length;
    await album.game(page, `${player + 1} joined`, [joined !== player + 1 && `${joined} players are in`]);
  }
  for (let player = 1; player < 4; player++) await page.key(keyOf(playerKeys[player][JUMP]));
  await album.game(page, 'only player 1 left', [(await page.state()).humanPlayers.length !== 1 && 'the others did not leave']);

  // Every fighter a player can choose, before and after unlocking the hidden ones.
  for (const unlocked of [false, true]) {
    if (unlocked) await page.run('Module._lf2_web_unlock_lf2net()');
    const seen = new Set();
    for (let i = 0; i < 80; i++) {
      const [{charId, name, isRandom}] = (await page.state()).humanPlayers;
      const key = isRandom ? 'random' : charId;
      if (seen.has(key)) break;
      seen.add(key);
      await album.game(page, `${unlocked ? 'unlocked' : 'locked'} ${key} ${name}`, [], {crop: [140, 80, 290, 300]});
      await page.key('KeyD', {hold: 45, after: 50});
    }
  }

  await page.key('KeyJ');
  for (const wanted of [0, 1, 2, 3, 4]) {
    const [{team}] = (await page.state()).humanPlayers;
    await album.game(page, `team ${wanted}`, [team !== wanted && `the state says team ${team}`]);
    await page.key(wanted < 4 ? 'KeyD' : 'KeyJ');
  }
  for (let second = 0; second < 5; second++) {
    await album.game(page, `countdown after ${second} s`);
    await sleep(900);
  }
  await reachPhase(page, 'count');
  // Somebody alone needs at least one to fight against.
  for (let count = 1; count <= 7; count++) {
    await page.hover(...countBox(count));
    await album.game(page, `${count} computer players`);
  }
  await page.click(...countBox(7));
  await reachPhase(page, 'computers');
  for (let computer = 1; computer <= 7; computer++) {
    await page.key('KeyD');
    await album.game(page, `computer ${computer}: fighter`);
    await page.key('KeyJ');
    await album.game(page, `computer ${computer}: team`);
    await page.key('KeyJ');
  }
  await reachPhase(page, 'options');
  for (const name of Object.keys(OPTIONS)) {
    await page.hover(...option(name, true));
    await album.game(page, `match option ${name}`);
  }
  const maps = (await page.state()).bgCount + 2;
  for (let i = 0; i < maps; i++) {
    await page.click(...option('arena'));
    await album.game(page, `background choice ${i}`, [], {crop: [0, 0, 320, 180]});
  }
  for (let i = 0; i < 4; i++) {
    await page.click(...option('difficulty'));
    await album.game(page, `difficulty choice ${i}`, [], {crop: [0, 0, 320, 180]});
  }
  for (let i = 0; i < 4; i++) {
    await page.click(...option('hp'));
    await album.game(page, `health choice ${i}`, [], {crop: [0, 0, 320, 204]});
  }
  await page.click(...option('resetAll'));
  await sleep(200);
  await album.game(page, 'reset all', [await phase(page) !== PHASE.players && 'the players do not choose again']);
}

// The other modes up to the moment the match would start.
async function modes({page, album, edition, url}) {
  await page.start(url);
  const leave = async () => {
    for (let i = 0; i < 8 && (await page.state()).scene !== SCENE.title; i++) {
      const {scene} = await page.state();
      if (scene === SCENE.modes) await page.click(...modeRow(MODES.quit));
      else if (scene === SCENE.players) {
        // Where the exit is in a versus match there is nothing in the other modes, so that one comes first.
        await page.click(...option('exit', true));
        if ((await page.state()).scene === SCENE.players) await page.click(...option('exit'));
      }
      else await page.key('KeyL', {after: 200}); // Defend goes back from the others.
    }
    if ((await page.state()).scene !== SCENE.title) throw new Error('No way back to the title');
  };

  await toPlayers(page, edition, 'stage');
  await album.game(page, 'stage: players');
  await lockIn(page, 'stage');
  await album.game(page, 'stage: number of computers');
  await addComputers(page, 1, 'stage');
  await page.hover(...option('arena'));
  for (let i = 0; i < 7; i++) {
    await album.game(page, `stage: choice ${i}`);
    await page.click(...option('arena'));
  }
  await leave();

  await page.run('Module._lf2_web_unlock_lf2net()');
  for (const mode of ['one', 'two']) {
    await toModes(page, edition);
    await page.click(...modeRow(MODES[mode]));
    await inScene(page, 'tournament');
    await album.game(page, `${mode}: contestants`);
    // Every fighter once, by clicking through the rows, to see whether the faces fit.
    for (let round = 0; round < (mode === 'one' ? 2 : 1); round++) {
      for (let row = 0; row < 8; row++) {
        for (let i = 0; i <= (round ? 4 : row); i++) await page.click(400, 76 + 44 * row + 18);
      }
      await album.game(page, `${mode}: faces ${round}`);
    }
    await page.click(150, 76 + 18);
    await album.game(page, `${mode}: controller of slot 1 changed`);
    // Without a human the matches are decided one by one, up to the champion.
    await page.click(397, 477);
    await sleep(600); // The places are drawn first.
    await album.game(page, `${mode}: ladder`);
    // The champions stay for a moment, whatever is pressed.
    for (let i = 0; i < 16 && (await page.state()).scene === SCENE.tournament; i++) {
      await page.key('KeyJ', {after: 160});
      if ((await page.state()).scene === SCENE.tournament) await album.game(page, `${mode}: ladder after ${i + 1}`);
    }
    if ([SCENE.loading, SCENE.battle].includes((await page.state()).scene)) {
      await inScene(page, 'battle');
      await album.game(page, `${mode}: match`);
      await page.start(url);
    } else await leave();
    await page.run('Module._lf2_web_unlock_lf2net()');
  }

  await toPlayers(page, edition, 'battle');
  await album.game(page, 'battle: players');
  await lockIn(page, 'battle');
  await addComputers(page, 3, 'battle');
  await inScene(page, 'army');
  for (const row of ['team', 'formation', 'size', 'defense', 'ok']) {
    await album.game(page, `battle: ${row}`);
    await page.key('ArrowDown');
  }
  // The second team: opens its panel, then takes the large size and the ranged attack.
  for (const [x, y] of [[570, 441], [215, 194], [215, 330]]) await page.click(x, y);
  await album.game(page, 'battle: panel of the second team');
  await page.click(397, 486);
  await reachPhase(page, 'options');
  for (const row of ['resetRandom', 'arena', 'difficulty', 'exit', 'fight', 'resetAll']) {
    await album.game(page, `battle options: ${row}`);
    await page.key('ArrowDown');
  }
  await page.key('ArrowRight');
  await album.game(page, 'battle options: next music');
}

// Rectangles that show something other than the background: the panels, objects and the label at the bottom.
// The name of a fighter who is out of view stays at the edge.
function coveredAreas({fighters, spawnedSample, cameraX}) {
  const near = x => Math.min(Math.max(x - cameraX, 0), WIDTH);
  return [
    [0, 0, WIDTH, 128], [430, 526, WIDTH, HEIGHT],
    ...fighters.map(({x, y, z}) => [near(x) - 75, z + y - 130, near(x) + 75, z + 24]),
    ...(spawnedSample || []).map(({x}) => [x - cameraX - 60, 0, x - cameraX + 60, HEIGHT]),
  ];
}

// Walks through every background and compares it with one composed from the data files.
async function backgrounds({page, album, data, url, only}) {
  await page.start(url);
  const roster = await page.run('JSON.parse(Module.UTF8ToString(Module._lf2_web_online_options()))');
  const missing = data.backgrounds.filter(({id}) => !roster.maps.some(map => map.id === id));
  for (const {id, name} of missing) album.fail(`map ${id} ${name}`, 'cannot be chosen online');
  const maps = [...data.backgrounds.filter(background => !missing.includes(background)), {id: 99, name: 'Lee On Road', width: 2400, layers: []}];
  const [first, second] = roster.fighters;
  for (const map of maps) {
    if (only && !only.split(',').includes(String(map.id))) continue;
    await lockstep(page, map.id, [player(first, 1), player(second, 2)]);
    const reference = (camera, tick) => (map.id === 99
      ? checks.composeDefaultArena(['back99_1.bmp', 'back99_2.bmp', 'back99_3.bmp'].map(name => data.image(name, true)), camera)
      : checks.composeBackground(map, (name, keyed) => data.image(name, keyed), camera, tick));
    const absent = map.layers.filter(layer => layer.rect === undefined && !data.image(layer.path)).map(layer => layer.path);
    let offset = null; // Between the ticks of the match and of the animation.
    const check = async place => {
      const image = (await page.picture());
      const state = await page.state();
      const tick = await page.run('window.__tick');
      const ignore = coveredAreas(state);
      const offsets = offset === null ? Array.from({length: 7}, (_, i) => i - 3) : [offset];
      const results = offsets.filter(by => tick + by >= 0)
        .map(by => ({by, ...checks.compare(image.image, reference(state.cameraX, tick + by), {ignore})}))
        .sort((a, b) => a.count - b.count || Math.abs(a.by) - Math.abs(b.by));
      const [best] = results;
      if (offset === null && !best.count && results[1]?.count) offset = best.by;
      album.add(`${map.id} ${map.name} ${place}`, image.image, [
        image.wrong !== 0 && `GPU and CPU differ: ${image.wrong}`,
        best.count > 0 && `${best.count} pixels differ from the data files, in ${best.box}`,
        absent.length > 0 && place === 'left' && 'missing files: ' + absent.join(', '),
      ], {camera: state.cameraX, tick, shift: best.by, differing: best.count, box: best.box, quiet: place.startsWith('animation')});
    };
    const range = Math.max(0, map.width - WIDTH);
    const walk = async (keys, reached) => {
      for (let i = 0; i < 60 && !reached((await page.state()).cameraX); i++) await step(page, 40, keys, keys);
      await step(page, 1);
    };
    await walk(LEFT, camera => camera === 0);
    await check('left');
    for (const tick of map.layers.length ? checks.animationTicks(map, 12).slice(1) : []) {
      const now = await page.run('window.__tick');
      const period = Math.max(1, ...map.layers.map(layer => layer.cc));
      await step(page, ((tick - now) % period + period) % period || period);
      await check(`animation ${tick}`);
    }
    if (range) {
      await walk(RIGHT, camera => camera >= range / 2);
      await check('middle');
      await walk(RIGHT, camera => camera >= range);
      const {cameraX} = await page.state();
      if (cameraX !== range) album.fail(`map ${map.id}`, `the camera stops at ${cameraX} instead of ${range}`);
      await check('right');
    }
    await step(page, 90, DOWN | RIGHT, DOWN | RIGHT);
    await step(page, 1);
    await check('front corner');
    await page.run('Module._lf2_web_online_end()');
  }
}

module.exports = {
  menus, options, players, modes, backgrounds,
  ...require('./page_web_scenes.cjs'), ...require('./page_battle_scenes.cjs'), seats: require('./page_seat_scenes.cjs').seats,
  championships, matches,
};
