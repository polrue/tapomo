// Yearly events (1.2.0): «Reto de Navidad». The logic lives in Rust (src-tauri/src/event.rs, `get_event`);
// this file loads its state, tells the wardrobe which years are owned and paints the card on «Hoy».
const Events = (() => {
  let ev = null; // last get_event answer { id, year, active, goal, xp, done, owned, ends_day, earned: {year: xp} }

  /** Reads the state and hands the owned years to the wardrobe (main window and pet). */
  async function load() {
    ev = await invoke('get_event').catch(() => null);
    if (ev && window.Wardrobe && Wardrobe.setEventYears) Wardrobe.setEventYears(ev.id, ev.owned || []);
    if (ev && window.Wardrobe && Wardrobe.setEventXp) Wardrobe.setEventXp(ev.id, ev.earned || {});
    return ev;
  }

  /** Best event XP reached this year. */
  const earned = () => (ev ? Number((ev.earned || {})[ev.year]) || 0 : 0);
  /** This year's items in unlock order: [{ id, xp }]. */
  const steps = () => (ev && window.Wardrobe ? Wardrobe.eventItems(ev.id).filter((i) => i.event.year === ev.year)
    .map((i) => ({ id: i.id, xp: i.event.xp })).sort((a, b) => a.xp - b.xp) : []);
  /** The next locked step { id, xp, costumes } or null. Costumes all come together at the goal. */
  function next() {
    const got = earned();
    const s = steps().find((i) => i.xp > got);
    return s ? { ...s, costumes: s.xp >= ev.goal } : null;
  }
  /** «Siguiente: bufanda con 60 XP» / «Siguiente: los disfraces con 300 XP». */
  function nextText() {
    const n = next();
    if (!n) return '';
    return n.costumes ? t('event.navidad.next.costumes', { xp: fmt(n.xp) }) : t('event.navidad.next', { item: t(`item.${n.id}`), xp: fmt(n.xp) });
  }

  const get = () => ev;
  const left = () => (ev ? Math.max(0, ev.goal - ev.xp) : 0);
  /** XP still missing for the next item. */
  const leftNext = () => { const n = next(); return n ? Math.max(0, n.xp - earned()) : 0; };
  /** The wardrobe section is shown while the event runs or once anything of it is owned. */
  const showSection = () => !!ev && (ev.active || (ev.owned || []).length > 0 || Object.values(ev.earned || {}).some((v) => v >= 30));

  /** The «Reto de Navidad» card of «Hoy»: only while the event is on. */
  function renderCard() {
    const card = document.getElementById('event');
    if (!card) return;
    card.hidden = !(ev && ev.active);
    if (card.hidden) return;
    const pct = ev.done ? 100 : Math.min(100, (ev.xp / ev.goal) * 100);
    card.classList.toggle('done', ev.done);
    document.getElementById('ev-title').textContent = t(ev.done ? 'event.navidad.done.title' : 'event.navidad.title');
    document.getElementById('ev-fill').style.width = `${pct.toFixed(1)}%`;
    const text = ev.done ? '' : `${t('event.navidad.progress', { xp: fmt(Math.min(ev.xp, ev.goal)), goal: fmt(ev.goal), n: fmt(left()) })} · ${nextText()}`;
    document.getElementById('ev-xp').textContent = text;
    document.getElementById('ev-xp').hidden = ev.done;
    document.getElementById('ev-help').textContent = t(ev.done ? 'event.navidad.done.body' : 'event.navidad.help', { goal: fmt(ev.goal) });
    const bar = document.getElementById('ev-bar');
    bar.setAttribute('aria-valuemax', String(ev.goal));
    bar.setAttribute('aria-valuenow', String(Math.min(ev.xp, ev.goal)));
    bar.setAttribute('aria-valuetext', ev.done ? t('event.navidad.done.title') : text);
  }

  return { load, get, left, leftNext, earned, next, nextText, showSection, renderCard };
})();
