// Shortcut trainer, phase B (0.4.3): the tip of the day and the album of shortcuts. Levels come only
// from using a shortcut on different days; "Ya lo sé" just stops suggesting it.
/** The keys of a combination: «Ctrl++» → ['Ctrl', '+'], «Ctrl+Shift+T» → ['Ctrl', 'Shift', 'T']. */
function shortcutKeyList(label) {
  const keys = [];
  const parts = String(label || '').split('+');
  for (let i = 0; i < parts.length; i++) {
    if (parts[i]) keys.push(parts[i]);
    else if (i > 0 && i + 1 < parts.length && !parts[i + 1]) { keys.push('+'); i++; } // «++»: the plus key itself
  }
  return keys;
}
/** As text: «Ctrl + +». */
const shortcutKeys = (label) => shortcutKeyList(label).join(' + ');
/** Drawn: one key cap per key, «[Ctrl] + [+]». */
function shortcutCaps(label, el = document.createElement('span')) {
  el.classList.add('sc-keys');
  el.replaceChildren();
  shortcutKeyList(label).forEach((key, i) => {
    if (i) el.append(' + ');
    const k = document.createElement('kbd');
    k.textContent = key;
    el.append(k);
  });
  el.setAttribute('aria-label', shortcutKeys(label));
  return el;
}

const Album = (() => {
  const $ = (id) => document.getElementById(id);
  const LEVELS = ['undiscovered', 'learning', 'getting', 'almost', 'mastered'];
  let built = false;
  let pendingReveal = null; // shortcut ids to scroll to and highlight once the album is drawn

  // The UI language; the backend picks the description (Catalan falls back to Spanish, the rest to English).
  const lang = () => document.documentElement.lang || 'en';

  async function refreshTip(range = 'today') {
    const card = $('sc-tip');
    if (!settings || !settings.count_shortcuts || !settings.shortcut_tips || range !== 'today') {
      card.hidden = true;
      return;
    }
    const tip = await invoke('get_shortcut_tip', { lang: lang() });
    card.hidden = !tip;
    if (!tip) return;
    shortcutCaps(tip.label, $('sc-tip-keys'));
    $('sc-tip-text').textContent = tip.app ? t('album.tip_in', { app: tip.app, text: tip.text }) : tip.text;
    $('sc-tip-known').onclick = async () => {
      await invoke('mark_shortcut_known', { id: tip.id }).catch(showError);
      card.hidden = true;
    };
    $('sc-tip-ok').onclick = () => (card.hidden = true);
  }

  async function renderAlbum() {
    const items = (await invoke('get_shortcut_album', { lang: lang() })) || [];
    const known = items.filter((i) => i.level > 0).length;
    $('al-count').textContent = known ? tn('album.count', known, { n: fmt(known), total: fmt(items.length) }) : t('album.none');
    const grid = $('al-grid');
    grid.replaceChildren();
    for (const cat of ['edit', 'office', 'windows', 'browser', 'files', 'code', 'design', 'chat'].filter((c) => items.some((i) => i.category === c))) {
      const h = document.createElement('h3');
      h.textContent = t(`album.cat.${cat}`);
      const ul = document.createElement('ul');
      ul.className = 'al-list';
      for (const i of items.filter((x) => x.category === cat).sort((a, b) => b.level - a.level)) {
        const li = document.createElement('li');
        li.className = 'al-item';
        li.dataset.level = String(i.level);
        li.dataset.id = i.id;
        const k = shortcutCaps(i.label);
        const txt = document.createElement('span');
        txt.className = 'al-text';
        txt.textContent = i.text;
        const lv = document.createElement('span');
        lv.className = 'al-level';
        lv.textContent = i.level ? t(`album.level.${LEVELS[i.level]}`) : t('album.level.undiscovered');
        const dots = document.createElement('span');
        dots.className = 'al-dots';
        dots.setAttribute('aria-hidden', 'true');
        dots.innerHTML = [1, 2, 3, 4].map((n) => `<i class="${n <= i.level ? 'on' : ''}"></i>`).join('');
        li.append(k, txt, lv, dots);
        ul.append(li);
      }
      grid.append(h, ul);
    }
    if (pendingReveal) highlight(pendingReveal);
  }

  /**
   * Scrolls to the first of these shortcuts and flashes it (the «learnt yesterday» challenge sends you here);
   * with none, to the album itself. Done after drawing: the lessons above it grow the page meanwhile, so
   * the scroll worked out when the page switched falls short.
   */
  function highlight(ids) {
    pendingReveal = null;
    const behavior = Mascot.reduced() ? 'auto' : 'smooth';
    const li = ids.map((id) => $('al-grid').querySelector(`[data-id="${CSS.escape(id)}"]`)).find(Boolean);
    if (!li) {
      $('album').scrollIntoView({ block: 'start', behavior });
      return;
    }
    li.scrollIntoView({ block: 'center', behavior });
    li.classList.add('flash');
    setTimeout(() => li.classList.remove('flash'), 2600);
  }

  /** Opens the album on its page; with ids, it lands on those shortcuts. */
  function reveal(ids = []) {
    pendingReveal = ids;
    const wasOpen = $('album').open;
    SectionNav.jump('album'); // opening it fires `toggle`, which draws it
    if (wasOpen) renderAlbum().catch(showError);
  }

  function bind() {
    $('album').addEventListener('toggle', () => {
      if ($('album').open) renderAlbum().catch(showError);
      built = true;
    });
  }

  /** `tapomo://shortcut-learnt`: refresh the album if it is open. */
  function onUsed() {
    if (built && $('album').open) renderAlbum().catch(showError);
  }

  return { bind, refreshTip, renderAlbum, onUsed, reveal };
})();
