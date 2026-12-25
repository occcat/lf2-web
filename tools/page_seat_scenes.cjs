// Whether everybody who plays steers the fighter they chose with their own keys, and nobody else's, in every mode.
const {sleep, keyEvent, keyOf} = require('./page_browser.cjs');
const {
  SCENE, MODES, inScene, modeRow, option, toModes, toPlayers, reachPhase, hurry, addComputers, startBattle, holdClock, play, inMatch,
} = require('./page_steps.cjs');

// The place of each key in `playerKeys` of the state JSON.
const KEY = {up: 0, down: 1, left: 2, right: 3, attack: 4, jump: 5, defend: 6};
const PRESSES = ['left', 'right', 'left', 'right'];
// What the key can lead to in every edition: attacks with and without a weapon, drinking, and picking something up.
const attacks = ({frame}) => (frame >= 20 && frame <= 99) || (frame >= 115 && frame <= 117);
const free = ({frame}) => frame < 20; // Standing, walking or running.
const ATTEMPTS = 12; // Nobody can turn while they are hit or on the ground.
const TOUGH = 5000; // Enough health to survive while the keys are tried.
const F7 = 118;

// Who looked to the side of the key after every press. `facings` has one list for each of them, 1 for left.
function followers(presses, facings) {
  return facings[0].map((_, who) => who).filter(who => presses.every((side, n) => facings[n][who] === Number(side === 'left')));
}

// The fighters of people, each with the seat that the game gave them.
const people = ({humanPlayers, fighters}) => fighters.filter(({owner}) => humanPlayers.some(({slot}) => slot === owner));

// Presses a key like a person does and returns the state while it is down. `wait` lets some ticks pass.
async function hold(page, code, wait) {
  const event = keyEvent(keyOf(code));
  await page.send('Input.dispatchKeyEvent', {type: 'rawKeyDown', ...event});
  await wait(4);
  const state = await page.state();
  await page.send('Input.dispatchKeyEvent', {type: 'keyUp', ...event});
  await wait(4);
  return state;
}

const stopped = page => ticks => play(page, ticks);
const running = ticks => sleep(ticks * 34);

// `chosen` has the fighter that each player took, or null for one that can turn into others. Returns what is wrong.
async function keyProblems(page, chosen, wait) {
  const {playerKeys} = await page.state();
  const problems = [];
  for (let player = 0; player < 4; player++) {
    const own = chosen[player];
    const right = moved => (own === undefined ? !moved.length
      : moved.length === 1 && (own === null ? moved[0].owner === player : moved[0].id === own));
    // In a stage the enemies do not wait. Whoever is hit all the time says nothing about the keys.
    const frames = [];
    let moved, ready = false;
    for (let attempt = 0; attempt < ATTEMPTS; attempt++) {
      const states = [];
      for (const side of PRESSES) states.push(people(await hold(page, playerKeys[player][KEY[side]], wait)));
      moved = followers(PRESSES, states.map(all => all.map(({facing}) => facing))).map(who => states[0][who]);
      ready ||= states.every(all => all.some(one => (own === null ? one.owner === player : one.id === own) && free(one)));
      if (right(moved)) break;
      await wait(15);
    }
    if (!right(moved)) {
      if (own !== undefined && !moved.length && !ready) continue;
      problems.push(`the keys of player ${player + 1} move ${moved.map(({id}) => id).join(' and ') || 'nobody'}`
        + (own === undefined ? '' : ` instead of ${own ?? 'their fighter'}`));
      continue;
    }
    if (own === undefined) continue;
    const {owner} = moved[0];
    ready = false;
    for (let attempt = 0; attempt < ATTEMPTS && !frames.some(attacks); attempt++) {
      // Some need a moment, so look again when the key is up.
      const during = await hold(page, playerKeys[player][KEY.attack], wait);
      ready ||= people(during).some(one => one.owner === owner && free(one));
      for (const state of [during, await page.state()]) frames.push(...people(state).filter(one => one.owner === owner));
      await wait(15);
    }
    if (!frames.some(attacks) && ready) problems.push(`${own} does not attack with the key of player ${player + 1}: ${frames.map(({frame}) => frame)}`);
  }
  return problems;
}

