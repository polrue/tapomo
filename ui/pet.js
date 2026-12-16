// Floating Tapomo. Reacts to events from the Rust side; it never sees which key was
// pressed, only its class (char/space/enter/delete/word_delete/nav), and receives nothing
// at all while a password field has focus.
//
// The window is click-through except over Tapomo's body (Rust compares the cursor with the
// rectangle reported by `reportHit`). Dragging is manual: this page only says "grab / move /
// release"; Rust reads the cursor and moves the window, so no window API is exposed here.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const SLEEP_AFTER_MS = 3 * 60 * 1000;
const OOPS_MS = 900;
const BAR_MAX = 130;
const TIP_MS = 4500;
const CLICK_MS = 350; // a press shorter than this that barely moves is a click
const CLICK_PX = 4;
const DBLCLICK_MS = 250; // a second click within this opens the main window instead of showing a tip
const HINT_MS = 3500;
const UPDATE_FIRST_IDLE_MS = 20000; // with an update waiting, the first click after this long without clicks talks about it
const UPDATE_BUBBLE_MS = 9000; // how long «¡Me he actualizado!» waits for a click
const RECORD_JUMP_MS = 900; // length of the new-record jump; the crown appears right after it
// When typing stops the bar eases down to 0 (exponential, tau 2.5 s, ~8 s in all), and the
// zone, colour, face and effects follow the falling value.
const DECAY_TAU = 2.5;
const BLEND_TAU = 0.15;
// Supermochi (>= 108 %) is a power-up: once in, Tapomo stays in it for at least SUPER_MIN_MS even if
// the pace drops, and shrugs off backspaces meanwhile (no "oops", the crown stays). Only the pet's
// reaction: the stats (streak without deleting, etc.) stay honest. It ends when typing stops.
const SUPER_MIN_MS = 35000;

const $ = (id) => document.getElementById(id);
const pet = $('pet');
const svg = $('mascot');

const state = {
  paused: false,
  asleep: false,
  lastKeyAt: Date.now(),
  zone: null,
  streak: { current: 0, best: 0 },
  oopsUntil: 0,
  oopsSize: 1, // 1-3: how big the last "oops" was (characters fixed)
  superSince: 0, // when Supermochi started (0 = off)
  crownHoldUntil: 0, // the crown waits for the new-record jump to finish
  // Live value shown (percent of the personal reference) and how it moves.
  display: 0,
  target: 0,
  mode: 'idle', // idle | live | decay
  decayFrom: 0,
  calibrating: null,
};
let bubbleTimer = null;
let oopsTimer = null;

// ------------------------------------------------------------------ face

/** Picks the face from sleep state, the "oops" flash and the streak (current / all-time best). */
function renderFace() {
  if (PetUpdate.busy) return; // the «after update» animation owns the face
  const sleeping = state.asleep || state.paused;
  Mascot.setSleeping(svg, sleeping);
  Mascot.setZone(svg, state.zone);
  if (sleeping) {
    Mascot.setCrown(svg, false);
    return Mascot.setFace(svg, { eyes: 'closed', mouth: 'small' });
  }
  // Supermochi keeps its own face, and the crown (if any) stays on even if a backspace reset the streak.
  if (state.zone === 'super') return Mascot.setFace(svg, { eyes: 'sparkle', mouth: 'open', cheeks: true });
  if (Date.now() < state.oopsUntil) {
    if (state.oopsSize === 3) return Mascot.setFace(svg, { eyes: 'wide', mouth: 'o', brows: true, cheeks: true });
    if (state.oopsSize === 2) return Mascot.setFace(svg, { eyes: 'wide', mouth: 'wavy', brows: true });
    return Mascot.setFace(svg, { eyes: 'dots', mouth: 'wavy' });
  }
  const level = faceLevel();
  Mascot.setCrown(svg, level === 5);
  if (level === 0) Mascot.setFace(svg, { eyes: 'round', mouth: 'smile' });
  else if (level === 1) Mascot.setFace(svg, { eyes: 'round', mouth: 'big' });
  else if (level === 2) Mascot.setFace(svg, { eyes: 'sparkle', mouth: 'big' });
  else if (level === 3) Mascot.setFace(svg, { eyes: 'sparkle', mouth: 'open', cheeks: true });
  else if (level === 4) Mascot.setFace(svg, { eyes: 'wide', mouth: 'o', brows: true, tense: true });
  else Mascot.setFace(svg, { eyes: 'star', mouth: 'open', cheeks: true });
}

/**
 * 0-5 from the streak (current / all-time best); while the value decays the face calms down with it.
 *   0 <25 %  1 25-50 %  2 50-75 %  3 75-90 %  4 90-<100 % ("don't lose it!")  5 >=100 % (extending the record: crown).
 * With no record yet (best 0) the absolute streak decides, capped at 2: 0-30, 30-80, 80+ characters.
 */
function faceLevel() {
  const { current, best } = state.streak;
  const calm = state.mode === 'decay' && state.decayFrom > 0 ? Math.min(1, state.display / state.decayFrom) : 1;
  if (!(best > 0)) {
    const c = current * calm;
    return c < 30 ? 0 : c < 80 ? 1 : 2;
  }
  const ratio = (current / best) * calm;
  if (ratio >= 1) return Date.now() < state.crownHoldUntil ? 4 : 5; // the record jump plays first
  return ratio < 0.25 ? 0 : ratio < 0.5 ? 1 : ratio < 0.75 ? 2 : ratio < 0.9 ? 3 : 4;
}

