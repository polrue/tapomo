// Yearly events (1.2.0): «Reto de Navidad». The logic lives in Rust (src-tauri/src/event.rs, `get_event`);
// this file loads its state, tells the wardrobe which years are owned and paints the card on «Hoy».
const Events = (() => {
  let ev = null; // last get_event answer { id, year, active, goal, xp, done, owned, ends_day }

  /** Reads the state and hands the owned years to the wardrobe (main window and pet). */
  async function load() {
    ev = await invoke('get_event').catch(() => null);
    if (ev && window.Wardrobe && Wardrobe.setEventYears) Wardrobe.setEventYears(ev.id, ev.owned || []);
    return ev;
  }

  const get = () => ev;
  const left = () => (ev ? Math.max(0, ev.goal - ev.xp) : 0);
  /** The wardrobe section is shown while the event runs or once any year is owned. */
  const showSection = () => !!ev && (ev.active || (ev.owned || []).length > 0);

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
    const text = ev.done ? '' : t('event.navidad.progress', { xp: fmt(Math.min(ev.xp, ev.goal)), goal: fmt(ev.goal), n: fmt(left()) });
    document.getElementById('ev-xp').textContent = text;
    document.getElementById('ev-xp').hidden = ev.done;
    document.getElementById('ev-help').textContent = t(ev.done ? 'event.navidad.done.body' : 'event.navidad.help');
    const bar = document.getElementById('ev-bar');
    bar.setAttribute('aria-valuemax', String(ev.goal));
    bar.setAttribute('aria-valuenow', String(Math.min(ev.xp, ev.goal)));
    bar.setAttribute('aria-valuetext', ev.done ? t('event.navidad.done.title') : text);
  }

  return { load, get, left, showSection, renderCard };
})();