// Every one of `players` joins with their own keys and takes a fighter that nobody else has. `teams` says how often each
// changes the team: a versus match offers "Independent" first, then team 1.
async function join(page, players, teams = []) {
  const {playerKeys} = await page.state();
  const press = (player, key) => page.key(keyOf(playerKeys[player][KEY[key]]), {after: 120});
  for (const player of players) await press(player, 'attack');
  for (const player of players) for (let i = 0; i <= 2 * player; i++) await press(player, 'right');
  const chosen = Object.fromEntries((await page.state()).humanPlayers.map(({slot, charId}) => [slot, charId]));
  if (Object.keys(chosen).join() !== players.join() || new Set(Object.values(chosen)).size !== players.length) {
    throw new Error('Not everybody has a fighter of their own: ' + JSON.stringify(chosen));
  }
  for (const [i, player] of players.entries()) {
    await press(player, 'attack');
    for (let n = 0; n < (teams[i] || 0); n++) await press(player, 'right');
    await press(player, 'attack');
  }
  await hurry(page, keyOf(playerKeys[players[0]][KEY.jump]));
  await reachPhase(page, 'count');
  return chosen;
}

const health = (page, fighters, hp) => page.run((slots, hp) => slots.forEach(slot => Module._qa_set_hp(slot, hp)), fighters.map(({slot}) => slot), hp);

// Plays for `player` until the match is decided. Returns whether they won.
const win = (page, player) => page.run((player, KEY, scene) => {
  const state = () => window.__lf2KateWeb.getState();
  const keys = state().playerKeys[player];
  const down = new Set();
  const press = (name, on) => {
    if (down.has(name) === on) return;
    down[on ? 'add' : 'delete'](name);
    Module._lf2_web_send_vk(keys[KEY[name]], Number(on));
  };
  let won = false;
  for (let i = 0; i < 12000; i++) {
    const now = state();
    const me = now.fighters.find(({owner}) => owner === player);
    const others = now.fighters.filter(({team, hp}) => team !== me?.team && hp > 0);
    if (now.scene !== scene || now.roundEnding || !me || !others.length) { won = !others.length; break; }
    const near = others.reduce((a, b) => (Math.abs(a.x - me.x) <= Math.abs(b.x - me.x) ? a : b));
    press('left', near.x < me.x - 45);
    press('right', near.x > me.x + 45);
    press('up', near.z < me.z - 5);
    press('down', near.z > me.z + 5);
    press('attack', Math.abs(near.x - me.x) < 80 && Math.abs(near.z - me.z) < 14 && i % 4 < 2);
    window.__play(2);
  }
  for (const name of [...down]) press(name, false);
  return won;
}, player, KEY, SCENE.battle);

async function seats({page, album, edition, url, qa}) {
  const check = async (name, chosen, wait = stopped(page)) => {
    const before = await page.state();
    if (before.roundEnding) return album.add(name, (await page.picture()).image, ['the match is over before anybody can play']);
    // The computers do not wait until every key has been tried.
    if (qa) await health(page, before.fighters, TOUGH);
    const problems = await keyProblems(page, chosen, wait);
    const state = await page.state();
    if (qa) await health(page, state.fighters, 500);
    await play(page, 2);
    album.add(name, (await page.picture()).image, problems, {chosen, seats: people(state).map(({owner, id}) => [owner, id])});
  };
  const fight = async () => {
    await inScene(page, 'battle');
    await holdClock(page);
    await play(page, 40);
  };
  // Everybody together, the others without the first player, and somebody alone who sits behind the computer or took team 2.
  for (const [players, teams] of [[[0, 1, 2, 3], [1, 2, 1, 2]], [[1, 2, 3], []], [[2], [1]], [[0], [2]]]) {
    await page.start(url);
    await toPlayers(page, edition, 'vs');
    const chosen = await join(page, players, teams);
    if (players.length > 1) await addComputers(page, 0, 'vs');
    else {
      // The computer keeps the team it is offered first. The player confirms it with their own key.
      await page.key('Enter');
      const attack = keyOf((await page.state()).playerKeys[players[0]][KEY.attack]);
      for (const key of [attack, attack]) await page.key(key);
      await reachPhase(page, 'options');
    }
    await page.click(...option('fight'));
    await fight();
    await check(`vs with ${players.map(player => player + 1).join(' ')}${teams.length ? ` in team ${teams.join(' ')}` : ''}`, chosen);
  }

  await page.start(url);
  await toPlayers(page, edition, 'vs');
  const pair = await join(page, [0, 1]);
  await addComputers(page, 0, 'vs');
  await page.click(...option('fight'));
  await fight();
  if (qa) await health(page, (await page.state()).fighters.slice(1), 1);
  if (await win(page, 0)) {
    await play(page, 60);
    await page.run(key => { Module._lf2_web_send_vk(key, 1); window.__play(4); Module._lf2_web_send_vk(key, 0); window.__play(40); }, F7);
    if ((await page.state()).roundEnding) album.fail('rematch', 'F7 does not begin another match');
    else await check('rematch', pair);
  } else album.fail('rematch', 'the first player does not win against somebody who stands still');

  for (const name of ['stage', 'survival']) {
    await page.start(url);
    await toPlayers(page, edition, 'stage');
    const team = await join(page, [0, 1, 2, 3]);
    await addComputers(page, 0, 'stage');
    for (let i = 0; i < 5 && name === 'survival'; i++) await page.click(...option('arena')); // It comes after the five chapters.
    await page.click(...option('fight'));
    await fight();
    if ((await page.state()).survivalWave > 0 !== (name === 'survival')) album.fail(name, 'another choice has started');
    await check(`${name} with 1 2 3 4`, team);
  }

  await page.start(url);
  await toPlayers(page, edition, 'battle');
  const heroes = await join(page, [0, 1, 2, 3], [0, 1, 0, 1]); // Everybody starts in team 1.
  await addComputers(page, 0, 'battle');
  await inScene(page, 'army');
  await startBattle(page);
  await fight();
  await check('battle with 1 2 3 4', heroes);

  for (const mode of ['one', 'two']) await tournament({page, album, edition, url, qa}, mode, check);

  await page.start(url);
  const buttons = await page.run('document.querySelectorAll("#quickActionGroup button").length');
  for (let i = 0; i < buttons; i++) {
    await page.start(url);
    const name = await page.run(i => {
      const button = document.querySelectorAll('#quickActionGroup button')[i];
      button.click();
      return button.textContent.trim();
    }, i);
    await fight();
    await check(`quick start ${i + 1}, ${name}`, {0: (await page.state()).humanPlayers[0]?.charId});
  }
}

