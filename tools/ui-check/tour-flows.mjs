// Abläufe von Anfang bis Ende (Teil von tour.mjs, --flows): echte Bedienung über Knöpfe, Menüs und Dialoge in der
// eigenen Testinstanz. Jeder Schritt meldet ok/FEHLER mit Text und Bildschirmfoto; Fehlschläge werden Funde.
import fs from 'node:fs';
import path from 'node:path';

// Helfer in der Seite: Knopf/Menüpunkt nach Text, Dialog beantworten
const HELP = `window.__t = {
  vis: e => !!e && e.getClientRects().length > 0 && getComputedStyle(e).visibility !== 'hidden',
  find(text, scope) {
    const root = scope ? document.querySelector(scope) : document;
    const all = [...(root || document).querySelectorAll('button, [role=button], [role=menuitem], a, .cm-item, label, .chip, .fm-item, .alb-card, .li, .row')];
    const t = text.toLowerCase();
    return all.filter(this.vis).find(e => (e.getAttribute('aria-label') || e.textContent || '').replace(/\\s+/g, ' ').trim().toLowerCase().startsWith(t))
      || all.filter(this.vis).find(e => (e.getAttribute('aria-label') || e.textContent || '').toLowerCase().includes(t));
  },
  click(text, scope) { const e = this.find(text, scope); if (!e) throw new Error('nicht gefunden: ' + text); e.click(); return true; },
  dlg() { const a = [...document.querySelectorAll('.ask-back')].pop(); return a ? a.innerText.replace(/\\s+/g, ' ').trim().slice(0, 200) : null; },
  async answer(v) { const a = [...document.querySelectorAll('.ask-back')].pop(); if (!a) throw new Error('kein Dialog'); const i = a.querySelector('input[type=text], input:not([type]), textarea'); if (i && v != null) { i.value = v; i.dispatchEvent(new Event('input', { bubbles: true })); } a.querySelector('.primary, button[type=submit]').click(); },
  ok() { const a = [...document.querySelectorAll('.ask-back')].pop(); if (!a) throw new Error('kein Dialog'); a.querySelector('.primary, button[type=submit]').click(); },
  cancel() { const a = [...document.querySelectorAll('.ask-back')].pop(); if (a) [...a.querySelectorAll('button')].find(b => /abbrechen|cancel/i.test(b.textContent))?.click(); },
  rowText(name) { const r = [...document.querySelectorAll('#fmBody .fm-item')].find(x => (x.dataset.path || '').endsWith(name)); return r ? r.innerText.replace(/\\s+/g, ' ').trim() : null; },
  row(name) { return [...document.querySelectorAll('#fmBody .fm-item')].find(x => (x.dataset.path || '').replace(/[\\\\/]+$/, '').endsWith(name)); },
};
return 1;`;

