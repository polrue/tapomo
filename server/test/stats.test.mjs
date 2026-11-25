import { test } from 'node:test';
import assert from 'node:assert/strict';
import { call, makeEnv, runCron, stats, thisWeek, lastWeek, uuid } from './helpers.mjs';
import { shiftWeek } from '../src/week.js';

test('POST /v1/stats stores one row per install and week (upsert)', async () => {
  const env = makeEnv();
  const s = stats({ install_id: uuid().toUpperCase() });
  assert.equal((await call(env, 'POST', '/v1/stats', { body: s })).status, 204);
  assert.equal((await call(env, 'POST', '/v1/stats', { body: { ...s, avg_wpm: 50, lang: 'en' } })).status, 204);
  assert.equal((await call(env, 'POST', '/v1/stats', { body: { ...s, week: lastWeek() } })).status, 204);
  const rows = env.DB.rows('SELECT * FROM weekly_stats ORDER BY week DESC');
  assert.equal(rows.length, 2);
  assert.equal(rows[0].install_id, s.install_id.toLowerCase());
  assert.equal(rows[0].avg_wpm, 50);
  assert.equal(rows[0].lang, 'en');
  assert.deepEqual(Object.keys(rows[0]).sort(), ['accuracy', 'active_min', 'avg_wpm', 'install_id', 'lang', 'peak_wpm', 'week']);
});

test('POST /v1/stats validates every field and plausibility', async () => {
  const env = makeEnv();
  const cases = [
    [{ install_id: 'not-a-uuid' }, 'invalid_install_id'],
    [{ install_id: '6ba7b810-9dad-11d1-80b4-00c04fd430c8' }, 'invalid_install_id'], // v1, not v4
    [{ week: '2026-42' }, 'invalid_week'],
    [{ week: '2025-W53' }, 'invalid_week'],
    [{ week: shiftWeek(thisWeek(), -3) }, 'week_not_writable'],
    [{ week: shiftWeek(thisWeek(), 2) }, 'week_not_writable'],
    [{ lang: 'fr' }, 'invalid_lang'],
    [{ avg_wpm: '40' }, 'invalid_avg_wpm'],
    [{ accuracy: null }, 'invalid_accuracy'],
    [{ active_min: 10.5 }, 'invalid_active_min'],
    [{ email: 'a@b.c' }, 'unknown_field:email'],
  ];
  for (const [patch, error] of cases) {
    const res = await call(env, 'POST', '/v1/stats', { body: stats(patch) });
    assert.equal(res.status, 400, JSON.stringify(patch));
    assert.deepEqual(res.json, { error }, JSON.stringify(patch));
  }
  const missing = stats();
  delete missing.accuracy;
  assert.deepEqual((await call(env, 'POST', '/v1/stats', { body: missing })).json, { error: 'missing_field:accuracy' });
  assert.equal((await call(env, 'POST', '/v1/stats', { body: [] })).status, 400);
  assert.equal((await call(env, 'POST', '/v1/stats', { raw: '{nope', headers: { 'Content-Type': 'application/json' } })).status, 400);
  assert.equal((await call(env, 'POST', '/v1/stats', { raw: JSON.stringify(stats()), headers: { 'Content-Type': 'text/plain' } })).status, 415);
  const big = await call(env, 'POST', '/v1/stats', { raw: JSON.stringify({ ...stats(), pad: 'x'.repeat(3000) }), headers: { 'Content-Type': 'application/json' } });
  assert.equal(big.status, 413);
  // Boundaries are accepted (last week is complete, so its whole 10 080 minutes would be allowed by elapsed time,
  // but 16 h/day caps it at 6 720).
  assert.equal((await call(env, 'POST', '/v1/stats', { body: stats({ week: lastWeek(), avg_wpm: 200, peak_wpm: 250, accuracy: 1, active_min: 7 * 960 }) })).status, 204);
  assert.equal((await call(env, 'POST', '/v1/stats', { body: stats({ avg_wpm: 0, peak_wpm: 0, accuracy: 0, active_min: 0 }) })).status, 204);
  assert.equal(env.DB.rows('SELECT COUNT(*) AS n FROM weekly_stats')[0].n, 2);
});

test('POST /v1/stats rejects implausible numbers with 422 and a code', async () => {
  const env = makeEnv();
  const w = lastWeek(); // a complete week: only the absolute caps matter here
  for (const [patch, error] of [
    [{ avg_wpm: 201, peak_wpm: 250 }, 'implausible_avg_wpm'],
    [{ avg_wpm: -1 }, 'implausible_avg_wpm'],
    [{ peak_wpm: 251 }, 'implausible_peak_wpm'],
    [{ avg_wpm: 90, peak_wpm: 80 }, 'implausible_avg_wpm'],
    [{ accuracy: 1.01 }, 'implausible_accuracy'],
    [{ active_min: 7 * 24 * 60 + 1 }, 'implausible_active_min'],
    [{ active_min: 7 * 960 + 1 }, 'implausible_active_min'], // more than 16 h a day
  ]) {
    const res = await call(env, 'POST', '/v1/stats', { body: stats({ week: w, ...patch }) });
    assert.equal(res.status, 422, JSON.stringify(patch));
    assert.deepEqual(res.json, { error }, JSON.stringify(patch));
  }
  assert.equal(env.DB.rows('SELECT COUNT(*) AS n FROM weekly_stats')[0].n, 0);
});