function say(key, ms, big = false) {
  sayText(t(key), ms, big);
}

function sayText(text, ms, big = false, tip = false) {
  if (PetUpdate.waiting) return; // a stone doesn't talk
  const el = $('bubble');
  clearTimeout(bubbleTimer);
  el.textContent = text;
  el.classList.toggle('big', big);
  el.classList.toggle('tip', tip);
  el.classList.remove('up-hi');
  el.hidden = false;
  // Restart the pop animation so the newest bubble always "arrives".
  el.style.animation = 'none';
  void el.offsetWidth;
  el.style.animation = '';
  bubbleTimer = setTimeout(() => (el.hidden = true), ms);
}

// --------------------------------------------------------------- handlers

/**
 * A shortcut was used: a small nod and its kind's icon floats up from Tapomo's head and fades. Only the
 * kind is known (never which shortcut). At most one every 700 ms, so a burst of Alt+Tab stays calm.
 */
const SHORTCUT_ICON = { clipboard: '📋', undo: '↩️', save: '💾', windows: '🪟', other: '⚡' };
let lastShortcutAt = 0;
function onShortcut(kind) {
  state.lastKeyAt = Date.now();
  if (state.paused || state.asleep || PetUpdate.waiting || Date.now() - lastShortcutAt < 700) return;
  lastShortcutAt = Date.now();
  Mascot.squish(svg);
  if (Mascot.reduced()) return;
  const el = document.createElement('span');
  el.className = 'sc-pop';
  el.setAttribute('aria-hidden', 'true');
  el.textContent = SHORTCUT_ICON[kind] || SHORTCUT_ICON.other;
  el.style.setProperty('--dx', `${Math.round((Math.random() - 0.5) * 36)}px`);
  $('stage').append(el);
  el.addEventListener('animationend', () => el.remove());
}

// Reactions to deleting. The stats stay strict (any delete resets the streak, in the core engine); the pet
// only complains about a typo caught on the fly, and only if it cost a long streak. Anything else is
// reviewing or rewording, which is not a mistake. Only key classes are known here, never keys.
const TYPO_MS = 1500; // a delete this soon after the last typed character is a typo being fixed
const TYPO_MAX_DELETES = 3; // a longer run of deletes is rewording
const OOPS_MIN_STREAK = 10; // the streak (characters, about two words) that must be lost for "¡ups!"
// The burst pause (settings `pause_ms`, 2000 ms by default) is not sent to this window; a delete after
// this long without typing counts as reviewing.
const REVIEW_PAUSE_MS = 2000;
const REVIEW_END_CHARS = 10; // normal typing for this many characters ends review mode
const REVIEW_IDLE_MS = 6000; // ...or this long without any key
let lastTypedAt = 0; // last char/space/enter
let delRun = null; // { n, streakBefore, typo, lastAt } while a run of deletes is going on
let review = false;
let reviewChars = 0;
let reviewTimer = null;

function setReview(on) {
  if (review === on) return;
  review = on;
  if (typeof Mascot.review === 'function') Mascot.review(svg, on);
}

/** Reviewing (navigating, or deleting after a pause): no complaints until typing carries on for a while. */
function touchReview() {
  setReview(true);
  reviewChars = 0;
  clearTimeout(reviewTimer);
  reviewTimer = setTimeout(() => setReview(false), REVIEW_IDLE_MS);
}

function onKey(cls) {
  const now = Date.now();
  state.lastKeyAt = now;
  if (PetUpdate.waiting) {
    // Still stone after an update: each key cracks it a bit more (10 keys or 3 clicks break it).
    PetUpdate.hit('key');
    return;
  }
  if (state.asleep) {
    state.asleep = false;
    if (!state.paused) {
      renderFace();
      Mascot.wake(svg);
      say('pet.hi', 1000);
    }
  }
  if (state.paused) return;
  if (cls === 'nav') {
    // Arrows, Home, End, PgUp/PgDn: the user is moving around the text, so what follows is review.
    delRun = null;
    touchReview();
    return;
  }
  Mascot.keyTick(svg);
  PetNotice.typing(); // the parcel (if any) is put down while typing
  const isDelete = cls === 'delete' || cls === 'word_delete';
  if (isDelete && state.zone === 'super') {
    Mascot.superAbsorb(svg); // shielded: no "oops", no tilt, the crown stays
    trace('delete: Supermochi shield');
    return;
  }
  if (isDelete) {
    const streakBefore = state.streak.current;
    if (!delRun || now - delRun.lastAt > REVIEW_PAUSE_MS) {
      const sincePause = lastTypedAt ? now - lastTypedAt : Infinity;
      // After a pause (or any time while reviewing) a delete is review, not a slip of the fingers.
      // (The very first delete since Tapomo started has nothing to compare with: neither review nor typo.)
      if ((lastTypedAt && sincePause >= REVIEW_PAUSE_MS) || review) touchReview();
      delRun = { n: 0, streakBefore, typo: !review && sincePause <= TYPO_MS, lastAt: now };
    }
    delRun.n += cls === 'word_delete' ? TYPO_MAX_DELETES + 1 : 1; // Ctrl+Backspace is always rewording
    delRun.lastAt = now;
    if (review) touchReview(); // keep the review going while deleting
    // A typo fixed on the fly: Tapomo reacts right away, a bit more with each character (up to three; a longer
    // run is rewording and gets nothing more).
    const oops = delRun.typo && delRun.n <= TYPO_MAX_DELETES && delRun.streakBefore >= OOPS_MIN_STREAK;
    trace(`delete n=${delRun.n} streak=${delRun.streakBefore} typo=${delRun.typo} review=${review} -> ${oops ? `oops${delRun.n}` : 'quiet'}`);
    if (oops) oopsReaction(delRun.n, now);
    // The streak stat is already broken; the face just recalculates (the crown, if any, only flies off on a real "oops").
    state.streak = { ...state.streak, current: 0 };
  } else {
    delRun = null;
    lastTypedAt = now;
    if (review && ++reviewChars >= REVIEW_END_CHARS) {
      clearTimeout(reviewTimer);
      setReview(false);
    } else if (review) {
      clearTimeout(reviewTimer);
      reviewTimer = setTimeout(() => setReview(false), REVIEW_IDLE_MS);
    }
  }
  renderFace();
}

