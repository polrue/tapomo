// Store build: asks once in a while «¿Quieres que me abra con Windows?» (the package starts with the StartupTask
// off, by Store policy). Rust decides when it is due (`autostart_ask_due`: packaged, still off, not the first
// open, opened by hand, not «no volver a preguntar», past the «ahora no» week); this file only waits for a calm
// moment. «Sí» goes through the normal settings path; if Windows refuses because the user switched the task off
// there, the dialog stays and says where to turn it on. Turning it off in Ajustes is remembered by Rust.
const AutostartAsk = (() => {
  const $ = (id) => document.getElementById(id);
  let open = false;
  let mounted = false;
  let checking = false;
  let opener = null;

  const blocked = () => document.hidden || open || WhatsNew.isOpen() || WhatsNew.isPending()
    || ['welcome', 'update-dialog', 'level-dialog', 'badge-dialog', 'league-dialog', 'weekly-dialog'].some((id) => !$(id).hidden);

  function close() {
    if (!open) return;
    open = false;
    $('autostart-dialog').hidden = true;
    document.querySelectorAll('.top, main').forEach((n) => (n.inert = false));
    if (opener && opener.isConnected) opener.focus({ preventScroll: true });
    Progress.maybeReveal(); // a level reveal may have waited for the question
  }

  function answer(kind) {
    invoke('autostart_ask_answer', { answer: kind }).catch(() => {});
    close();
  }

  async function yes() {
    const btn = $('as-yes');
    btn.disabled = true;
    try {
      await saveSettings({ autostart: true }, true);
      close();
      invoke('pet_thanks').catch(() => {});
    } catch (e) {
      // The user (or a policy) switched the startup task off in Windows: only Windows can turn it back on.
      if (/^startup_disabled/.test(String(e))) {
        $('as-error').textContent = t('autostart.blocked');
        $('as-error').hidden = false;
      }
    } finally {
      btn.disabled = false;
    }
  }

  function onKey(e) {
    if (e.key === 'Escape') {
      e.preventDefault();
      answer('later'); // Esc is «ahora no»
    } else if (e.key === 'Tab') {
      const items = [$('as-yes'), $('as-later'), $('as-never')].filter((b) => !b.hidden && !b.disabled);
      const i = items.indexOf(document.activeElement);
      const next = e.shiftKey ? (i <= 0 ? items.length - 1 : i - 1) : (i === items.length - 1 ? 0 : i + 1);
      e.preventDefault();
      items[next].focus();
    }
  }

  function show() {
    opener = document.activeElement;
    if (!mounted) {
      mounted = true;
      Mascot.mount($('as-mascot'));
      $('autostart-dialog').addEventListener('keydown', onKey);
      $('as-yes').addEventListener('click', yes);
      $('as-later').addEventListener('click', () => answer('later'));
      $('as-never').addEventListener('click', () => answer('never'));
    }
    $('as-error').hidden = true;
    Mascot.setFace($('as-mascot'), { eyes: 'sparkle', mouth: 'smile', cheeks: true });
    open = true;
    $('autostart-dialog').hidden = false;
    document.querySelectorAll('.top, main').forEach((n) => (n.inert = true));
    $('as-yes').focus();
  }

  /** Shows the question if it is due and nothing else is on screen (the «Novedades» card goes first). Safe to call often. */
  async function maybeShow() {
    if (blocked() || checking) return;
    checking = true;
    try {
      if (await invoke('autostart_ask_due') && !blocked()) show();
    } catch (_) { /* a courtesy: nothing to recover */ } finally { checking = false; }
  }

  return { maybeShow };
})();