test('POST /v1/stats: active minutes cannot exceed the time elapsed in the week', async () => {
  const env = makeEnv();
  // Monday 2026-11-02 (ISO week 2026-W45), 11:00 UTC. From the earliest time zone (UTC+14) the
  // week began Sunday 10:00 UTC, so 25 h have gone by and two days have started (cap 1 500 min + 15 skew).
  const week = '2026-W45';
  const monday10 = Date.UTC(2026, 10, 2, 11, 0);
  const real = Date.now;
  Date.now = () => monday10;
  try {
    const elapsed = 25 * 60 + 15; // minutes since Sunday 10:00 UTC, plus the 15 min skew margin
    const post = (extra) => call(env, 'POST', '/v1/stats', { body: stats({ week, ...extra }) });
    const id = uuid();
    assert.equal((await post({ install_id: id, active_min: elapsed })).status, 204);
    const res = await post({ install_id: uuid(), active_min: elapsed + 1 });
    assert.equal(res.status, 422);
    assert.deepEqual(res.json, { error: 'implausible_active_min' });
  } finally {
    Date.now = real;
  }
});

test('POST /v1/stats: a lower active_min total is accepted but the stored higher one is kept; other fields update', async () => {
  const env = makeEnv();
  const s = stats({ active_min: 300, avg_wpm: 50, peak_wpm: 90 });
  assert.equal((await call(env, 'POST', '/v1/stats', { body: s })).status, 204);
  assert.equal((await call(env, 'POST', '/v1/stats', { body: { ...s, active_min: 299 } })).status, 204);
  assert.equal(env.DB.rows('SELECT active_min FROM weekly_stats WHERE install_id = ? AND week = ?', s.install_id, s.week)[0].active_min, 300);
  assert.equal((await call(env, 'POST', '/v1/stats', { body: { ...s, active_min: 300, avg_wpm: 45, accuracy: 0.9 } })).status, 204);
  assert.equal((await call(env, 'POST', '/v1/stats', { body: { ...s, active_min: 340 } })).status, 204);
  // Another week or another install starts fresh.
  assert.equal((await call(env, 'POST', '/v1/stats', { body: { ...s, week: lastWeek(), active_min: 10 } })).status, 204);
  assert.equal((await call(env, 'POST', '/v1/stats', { body: stats({ active_min: 10 }) })).status, 204);
  assert.equal(env.DB.rows('SELECT active_min FROM weekly_stats WHERE install_id = ? AND week = ?', s.install_id, s.week)[0].active_min, 340);
});

test('GET /v1/stats/percentile needs a sample of 30 and answers from the hourly histogram', async () => {
  const env = makeEnv();
  const week = thisWeek();
  for (let i = 0; i < 29; i++) {
    await call(env, 'POST', '/v1/stats', { body: stats({ avg_wpm: 10 + i, peak_wpm: 100 }) });
  }
  await runCron(env);
  const q = (avg, lang = 'es', w = week) => call(env, 'GET', `/v1/stats/percentile?lang=${lang}&week=${w}&avg_wpm=${avg}`);

  let res = await q(30);
  assert.equal(res.status, 200);
  assert.deepEqual(res.json, { percent: null });

  for (let i = 29; i < 40; i++) {
    await call(env, 'POST', '/v1/stats', { body: stats({ avg_wpm: 10 + i, peak_wpm: 100 }) });
  }
  assert.deepEqual((await q(30)).json, { percent: null }, 'not visible before the cron rebuilds the histogram');
  await runCron(env);

  assert.deepEqual((await q(30)).json, { percent: 50, sample: 40 }); // 20 of 40 below 30 wpm
  assert.deepEqual((await q(30.9)).json, { percent: 50, sample: 40 }); // whole-wpm buckets, rounded down
  assert.deepEqual((await q(5)).json, { percent: 0, sample: 40 });
  assert.deepEqual((await q(250)).json, { percent: 100, sample: 40 });
  assert.deepEqual((await q(30, 'en')).json, { percent: null });
  assert.deepEqual((await q(30, 'es', lastWeek())).json, { percent: null });
  // Asking never stores anything.
  assert.equal(env.DB.rows('SELECT COUNT(*) AS n FROM weekly_stats')[0].n, 40);
});

test('GET /v1/stats/percentile validates its query', async () => {
  const env = makeEnv();
  const w = thisWeek();
  for (const qs of [
    `lang=fr&week=${w}&avg_wpm=30`,
    `week=${w}&avg_wpm=30`,
    `lang=es&week=nope&avg_wpm=30`,
    `lang=es&avg_wpm=30`,
    `lang=es&week=${w}&avg_wpm=abc`,
    `lang=es&week=${w}&avg_wpm=-3`,
    `lang=es&week=${w}&avg_wpm=251`, // above the lenient lookup cap (the submit cap is lower)
    `lang=es&week=${w}`,
  ]) {
    assert.equal((await call(env, 'GET', `/v1/stats/percentile?${qs}`)).status, 400, qs);
  }
});

test('DELETE /v1/stats/:install_id removes every row of that install only', async () => {
  const env = makeEnv();
  const mine = uuid();
  const other = uuid();
  await call(env, 'POST', '/v1/stats', { body: stats({ install_id: mine }) });
  await call(env, 'POST', '/v1/stats', { body: stats({ install_id: mine, week: lastWeek() }) });
  await call(env, 'POST', '/v1/stats', { body: stats({ install_id: other }) });
  const res = await call(env, 'DELETE', `/v1/stats/${mine.toUpperCase()}`);
  assert.equal(res.status, 204);
  assert.equal(res.json, null);
  const rows = env.DB.rows('SELECT install_id FROM weekly_stats');
  assert.deepEqual(rows.map((r) => r.install_id), [other]);
  // Idempotent, and validated.
  assert.equal((await call(env, 'DELETE', `/v1/stats/${mine}`)).status, 204);
  assert.equal((await call(env, 'DELETE', '/v1/stats/123')).status, 400);
});
