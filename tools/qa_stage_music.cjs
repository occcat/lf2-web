'use strict';

const assert = require('node:assert/strict');
const { open } = require('./qa_runtime.cjs');

const right = 'D'.charCodeAt(0);
const depthRoutes = [null, 'W'.charCodeAt(0), 'S'.charCodeAt(0)];
const attack = 'J'.charCodeAt(0);
const jump = 'K'.charCodeAt(0);
const f5 = 0x74;
const f9 = 0x78;
const sourceStage = 30;
const musicRoom = 31;
const afterMusicRoom = 32;
const skillRoom = 40;

function peek(Module) {
  return JSON.parse(Module.UTF8ToString(Module._lf2_web_get_state_json()));
}

function key(Module, vk, down) {
  if (Number.isInteger(vk)) Module._lf2_web_send_vk(vk, +down);
}

function tap(Module, vk) {
  key(Module, vk, true);
  key(Module, vk, false);
}

function enterMusicRoom(Module, seed, direction) {
  assert.equal(Module._lf2_qa_stage_start(52, sourceStage, 1, seed, 0, 0, 0), 1);
  tap(Module, f5);
  key(Module, right, true);
  key(Module, direction, true);
  let ticks = 0;
  let state = peek(Module);
  while (state.stageId === sourceStage && ticks < 8000) {
    Module._qa_ticks(20);
    ticks += 20;
    state = peek(Module);
  }
  key(Module, right, false);
  key(Module, direction, false);
  assert.equal(state.stageId, musicRoom, 'The no-jump route must reach the music room');
  return ticks;
}

function observeCycles(Module) {
  const cycles = [];
  for (let i = 0; i < 3; ++i) {
    Module._qa_ticks(1000);
    const state = peek(Module);
    assert.equal(state.stageId, musicRoom);
    assert.equal(state.stagePhase, 0);
    assert.equal(state.functionUses[3], 0);
    const bat = state.spawnedSample.find(actor => actor.id === 56 && actor.frame === 340);
    assert(bat && bat.hp > 0, 'The music room Bat must still be active in its repeating frame');
    const signs = state.spawnedSample.filter(actor => actor.id === 998 && actor.frame === 79);
    assert(signs.length > (cycles.at(-1)?.signs ?? 0), 'The sign object must recur');
    cycles.push({ ticks: (i + 1) * 1000, batHp: bat.hp, signs: signs.length });
  }
  return cycles;
}

// F9 only opens the exit. The player still walks out, jumps over the stones on the way, and
// presses a key after the last room of the chapter.
function exitUsingF9(Module) {
  tap(Module, f9);
  key(Module, right, true);
  const transitions = [];
  let state = peek(Module);
  let lastStage = state.stageId;
  for (let tick = 1; tick <= 4000 && state.stageId !== skillRoom; ++tick) {
    key(Module, attack, state.roundEnding && tick % 20 < 10);
    key(Module, jump, !state.roundEnding && tick % 60 < 4);
    Module._qa_ticks(1);
    state = peek(Module);
    if (state.stageId !== lastStage) {
      transitions.push({ from: lastStage, to: state.stageId, tick });
      lastStage = state.stageId;
    }
  }
  key(Module, attack, false);
  key(Module, jump, false);
  key(Module, right, false);
  assert.equal(state.functionUses[3], 1);
  assert.deepEqual(transitions.map(({from, to}) => [from, to]), [
    [musicRoom, afterMusicRoom], [afterMusicRoom, skillRoom],
  ]);
  return transitions;
}

async function main() {
  const { Module } = await open('ver3');
  for (let i = 0; i < depthRoutes.length; ++i) {
    const seed = i + 1;
    const entryTicks = enterMusicRoom(Module, seed, depthRoutes[i]);
    console.log(JSON.stringify({
      observation: 'music-room-loop', seed, entryTicks, cycles: observeCycles(Module),
    }));
    const assistedEntryTicks = enterMusicRoom(Module, seed, depthRoutes[i]);
    console.log(JSON.stringify({
      observation: 'f9-assisted-exit', seed, entryTicks: assistedEntryTicks,
      cycles: observeCycles(Module), transitions: exitUsingF9(Module),
    }));
  }
}

main().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
