// 1.2 P13 Fotos drucken: ein Foto je Seite, an die Seite angepasst, Hoch/Quer nach Bild, volle Auflösung
// (Api.view = Original bzw. bei HEIC/RAW das umgewandelte Großbild; EXIF-Drehung beachtet die WebView).
// PC und Browser: eigene Druckansicht (#printBox, app.css @media print) und der Druckdialog des Systems.
// Android: die WebView kann nicht drucken – Druckdienst von Android (print_photos → MediaPlugin.printPhotos).
const Print = (() => {
  const { h } = Util;
  const MANY = 50;
  const native = () => Api.can.printNative;

  // mehr als 50 Fotos: erst fragen (kein riesiger Auftrag aus Versehen)
  const many = n => n <= MANY || Ask.confirm(T('{0} Fotos drucken?', n), { ok: T('Drucken') });

  /// Fotos der Bibliothek (Einzelfoto oder Auswahl); Videos und Dokumente werden übersprungen
  async function ids(list, title = '') {
    list = Array.isArray(list) ? list : [list];
    let ok;
    try { ok = await Api.invoke('print_ids', { ids: list }); } catch (e) { Ask.alert(T(String(e))); return; }
    if (!ok.length) { Files.toast(T('Videos und Dokumente lassen sich nicht drucken.')); return; }
    if (!await many(ok.length)) return;
    const skip = list.length - ok.length;
    if (skip) Files.toast(skip === 1 ? T('Ein Video oder Dokument wird nicht gedruckt.') : T('{0} Videos oder Dokumente werden nicht gedruckt.', skip));
    if (native()) return android({ ids: ok }, title);
    return web(ok.map(id => Api.view(id)), title);
  }

  /// einzelne Datei außerhalb der Bibliothek (Öffnen mit, Dateien): src = Adresse fürs Bild, nat = Angaben fürs Handy
  function file(src, nat, title = '') {
    if (native()) return android(nat, title);
    return web([src], title);
  }

  async function android({ ids = [], ext = [], paths = [] }, title) {
    try { await Api.invoke('print_photos', { ids, ext, paths, title: title || 'Unforget' }); }
    catch (e) { Ask.alert(T('Drucken geht gerade nicht ({0}).', T(String(e)))); }
  }

  // Druckansicht: alle Bilder laden, dann der Druckdialog; danach wieder weg
  // busy = Beginn des laufenden Auftrags (kommt „afterprint“ nicht, gilt er nach 2 min als beendet)
  let busy = 0;
  async function web(srcs, title) {
    if (busy && Date.now() - busy < 120000) return;
    busy = Date.now();
    document.getElementById('printBox')?.remove();
    const box = h('div', { id: 'printBox', 'aria-hidden': 'true' });
    document.body.append(box);
    const t = srcs.length > 1 ? setTimeout(() => Files.toast(T('{0} Fotos werden vorbereitet …', srcs.length)), 300) : null;
    const imgs = srcs.map(src => h('img', { src, alt: '' }));
    const res = await Promise.all(imgs.map(img => img.decode().then(() => true, () => false)));
    clearTimeout(t);
    // Seite hoch oder quer wie die meisten Fotos (ein Foto: wie dieses); die anderen dreht app.css auf der Seite
    const good = imgs.filter((_, i) => res[i]);
    const n = good.length, land = good.filter(img => img.naturalWidth > img.naturalHeight).length;
    const page = land * 2 > n || (land * 2 === n && good[0]?.naturalWidth > good[0]?.naturalHeight) ? 'land' : 'port';
    box.className = page;
    box.append(h('style', {}, `@page { size: ${page === 'land' ? 'landscape' : 'portrait'}; }`));
    for (const img of good) box.append(h('div', { class: 'pp ' + (img.naturalWidth > img.naturalHeight ? 'land' : 'port') }, img));
    const bad = srcs.length - n;
    if (!n) { box.remove(); busy = 0; Ask.alert(T('Die Fotos ließen sich nicht laden.')); return; }
    if (bad) Files.toast(T('{0} Fotos ließen sich nicht laden und fehlen im Ausdruck.', bad));
    const old = document.title;
    if (title) document.title = title;
    const done = () => { box.remove(); document.title = old; busy = 0; };
    addEventListener('afterprint', done, { once: true });
    // ein Bild erst gezeichnet, dann drucken (sonst fehlt am Anfang ab und zu eine Seite)
    await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
    try { window.print(); } catch (e) { done(); Ask.alert(T('Drucken geht gerade nicht ({0}).', String(e))); }
  }

  return { ids, file };
})();
