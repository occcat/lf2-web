// Steps shared by the scenes of tools/page_shots.cjs.
const KATE = new Set(['ver1', 'ver2', 'ver3']);
// `scene` in the engine's state JSON.
const SCENE = {title: 0, modes: 1, players: 2, loading: 3, battle: 4, options: 5, tournament: 6, army: 7};
const MODES = {vs: 0, stage: 1, one: 2, two: 3, battle: 4, demo: 5, quit: 6};

const inScene = (page, name) => page.until(
  `window.__lf2KateWeb.getState().scene === ${SCENE[name]}`, `the ${name} scene`, name === 'battle' ? 90000 : 8000);
const titleRow = (edition, row) => [400, (KATE.has(edition) ? 164 + 32 * row : 216 + 34 * row) + 14];
const modeRow = row => [415, 208 + 30 * row + 12];
const optionRow = row => [397, 210 + 38 * row + 15];

async function toModes(page, edition) {
  await page.click(...titleRow(edition, 0));
  await inScene(page, 'modes');
}

async function toPlayers(page, edition, mode) {
  await toModes(page, edition);
  await page.click(...modeRow(MODES[mode]));
  await inScene(page, 'players');
}

const phase = page => page.run('window.__lf2KateWeb.getState().charPhase');
const reachPhase = (page, wanted) => page.until(
  `window.__lf2KateWeb.getState().charPhase === ${wanted}`, `phase ${wanted} of the character selection`, 12000);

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
  KATE, SCENE, MODES, inScene, titleRow, modeRow, optionRow, toModes, toPlayers, phase, reachPhase, player, lockstep, step,
  holdClock, play, inMatch,
};
