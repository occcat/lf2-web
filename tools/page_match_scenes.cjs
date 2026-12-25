// Whole matches the way people play them: from the title screen to what comes after the results, with nothing but the keys
// and the mouse. No shortcut of the engine is used to get anywhere, unlike in the scenes of page_battle_scenes.cjs.
const {keyEvent, keyOf} = require('./page_browser.cjs');
const {SCENE, MODES, inScene, modeRow, option, toModes, toPlayers, reachPhase, addComputers, holdClock, play} = require('./page_steps.cjs');
const {KEY, people, keyProblems, stopped, join} = require('./page_seat_scenes.cjs');

const ATTACK = 'KeyJ';

// Fights for some players in the page until the match is over. It sees what is on the screen and types on their keys.
// A player who is not in `attacking` only runs after the others. It stops as well when `until` of the state changes.
const fightInPage = async (seats, keys, KEY, scene, middles, attacking, limit, until) => {
  const canvas = document.getElementById('canvas');
  const type = (key, down) => canvas.dispatchEvent(new KeyboardEvent(down ? 'keydown' : 'keyup', {
    ...key, keyCode: key.windowsVirtualKeyCode, which: key.windowsVirtualKeyCode, bubbles: true, cancelable: true,
  }));
  const pads = seats.map((seat, i) => {
    const down = new Set();
    const press = (name, on) => {
      if (down.has(name) === on) return;
      down[on ? 'add' : 'delete'](name);
      type(keys[i][KEY[name]], on);
    };
    return {seat, press, release: () => [...down].forEach(name => press(name, false)), script: [], x: 0, stuck: 0, away: 1};
  });
  let now, ticks = 0;
  // In a battle no more of a kind are on the field than were chosen.
  const armies = new Set();
  const count = () => (now.armies || []).forEach(({units}, team) => units.forEach(({id, onField, cap}) => {
    if (onField > cap) armies.add(`army ${team + 1} has ${onField} of ${id}, not ${cap}`);
  }));
  // The end of a battle begins as well when one army has only its reserve left, and stops when that has come. The last two units are drinks.
  const stands = ({units}, team) => units.slice(0, 9).some(({alive, reserve}) => alive + reserve > 0)
    || now.fighters.some(one => one.team === team + 1 && one.hp > 0);
  const over = () => now.scene !== scene || (now.roundEnding && !(now.armies?.length && now.armies.every(stands)));
  const first = window.__lf2KateWeb.getState()[until];
  for (now = window.__lf2KateWeb.getState(); ticks < limit && !over() && now[until] === first; now = window.__lf2KateWeb.getState()) {
    const allies = now.fighters.find(({owner}) => now.humanPlayers.some(({slot}) => slot === owner))?.team;
    for (const pad of pads) {
      const me = now.fighters.find(({owner}) => owner === pad.seat);
      if (!me || me.hp <= 0) { pad.release(); continue; }
      if (pad.script.length) {
        const wanted = pad.script.shift();
        for (const name of ['up', 'down', 'left', 'right', 'attack', 'defend', 'jump']) pad.press(name, wanted.includes(name));
        continue;
      }
      // In a stage all the people are friends, whatever team the game gave them.
      const friend = ({owner}) => now.stageMode && now.humanPlayers.some(({slot}) => slot === owner);
      const others = now.fighters.filter(one => one.team !== me.team && one.hp > 0 && !friend(one));
      // The other computers and the enemies of a stage are only known by the bar above them.
      if (me.team === allies || now.stageMode) for (const {slot, x, y} of now.opponents) {
        if (now.fighters.some(one => one.slot === slot)) continue;
        const thing = now.spawnedSample.find(other => other.slot === slot);
        others.push({slot, x: thing?.x ?? x + 24 + now.cameraX, z: y + 20 + (middles[thing?.id] ?? 79) - (thing?.y ?? 0)});
      }
      const far = ({x, z}) => Math.abs(x - me.x) + 2 * Math.abs(z - me.z);
      const near = others.sort((a, b) => far(a) - far(b))[0];
      if (!near) {
        // Whoever is left waits further on. The way out of a stage is on the right, and everybody has to be there at once.
        // The last enemy can stand right there, half out of the picture, so a hand that gets no further tries every blow.
        pad.stuck = Math.abs(me.x - pad.x) < 1 ? pad.stuck + 1 : 0;
        pad.x = me.x;
        if (now.stageMode) pad.away = 1;
        else if (pad.stuck > 60) { pad.away = -pad.away; pad.stuck = 0; }
        if (attacking.includes(pad.seat) && now.stageMode && pad.stuck > 60 && ticks % 30 === 0) {
          const depth = ticks % 240 < 120 ? 'up' : 'down';
          pad.release();
          pad.script = [
            [...Array(6).fill([depth]), [], ['attack'], ['attack'], []],
            [['right', 'jump'], ['right', 'jump'], ...Array(8).fill(['right']), ['attack'], ['attack'], []],
            [['defend'], ['defend'], ['right'], ['right'], ['attack'], ['attack'], []],
          ][ticks / 30 % 3];
          continue;
        }
        for (const name of ['up', 'down', 'attack', 'defend']) pad.press(name, false);
        pad.press('right', pad.away > 0);
        pad.press('left', pad.away < 0);
        continue;
      }
      const side = near.x < me.x ? 'left' : 'right', dx = Math.abs(near.x - me.x), dz = near.z - me.z;
      const aligned = Math.abs(dz) < 10;
      const fighting = attacking.includes(pad.seat);
      if (fighting && aligned && dx > 90 && dx < (now.stageMode ? 700 : 420) && me.mp > 120 && (ticks >> 1) % 20 === 0) {
        pad.release();
        pad.script = [['defend'], ['defend'], [side], [side], ['attack'], ['attack'], []];
        continue;
      }
      if (fighting && aligned && dx < 15 && ticks % 40 === 0) {
        // A blow lands a little in front of the fighter and passes over somebody narrow who stands on the same spot.
        const back = side === 'left' ? 'right' : 'left';
        pad.release();
        pad.script = [...Array(8).fill([back]), [], [side], [], ['attack'], ['attack'], []];
        continue;
      }
      pad.press('defend', false);
      pad.press('up', dz < -5);
      pad.press('down', dz > 5);
      pad.press('left', side === 'left' && (dx > 40 || me.facing === 0));
      pad.press('right', side === 'right' && (dx > 40 || me.facing === 1));
      pad.press('attack', fighting && aligned && dx < 85 && ticks % 4 < 2);
    }
    if (ticks % 5 === 0) count();
    window.__play(1);
    if (++ticks % 200 === 0) await new Promise(done => setTimeout(done));
  }
  for (const pad of pads) pad.release();
  return {ticks, armies: [...armies].slice(0, 3), over: over(), scene: now.scene, alive: [...new Set(now.fighters.filter(({hp}) => hp > 0).map(({team}) => team))]};
};