/** «¡ups!», «¡uy, uy!», «¡ay, ay, ay!»: one more character to fix, a bigger (still comic) fuss. */
function oopsReaction(size, now) {
  const ms = OOPS_MS + (size - 1) * 350;
  if (size === 1) Mascot.crownFlyOff(svg);
  say(size === 1 ? 'pet.oops' : `pet.oops${size}`, ms);
  Mascot.tilt(svg, size);
  state.oopsSize = size;
  state.oopsUntil = now + ms;
  clearTimeout(oopsTimer);
  oopsTimer = setTimeout(renderFace, ms + 20);
}

/** One line in Tapomo's log about what the pet decided (key classes and counts only, never a key). */
function trace(line) {
  invoke('pet_trace', { line }).catch(() => {});
}

// Same thresholds as `Zone::of` in tapomo-core.
const zoneOfPct = (p) =>
  p >= 108 ? 'super' : p >= 95 ? 'beating' : p >= 80 ? 'fire' : p >= 60 ? 'good' : p >= 40 ? 'rhythm' : 'warming';

/**
 * Supermochi explains itself: the first time ever with a longer line (what it means and the 35 s
 * shield), afterwards with how far above the usual pace you are.
 */
function announceSuper() {
  let first = false;
  try { first = !localStorage.getItem('tapomo.super.explained'); localStorage.setItem('tapomo.super.explained', '1'); } catch (_) { /* optional */ }
  lastZoneSaidAt = Date.now();
  // The real pace right now (the displayed value is still easing up to it).
  const p = Math.round(Math.max(state.target || 0, state.display));
  if (first) {
    // Two short bubbles instead of a long one that would cover Tapomo's face.
    sayText(t('pet.super.first'), 2600);
    setTimeout(() => { if (state.superSince) sayText(t('pet.super.first2'), 3200, false, true); }, 2550);
  } else sayText(t('pet.super', { p }), 2800);
}

/** Going UP a zone gets a short line ("¡Buen ritmo!"), at most one every 8 s so it never chatters. */
const ZONE_SAY_GAP_MS = 8000;
let lastZoneSaidAt = 0;
function announceZone(zone) {
  if (!['rhythm', 'good', 'fire', 'beating'].includes(zone)) return;
  if (Date.now() - lastZoneSaidAt < ZONE_SAY_GAP_MS) return;
  lastZoneSaidAt = Date.now();
  say(`pet.zone.${zone}`, 1800);
}

/** Zone shown by the pet: the pace zone, except that Supermochi holds for at least SUPER_MIN_MS. */
function petZone(paceZone) {
  if (!paceZone || state.asleep || state.paused) {
    state.superSince = 0;
    return paceZone;
  }
  const now = Date.now();
  if (paceZone === 'super') {
    if (!state.superSince) {
      state.superSince = now;
      announceSuper();
    }
    return 'super';
  }
  if (state.superSince && now - state.superSince < SUPER_MIN_MS) return 'super';
  state.superSince = 0;
  return paceZone;
}
let rafId = 0;
let lastFrame = 0;
let lastSig = '';

function onLive(p) {
  state.streak = p.streak || state.streak;
  state.calibrating = p.wpm != null && p.percent == null ? p.calibrating || null : null;
  if (p.wpm != null && p.percent != null) {
    state.target = Math.max(0, p.percent);
    if (state.mode !== 'live') state.mode = 'live';
  } else if (p.wpm != null) {
    // Calibrating: no percentage to show, progress is drawn as stripes.
    state.mode = 'idle';
    state.display = 0;
  } else if (state.mode === 'live' || (state.mode === 'idle' && state.display > 0)) {
    state.mode = 'decay';
    state.decayFrom = Math.max(1, state.display);
  }
  paintBar();
  ensureFrames();
}

