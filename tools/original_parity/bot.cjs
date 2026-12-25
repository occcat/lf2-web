// Plays the first player of play.cjs roughly like a person: walks up to the nearest enemy, strikes in
// reach, throws whoever it holds and reacts a few ticks late. Good enough to get through a stage.
'use strict';
const UP = 1, DOWN = 2, LEFT = 4, RIGHT = 8, ATTACK = 16, JUMP = 32, DEFEND = 64;
const LYING_DUMMY = 3005, ON_THE_GROUND = 1004;

const enemy = o => o.type === 0 && o.team === 5 && o.hp > 0 && o.state !== LYING_DUMMY && o.y > -90;
const nearest = (list, distance) => list.reduce((best, o) => (!best || distance(o) < distance(best) ? o : best), null);

/**
 * Returns a function from the state of a tick to the keys to hold.
 *
 * `delay`: how many ticks old the state is that the bot goes by. `reach`: how close it goes before it
 * strikes. `special`: uses defend, forward, attack against somebody far off. `weapon`: the id of a
 * weapon to pick up near the left edge and throw.
 */
function fighter({ delay = 6, reach = 75, special = false, weapon = null } = {}) {
  const seen = [];
  let plan = [];
  return view => {
    seen.push(view);
    if (seen.length > delay) seen.shift();
    const me = view.objects.find(o => o.slot === 0);
    if (!me) return 0;
    if (view.exit) return RIGHT;
    if (plan.length) return plan.shift();
    if (me.state === 9) { // holds somebody: strikes backwards to throw, in the end jumps
      return view.tick % 6 < 2 ? ATTACK | (me.left ? LEFT : RIGHT) : view.tick % 60 > 50 ? JUMP : 0;
    }
    const objects = seen[0].objects;
    const foe = nearest(objects.filter(enemy), o => Math.abs(o.x - me.x) + 2 * Math.abs(o.z - me.z));
    const armed = me.held > 0 && me.held < 100;
    if (weapon !== null && !armed) {
      const free = o => o.id === weapon && o.held === 0 && o.y >= -5 && o.state === ON_THE_GROUND && o.x < 130;
      const lying = nearest(objects.filter(free), o => Math.abs(o.x - me.x));
      if (lying && (!foe || Math.abs(foe.x - me.x) > 250)) {
        const dx = lying.x - me.x, dz = lying.z - me.z;
        if (Math.abs(dx) < 25 && Math.abs(dz) < 8) return view.tick % 4 < 2 ? ATTACK : 0;
        return (dx > 12 ? RIGHT : dx < -12 ? LEFT : 0) | (dz > 4 ? DOWN : dz < -4 ? UP : 0);
      }
    }
    if (!foe) return me.x > 70 ? LEFT : me.x < 30 ? RIGHT : 0;
    const dx = foe.x - me.x, dz = foe.z - me.z, toward = dx < 0 ? LEFT : RIGHT;
    const faces = (me.left === 1) === (dx < 0), far = Math.abs(dx) > reach;
    if (Math.abs(dz) <= 10) {
      if (armed) {
        if (faces) plan = [toward | ATTACK, toward | ATTACK, 0, 0, 0, 0];
        return toward;
      }
      if (Math.abs(dx) < reach) return faces ? (view.tick % 4 < 2 ? ATTACK : 0) : toward;
      if (special && Math.abs(dx) > 150 && me.mp > 60 && me.state <= 1) {
        plan = [DEFEND, toward, toward, ATTACK, ATTACK, 0, 0, 0];
        return DEFEND;
      }
    }
    let keys = dz > 5 ? DOWN : dz < -5 ? UP : 0;
    // Waits near the left edge, where nobody comes from behind.
    const waits = me.x >= 105 || foe.state === 9 || foe.state === 7;
    if (far && dx > 0 && !waits) keys |= RIGHT;
    else if (!faces) keys |= toward;
    if (far && dx < 0) keys |= LEFT;
    return keys;
  };
}

/** Presses nothing. */
const idle = () => () => 0;

module.exports = { fighter, idle };