const fight = async (page, data, seats, {attacking = seats, limit = 20000, until} = {}) => {
  const {playerKeys} = await page.state();
  const middles = Object.fromEntries(data.objects.filter(({type}) => type === 0).map(({id}) => [id, data.object(id)?.frames.get(0)?.centery]));
  return page.run(fightInPage, seats, seats.map(seat => playerKeys[seat].map(key => keyEvent(keyOf(key)))), KEY, SCENE.battle, middles, attacking, limit, until);
};

// Types a key while the clock stands still.
const tap = async (page, code, {hold = 3, after = 8} = {}) => {
  const event = keyEvent(code);
  await page.send('Input.dispatchKeyEvent', {type: 'rawKeyDown', ...event});
  await play(page, hold);
  await page.send('Input.dispatchKeyEvent', {type: 'keyUp', ...event});
  await play(page, after);
};

const loaded = async page => {
  for (let i = 0; i < 900 && (await page.state()).scene === SCENE.loading; i++) {
    await play(page, 1);
    await page.frames(1);
  }
  return (await page.state()).scene;
};

// Leaves the results with the attack key of somebody who has played, which works only after a while. Returns the scene that follows.
const leaveResults = async page => {
  const state = await page.state();
  const attack = keyOf(state.playerKeys[people(state)[0]?.owner ?? 0][KEY.attack]);
  for (let i = 0; i < 60 && (await page.state()).scene === SCENE.battle; i++) await tap(page, attack);
  return loaded(page);
};