function ensureFrames() {
  if (!rafId && state.mode !== 'idle') {
    lastFrame = performance.now();
    rafId = requestAnimationFrame(frame);
  }
}

function frame(now) {
  rafId = 0;
  const dt = Math.min(0.1, Math.max(0.001, (now - lastFrame) / 1000));
  lastFrame = now;
  const calm = Mascot.reduced();
  if (state.mode === 'live') {
    state.display += (state.target - state.display) * (1 - Math.exp(-dt / BLEND_TAU));
    if (Math.abs(state.target - state.display) < 0.05) {
      state.display = state.target;
      paintBar();
      return; // settled: the next live event wakes the loop again
    }
  } else if (state.mode === 'decay') {
    state.display *= Math.exp(-dt / (calm ? 0.5 : DECAY_TAU));
    if (state.display < 4) {
      state.display = 0;
      state.mode = 'idle';
    }
  }
  paintBar();
  if (state.mode !== 'idle') rafId = requestAnimationFrame(frame);
}

/** Draws the mini bar, zone and face from the value currently displayed. */
function paintBar() {
  const bar = $('livebar');
  // The next zone's threshold, as a mark on the bar (none in Supermochi or while idle).
  const NEXT_AT = { warming: 40, rhythm: 60, good: 80, fire: 95, beating: 108 };
  const next = NEXT_AT[state.zone];
  if (next) bar.style.setProperty('--next', `${((next / BAR_MAX) * 100).toFixed(2)}%`);
  else bar.style.removeProperty('--next');
  const cal = state.calibrating;
  const active = state.display > 0 && !state.paused;
  state.zone = petZone(active ? zoneOfPct(state.display) : null);
  pet.dataset.zone = state.zone || 'idle';
  const show = !state.paused && (active || !!cal);
  bar.hidden = !show;
  bar.classList.toggle('calibrating', !!cal);
  if (show) {
    const pct = cal ? (cal.have / Math.max(1, cal.need)) * 100 : (Math.min(BAR_MAX, state.display) / BAR_MAX) * 100;
    $('livefill').style.width = `${Math.max(cal ? 6 : 0, Math.min(100, pct)).toFixed(2)}%`;
  }
  const level = faceLevel();
  const zr = ZONE_RANK[state.zone] ?? -1;
  // Positive change only (level or zone going up) earns a burst, sized by importance; the biggest wins.
  const rank = Math.max(level > prevLevel ? LEVEL_BURST[level] : 0, zr > prevZoneRank ? ZONE_BURST[zr] : 0);
  if (zr > prevZoneRank && prevZoneRank >= 0 && !state.asleep && !state.paused) announceZone(state.zone);
  prevLevel = level;
  prevZoneRank = zr;
  if (rank && !state.asleep && !state.paused) celebrate(rank);
  const sig = `${state.zone}|${state.asleep}|${state.paused}|${level}`;
  if (sig !== lastSig) {
    lastSig = sig;
    renderFace();
  }
}

// Star bursts on upgrades: 1 small (4-5 tiny stars), 2 medium, 3 full. At most one per BURST_GAP_MS.
const ZONE_RANK = { warming: 0, rhythm: 1, good: 2, fire: 3, beating: 4, super: 5 };
const ZONE_BURST = [0, 0, 1, 2, 3, 3]; // rhythm earns nothing yet: it sits right next to warming
const LEVEL_BURST = [0, 1, 1, 2, 2, 3]; // by face level 0-5 (levels 1-2 small, 3-4 medium, 5 full)
const BURST_GAP_MS = 1500;
const BURSTS = [null, [5, 0.45], [7, 0.75], [10, 1]];
let prevLevel = 0;
let prevZoneRank = -1;
let lastBurstAt = 0;
function celebrate(rank, force = false) {
  const now = Date.now();
  if (!force && now - lastBurstAt < BURST_GAP_MS) return;
  lastBurstAt = now;
  Mascot.burstStars(svg, ...BURSTS[rank]);
}

function onRecord() {
  if (state.paused || state.asleep) return;
  if (!svg.__crown) {
    state.crownHoldUntil = Date.now() + RECORD_JUMP_MS;
    setTimeout(paintBar, RECORD_JUMP_MS + 20);
  }
  lastBurstAt = Date.now(); // the jump throws its own full burst
  Mascot.jump(svg, { big: true });
  say('pet.record', 2200, true);
}

/** A speed record: the absolute one jumps like a streak record; the weekly one is a small hop. */
function onPeakRecord(p) {
  if (state.paused || state.asleep) return;
  if (p && p.all_time) {
    lastBurstAt = Date.now();
    Mascot.jump(svg, { big: true });
    say('pet.peak_record', 2200, true);
  } else {
    Mascot.jump(svg);
    say('pet.week_record', 2200, false);
  }
}

/** Today's goal reached: a hop, a full burst (even if a smaller one was just thrown) and a big bubble. */
function onGoal() {
  if (state.paused || state.asleep) return;
  const wait = BURST_GAP_MS - (Date.now() - lastBurstAt);
  if (wait > 0) setTimeout(() => celebrate(3, true), wait); // respects the gap between bursts
  else celebrate(3);
  Mascot.jump(svg, { big: false });
  say('goal.done', 3500, true);
}

