// Darstellung: hell, dunkel oder wie das Geraet eingestellt ist (pro Geraet gemerkt) – wie in AgrarOpen.
// Wird im <head> geladen, damit beim Start nichts aufblitzt.
const Theme = (() => {
  const THEMES = { system: ['Wie System', 'i-auto'], light: ['Hell', 'i-sun'], dark: ['Dunkel', 'i-moon'] };
  const KEY = 'unforget.theme';
  let key = 'system';
  try { const v = localStorage.getItem(KEY); if (v && v in THEMES) key = v; } catch { /* kein Speicher */ }
  const mq = typeof matchMedia === 'function' ? matchMedia('(prefers-color-scheme: light)') : null;
  const listeners = [];
  function apply() {
    document.documentElement.dataset.theme = key === 'system' ? (mq?.matches ? 'light' : 'dark') : key;
    listeners.forEach(f => f(key));
  }
  mq?.addEventListener('change', apply);
  function set(k) {
    const keys = Object.keys(THEMES);
    key = k === 'next' ? keys[(keys.indexOf(key) + 1) % keys.length] : k;
    try { localStorage.setItem(KEY, key); } catch { /* egal */ }
    apply();
  }
  apply();
  return { THEMES, set, get key() { return key; }, onChange: f => listeners.push(f) };
})();
