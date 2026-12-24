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

module.exports = {
  KATE, SCENE, MODES, inScene, titleRow, modeRow, optionRow, toModes, toPlayers, phase, reachPhase, player, lockstep, step,
};