function goToSleep() {
  if (state.asleep || state.paused || PetUpdate.busy) return;
  state.asleep = true;
  state.mode = 'idle';
  state.display = 0;
  paintBar();
  renderFace();
}

/** What Tapomo wears: the saved look, limited to what the current level has unlocked. */
async function applyLook(settings) {
  const [xp, supporter] = await Promise.all([invoke('get_xp'), invoke('get_supporter').catch(() => false), Events.load()]);
  if (Wardrobe.setSupporter) Wardrobe.setSupporter(supporter);
  if (Wardrobe.grandfather) Wardrobe.grandfather(xp.level);
  const open = new Set(Wardrobe.unlocked(xp.level));
  Wardrobe.set({
    skin: open.has(settings.skin) ? settings.skin : 'clasico',
    acc: (settings.accessories || []).filter((a) => open.has(a)),
    style: settings.wear_style === 'subtle' ? 'subtle' : 'bold',
    hair: settings.hair_color || 'castano',
  });
}

/** A burst discarded as keyboard mashing: no scolding, a laugh. */
function onMash() {
  if (state.paused || PetUpdate.waiting) return;
  Mascot.setFace(svg, { eyes: 'closed', mouth: 'big', cheeks: true });
  Mascot.tilt(svg);
  say('pet.mash', 2600);
  setTimeout(renderFace, 1400);
}

/** A suggested shortcut used for the first time, or one just mastered. */
function onShortcutLearnt(u) {
  if (state.paused || state.asleep) return;
  Mascot.jump(svg, { big: false });
  say(u.tip_learnt ? 'pet.shortcut_learnt' : 'pet.shortcut_mastered', 3500, true);
}

/** `tapomo://xp`: a level-up gets the big celebration, a finished challenge a small one. */
function onXp(p) {
  if (p.level > p.prev_level) {
    invoke('get_settings').then(applyLook).catch(console.error);
    if (state.paused) return;
    celebrate(3, true);
    Mascot.jump(svg, { big: true });
    sayText(t('pet.levelup', { lv: p.level }), 4000, true);
  } else if ((p.badges || []).length && !state.paused && !state.asleep) {
    celebrate(2, true);
    Mascot.jump(svg, { big: true });
    sayText(t('pet.badge', { name: t(`badge.${p.badges[0]}`) }), 3000, true);
    // Then what it was for, so a badge never arrives without its reason.
    const id = p.badges[0];
    setTimeout(() => sayText(t(`badge.${id}.hint`), 3500, true), 3100);
  } else if ((p.challenges || []).length && !state.paused && !state.asleep) {
    Mascot.jump(svg, { big: false });
    say('pet.challenge', 2500);
  }
}

async function loadSettings() {
  const settings = await invoke('get_settings');
  setLanguage(resolveLanguage(settings.language));
  applyI18n();
  const wasPaused = state.paused;
  state.paused = settings.paused;
  if (wasPaused && !state.paused) {
    state.asleep = false;
    state.lastKeyAt = Date.now();
  }
  if (state.paused) {
    state.mode = 'idle';
    state.display = 0;
  }
  paintBar();
  renderFace();
  applyLook(settings).catch(console.error);
}

// ------------------------------------------------- hover, eyes and dragging

let hitRect = null;
let lastDpr = 0;

/** Tells Rust where Tapomo's body is (CSS px in the window) so it can switch click-through on and off. */
function reportHit() {
  const r = $('stage').getBoundingClientRect();
  const s = r.width / 160; // the SVG viewBox is 160 wide; the body rect inside it is x 30-130, y 40-138
  const pad = 4;
  const lift = 5; // room for the hover lift
  hitRect = { x: r.left + 30 * s - pad, y: r.top + 40 * s - pad - lift, w: 100 * s + pad * 2, h: 98 * s + pad * 2 + lift };
  if (updateNotice || eventNotice) {
    // The «Mira las novedades» / «Mira el armario» bubble is clickable too: report the box around the bubble and the body.
    const b = $('bubble').getBoundingClientRect();
    const x = Math.min(hitRect.x, b.left);
    const y = Math.min(hitRect.y, b.top);
    hitRect = { x, y, w: Math.max(hitRect.x + hitRect.w, b.right) - x, h: Math.max(hitRect.y + hitRect.h, b.bottom) - y };
  }
  lastDpr = window.devicePixelRatio || 1;
  invoke('pet_set_hit', { ...hitRect, dpr: lastDpr }).catch(console.error);
}

function inHit(x, y) {
  return !!hitRect && x >= hitRect.x && x <= hitRect.x + hitRect.w && y >= hitRect.y && y <= hitRect.y + hitRect.h;
}

let hintAsked = 0;
function setHover(on) {
  pet.classList.toggle('hover', on);
  Mascot.setHover(svg, on);
  // The first three times only, a tiny hint about the mouse actions.
  if (on && !state.paused && !state.asleep && $('bubble').hidden && Date.now() - hintAsked > 30000) {
    hintAsked = Date.now();
    invoke('pet_hint')
      .then((show) => show && $('bubble').hidden && sayText(t('pet.hint'), HINT_MS, false, true))
      .catch(console.error);
  }
}

