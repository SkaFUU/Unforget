// Teilen an andere Apps: Handy = Teilen-Menü von Android (WhatsApp, Mail …), PC = Teilen-Fenster von Windows.
// appItems(ids, title) liefert Einträge für ein ⋯-Menü ([Text, Funktion, Hinweis]); toApps(ids, title) teilt direkt.
const Share = (() => {
  async function toApps(ids, title = '') {
    if (!ids?.length) return;
    if (ids.length > 100 && !await Ask.confirm(T('{0} Fotos teilen? Viele Apps nehmen nur wenige auf einmal an.', ids.length))) return;
    try { await Api.invoke('share_files', { ids, title: title || T('Fotos aus Unforget') }); }
    catch (e) {
      // Ersatz, falls das Teilen-Fenster nicht geht: Exportieren
      if (await Ask.confirm(T('Teilen geht gerade nicht ({0}). Stattdessen in einen Ordner exportieren?', T(String(e))))) Tools.exportIds(ids, title || T('{0} Fotos', ids.length));
    }
  }
  // im Server-Browser gibt es kein Teilen-Fenster (share_files fehlt dort, M07) – dort „Herunterladen“/„Exportieren“
  const appItems = (ids, title) => ids?.length && !Api.server
    ? [[T('An andere App teilen …'), () => toApps(ids, title), App.mobile ? T('WhatsApp, Mail, Nachrichten …') : T('Teilen-Fenster von Windows: Mail, Nearby Share, Apps …')]]
    : [];
  return { appItems, toApps };
})();
