// Wardrobe tests: event-only items (Christmas 2026) and the level schedule. Run: node --test ui/tests/
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';

const UI = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const XMAS = ['arbolnevado', 'tio', 'reno', 'gorronoel', 'diademareno', 'bufandacaramelo', 'lucecitas', 'orejerasblancas', 'orejerasrosas', 'muerdago', 'nevada'];

const plain = (x) => JSON.parse(JSON.stringify(x));
function wardrobe() {
  const store = new Map();
  const ctx = { console, localStorage: { getItem: (k) => (store.has(k) ? store.get(k) : null), setItem: (k, v) => store.set(k, String(v)) } };
  ctx.window = ctx;
  vm.createContext(ctx);
  vm.runInContext(fs.readFileSync(path.join(UI, 'wardrobe.js'), 'utf8'), ctx, { filename: 'wardrobe.js' });
  return ctx.window.Wardrobe;
}

test('event items exist, are level 0 and carry the event', () => {
  const W = wardrobe();
  assert.deepEqual(plain(W.eventItems('navidad').map((i) => i.id)), XMAS);
  for (const i of W.eventItems('navidad')) {
    assert.equal(i.level, 0);
    assert.equal(i.event.id, 'navidad');
    assert.equal(i.event.year, 2026);
    assert.ok(i.event.xp > 0 && i.event.xp <= 300);
  }
  assert.deepEqual(plain(W.eventItems('otro')), []);
});

test('unlocked() lists event items only for an owned year', () => {
  const W = wardrobe();
  const has = (lv) => W.unlocked(lv).filter((id) => XMAS.includes(id));
  assert.deepEqual(plain(has(99)), []);
  W.setEventYears('navidad', [2025]);
  assert.deepEqual(plain(has(99)), []);
  W.setEventYears('navidad', [2026]);
  assert.deepEqual(plain(has(1)), XMAS); // independent of level
  W.setEventYears('navidad', []);
  assert.deepEqual(plain(has(99)), []);
});

test('event items unlock one by one with the event XP; costumes only at 300', () => {
  const W = wardrobe();
  const has = () => plain(W.unlocked(1).filter((id) => XMAS.includes(id))).sort();
  W.setEventYears('navidad', []);
  W.setEventXp('navidad', { 2026: 29 });
  assert.deepEqual(has(), []);
  W.setEventXp('navidad', { 2026: 30 });
  assert.deepEqual(has(), ['gorronoel']);
  W.setEventXp('navidad', { 2026: 299 });
  assert.deepEqual(has(), ['bufandacaramelo', 'diademareno', 'gorronoel', 'lucecitas', 'muerdago', 'nevada', 'orejerasblancas', 'orejerasrosas']);
  W.setEventXp('navidad', { 2026: 300 });
  assert.deepEqual(has(), [...XMAS].sort());
  W.setEventXp('navidad', { 2025: 999 }); // another year's XP does not count
  assert.deepEqual(has(), []);
});

test('event items never enter the level schedule', () => {
  const W = wardrobe();
  for (let lv = 0; lv <= 60; lv++) assert.ok(!W.itemsAt(lv).some((id) => XMAS.includes(id)), `level ${lv}`);
  assert.ok(!W.REWARD_LEVELS.includes(0));
  assert.ok(!W.newRewardsFor(99).some((id) => XMAS.includes(id)));
  assert.equal(W.nextReward(50), null);
  assert.deepEqual(plain(W.itemsAt(2)), ['tirita']); // existing levels unchanged
  assert.deepEqual(plain(W.itemsAt(45)), ['dino']);
  assert.equal(W.ITEMS.find((i) => i.id === 'aureola').level, 47);
  W.grandfather(50); // legacy unlocks must not list event items either
  assert.ok(!W.unlocked(1).some((id) => XMAS.includes(id)));
});

test('clothing rules for the Christmas items', () => {
  const W = wardrobe();
  const wear = (cur, id) => W.wear(cur, id).acc;
  assert.deepEqual(plain(wear(['bufandacaramelo'], 'lucecitas')), ['lucecitas']); // same neck slot
  assert.deepEqual(plain(wear(['bufanda'], 'lucecitas')), ['lucecitas']);
  assert.deepEqual(plain(wear(['musculitos'], 'bufandacaramelo')), ['bufandacaramelo']);
  assert.deepEqual(plain(wear(['orejerasblancas'], 'orejerasrosas')), ['orejerasrosas']);
  assert.deepEqual(plain(wear(['aureola'], 'muerdago')), ['muerdago']); // replaces the halo
  assert.deepEqual(plain(wear(['muerdago'], 'nevada')), ['nevada']);
  assert.deepEqual(plain(wear(['gorrito', 'tupe'], 'gorronoel')), ['gorronoel']); // hat + hairstyle off
  assert.deepEqual(plain(wear(['gorronoel'], 'diademareno')), ['diademareno']);
  assert.deepEqual(plain(wear(['gorronoel', 'orejerasblancas', 'bufandacaramelo'], 'nevada')), ['gorronoel', 'orejerasblancas', 'bufandacaramelo', 'nevada']);
  // costume: takes off every external accessory, keeps face items and the aura
  assert.deepEqual(plain(wear(['gorronoel', 'bufandacaramelo', 'orejerasblancas', 'gafas', 'nevada'], 'reno').sort()), ['gafas', 'nevada', 'reno']);
  assert.deepEqual(plain(wear(['dino'], 'tio')), ['tio']);
  assert.deepEqual(plain(wear(['arbolnevado'], 'lucecitas')), ['lucecitas']);
});