// A press is a click until it moves CLICK_PX or lasts CLICK_MS; only then does it become a drag
// (Rust learns about it at that point, so a click never moves or saves the window).
let press = null; // { id, x, y, t }
let dragging = false;
let movePending = false;
let moveDirty = false;
let clickTimer = null;

function sendMove() {
  if (movePending) {
    moveDirty = true;
    return;
  }
  movePending = true;
  invoke('pet_drag_move')
    .catch(console.error)
    .finally(() => {
      movePending = false;
      if (moveDirty) {
        moveDirty = false;
        sendMove();
      }
    });
}

function startDrag() {
  dragging = true;
  pet.classList.add('dragging');
  Mascot.setHeld(svg, true);
  invoke('pet_drag_start').catch(console.error);
}

/** Click on Tapomo: a small happy hop and a personalised, always positive tip. */
let lastClickAt = 0;

async function onClick() {
  if (state.paused) return;
  const now = Date.now();
  const updateFirst = PetNotice.available && now - lastClickAt > UPDATE_FIRST_IDLE_MS;
  lastClickAt = now;
  if (state.asleep) {
    state.asleep = false;
    renderFace();
    Mascot.wake(svg);
    state.lastKeyAt = Date.now();
  } else {
    Mascot.jump(svg, { big: false });
    celebrate(1); // small burst with the happy hop (rate-limited)
  }
  if (updateFirst) return sayText(t('pet.update.click'), TIP_MS, false, true);
  try {
    const tip = await invoke('get_pet_tip', { lang: current });
    if (tip && tip.key) sayText(t(tip.key, tip.vars), TIP_MS, false, true);
  } catch (e) {
    console.error(e);
  }
}

function bindDrag() {
  pet.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || press || !inHit(e.clientX, e.clientY)) return;
    e.preventDefault();
    pet.setPointerCapture(e.pointerId);
    press = { id: e.pointerId, x: e.screenX, y: e.screenY, t: performance.now() };
  });
  pet.addEventListener('pointermove', (e) => {
    if (!press) return;
    if (!dragging) {
      if (Math.hypot(e.screenX - press.x, e.screenY - press.y) < CLICK_PX) return;
      startDrag();
    }
    sendMove();
  });
  const end = (e) => {
    if (!press || (e.pointerId !== undefined && e.pointerId !== press.id)) return;
    const wasClick = !dragging && e.type === 'pointerup' && performance.now() - press.t < CLICK_MS;
    press = null;
    try { pet.releasePointerCapture(e.pointerId); } catch (_) { /* already released */ }
    if (dragging) {
      dragging = false;
      pet.classList.remove('dragging');
      Mascot.setHeld(svg, false);
      invoke('pet_drag_end').catch(console.error);
    } else if (wasClick) {
      if (PetUpdate.waiting) {
        PetUpdate.hit('click');
      } else if (eventNotice) {
        dismissEvent();
        invoke('pet_open_wardrobe').catch(console.error);
      } else if (updateNotice) {
        // The «¡Me he actualizado!» bubble is showing: a click on it or on Tapomo opens the news.
        dismissUpdate();
        invoke('pet_open_news').catch(console.error);
      } else if (clickTimer) {
        clearTimeout(clickTimer);
        clickTimer = null;
        invoke('pet_open_main').catch(console.error);
      } else {
        clickTimer = setTimeout(() => {
          clickTimer = null;
          onClick();
        }, DBLCLICK_MS);
      }
    }
  };
  pet.addEventListener('pointerup', end);
  pet.addEventListener('pointercancel', end);
  pet.addEventListener('lostpointercapture', end);
  // Right-click on Tapomo: native menu (built and shown by Rust).
  pet.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    if (inHit(e.clientX, e.clientY)) invoke('pet_menu').catch(console.error);
  });
}

// Going under the ground (approved in the lab's shy mode): Tapomo sinks below a little ground line,
// the line shrinks to its centre and two soft rings mark the spot. pet.rs hides the window once it
// is over (HIDE_ANIM). Coming out plays it backwards: the line grows and Tapomo pops up through it.
const ground = Object.assign(document.createElement('div'), { className: 'ground' });
const fxLayer = Object.assign(document.createElement('div'), { className: 'under-fx' });
let underTimers = [];
const later = (ms, fn) => underTimers.push(setTimeout(fn, ms));

function goUnder() {
  underTimers.forEach(clearTimeout);
  underTimers = [];
  $('bubble').hidden = true;
  pet.classList.add('under');
  ground.classList.remove('shrink');
  ground.classList.add('show');
  later(650, () => ground.classList.add('shrink'));
  later(1050, () => {
    if (Mascot.reduced()) return;
    fxLayer.replaceChildren(...[0, 1].map((i) => {
      const ring = document.createElement('i');
      ring.style.setProperty('--i', String(i));
      return ring;
    }));
  });
}

/** Back from under the ground; returns how long until Tapomo is fully up. */
function comeUp() {
  underTimers.forEach(clearTimeout);
  underTimers = [];
  fxLayer.replaceChildren();
  if (!pet.classList.contains('under')) return 0;
  ground.classList.add('show');
  ground.classList.remove('shrink');
  later(330, () => pet.classList.remove('under'));
  later(900, () => ground.classList.remove('show'));
  return 330 + 600;
}

