// Measures how a match feels in a page, in the same way for rollback and lockstep. Run `probe` inside the page once a
// match has begun, for example with page.evaluate(probe, {seconds: 20}). What the numbers mean:
//
// - `latency`: from the key event to the first picture in which the fighter of this player has moved sideways, in
//   milliseconds. The time of a picture is the one that requestAnimationFrame passes on, so the way to the screen after
//   that is not in it. The fighter stands still before, and each press comes at a random time. `missed` counts the
//   presses without any movement within 2 seconds; they are not in `latency`.
// - `steps`: between two pictures that show a later frame of the match than the one before, in milliseconds. `jumps`
//   counts those in which the match has gone on by more than one frame, and `per` how many frames each.
// - `back`: how many frames the engine has played again for each new frame. One number for each frame of the match, so
//   those without a correction count as 0. Only in a rollback match.
//
// - `pictures`: how many of them the page has drawn in a second. Well below the rate of the screen, the other numbers
//   tell more about the page than about the line. The browser draws a tab behind another one less often.
export async function probe({seconds = 20, keys = true} = {}) {
  const wait = ms => new Promise(done => setTimeout(done, ms));
  const state = () => window.__lf2KateWeb.getState();
  const place = ({fighters, localSlot}) => fighters[localSlot]?.x;
  const press = (code, down) => document.body.dispatchEvent(new KeyboardEvent(down ? 'keydown' : 'keyup',
    {code, key: code.slice(3).toLowerCase(), keyCode: code.charCodeAt(3), bubbles: true}));
  const summary = values => {
    const sorted = [...values].sort((a, b) => a - b), at = part => sorted[Math.max(0, Math.ceil(part * sorted.length) - 1)];
    const mean = sorted.reduce((sum, value) => sum + value, 0) / sorted.length;
    const spread = Math.sqrt(sorted.reduce((sum, value) => sum + (value - mean) ** 2, 0) / sorted.length);
    const round = value => value === undefined || Number.isNaN(value) ? null : Math.round(value * 10) / 10;
    return {count: sorted.length, middle: round(at(.5)), most: round(at(.95)), max: round(at(1)), mean: round(mean), spread: round(spread)};
  };

  const latency = [], steps = [], per = [], back = [];
  let missed = 0, pictures = 0, running = true, last, pressed, before;
  const rollback = () => {
    const stats = state().online && window.Module.rollback?.phase?.() === 'running' ? window.Module.rollback.stats() : null;
    return stats?.totalResimFrames;
  };
  const look = time => {
    if (!running) return;
    requestAnimationFrame(look);
    pictures++;
    const now = state(), frame = now.onlineFrame;
    if (last && frame > last.frame) {
      steps.push(time - last.time);
      per.push(frame - last.frame);
      const again = rollback();
      if (again !== undefined && before !== undefined) back.push(again - before, ...Array(frame - last.frame - 1).fill(0));
      before = again;
    }
    if (!last || frame > last.frame) last = {frame, time};
    if (pressed && place(now) !== pressed.x) {
      latency.push(time - pressed.time);
      pressed = undefined;
    }
  };
  requestAnimationFrame(look); // After the loop of the page, so what it reads is what has just been drawn.

  const from = performance.now(), until = from + seconds * 1000;
  for (let turn = 0; keys && performance.now() < until; turn++) {
    const code = turn % 2 ? 'KeyA' : 'KeyD';
    pressed = {x: place(state()), time: performance.now()};
    press(code, true);
    for (const start = performance.now(); pressed && performance.now() - start < 2000;) await wait(4);
    if (pressed) missed++;
    pressed = undefined;
    press(code, false);
    await wait(500 + Math.random() * 200); // To stand still again, and to get out of step with the frames.
  }
  if (!keys) await wait(until - performance.now());
  running = false;
  pictures = Math.round(1000 * pictures / (performance.now() - from));
  const depths = {};
  for (const frames of back) depths[frames] = (depths[frames] ?? 0) + 1;
  return {pictures, latency: summary(latency), missed, steps: summary(steps), jumps: per.filter(n => n > 1).length,
    frames: per.reduce((sum, n) => sum + n, 0), ...(back.length && {back: summary(back), depths})};
}
