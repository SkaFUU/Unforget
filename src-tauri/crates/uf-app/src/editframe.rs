// Rahmen zum Bearbeiten von Word-/odt-Dateien (docview.js). Wie der Rahmen zum Ansehen (protocol.rs, docframe), nur
// dürfen hier zusätzlich die festen Skripte von odr-core laufen – erkannt an ihrer Prüfsumme (sha256). Alles andere,
// was in einem Dokument steckt, bleibt gesperrt: kein fremdes Skript, kein Netz, keine Formulare.
// Wichtig: In der App ist die Brücke zur App auch in diesem Rahmen vorhanden – darum hier nie 'unsafe-inline',
// 'unsafe-eval' oder eine Adresse als Skriptquelle eintragen.
// Nach jedem odr-Update und jeder Änderung an EDITFRAME_JS: node tools/odr-editframe.mjs --write
// (ohne --write prüft es nur). Der Test editframe_hash passt auf die Prüfsumme des Laders auf.
/// Prüfsummen der festen Skripte von odr-core (erzeugt, nicht von Hand ändern)
// odr-hashes:start
pub const ODR_HASHES: &str = "'sha256-3dBXO+LC7R3v4+pnzrFGngO+PpxClbi4qQnH0rNKUJc=' 'sha256-9tc7CMyUkYlG/R+cXGWJlfBbFwZeT7nrH1mw3TRCGd8=' 'sha256-EirLB0mmO+2GppFE3xKBCAhHSaqAROD3beUml9n0Xrw=' 'sha256-FuaOZBh1Kf69pJG4NNcm5sG/GVa3pyJaYTb/ZPnUkjY=' 'sha256-OPlNo+icGdDK1yODbXcKRugA2mngXFALq88hQcKXc2w=' 'sha256-OScwR4nrNuZtfiVG5FjRyquto3g6lfSf1IWUPKMGYfA=' 'sha256-PMZdUV6In/x4lt+40NMtjq8h8/21Kba8udRof2qdCDc=' 'sha256-SldcDrL21NqecN8+DQi/7NNEGPtzqw2MaQNJ3YPkz4Q=' 'sha256-frlwfth+s0A520L7SNVtVj7Rt6fNm6iM8bqg3bkCMdA=' 'sha256-hXG/NGOBUwVn1ZIRAkfSh5OH15lbHjVdB7J3YwvudNI=' 'sha256-hjBOSWmEQ8vL3PTMhLDFQbI7lcI2WnstDCPO0VcYvAc=' 'sha256-sJ9YVhRSgIsxV2XZ2ErENQimSITSSpASNwNqLa7VFsw=' 'sha256-t6wu3l5HNntYTFPMNWH2roAcyTcb/fQFPgpS01HHCiA=' 'sha256-vo0fUj7Et4S2+/stlTFVzh+YH67r03q6BZxQgA9Q8xE=' 'sha256-xs7jVlxtsdzUpMkogvtX39wncPLv9hjtyu21NR8qxco='";
pub const LOADER_HASH: &str = "sha256-kMaKMFRwuxoRC8N0kokhKiKyWh3mWTxnuuM3uJCZnpM=";
// odr-hashes:end