// Hidden (setting, one hour): it goes under. A fullscreen app hides the window at once.
// Coming back: it pops up, hops and says hello.
let wasVisible = false;
function onPetState(p) {
  const visible = !!(p && p.visible);
  const appeared = visible && !wasVisible;
  const left = !visible && wasVisible;
  wasVisible = visible;
  if (left && p.reason !== 'fullscreen') goUnder();
  if (!appeared) return;
  // The window has only just been shown; give the webview a beat to paint before coming up.
  setTimeout(() => {
    const up = comeUp();
    setTimeout(() => {
      if (updateVersion) return playUpdate();
      if (PetUpdate.waiting) return; // still stone: no greeting, no jump
      say('pet.here', 2500);
      Mascot.jump(svg, { big: false });
      PetNotice.maybeSay();
      setTimeout(() => maybeEventSay().catch(console.error), 4000);
    }, up);
  }, 200);
}

// ------------------------------------------------------------ after an update

// Rust hands over the new version once (`pet_update_moment`) the first time Tapomo runs on it. Tapomo
// turns to stone as soon as it is on screen (if it is hidden, when it next shows up) and bursts once the
// user is around: every key or click cracks it a bit more, and 10 keys or 3 clicks break it (PetUpdate.hit).
let updateVersion = null;
let updateNotice = false; // the news bubble is up: a click opens the main window
let updateTimer = null;

function dismissUpdate() {
  updateNotice = false;
  clearTimeout(updateTimer);
  $('bubble').hidden = true;
  $('bubble').classList.remove('up-hi');
  reportHit(); // back to the body rectangle
}

function playUpdate() {
  if (!updateVersion) return;
  const v = updateVersion;
  updateVersion = null;
  PetUpdate.play({
    renderFace,
    pre: (key) => sayText(t(key), 1500, true),
    news: () => {
      const el = $('bubble');
      clearTimeout(bubbleTimer);
      const title = Object.assign(document.createElement('b'), { textContent: t('pet.update.title', { v }) });
      const sub = Object.assign(document.createElement('u'), { textContent: t('pet.update.sub') });
      el.replaceChildren(title, document.createElement('br'), sub);
      el.classList.remove('big', 'tip');
      el.classList.add('up-hi');
      el.hidden = false;
      el.style.animation = 'none';
      void el.offsetWidth;
      el.style.animation = '';
      updateNotice = true;
      updateTimer = setTimeout(dismissUpdate, UPDATE_BUBBLE_MS);
      reportHit();
      setTimeout(reportHit, 300); // again once the pop-in animation has settled
    },
  });
}

// ------------------------------------------------------------------ Christmas event
// «Reto de Navidad» (src-tauri/src/event.rs). Three bubbles, each remembered in localStorage: the start once
// per year, a reminder at most once a day (never the day of the start), the unlock once (clickable: opens the
// wardrobe). Nothing is said outside the window. (This build has no talk-mode setting yet: always «normal».)
const EV_KEY = 'tapomo.event.navidad';
let eventNotice = false; // the «Mira el armario» bubble is up: a click opens the wardrobe
let eventTimer = null;
const EV_BUBBLE_MS = 7000;

function dismissEvent() {
  eventNotice = false;
  clearTimeout(eventTimer);
  $('bubble').hidden = true;
  $('bubble').classList.remove('up-hi');
  reportHit();
}

const evGet = (k) => { try { return localStorage.getItem(`${EV_KEY}.${k}`); } catch (_) { return null; } };
const evSet = (k, v) => { try { localStorage.setItem(`${EV_KEY}.${k}`, String(v)); } catch (_) { /* optional */ } };
const localDay = () => { const d = new Date(); return `${d.getFullYear()}-${d.getMonth() + 1}-${d.getDate()}`; };

/** Says the right event bubble, if any, when Tapomo is free to talk. */
let eventRetry = null;
/** Tapomo is busy talking: try again shortly (an item won while another bubble is up must not wait 10 minutes). */
function retryEventSay() {
  if (eventRetry) return;
  eventRetry = setTimeout(() => { eventRetry = null; maybeEventSay().catch(console.error); }, 15000);
}

