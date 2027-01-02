'use strict';

// Tells the game about the gamepads of this computer. Who plays with which, and what their parts do, is up to the game, see
// crates/lf2-app/src/devices.rs. This only reads them for every picture, because browsers do not say when something moves.
//
// `listens()` is true while the keys of the keyboard would reach the game as well. Otherwise all that is down on a gamepad
// is up for the game, and then Back closes the `dialog()` that is open, if any, like Escape. `pressed(key)` gets the key
// that a button stood for during a match. The game has had it already. `used()` is for every button that goes down, and
// `plugged(is)` tells that a gamepad has come or gone.
window.installGamepads = ({engine, listens, dialog, pressed, used, plugged}) => {
  const BUTTONS = 16, BACK = 1 << 8, CROSS = 15 << 12; // In the order of the standard mapping.
  // A stick that nobody touches is not quite in the middle, and never still. Nothing in the game is as fine as this.
  const IDLE = .15;
  // By the number that the browser gives them. What is `held` is down for the game, and `ignored` is what the player has to
  // let go of before it counts. `known`: the game has heard of it. `rested`: the stick was in the middle once.
  const pads = new Map();

  function look() {
    try { return [...navigator.getGamepads()].filter(pad => pad?.connected); } catch { return []; } // A page inside another may not.
  }

  function letGo(index, pad) {
    for (let button = 0; button < BUTTONS; button++) {
      if (pad.held >> button & 1) engine._lf2_web_pad_button(index, button, 0);
    }
    if (pad.pushed) engine._lf2_web_pad_stick(index, 0, 0);
    Object.assign(pad, {held: 0, pushed: false});
  }

  function read() {
    if (!engine._lf2_web_pad_button) return; // Built before there were gamepads.
    const there = look();
    for (const [index, pad] of pads) {
      if (there.some(({index: at, id}) => at === index && id === pad.id)) continue;
      pads.delete(index);
      if (!pad.known) continue;
      engine._lf2_web_pad_disconnect(index);
      plugged(false);
    }
    for (const {index, id, buttons, axes} of there) {
      if (!pads.has(index)) pads.set(index, {id, known: false, rested: false, held: 0, pushed: false, ignored: 0, down: 0});
      const pad = pads.get(index), before = pad.down;
      pad.down = 0;
      for (let button = 0; button < BUTTONS; button++) if (buttons[button]?.pressed) pad.down |= 1 << button;
      if (!listens()) {
        letGo(index, pad);
        // The button that closes a dialog must not do something in the game as well. A direction may be down all the time.
        pad.ignored = ~CROSS;
        if (pad.known && pad.down & ~before & BACK) dialog()?.close();
        continue;
      }

      pad.ignored &= pad.down;
      const held = pad.down & ~pad.ignored;
      const [x = 0, y = 0] = axes, reach = Math.hypot(x, y);
      // Some things that are not gamepads are listed too, with an axis that is always at its end.
      pad.rested ||= reach < 2 * IDLE;
      const pushed = pad.rested && reach >= IDLE;
      // So it is the first one that somebody uses which gets player 1, and not the first in the list.
      if (!pad.known) {
        if (!held && !(pushed && reach >= 2 * IDLE)) continue;
        pad.known = true;
        engine._lf2_web_pad_connect(index);
        plugged(true);
      }
      const keys = [];
      for (let button = 0; button < BUTTONS; button++) {
        const bit = 1 << button, was = pad.held & bit;
        // Rooms let go of everything now and then. Directions that are still down go on after that.
        if (held & bit && (!was || bit & CROSS)) {
          const key = engine._lf2_web_pad_button(index, button, 1);
          if (key) keys.push(key);
        } else if (was && !(held & bit)) engine._lf2_web_pad_button(index, button, 0);
      }
      if (held & ~pad.held) used();
      pad.held = held;
      if (pushed) engine._lf2_web_pad_stick(index, x, y);
      else if (pad.pushed) engine._lf2_web_pad_stick(index, 0, 0);
      pad.pushed = pushed;
      keys.forEach(pressed);
    }
  }

  engine.readDevices = read;
};
