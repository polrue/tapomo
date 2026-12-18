// Pure helpers for the lessons screen (0.9): no DOM, no Tauri, so node can test them
// (ui/tests/lessons.test.mjs). lessons.js uses them through `LessonLogic`.
const LessonLogic = (() => {
  const DAY_MS = 86_400_000;
  /** Day 0 of «Texto del día». */
  const EPOCH = Date.UTC(2026, 0, 1);

  /** Library language of a lesson keyboard layout (the same mapping as lesson-texts.js). */
  function libLang(layout) {
    return { es: 'es', us: 'en', fr: 'fr', de: 'de' }[layout] || 'en';
  }

  /** «Texto del día»: the same index for everyone on the same local date, cycling through `n` texts. */
  function dailyIndex(date, n) {
    if (!n) return -1;
    const days = Math.round((Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) - EPOCH) / DAY_MS);
    return ((days % n) + n) % n;
  }

  /** Path of texts: the first is open; text n+1 opens with 2★ on text n. One already done stays open. */
  function pathUnlocked(texts, bestOf) {
    return texts.map((x, i) => i === 0 || bestOf(texts[i - 1].id) >= 2 || bestOf(x.id) > 0);
  }

  /** `[[level, [texts…]], …]` in level order, keeping the library order inside each level. */
  function byLevel(texts) {
    const map = new Map();
    for (const x of texts) {
      if (!map.has(x.level)) map.set(x.level, []);
      map.get(x.level).push(x);
    }
    return [...map.entries()].sort((a, b) => a[0] - b[0]);
  }

  /** Highest level with a text done at least once (1 when none). */
  function levelReached(texts, bestOf) {
    return texts.reduce((m, x) => (bestOf(x.id) > 0 ? Math.max(m, x.level) : m), 1);
  }

  /** Typographic characters the lesson keyboards cannot type, as their plain equivalents. */
  function plainText(s) {
    return String(s)
      .replace(/[‘’‚‛′]/g, "'")
      .replace(/[“”„‟«»″]/g, '"')
      .replace(/[‹›]/g, "'")
      .replace(/[—–‒―]/g, '-')
      .replace(/…/g, '...')
      .replace(/[\s  ]+/g, ' ')
      .trim();
  }

  /** Sentences of a text, punctuation kept. */
  function sentences(text) {
    return plainText(text).split(/(?<=[.!?;:])\s+/).filter((s) => s.length >= 8);
  }

  /** Cuts `text` to at most `len` characters at a space (never mid-word); short texts stay whole. */
  function trimTo(text, len) {
    if (text.length <= len) return text;
    const cut = text.lastIndexOf(' ', len);
    return (cut > 0 ? text.slice(0, cut) : text.slice(0, len)).trim();
  }

  /** Share (0–1) of a word's characters typed by the finger whose keys are `keys`. */
  function fingerScore(word, keys) {
    const chars = [...word.toLowerCase()];
    if (!chars.length) return 0;
    const set = new Set(keys.map((k) => k.toLowerCase()));
    return chars.filter((c) => set.has(c)).length / chars.length;
  }

  /** Words dense in the finger's keys, best first: at least `min` share, at most `n` words. */
  function fingerWords(words, keys, n = 40, min = 0.3) {
    const seen = new Set();
    const scored = [];
    for (const w of words) {
      const lw = w.toLowerCase();
      if (lw.length < 2 || seen.has(lw) || !/^\p{L}+$/u.test(lw)) continue;
      seen.add(lw);
      const s = fingerScore(lw, keys);
      if (s >= min) scored.push([lw, s]);
    }
    scored.sort((a, b) => b[1] - a[1] || a[0].length - b[0].length);
    return scored.slice(0, n).map((x) => x[0]);
  }

  /** Keys of a finger worth drilling: letters, digits and common punctuation (no rare symbols). */
  function drillableKeys(keys) {
    return keys.filter((k) => /^[\p{L}\d,.;:'-]$/u.test(k) && !'ºª'.includes(k));
  }

  /** «Ritmo»: target pace = 110 % of the recent lesson speed, or the lesson target with no history. */
  function pacerWpm(recentWpm, targetWpm) {
    return recentWpm > 0 ? Math.max(5, Math.round(recentWpm * 1.1)) : Math.max(5, Math.round(targetWpm || 0));
  }

  /** Character index the pacer has reached after `ms` at `wpm` (5 characters a word), within the text. */
  function pacerPos(ms, wpm, len) {
    if (!(ms > 0) || !(wpm > 0)) return 0;
    return Math.min(len, Math.floor((ms / 60_000) * wpm * 5));
  }

  /** Start of the word the cursor is in (after the previous space). */
  function wordStart(text, pos) {
    let i = Math.min(pos, text.length);
    while (i > 0 && text[i - 1] !== ' ') i--;
    return i;
  }

  /** Where the cursor goes after a key. Normal: right key moves on, wrong key waits. «Precisión»: a
   * wrong key sends you back to the start of the word, which you type again. */
  function advance(text, pos, ok, mode) {
    if (ok) return pos + 1;
    return mode === 'precision' ? wordStart(text, pos) : pos;
  }

  /** «Tu práctica del día»: about 3 minutes at `wpm` (5 characters a word), 150–900 characters. */
  function practiceChars(wpm) {
    const w = wpm > 0 ? wpm : 20;
    return Math.max(150, Math.min(900, Math.round(w * 5 * 3)));
  }

  /** Net speed: correct characters minus the mistakes, per minute (5 characters a word), never below 0. */
  function netWpm(chars, errors, ms) {
    if (!(ms > 0)) return 0;
    return Math.max(0, (chars - errors) / 5 / (ms / 60_000));
  }

  // ------------------------------------------------------------ tiers (1.2.0)
  // Each lesson of the path has three tiers: 0 Inicial (bronze), 1 Intermedio (silver), 2 Difícil (gold).
  // The same rules live in tapomo-core (lessons.rs), which stores the results and freezes the targets;
  // these drive the page. `s` is a lesson's best stars per tier, `[Inicial, Intermedio, Difícil]`.
  const TIERS = 3;
  const TIER_SHARE = [0.7, 0.85, 0.9];
  const TIER_CEILING = [1, 1.6, 1.9]; // 2026-12-18: silver should cost, gold a bit more (was 1.3 / 1.6)
  /** The gradual first lessons (two, three, four letters) ask for less speed. */
  const GRADUAL = ['home-1a', 'home-1b', 'home-1'];

  /** Tier 0 is always open; tier n opens with three stars in tier n-1. */
  function tierOpen(s, tier) {
    return tier === 0 || (tier > 0 && tier < TIERS && s[tier - 1] >= 3);
  }

  /** Highest tier with a medal (at least one star), or -1 with none yet. */
  function medalOf(s) {
    for (let i = TIERS - 1; i >= 0; i--) if (s[i] > 0) return i;
    return -1;
  }

  /** The tier the start sheet picks: the highest open one without three stars (Difícil once all are). */
  function defaultTier(s) {
    for (let i = TIERS - 1; i >= 0; i--) if (tierOpen(s, i) && s[i] < 3) return i;
    return TIERS - 1;
  }

  /** Which lessons of the path are open: the first; the next one with bronze and two stars in the
   * previous one, or when the previous one was done before 1.2.0 (`legacy[i]`: under the old rule,
   * done once opened the next one). A lesson done in any tier stays open, and so does every lesson
   * before it, so old progress (or lessons inserted later) never locks. */
  function pathOpen(stars, legacy = []) {
    const done = (s) => s.some((x) => x > 0);
    const later = new Array(stars.length + 1).fill(false);
    for (let i = stars.length - 1; i >= 0; i--) later[i] = later[i + 1] || done(stars[i]);
    return stars.map((_, i) => i === 0 || stars[i - 1][0] >= 2 || !!legacy[i - 1] || later[i]);
  }

  /** Target pace of a tier: 70 / 85 / 90 % of the everyday speed (the unit base while unknown), capped
   * at the base × 1 / 1.6 / 1.9 (× 0.8 for the gradual lessons), at least 5 wpm. */
  function tierTarget(base, gradual, everyday, tier) {
    const t = Math.min(Math.max(tier, 0), TIERS - 1);
    const ceiling = base * TIER_CEILING[t] * (gradual ? 0.8 : 1);
    const ev = everyday > 0 ? everyday : base;
    return Math.round(Math.max(5, Math.min(ev * TIER_SHARE[t], ceiling)));
  }

  /** Words of `words` typed only with the letters of `known` (lowercase, at least 2 letters). */
  function knownWords(words, known) {
    const ok = new Set(known);
    return [...new Set(words)].filter((w) => w.length >= 2 && [...w].every((c) => ok.has(c)));
  }

  /** Intermedio/Difícil text: the drill's groups and real words in turns of two or three, until `len`. */
  function mixTokens(drill, words, len, r) {
    if (!words.length) return trimTo(drill.join(' '), len);
    const out = [];
    let size = 0, d = 0;
    while (size < len) {
      const fromWords = out.length % 5 >= 2; // two drill groups, three words, …
      const w = fromWords || !drill.length ? words[Math.floor(r() * words.length)] : drill[d++ % drill.length];
      if (out[out.length - 1] === w && words.length > 1) continue;
      out.push(w);
      size += w.length + 1;
    }
    return trimTo(out.join(' '), len);
  }

  /** Difícil: sentences of 3 to about 10 words, with a capital to start them and commas inside, but only
   * what was already taught. `canCap(c)` says whether the capital of `c` can be typed. */
  function decorate(tokens, { caps, punct, canCap = () => true }, r) {
    if (!caps && !punct) return tokens.slice();
    const up = (w) => (caps && canCap(w[0]) ? w[0].toUpperCase() + w.slice(1) : w);
    const out = [];
    let since = 0; // words in the sentence so far
    tokens.forEach((w, i) => {
      let x = since === 0 ? up(w) : w;
      since++;
      if (punct && i < tokens.length - 1 && /\p{L}$/u.test(x) && since >= 3) {
        const p = r();
        if (p < 0.12 + 0.04 * (since - 3)) { x += '.'; since = 0; } else if (p > 0.9) x += ',';
      }
      out.push(x);
    });
    if (punct && /\p{L}$/u.test(out[out.length - 1] || '')) out[out.length - 1] += '.';
    return out;
  }

  return { TIERS, GRADUAL, tierOpen, medalOf, defaultTier, pathOpen, tierTarget, knownWords, mixTokens, decorate, libLang, dailyIndex, pathUnlocked, byLevel, levelReached, plainText, sentences, trimTo, fingerScore, fingerWords, drillableKeys, pacerWpm, pacerPos, wordStart, advance, practiceChars, netWpm };
})();

if (typeof window !== 'undefined') window.LessonLogic = LessonLogic;
if (typeof module !== 'undefined') module.exports = LessonLogic;