// A whole championship. `humans` has the rows of the people, the first of them is the first player. Whoever is in `losing`
// never hits back. With `qa` every match is over after a few blows.
async function championship({page, album, data, edition, url, qa}, mode, draw, {humans = [0], losing = false} = {}) {
  const name = `${mode}, draw ${draw}${humans.length > 1 ? `, ${humans.length} people` : ''}${losing ? ', lost' : ''}`;
  await page.start(url.replace(/&seed=\d+/, '') + '&seed=' + draw);
  await toModes(page, edition);
  await page.click(...modeRow(MODES[mode]));
  await inScene(page, 'tournament');
  // The first row begins with a fighter instead of chance, so whom the first player gets shows only in their first match.
  const {fighters} = await page.run('JSON.parse(Module.UTF8ToString(Module._lf2_web_online_options()))');
  const chosen = {};
  for (const [player, row] of humans.entries()) {
    if (player) await page.click(200, 76 + 44 * row + 18);
    const clicks = player ? 4 + player : 0;
    for (let i = 0; i < clicks; i++) await page.click(400, 76 + 44 * row + 18);
    if (player) chosen[player] = fighters[clicks - 1];
  }
  await album.game(page, `${name}: the contestants`);
  await page.click(397, 477);
  await holdClock(page);
  await play(page, 10);
  const sides = [];
  const lost = new Set();
  let matches = 0, health = null;
  for (let i = 0; i < 40; i++) {
    const table = (await page.picture()).image;
    await tap(page, ATTACK);
    const scene = await loaded(page);
    if (scene === SCENE.tournament) continue;
    if (scene !== SCENE.battle) {
      album.add(`${name}: the end`, table, [scene !== SCENE.modes && `after the champion comes scene ${scene}`,
        !losing && humans.length === 1 && matches !== (mode === 'one' ? 3 : 2) && `${matches} matches`], {sides, matches});
      return sides;
    }
    matches++;
    await play(page, 40);
    const before = await page.state();
    chosen[0] ??= people(before).find(({id}) => !Object.values(chosen).includes(id))?.id;
    const again = Object.keys(chosen).filter(player => lost.has(player) && people(before).some(({id}) => id === chosen[player]));
    album.add(`${name}: table before match ${matches}`, table, [again.length && `player ${Number(again[0]) + 1} has to play again after losing`]);
    const strange = people(before).filter(({id}) => !Object.values(chosen).includes(id)).map(({id}) => id);
    if (strange.length) { album.fail(name, `${strange} plays instead of ${Object.values(chosen)}`); return sides; }
    const here = Object.fromEntries(Object.entries(chosen).filter(([, id]) => people(before).some(one => one.id === id)));
    const [me] = people(before);
    if (!me) { album.fail(name, `match ${matches} has nobody for a player`); return sides; }
    sides.push(...Object.entries(here).map(([player, id]) => `${Number(player) + 1}:${people(before).find(one => one.id === id).team}`));
    const problems = [];
    if (health && !(me.hp >= health[0] && me.hp <= health[1])) problems.push(`${me.hp} health instead of ${health.join(' to ')}`);
    const set = (all, hp) => page.run((slots, hp) => slots.forEach(slot => Module._qa_set_hp(slot, hp)), all.map(({slot}) => slot), hp);
    if (qa) await set(before.fighters, 5000);
    problems.push(...await keyProblems(page, here, stopped(page)));
    const state = await page.state();
    const own = ({team}) => team === me.team;
    if (qa) {
      await set(state.fighters.filter(own), losing ? 1 : 300);
      // Some fighters hit whoever they run into, so somebody who only runs could still win against the usual health.
      await set(state.fighters.filter(one => !own(one)), losing ? 5000 : 1);
    }
    album.add(`${name}: match ${matches}`, (await page.picture()).image, problems, {here, fighters: state.fighters.map(({owner, id, team, hp}) => [owner, id, team, hp])});
    const seats = people(state).map(({owner}) => owner);
    const end = await fight(page, data, seats, {attacking: losing ? [] : people(state).filter(own).map(({owner}) => owner)});
    if (!end.over) { album.fail(name, `match ${matches} does not end`); return sides; }
    if (qa && losing) await set((await page.state()).fighters.filter(({hp}) => hp > 500), 500);
    const won = end.alive.includes(me.team);
    for (const [player, id] of Object.entries(here)) if (!end.alive.includes(people(before).find(one => one.id === id).team)) lost.add(player);
    const after = (await page.state()).fighters.find(({slot}) => slot === me.slot);
    if (qa && !losing && humans.length === 1) health = after.hp > 0 ? [after.hp, 300] : null;
    await play(page, 120);
    album.add(`${name}: results ${matches}`, (await page.picture()).image, [won === losing && humans.length === 1 && `the player has ${won ? 'won' : 'lost'}`],
      {hp: after.hp, ticks: end.ticks});
    const next = await leaveResults(page);
    if (next !== SCENE.tournament) { album.fail(name, `after match ${matches} comes scene ${next} instead of the table`); return sides; }
  }
  album.fail(name, 'the championship does not end');
  return sides;
}