async function maybeEventSay() {
  const free = wasVisible && !state.paused && !state.asleep && !PetUpdate.waiting && !PetUpdate.busy && !updateVersion && $('bubble').hidden;
  if (!free) return retryEventSay();
  const ev = await Events.load();
  if (!ev) return;
  if (!$('bubble').hidden) return retryEventSay();
  const year = String(ev.year);
  if (ev.done && evGet('unlocked') !== year) {
    evSet('unlocked', year);
    evSet('remind', localDay());
    Mascot.jump(svg, { big: true });
    const el = $('bubble');
    clearTimeout(bubbleTimer);
    el.textContent = t('pet.event.unlocked');
    el.classList.remove('tip');
    el.classList.add('big', 'up-hi');
    el.hidden = false;
    el.style.animation = 'none';
    void el.offsetWidth;
    el.style.animation = '';
    eventNotice = true;
    eventTimer = setTimeout(dismissEvent, EV_BUBBLE_MS);
    reportHit();
    setTimeout(reportHit, 300);
    return;
  }
  if (!ev.active || ev.done) return;
  // A new item along the way: «¡Prenda nueva: Gorro de Papá Noel!» (clickable, opens the wardrobe).
  const seen = Number((evGet('item') || '').split(':')[0] === year ? evGet('item').split(':')[1] : 0) || 0;
  const got = Events.earned();
  const fresh = Wardrobe.eventItems(ev.id).filter((i) => i.event.year === ev.year && i.event.xp > seen && i.event.xp <= got && i.event.xp < ev.goal)
    .sort((a, b) => b.event.xp - a.event.xp)[0];
  if (fresh) {
    evSet('item', `${year}:${fresh.event.xp}`);
    evSet('start', year);
    evSet('remind', localDay());
    Mascot.jump(svg, { big: false });
    const el = $('bubble');
    clearTimeout(bubbleTimer);
    el.textContent = t('pet.event.item', { item: t(`item.${fresh.id}`) });
    el.classList.remove('tip', 'big');
    el.classList.add('up-hi');
    el.hidden = false;
    el.style.animation = 'none';
    void el.offsetWidth;
    el.style.animation = '';
    eventNotice = true;
    eventTimer = setTimeout(dismissEvent, EV_BUBBLE_MS);
    reportHit();
    setTimeout(reportHit, 300);
    return;
  }
  if (evGet('start') !== year) {
    evSet('start', year);
    evSet('remind', localDay()); // the start counts as today's message
    sayText(t('pet.event.start', { goal: ev.goal }), 6000, false, true);
  } else if (evGet('remind') !== localDay()) {
    evSet('remind', localDay());
    if (Events.next()) sayText(t('pet.event.remind', { n: Events.leftNext() }), 4500, false, true);
  }
}

// ------------------------------------------------------------------ init

async function init() {
  await loadAll();
  Mascot.mount(svg);
  $('stage').append(ground);
  pet.append(fxLayer); // outside the stage, whose clip would cut the rings in half
  renderFace();
  bindDrag();
  reportHit();
  window.addEventListener('resize', reportHit);
  await Promise.all([
    listen('tapomo://key', (e) => onKey(e.payload)),
    listen('tapomo://shortcut', (e) => onShortcut(e.payload)),
    listen('tapomo://mash', onMash),
    listen('tapomo://live', (e) => onLive(e.payload)),
    listen('tapomo://record', onRecord),
    listen('tapomo://peak-record', (e) => onPeakRecord(e.payload)),
    listen('tapomo://goal', onGoal),
    listen('tapomo://xp', (e) => onXp(e.payload)),
    listen('tapomo://shortcut-learnt', (e) => onShortcutLearnt(e.payload)),
    listen('tapomo://settings', () => loadSettings().catch(console.error)),
    listen('tapomo://pet-say', () => onClick()),
    listen('tapomo://pet-thanks', () => { Mascot.jump(svg, { big: false }); say('pet.thanks', TIP_MS); }),
    listen('tapomo://event', () => { invoke('get_settings').then(applyLook).catch(console.error); setTimeout(() => maybeEventSay().catch(console.error), 1500); }),
    listen('tapomo://pet-state', (e) => onPetState(e.payload)),
    listen('tapomo://pet-hover', (e) => setHover(!!e.payload)),
    listen('tapomo://cursor', (e) => Mascot.lookAtPoint(svg, e.payload.x, e.payload.y)),
    listen('tapomo://update-state', (e) => PetNotice.onState(e.payload)),
    listen('tapomo://update-progress', (e) => PetNotice.onProgress(e.payload)),
  ]);
  await loadSettings();
  // Know whether we are already on screen, so only a real reappearance gets the greeting.
  wasVisible = !!(await invoke('get_pet_state').catch(() => ({ visible: true }))).visible;
  updateVersion = await invoke('pet_update_moment').catch(() => null);
  if (updateVersion && wasVisible) {
    // The look is applied asynchronously: wait for the clothes before the stone covers them.
    await invoke('get_settings').then(applyLook).catch(console.error);
    playUpdate();
  }
  PetNotice.init({
    svg,
    pet,
    say: (text, ms) => sayText(text, ms, false, true),
    canSpeak: () => wasVisible && !state.paused && !state.asleep && !PetUpdate.waiting && !PetUpdate.busy && !updateVersion && $('bubble').hidden,
  });
  setTimeout(() => maybeEventSay().catch(console.error), 8000);
  setInterval(() => maybeEventSay().catch(console.error), 10 * 60 * 1000); // the day may turn over while it is on
  setInterval(() => {
    if (Date.now() - state.lastKeyAt > SLEEP_AFTER_MS) goToSleep();
    if ((window.devicePixelRatio || 1) !== lastDpr) reportHit(); // moved to another monitor
  }, 5000);
}

// Used by the animation lab (lab.html) to force sleep without waiting three minutes.
window.TapomoPet = { celebrate: (r) => celebrate(r, true), sleep: goToSleep, click: onClick, appear: () => onPetState({ visible: false }) || onPetState({ visible: true }), get asleep() { return state.asleep; }, get display() { return state.display; }, get mode() { return state.mode; } };

init().catch(console.error);