macro_rules! editframe_js { () => { r#"(function () {
  var done = false, wide = 0, URLA = /^(href|src|xlink:href|action|formaction|data|poster|background)$/i;
  var BAD = 'script,noscript,iframe,frame,frameset,object,embed,applet,base,form,portal,meta[http-equiv],link';
  function clean(d) {
    var n = d.querySelectorAll(BAD), i, j;
    for (i = n.length - 1; i >= 0; i--) n[i].remove();
    var all = d.getElementsByTagName('*');
    for (i = 0; i < all.length; i++) {
      for (j = all[i].attributes.length - 1; j >= 0; j--) {
        var a = all[i].attributes[j];
        if (/^on/i.test(a.name) || (URLA.test(a.name) && /^\s*(javascript|vbscript|data:text\/html)/i.test(a.value))) all[i].removeAttribute(a.name);
      }
    }
  }
  // Seite breiter als das Fenster (Handy): verkleinern
  function fitW() {
    var b = document.body, r = document.documentElement;
    if (!done || !b || r.clientWidth === wide) return;
    b.style.zoom = '';
    wide = r.clientWidth;
    if (r.scrollWidth > wide + 1) b.style.zoom = String(Math.max(0.25, wide / r.scrollWidth));
  }
  addEventListener('resize', fitW);
  addEventListener('click', function (e) {
    var a = e.target.closest && e.target.closest('a[href]');
    if (a && a.getAttribute('href').charAt(0) !== '#') e.preventDefault();
  }, true);
  addEventListener('keydown', function (e) {
    if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 's') { e.preventDefault(); e.stopImmediatePropagation(); parent.postMessage({ ufKey: 'save' }, '*'); }
  }, true);
  // Stellen, an denen odr mehr zulässt, als die Datei verträgt (docedit.js: scan): line = hier kein neuer Absatz,
  // cut = nicht mit dem Absatz davor verbinden
  var line = {}, cut = {};
  function para(n) { n = n && n.nodeType !== 1 ? n.parentElement : n; return n && n.closest('x-p[data-odr-id]'); }
  function idOf(p) { return p.getAttribute('data-odr-id'); }
  function held(e) {
    var t = e.inputType || '', r = e.getTargetRanges && e.getTargetRanges()[0], s = getSelection();
    if (/^history/.test(t)) return false;
    if (!r && s.rangeCount) r = s.getRangeAt(0);
    if (!r) return false;
    var a = para(r.startContainer), b = para(r.endContainer), i, all;
    if (a && line[idOf(a)] && (t === 'insertParagraph' || (/^insertFrom/.test(t) && e.dataTransfer && /[\r\n]/.test(e.dataTransfer.getData('text/plain'))))) return true;
    all = document.querySelectorAll('x-p[data-odr-id]');
    // Löschen ohne Auswahl am Rand des Absatzes: Firefox nennt dafür keinen Bereich
    var m = /^delete.*(Backward|Forward)$/.exec(t);
    if (m && s.isCollapsed && s.rangeCount && a && a === b && para(s.anchorNode) === a) {
      var fwd = m[1] === 'Forward', q = document.createRange(), to = fwd ? all[Array.prototype.indexOf.call(all, a) + 1] : a;
      q.selectNodeContents(a);
      if (fwd) q.setStart(s.anchorNode, s.anchorOffset); else q.setEnd(s.anchorNode, s.anchorOffset);
      // ganz am Rand (Bilder dazwischen zählen als Inhalt, der Platzhalter im leeren Absatz nicht)
      if (to && cut[idOf(to)] && !q.toString() && !q.cloneContents().querySelector(a.textContent ? 'img,svg,br' : 'img,svg')) return true;
    }
    if (!b || a === b) return false;
    for (i = Array.prototype.indexOf.call(all, a) + 1; i < all.length; i++) {
      if (cut[idOf(all[i])]) return true;
      if (all[i] === b) break;
    }
    return false;
  }
  addEventListener('beforeinput', function (e) {
    if (!e.cancelable || !held(e)) return;
    e.preventDefault(); e.stopImmediatePropagation();
    parent.postMessage({ ufRefused: true }, '*');
  }, true);
  addEventListener('message', function (e) {
    if (done || e.source !== parent || !e.data || typeof e.data.ufHtml !== 'string') return;
    done = true;
    var hold = e.data.ufHold || {};
    [].concat(hold.line || []).forEach(function (i) { line[i] = 1; });
    [].concat(hold.cut || []).forEach(function (i) { cut[i] = 1; });
    var d = new DOMParser().parseFromString(e.data.ufHtml, 'text/html'), S = [];
    d.querySelectorAll('script').forEach(function (s) { S.push(s.textContent); });
    clean(d);
    document.replaceChild(document.adoptNode(d.documentElement), document.documentElement);
    // odr schreibt die Adresse der Seite als eigenes kleines Skript hinein (überall anders) – die setzt der Lader selbst
    window.odr = { hostOrigin: e.origin };
    S.forEach(function (t) {
      if (/^\s*window\.odr = window\.odr \|\| \{\};\s*window\.odr\.hostOrigin = "[^"]*";?\s*$/.test(t)) return;
      // läuft nur, wenn die Richtlinie die Prüfsumme kennt
      var s = document.createElement('script');
      s.textContent = t;
      document.body.appendChild(s);
    });
    fitW();
  });
  parent.postMessage({ ufFrame: 'ready' }, '*');
})();"# }; }
pub const EDITFRAME_JS: &str = editframe_js!();
pub const EDITFRAME_HTML: &str = concat!(
    r#"<!doctype html><html><head><meta charset="utf-8"><meta name="referrer" content="no-referrer"></head><body><script>"#,
    editframe_js!(),
    "</script></body></html>"
);

pub fn csp() -> String {
    format!("default-src 'none'; script-src '{LOADER_HASH}' {ODR_HASHES}; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; base-uri 'none'; form-action 'none'")
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use sha2::Digest;

    #[test]
    fn editframe_hash() {
        let h = base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(EDITFRAME_JS.as_bytes()));
        assert_eq!(LOADER_HASH, format!("sha256-{h}"), "node tools/odr-editframe.mjs --write");
        assert!(EDITFRAME_HTML.contains(&format!("<script>{EDITFRAME_JS}</script>")));
    }

    /// Skripte nur über Prüfsummen, sonst nichts
    #[test]
    fn editframe_only_hashes() {
        let csp = csp();
        let src = csp.split(';').find_map(|p| p.trim().strip_prefix("script-src ")).unwrap();
        let list: Vec<&str> = src.split(' ').collect();
        assert!(list.len() > 5);
        assert!(list.iter().all(|s| s.starts_with("'sha256-") && s.ends_with("='") && s.len() == 53), "{list:?}");
        assert!(csp.starts_with("default-src 'none';") && !csp.contains("unsafe-eval") && !csp.contains("connect-src") && !csp.contains("http"));
    }
}