async function championships(context) {
  const {album} = context;
  if (!context.qa) return album.fail('championships', 'needs --qa');
  const seen = new Set();
  for (const mode of ['one', 'two']) {
    for (const draw of [1, 2, 3, 4]) for (const side of await championship(context, mode, draw)) seen.add(mode + side);
    await championship(context, mode, 5, {losing: true});
    for (const draw of [6, 7]) await championship(context, mode, draw, {humans: [0, 3]});
  }
  for (const mode of ['one', 'two']) for (const team of [1, 2]) if (!seen.has(`${mode}1:${team}`)) album.note(mode, `the first player was never on side ${team}`);
}

// Every mode from the title screen to what comes after the results.
async function matches({page, album, data, edition, url, qa}) {
  const picture = async (name, findings = [], notes) => {
    const {wrong, image} = await page.picture();
    album.add(name, image, [wrong !== 0 && `GPU and CPU differ: ${wrong}`, ...findings], notes);
  };
  // From normal over difficult to easy.
  const easy = async () => { for (let i = 0; i < 2; i++) await page.click(...option('difficulty')); };
  const begin = async () => {
    if (await page.run('!window.__play')) {
      await inScene(page, 'battle');
      await holdClock(page);
    }
    await play(page, 40);
  };
  // Their keys, and whether the players are in the teams that they have chosen.
  const start = async (name, chosen, teams) => {
    await begin();
    const all = people(await page.state());
    const seen = all.map(({team}) => team);
    await picture(`${name}: beginning`, [...await keyProblems(page, chosen, stopped(page)),
      teams && String(seen) !== String(teams) && `the teams are ${seen} instead of ${teams}`], {seen: all.map(({owner, id, team}) => [owner, id, team])});
  };
  // The results, and that the attack key leads from there back to the choice of the next match.
  const results = async (name, end, {wanted = SCENE.players, won} = {}) => {
    const state = await page.state();
    await play(page, 120);
    const [me] = people(state);
    const victory = Boolean(me) && end.alive.length === 1 && end.alive[0] === me.team;
    await picture(`${name}: results`, [!end.over && 'the match does not end', won !== undefined && won !== victory && `the player has ${victory ? 'won' : 'lost'}`],
      {ticks: end.ticks, alive: end.alive, scene: state.scene, wave: state.survivalWave, fighters: state.fighters.map(({owner, id, team, hp}) => [owner, id, team, hp])});
    if (!end.over) return;
    const next = await leaveResults(page);
    await play(page, 10);
    await picture(`${name}: after the results`, [next !== wanted && `scene ${next} instead of ${wanted}`]);
  };

  // Against a computer, once with a player who fights and once with one who does not.
  for (const [name, attacking] of [['won', [0]], ['lost', []]]) {
    await page.start(url);
    await toPlayers(page, edition, 'vs');
    const chosen = await join(page, [0], [1]);
    await addComputers(page, 1, 'vs');
    await easy();
    await page.click(...option('fight'));
    await start(`vs ${name}`, chosen, [1]);
    if (qa && name === 'won') await page.run(() => {
      // The player who stands in here loses often enough against somebody with all their health.
      for (const {slot, team} of window.__lf2KateWeb.getState().fighters) if (team !== 1) Module._qa_set_hp(slot, 60);
    });
    await results(`vs ${name}`, await fight(page, data, [0], {attacking}), {won: name === 'won'});
  }

  // Four people, two against two.
  await page.start(url);
  await toPlayers(page, edition, 'vs');
  const four = await join(page, [0, 1, 2, 3], [1, 1, 2, 2]);
  await addComputers(page, 0, 'vs');
  await page.click(...option('fight'));
  await start('four people', four, [1, 1, 2, 2]);
  await results('four people', await fight(page, data, [0, 1, 2, 3]));

  // Four people in the first chapter, until they are through or nobody is left.
  await page.start(url);
  await toPlayers(page, edition, 'stage');
  const team = await join(page, [0, 1, 2, 3]);
  await addComputers(page, 0, 'stage');
  await easy();
  await page.click(...option('fight'));
  await start('stage', team, [1, 1, 1, 1]);
  let {stageId: last} = await page.state(), end;
  for (let round = 0; round < 40; round++) {
    const {stageId, stagePhase, roundEnding, fighters} = await page.state();
    if (roundEnding || (await page.state()).scene !== SCENE.battle) break;
    if (stageId !== last) {
      last = stageId;
      const alive = Object.fromEntries(Object.entries(team).filter(([seat]) => fighters.some(({owner, hp}) => owner === Number(seat) && hp > 0)));
      await picture(`stage ${stageId}: beginning`, await keyProblems(page, alive, stopped(page)), {stagePhase, fighters});
    }
    end = await fight(page, data, [0, 1, 2, 3], {limit: 40000, until: 'stageId'});
    if (end.over || end.ticks >= 40000) break;
  }
  // A chapter that was cleared leads to the next one.
  await results(`stage ${last}`, end, {wanted: end.alive.length ? SCENE.battle : SCENE.players});

  await page.start(url);
  await toPlayers(page, edition, 'stage');
  const one = await join(page, [0, 1]);
  await addComputers(page, 0, 'stage');
  await easy();
  for (let i = 0; i < 5; i++) await page.click(...option('arena')); // It comes after the five chapters.
  await page.click(...option('fight'));
  await start('survival', one, [1, 1]);
  const survival = await fight(page, data, [0, 1], {limit: 60000});
  await results(`survival, wave ${(await page.state()).survivalWave}`, survival);

  // Two armies as they are offered first, and two that were chosen with the keys: how often each row is moved on to the right.
  for (const [name, choices, offered] of [
    ['battle', [], edition === 'ntsd' ? [7, 9] : [9, 11]],
    ['large battle', [{formation: 3, size: 2, defense: 1}, {formation: 5, size: 1, defense: 0}]],
  ]) {
    await page.start(url);
    await toPlayers(page, edition, 'battle');
    const heroes = await join(page, [0, 1], [0, 1]);
    await addComputers(page, 0, 'battle');
    await inScene(page, 'army');
    const {playerKeys: [keys]} = await page.state();
    const press = async (key, count = 1) => { for (let i = 0; i < count; i++) await page.key(keyOf(keys[KEY[key]])); };
    for (const [team, {formation, size, defense}] of choices.entries()) {
      if (team) await press('right');
      for (const count of [formation, size, defense]) { await press('down'); await press('right', count); }
      await press('up', 3);
    }
    const {armies: chosen} = await page.state();
    const words = all => all.map(({label, units}) => `${label}: ${units.map(({id, onField, reserve}) => `${id} ${onField}+${reserve}`).join(', ')}`);
    await picture(`${name}: the choice`, chosen.flatMap(({men, reserve, label}, team) => [
      offered && String([men, reserve]) !== String(offered) && `army ${team + 1} has ${men} and ${reserve}, not ${offered}`,
      choices.length && label === 'Balanced(S)' && `army ${team + 1} has not changed`,
    ]), {armies: words(chosen)});
    await press('down', 4);
    await press('attack');
    await reachPhase(page, 'options');
    await press('up', 2);
    await press('attack');
    await inScene(page, 'battle');
    await holdClock(page);
    await play(page, 25);
    const {armies: there} = await page.state();
    await picture(`${name}: the armies`, [JSON.stringify(there) !== JSON.stringify(chosen) && `not the armies that were chosen: ${words(there).join('; ')}`]);
    await start(name, heroes, [1, 2]);
    const end = await fight(page, data, [0, 1], {limit: 60000});
    await picture(`${name}: the end of the fight`, end.armies);
    await results(name, end, {wanted: SCENE.army});
    const {armies: again} = await page.state();
    if (JSON.stringify(again) !== JSON.stringify(chosen)) album.fail(name, 'another choice is offered after the match');
  }
}

module.exports = {championships, matches, fight, tap};
