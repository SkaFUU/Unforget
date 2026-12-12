// Unforget-Website: passenden Download-Knopf nach vorne, Kopier-Knöpfe. Nichts gespeichert, keine Cookies, nichts gesendet.
(function () {
  // Download-Zeile: Gerät erkennen (ohne JavaScript bleiben alle Knöpfe sichtbar)
  var row = document.getElementById('dl');
  if (row) {
    var ua = navigator.userAgent || '';
    var os = /Android/i.test(ua) ? 'android' : /Windows/i.test(ua) ? 'win' : /Linux|X11|CrOS/i.test(ua) ? 'linux' : '';
    // Server-Seite: am PC wird meist das Linux-Paket für den Server geladen
    if (row.getAttribute('data-page') === 'server' && os === 'win') os = 'linux';
    var b = os && row.querySelector('[data-os="' + os + '"]');
    if (b) {
      var old = row.querySelector('.btn.main');
      if (old && old !== b) old.classList.remove('main');
      b.classList.add('main');
      row.insertBefore(b, row.firstChild);
      var hint = document.getElementById('dlHint');
      if (hint) hint.hidden = false;
    }
  }
  // Kopier-Knöpfe an Code-Blöcken
  var boxes = document.querySelectorAll('.codebox');
  for (var i = 0; i < boxes.length; i++) (function (box) {
    var btn = box.querySelector('.copy'), code = box.querySelector('code');
    if (!btn || !code) return;
    var label = btn.textContent;
    btn.hidden = false;
    btn.addEventListener('click', function () {
      var text = code.textContent;
      var done = function () { btn.textContent = btn.getAttribute('data-done') || '✓'; setTimeout(function () { btn.textContent = label; }, 1800); };
      if (navigator.clipboard && navigator.clipboard.writeText) navigator.clipboard.writeText(text).then(done, function () { select(code); });
      else select(code);
    });
  })(boxes[i]);
  function select(el) { var r = document.createRange(); r.selectNodeContents(el); var s = window.getSelection(); s.removeAllRanges(); s.addRange(r); }
})();
