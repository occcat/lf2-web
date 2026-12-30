// Steps shared by the scenes of tools/page_shots.cjs.
const KATE = new Set(['ver1', 'ver2', 'ver3']);
// `scene` in the engine's state JSON.
const SCENE = {title: 0, modes: 1, players: 2, loading: 3, battle: 4, options: 5, tournament: 6, army: 7};
const MODES = {vs: 0, stage: 1, one: 2, two: 3, battle: 4, demo: 5, quit: 6};

const inScene = (page, name) => page.until(
  `window.__lf2KateWeb.getState().scene === ${SCENE[name]}`, `the ${name} scene`, name === 'battle' ? 90000 : 8000);
const titleRow = (edition, row) => [400, (KATE.has(edition) ? 164 + 32 * row : 216 + 34 * row) + 14];
const modeRow = row => [415, 208 + 30 * row + 12];
// The match options, from top to bottom. A versus match has one more for the health, between the difficulty and
// the exit, which is that much lower there.
const OPTIONS = {fight: 26, resetAll: 49, resetRandom: 74, arena: 98, difficulty: 122, hp: 147, exit: 146};
const HP_ROW = 24;
const option = (name, versus = false) => [155, OPTIONS[name] + (versus && name === 'exit' ? HP_ROW : 0)];
const countBox = count => [280 + 30 * count + 10, 293];

async function toModes(page, edition) {
  await page.click(...titleRow(edition, 0));
  await inScene(page, 'modes');
}

async function toPlayers(page, edition, mode) {
  await toModes(page, edition);
  await page.click(...modeRow(MODES[mode]));
  await inScene(page, 'players');
}

// `charPhase` in the engine's state JSON: people choose, then how many computers join, then each of those, then the options. A battle has
// its armies set up before.
const PHASE = {players: 0, count: 1, computers: 2, options: 3, armies: 4};
const phase = page => page.run('window.__lf2KateWeb.getState().charPhase');
const reachPhase = (page, name) => page.until(
  `window.__lf2KateWeb.getState().charPhase === ${PHASE[name]}`, `the ${name} of the character selection`, 12000);
const press = async (page, keys) => { for (const key of keys) await page.key(key); };
// Everybody who joined is ready. Takes the rest of the time for others to join away.
const hurry = (page, jump = 'KeyK') => press(page, Array(5).fill(jump));

// The first player joins and takes what is offered: a fighter drawn by lot, in team 1 where there are teams.
async function lockIn(page, mode) {
  await press(page, {stage: ['KeyJ', 'KeyJ'], battle: ['KeyJ', 'KeyJ', 'KeyJ']}[mode] || ['KeyJ', 'KeyJ', 'KeyD', 'KeyJ']);
  await hurry(page);
  await reachPhase(page, 'count');
}

// Adds computers with fighters drawn by lot. In a versus match they join team 2 and team 1 by turns.
async function addComputers(page, count, mode) {
  await reachPhase(page, 'count');
  await page.click(...countBox(count));
  for (let i = 0; i < count; i++) {
    await press(page, {stage: ['KeyJ'], battle: ['KeyJ', 'KeyJ']}[mode]
      || ['KeyJ', ...(i % 2 ? ['KeyD'] : ['KeyA', 'KeyA', 'KeyA']), 'KeyJ']);
  }
  await reachPhase(page, mode === 'battle' ? 'armies' : 'options');
}

// From the page with the armies through the match options into the fight.
async function startBattle(page) {
  await page.click(397, 486);
  await reachPhase(page, 'options');
  await page.click(...option('fight'));
  await inScene(page, 'battle');
}

const player = (id, team) => id | team << 16;

// Starts a match that only moves when `step` is called, with the same result every time.
async function lockstep(page, map, slots, {mode = 0} = {}) {
  await page.run((mode, map, slots) => {
    if (!Module._lf2_web_online_begin(mode, map, 1, 7, 0, ...slots, ...Array(8 - slots.length).fill(0))) {
      throw new Error('The match could not begin');
    }
    window.__tick = 0;
    window.__step = (count, ...keys) => {
      Module._lf2_web_online_catchup(Number(count > 3));
      for (let i = 0; i < count; i++) {
        if (!Module._lf2_web_online_step(++window.__tick, ...[0, 1, 2, 3].map(p => keys[p] || 0))) return false;
      }
      Module._lf2_web_online_catchup(0);
      return true;
    };
  }, mode, map, slots);
  await page.until('window.__lf2KateWeb.getState().scene === 4', 'the match to load', 90000);
}

const step = (page, count, ...keys) => page.run((count, keys) => window.__step(count, ...keys), count, keys);

// Stops the clock of the page. From then on the game only moves with `play`.
const holdClock = page => page.run(async () => {
  const real = window.requestAnimationFrame;
  window.__clock = Math.floor(performance.now());
  // The game catches up with this time in its next frames. Once that is over nothing moves by itself.
  await new Promise(done => {
    let frames = 0;
    window.requestAnimationFrame = callback => real(() => {
      callback(window.__clock);
      if (++frames === 3) done();
    });
  });
  window.__play = count => { for (let i = 0; i < count; i++) Module._lf2_frame_tick(window.__clock += 33); };
});
const play = (page, ticks) => page.run(ticks => window.__play(ticks), ticks);
// To the start of a match, with the clock already stopped.
const inMatch = async page => {
  for (let i = 0; i < 600; i++) {
    if ((await page.state()).scene === SCENE.battle) return;
    await play(page, 1);
    await page.frames(1);
  }
  throw new Error('The match did not begin');
};

module.exports = {
  KATE, SCENE, MODES, PHASE, OPTIONS, inScene, titleRow, modeRow, option, countBox, toModes, toPlayers, phase, reachPhase,
  hurry, lockIn, addComputers, startBattle, player, lockstep, step, holdClock, play, inMatch,
};