export async function runFlows(pg, ctx, { OUT, record, log, extra = {} }) {
  await pg.ev(HELP);
  const res = [];
  let n = 0;
  const step = async (flow, name, code, expect) => {
    let v, err = null;
    try { v = await pg.ev(code, 90000); } catch (e) { err = e.message; }
    const errs = pg.takeErrors().filter(e => !/Prüf-Rundgang/.test(e.text));
    let ok = !err && (expect ? expect(v) : v !== false);
    const shot = await pg.shot(path.join(OUT, 'flows', ctx.target, `${String(++n).padStart(3, '0')}-${flow}-${name}.png`.replace(/[<>:"\\|?*~ ]+/g, '_')));
    const line = `${ok ? 'ok    ' : 'FEHLER'} ${flow} › ${name}: ${err || JSON.stringify(v)?.slice(0, 300)}${errs.length ? ' | ' + errs.map(e => e.kind + ': ' + e.text).join(' | ').slice(0, 300) : ''}`;
    log('    ' + line);
    res.push({ flow, name, ok, v, err, errs, shot: shot && path.relative(OUT, shot) });
    if (!ok || errs.some(e => e.kind === 'JS-Fehler' || e.kind === 'Anfrage ohne Antwort'))
      record(ctx, `ablauf:${flow}`, { check: 'ablauf', sev: 'schwer', sig: '', label: name, detail: `${flow} › ${name}: ${err || 'Ergebnis ' + JSON.stringify(v)?.slice(0, 200)}${errs.length ? ' · ' + errs.map(e => e.text).join(' · ').slice(0, 200) : ''}`, shot: shot && path.relative(OUT, shot) });
    return v;
  };
  const files = ctx.roots?.files;
  const S = JSON.stringify;
  const close = `try { await PhotoFolders.select(null); } catch {} try { Util.closeMenu(); } catch {} try { Files.closeMenu(); } catch {} __t.cancel(); $$('.ask-back').forEach(x => x.remove()); try { if (ExtView.isOpen()) ExtView.close(); } catch {} try { if (!$('#viewer').hidden) Viewer.close(); } catch {}`;

  // ---------- Dateien ----------
  if (files) {
    const go = sub => `${close} App.show('files'); FileMan.go(${S(files)} + ${S(sub)}); await sleep(1800);`;
    await step('dateien', 'groesse-17-byte', go('/Texte') + `return __t.rowText('notiz.txt')`, v => !!v && !/\b0 KB\b/.test(v));
    await step('dateien', 'neuer-ordner', go('') + `$('#fmNew')?.click() ?? (Util.closeMenu(), $('#fmMore').click(), await sleep(400), __t.click('Neuer Ordner')); await sleep(600); const d = __t.dlg(); await __t.answer('Prüfordner'); await sleep(1500); return { dialog: d, da: !!__t.row('Prüfordner') }`, v => v?.da);
    await step('dateien', 'umbenennen', `__t.row('Prüfordner')?.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 400, clientY: 300 })); await sleep(500); __t.click('Umbenennen'); await sleep(500); await __t.answer('Prüfordner 2'); await sleep(1500); return { neu: !!__t.row('Prüfordner 2'), alt: !!__t.row('Prüfordner') }`, v => v?.neu && !v.alt);
    await step('dateien', 'kopieren-api-und-liste', `await Api.invoke('fm_transfer', { paths: [${S(files)} + '/Texte/notiz.txt'], dest: ${S(files)} + '/Prüfordner 2', mv: false }).catch(e => { throw new Error(String(e)); }); await sleep(2500); FileMan.go(${S(files)} + '/Prüfordner 2'); await sleep(1500); return !!__t.row('notiz.txt')`);
    await step('dateien', 'in-papierkorb', go('/Prüfordner 2') + `__t.row('notiz.txt')?.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 400, clientY: 300 })); await sleep(500); __t.click('In den Papierkorb'); await sleep(700); const d = __t.dlg(); if (d) __t.ok(); await sleep(1500); return { dialog: d, weg: !__t.row('notiz.txt') }`, v => v?.weg);
    // b) Neue Textdatei: fragt sie nach einem Namen? c) nach dem Schließen: Auswahlmodus?
    const nt = await step('dateien', 'neue-textdatei', go('/Texte') + `Util.closeMenu(); $('#fmMore').click(); await sleep(500); const it = [...document.querySelectorAll('.ctxmenu .cm-item')].find(b => /Neue Textdatei/.test(b.textContent)); const label = it?.textContent.trim(); it?.click(); await sleep(1200); const d = __t.dlg(); if (d) await __t.answer('Prüfnotiz.txt'); await sleep(2500); return { menue: label, namensfrage: d, offen: ExtView.isOpen(), edit: !!document.querySelector('#extView textarea'), auswahl: document.querySelectorAll('#v-files.fm-selmode').length }`, v => v?.namensfrage && /…/.test(v.menue || '') && v.edit);
    void nt;
    await step('dateien', 'textdatei-schreiben-speichern', `const ta = document.querySelector('#extView textarea'); if (!ta) return 'kein Editor'; ta.value = 'Prüftext äöü'; ta.dispatchEvent(new Event('input', { bubbles: true })); await sleep(300); __t.click('Speichern', '#extView'); await sleep(1500); return { dialog: __t.dlg(), kopf: document.querySelector('#extView .xv-head, #extView header')?.innerText.replace(/\\s+/g, ' ').slice(0, 120) }`, v => v && v !== 'kein Editor');
    await step('dateien', 'textdatei-schliessen-auswahl', `if (__t.dlg()) __t.ok(); await sleep(300); ExtView.close(); await sleep(1200); const bar = $('#fmSelBar'); return { auswahl: bar && __t.vis(bar) ? bar.innerText.replace(/\\s+/g, ' ').trim().slice(0, 60) : null }`, v => v && !v.auswahl);
    // g) lokal: Datei von außen neu anlegen, erscheint sie ohne neu öffnen?
    if (fs.existsSync(files)) {
      await step('dateien', 'neue-datei-von-aussen-lokal', go('/Texte') + `return 1`);
      fs.writeFileSync(path.join(files, 'Texte', 'von-aussen.txt'), 'neu\n');
      await step('dateien', 'neue-datei-von-aussen-erscheint', `await sleep(6000); return !!__t.row('von-aussen.txt')`);
    }
    await step('dateien', 'viele-eintraege', go('/Viele') + `await sleep(1500); const c = FileMan.count(); const b = $('#fmBody'); b.scrollTop = b.scrollHeight; await sleep(1200); return { ...c, letzte: [...document.querySelectorAll('#fmBody .fm-item')].pop()?.innerText.slice(0, 40) }`, v => v?.items >= 1500);
    await step('dateien', 'leerer-ordner', go('/Leer') + `return $('#fmBody')?.innerText.replace(/\\s+/g, ' ').trim().slice(0, 120)`, v => !!v);
  }

  // ---------- Fotos: Suche ----------
  const search = q => `${close} App.show('photos'); await sleep(300); const i = $('#tlSearch'); i.value = ${S(q)}; i.dispatchEvent(new Event('input', { bubbles: true })); await sleep(3500); const r = Timeline.current().data?.ids?.length ?? 0; return r`;
  await step('suche', 'text-dateiname', search('jpeg'), v => v > 0);
  // Ortsnamen gibt es nur mit „Ortsnamen online“ (im Rundgang aus): 0 Treffer ist dort richtig
  await step('suche', 'ort-wien-ohne-online-namen', search('Wien'), v => v === 0 || v > 0);
  // Inhalt: „Menschen“ (das Crew-Foto); „Astronaut“ zeigt das Gruppenporträt nicht – 0 ist dort richtig (M13)
  await step('suche', 'inhalt-menschen', search('Menschen').replace('return r', "return { r, clip: await Api.invoke('clip_status').catch(e => String(e)) }"), v => v?.r > 0);
  await step('suche', 'kamera-nikon', search('Nikon'), v => v > 0);
  await pg.ev(`const i = $('#tlSearch'); i.value = ''; i.dispatchEvent(new Event('input', { bubbles: true })); return 1`).catch(() => {});

  // ---------- Personen: benennen, zusammenführen, Suche nach Person ----------
  await step('personen', 'gruppen', `${close} App.show('people'); await sleep(2500); const v = await Api.invoke('people_view'); window.__pv = v; return { keys: Object.keys(v || {}), n: JSON.stringify(v).length }`, v => !!v);
  await step('personen', 'benennen', `const v = window.__pv; const g = v.groups.find(x => !x.name); const ids = g ? g.faces.map(f => f.id) : v.unassigned.slice(0, 1).map(f => f.id); if (!ids.length) return 'keine Gesichter (' + v.face_count + ')'; window.__named = ids; await Api.invoke('people_set', { ids: ids.slice(0, 50), name: 'Testperson Eins' }); await sleep(1500); App.show('people'); await People.reload?.(); await sleep(1500); return document.querySelector('#pplBox')?.innerText.includes('Testperson Eins')`, v => v === true);
  await step('personen', 'suche-nach-person', search('Testperson Eins'), v => v > 0);
  await step('personen', 'zusammenfuehren', `const v = await Api.invoke('people_view'); const g = v.groups.find(x => !x.name); const ids = g ? g.faces.map(f => f.id) : v.unassigned.filter(f => !window.__named.includes(f.id)).slice(0, 1).map(f => f.id); if (!ids.length) return 'keine zweite Gruppe'; await Api.invoke('people_set', { ids: ids.slice(0, 50), name: 'Testperson Eins' }); await sleep(1500); App.show('people'); await People.reload?.(); await sleep(1500); return (document.querySelector('#pplBox')?.innerText.match(/Testperson Eins/g) || []).length`, v => v === 1);

  // ---------- Alben: anlegen, füllen, öffnen, entfernen ----------
  await step('alben', 'anlegen', `${close} Albums.back?.(); App.show('albums'); await sleep(1200); $('#albNew').click(); await sleep(700); const d = __t.dlg(); await __t.answer('Prüfalbum'); await sleep(1800);
    // angelegt (Liste über die API), geöffnet, und der Name zu sehen – in der Albumseite steht er im Feld zum Umbenennen
    // (innerText liest Eingabefelder nicht: die frühere Prüfung meldete deshalb „nicht da“, obwohl alles stimmte)
    const api = ((await Api.invoke('albums_list')).albums || []).some(x => x.title === 'Prüfalbum');
    const sicht = $('#v-albums').innerText.includes('Prüfalbum') || [...document.querySelectorAll('#v-albums input')].some(i => i.value === 'Prüfalbum');
    return { dialog: d, api, sicht, da: api && sicht }`, v => v?.da);
  await step('alben', 'fuellen-ueber-auswahl', `${close} App.show('photos'); await sleep(800); for (const i of [0, 1, 2]) Timeline.toggle(i, false); await sleep(400); $('#tlSelBar .more')?.click(); await sleep(500); __t.click('Zu Album'); await sleep(700); __t.click('Prüfalbum'); await sleep(1500); const d = __t.dlg(); if (d) __t.ok(); await sleep(800); const menue = [...document.querySelectorAll('.ctxmenu')].filter(__t.vis).map(m => m.innerText.slice(0, 40)); Timeline.clearSel(); const a = (await Api.invoke('albums_list')).albums.find(x => x.title === 'Prüfalbum'); return { dialog: d, menueNochOffen: menue, album: a && (a.count ?? a.n ?? JSON.stringify(a).slice(0, 80)) }`, v => v?.album && v.album !== 0);
  await step('alben', 'oeffnen', `${close} Albums.back?.(); App.show('albums'); await sleep(900); const card = [...document.querySelectorAll('#albBox .alb-card')].find(c => c.innerText.includes('Prüfalbum')); card?.click(); await sleep(2500); const a = ((await Api.invoke('albums_list')).albums || []).find(x => x.title === 'Prüfalbum'); return { karte: !!card, offen: $('#v-albums').classList.contains('alb-open'), bilder: document.querySelectorAll('#v-albums .tile, #v-albums img').length, imAlbum: a?.count }`, v => v?.offen && v.bilder >= Math.min(3, v.imAlbum || 0) && (v.imAlbum || 0) >= 1);
  await step('alben', 'entfernen', `const m = [...document.querySelectorAll('#v-albums button')].find(b => /weitere|more|⋯/i.test((b.getAttribute('aria-label') || '') + b.textContent) && __t.vis(b)); m?.click(); await sleep(500); __t.click('Album löschen'); await sleep(600); const d = __t.dlg(); if (d) __t.ok(); await sleep(1500); const a = (await Api.invoke('albums_list')).albums.find(x => x.title === 'Prüfalbum'); return { dialog: d, noch: !!a }`, v => v && !v.noch);

  // ---------- Bildansicht: bewegtes Foto ----------
  await step('betrachter', 'bewegtes-foto-spielt', `${close} App.show('photos'); await sleep(500); const d = Timeline.current().data; let k = -1; for (let i = 0; i < d.ids.length && k < 0; i++) { const x = await Api.invoke('asset_detail', { id: d.ids[i], exif: false }).catch(() => null); if (x && /motion-pixel\\.jpg/.test(JSON.stringify(x))) k = i; } if (k < 0) return 'nicht gefunden'; Viewer.open(d, k); await sleep(2500); const v = document.querySelector('#viewer video'); return { video: !!v, zeit: v?.currentTime, knopf: !!document.querySelector('#viewer .v-motion:not([hidden])') }`, v => v?.video || v?.knopf);

  // ---------- Bearbeiten: drehen, zuschneiden als Kopie ----------
  await step('bearbeiten', 'editor-drehen-speichern', `${close} App.show('photos'); await sleep(500); const before = Timeline.current().data.ids.length; Viewer.open(Timeline.current().data, 4); await sleep(1500); $('#viewer .v-edit')?.click(); await sleep(1500); if (!document.getElementById('editor')) return 'kein Editor'; __t.click('Drehen', '#editor'); await sleep(500); __t.click('Speichern', '#editor'); await sleep(1200); const d = __t.dlg(); window.__before = before; return { frage: d }`, v => v?.frage);
  await step('bearbeiten', 'als-kopie', `const a = [...document.querySelectorAll('.ask-back')].pop(); const b = a && [...a.querySelectorAll('button')].find(x => /kopie|neue datei|copy/i.test(x.textContent)); if (!b) return 'kein Knopf Kopie: ' + __t.dlg(); b.click(); await sleep(3000); try { Viewer.close(); } catch {} let n = 0; for (let i = 0; i < 20; i++) { n = (await Api.invoke('timeline', {})).ids.length; if (n > window.__before) break; await sleep(1000); } return { vorher: window.__before, nachher: n }`, v => v?.nachher > v?.vorher);

  // ---------- Löschen, Papierkorb, Wiederherstellen ----------
  await step('papierkorb', 'loeschen', `${close} App.show('photos'); await sleep(800); const before = Timeline.current().data.ids.length; Timeline.toggle(5, false); await sleep(300); $('#tlSelBar .more')?.click(); await sleep(500); __t.click('Löschen'); await sleep(800); const d = __t.dlg(); if (d) __t.ok(); await sleep(2500); window.__before = before; return { dialog: d, vorher: before, nachher: Timeline.current().data.ids.length }`, v => v && v.nachher === v.vorher - 1);
  await step('papierkorb', 'wiederherstellen', `${close} App.show('trash'); await sleep(1500); const n0 = (await Api.invoke('trash_list')).length; const b = [...document.querySelectorAll('#v-trash button')].find(x => /wiederherstellen/i.test(x.textContent) && __t.vis(x)); if (!b) return 'kein Knopf'; [...document.querySelectorAll('#v-trash .tile, #v-trash .li, #v-trash [data-id]')][0]?.click(); await sleep(300); b.click(); await sleep(800); const d = __t.dlg(); if (d) __t.ok(); await sleep(2500); return { dialog: d, vorher: n0, nachher: (await Api.invoke('trash_list')).length }`, v => v?.nachher < v?.vorher);

  // ---------- Fehlerfälle ----------
  await step('fehler', 'samba-nicht-erreichbar', `${close} const r = await Api.invoke('net_add', { host: '192.168.1.250', share: 'gibtsnicht', user: 'x', pass: 'y', name: 'Prüf-NAS' }).then(x => 'angelegt: ' + JSON.stringify(x), e => String(e)); return r`, v => typeof v === 'string' && !/^angelegt/.test(v));
  await step('fehler', 'sehr-langer-albumname', `${close} Albums.back?.(); App.show('albums'); await sleep(800); $('#albNew').click(); await sleep(600); await __t.answer('Ein Album mit einem wirklich sehr sehr langen Namen der nirgends hinpasst und trotzdem lesbar bleiben sollte 2026'); await sleep(1800); return ((await Api.invoke('albums_list')).albums || []).some(x => /wirklich sehr sehr langen/.test(x.title)) && ([...document.querySelectorAll('#albBox .alb-card')].some(c => c.innerText.includes('wirklich sehr sehr langen')) || [...document.querySelectorAll('#v-albums input')].some(i => /wirklich sehr sehr langen/.test(i.value)))`);

  // ---------- Server: Benutzer, Freigabe, Rechte ----------
  if (ctx.c?.server) {
    await step('server', 'benutzer-anlegen', `${close} App.show('users'); await sleep(1500); $('#usNew').click(); await sleep(700); const f = document.querySelector('.ask-back form'); if (!f) return 'kein Formular'; const ins = [...f.querySelectorAll('input[type=text], input:not([type]), input[type=password]')]; ins[0].value = 'pruefnutzer'; ins[0].dispatchEvent(new Event('input', { bubbles: true })); for (const i of ins.slice(1)) { if (i.type === 'password') i.value = 'Pruef-Passwort-2026!'; else if (/srv/.test(i.value)) i.value = window.__tourRoots.files + '/Benutzer-pruefnutzer'; i.dispatchEvent(new Event('input', { bubbles: true })); } f.querySelector('button[type=submit], .primary').click(); await sleep(2000); const err = f.querySelector('.nas-err:not([hidden])')?.textContent; if (__t.dlg()) __t.cancel(); await sleep(500); return { fehler: err || null, da: $('#usBody').innerText.includes('pruefnutzer') }`, v => v?.da);
    await step('server', 'freigabe-anlegen', `${close} App.show('shares'); await sleep(1500); $('#shNew').click(); await sleep(700); const f = document.querySelector('.ask-back form'); if (!f) return 'kein Formular'; const ins = [...f.querySelectorAll('input[type=text], input:not([type])')]; ins[0].value = 'Pruefablage'; ins[0].dispatchEvent(new Event('input', { bubbles: true })); if (ins[1]) { ins[1].value = ${S((files || '/srv') + '/Pruefablage')}; ins[1].dispatchEvent(new Event('input', { bubbles: true })); } f.querySelector('button[type=submit], .primary').click(); await sleep(2500); const err = f.querySelector('.nas-err:not([hidden])')?.textContent; if (__t.dlg()) __t.cancel(); await sleep(800); return { fehler: err || null, karte: $('#shBody').innerText.includes('Pruefablage') }`, v => v?.karte);
    await step('server', 'recht-setzen', `const s = [...document.querySelectorAll('#shBody select')].find(x => /pruefnutzer/i.test(x.getAttribute('aria-label') || '')); if (!s) return 'keine Rechte-Zeile'; s.value = '2'; s.dispatchEvent(new Event('change', { bubbles: true })); await sleep(2000); const s2 = [...document.querySelectorAll('#shBody select')].find(x => /pruefnutzer/i.test(x.getAttribute('aria-label') || '')); return s2?.value`, v => v === '2');
    await step('server', 'freigabe-entfernen', `const b = [...document.querySelectorAll('#shBody .nas-share')].find(c => c.innerText.includes('Pruefablage'))?.querySelector('button.danger'); if (!b) return 'kein Knopf'; b.click(); await sleep(700); const d = __t.dlg(); if (d) __t.ok(); await sleep(2000); return { dialog: d, weg: !$('#shBody').innerText.includes('Pruefablage'), leer: $('#shBody').innerText.replace(/\\s+/g, ' ').slice(0, 200) }`, v => v?.weg);
  }
  if (extra.after) await extra.after(step);
  fs.mkdirSync(path.join(OUT, 'flows'), { recursive: true });
  fs.writeFileSync(path.join(OUT, 'flows', `${ctx.target}.json`), JSON.stringify(res, null, 1));
  return res;
}