// The only person of a tournament has to be the first player on both sides of the table, and still after a victory.
async function tournament({page, album, edition, url, qa}, mode, check) {
  const sides = new Set();
  let advanced = !qa;
  for (let draw = 1; draw <= 8 && (sides.size < 2 || !advanced); draw++) {
    // Another seed puts everybody somewhere else.
    await page.start(url.replace(/&seed=\d+/, '') + '&seed=' + draw);
    await page.run('Module._lf2_web_unlock_lf2net()');
    await toModes(page, edition);
    await page.click(...modeRow(MODES[mode]));
    await inScene(page, 'tournament');
    await page.key('KeyA'); // The last fighter of the list, one of the strongest.
    await page.click(397, 477);
    for (let i = 0; i < 12 && (await page.state()).scene === SCENE.tournament; i++) await page.key('KeyJ', {after: 200});
    if (![SCENE.loading, SCENE.battle].includes((await page.state()).scene)) { album.fail(mode, 'no match has started'); return; }
    await inScene(page, 'battle');
    await holdClock(page);
    await play(page, 40);
    const [me] = people(await page.state());
    if (!me) { album.fail(mode, 'the match has nobody for the player'); return; }
    if (!sides.has(me.team)) {
      sides.add(me.team);
      await check(`${mode}: side ${me.team}`, {0: me.id});
    }
    if (advanced) continue;
    // One blow is enough.
    await health(page, (await page.state()).fighters.filter(({team}) => team !== me.team), 1);
    if (!await win(page, me.owner)) continue;
    // The clock stands still, so every key needs some time of its own.
    const attack = async scene => {
      for (let i = 0; i < 80 && (await page.state()).scene === scene; i++) {
        await page.run(() => { Module._lf2_web_send_vk(74, 1); window.__play(1); Module._lf2_web_send_vk(74, 0); window.__play(5); });
        await page.frames(1);
      }
      return (await page.state()).scene;
    };
    const next = await attack(SCENE.battle);
    if (next !== SCENE.tournament) {
      album.add(`${mode}: after a victory`, (await page.picture()).image, [`the table does not come back, it is scene ${next}`]);
      advanced = true;
      continue;
    }
    if (![SCENE.loading, SCENE.battle].includes(await attack(SCENE.tournament))) continue;
    await inMatch(page);
    await play(page, 40);
    const [again] = people(await page.state());
    if (!again) continue;
    advanced = true;
    await check(`${mode}: after a victory`, {0: again.id});
  }
  if (sides.size < 2) album.note(mode, `the player was only on side ${[...sides]}`);
  if (!advanced) album.fail(mode, 'the player never reached another match');
  if (!qa) album.note(mode, 'the match after a victory needs --qa');
}

module.exports = {seats, followers, keyProblems, stopped, running, KEY, people, join};
