// QR-Code des PCs scannen (Handy, „Mit PC verbinden“). Kamera über getUserMedia im WebView – Android fragt dabei nach der
// Berechtigung „Kamera“ (Tauri/wry reicht die Anfrage weiter). Lesen mit zxing-wasm (MIT, darin ZXing-C++, Apache-2.0),
// ohne Google-Dienste und ohne Internet: Leser und WASM-Datei liegen in ui/vendor und werden erst beim ersten Scan geladen.
// rc.5: ersetzt den nativen ZXing-Scanner (gemessen 1 von 10 erkannt; so wie hier in AgrarOpen 10 von 10, Median 1,8 s).
//   const r = await QrScan.scan()   ->  Text | null (abgebrochen) | QrScan.TIPPEN (ohne Kamera: Code einfügen)
const QrScan = (() => {
  const { h } = Util;
  const TIPPEN = Symbol('tippen');
  const OPTS = { formats: ['QRCode'], tryHarder: true, tryRotate: true, maxNumberOfSymbols: 1 };
  let open = null;   // laufender Scan: { close(result) }

  // Leser einmal laden (Script aus ui/vendor; die WASM-Datei ebenfalls lokal, nie von jsDelivr)
  let ready = null;
  function reader() {
    return ready ??= new Promise((res, rej) => {
      const s = document.createElement('script');
      s.src = 'vendor/zxing-reader.js';
      s.onload = () => {
        ZXingWASM.prepareZXingModule({ overrides: { locateFile: (p, pre) => p.endsWith('.wasm') ? 'vendor/zxing_reader.wasm' : pre + p } });
        res(ZXingWASM);
      };
      s.onerror = () => { ready = null; rej(new Error('zxing')); };
      document.head.append(s);
    });
  }

  // Fehler von getUserMedia -> Art des Problems
  function problemOf(e) {
    const n = e?.name || '';
    if (n === 'NotAllowedError' || n === 'SecurityError' || n === 'PermissionDeniedError') return 'denied';
    if (n === 'NotFoundError' || n === 'OverconstrainedError' || n === 'DevicesNotFoundError') return 'none';
    if (n === 'NotReadableError' || n === 'TrackStartError' || n === 'AbortError') return 'busy';
    return 'other';
  }
  const problemText = p => ({
    denied: T('Unforget darf die Kamera nicht benutzen. Erlaube sie in den Android-Einstellungen unter Apps → Unforget → Berechtigungen – oder nimm „Code einfügen …“.'),
    none: T('Dieses Gerät hat keine passende Kamera. Nimm „Code einfügen …“.'),
    busy: T('Die Kamera ist gerade von einer anderen App belegt. Schließe sie und versuche es noch einmal – oder nimm „Code einfügen …“.'),
    other: T('Die Kamera lässt sich nicht starten. Versuche es noch einmal – oder nimm „Code einfügen …“.'),
  })[p];

  function scan() {
    if (open) return Promise.resolve(null);
    return new Promise(resolve => {
      let stream = null, stopped = false, run = 0, light = false, lightBusy = false, t0 = 0, frames = 0;
      const canvas = document.createElement('canvas');
      const ctx = canvas.getContext('2d', { willReadFrequently: true });
      const video = h('video', { class: 'qrs-video qrs-hidden', playsinline: true, muted: true, 'aria-hidden': 'true' });
      video.muted = true;
      const hint = h('p', { class: 'qrs-hint' }, T('Kamera startet …'));
      const frame = h('div', { class: 'qrs-frame', 'aria-hidden': 'true' });
      const msg = h('div', { class: 'qrs-msg', hidden: true });
      const lightBtn = h('button', { hidden: true, onclick: () => toggleLight() }, T('Licht an'));
      const root = h('div', { class: 'qrs', role: 'dialog', 'aria-modal': 'true', 'aria-label': T('QR-Code scannen') },
        video, frame, hint, msg,
        h('div', { class: 'qrs-bar' }, lightBtn, Util.btn('i-close', T('Abbrechen'), () => close(null))));

      const camOff = () => { stream?.getTracks().forEach(t => t.stop()); stream = null; };
      function close(result) {
        if (stopped) return;
        stopped = true; run++; camOff(); root.remove(); open = null;
        resolve(result);
      }
      open = { close };
      document.body.append(root);

      function showProblem(p) {
        camOff(); run++;
        video.classList.add('qrs-hidden'); frame.hidden = true; hint.hidden = true; lightBtn.hidden = true;
        msg.replaceChildren(h('p', {}, problemText(p)),
          h('div', { class: 'qrs-row' },
            h('button', { class: 'primary', onclick: () => close(TIPPEN) }, T('Code einfügen …')),
            p !== 'none' ? h('button', { onclick: () => start() }, T('Noch einmal versuchen')) : null));
        msg.hidden = false;
        Api.log('qr', 'Kamera: ' + p);
      }

      // Kamera öffnen; false = Problem (angezeigt) oder inzwischen geschlossen
      async function camera() {
        try {
          stream = await navigator.mediaDevices.getUserMedia({ audio: false, video: { facingMode: { ideal: 'environment' }, width: { ideal: 1280 }, height: { ideal: 720 } } });
        } catch (e) { if (!stopped) showProblem(problemOf(e)); return false; }
        if (stopped) { camOff(); return false; }
        video.srcObject = stream;
        await video.play().catch(() => {});
        return true;
      }

      async function start() {
        msg.hidden = true; frame.hidden = false; hint.hidden = false; hint.textContent = T('Kamera startet …');
        if (!navigator.mediaDevices?.getUserMedia) return showProblem('other');
        const zx = reader().catch(() => null);   // Leser parallel zur Kamera laden
        if (!await camera()) return;
        const z = await zx;
        if (!z) return showProblem('other');
        if (stopped) return;
        // Video erst zeigen, wenn es läuft (sonst zeigt das Android-WebView ein leeres Standardbild)
        video.classList.remove('qrs-hidden');
        hint.textContent = T('QR-Code vom PC in den Rahmen halten');
        const track = stream.getVideoTracks()[0];
        lightBtn.hidden = !track?.getCapabilities?.()?.torch;
        t0 = performance.now(); frames = 0;
        read(z, ++run);
      }

      // Bild für Bild lesen, bis ein QR-Code erkannt ist
      async function read(z, n) {
        while (!stopped && stream && n === run) {
          const vw = video.videoWidth, vh = video.videoHeight;
          if (video.readyState >= 2 && vw) {
            const s = Math.min(1, 1280 / Math.max(vw, vh)), w = Math.round(vw * s), hh = Math.round(vh * s);
            if (canvas.width !== w || canvas.height !== hh) { canvas.width = w; canvas.height = hh; }
            ctx.drawImage(video, 0, 0, w, hh);
            let text = null;
            try { text = (await z.readBarcodes(ctx.getImageData(0, 0, w, hh), OPTS)).find(x => x.isValid && x.text)?.text || null; }
            catch (e) { Api.log('qr', String(e)); }
            frames++;
            if (text && !stopped && n === run) {
              // Messung (Protokoll, ohne Inhalt): Zeit ab laufender Kamera bis erkannt
              Api.log('qr', `erkannt nach ${Math.round(performance.now() - t0)} ms, ${frames} Bilder, ${w}×${hh}${light ? ', Licht an' : ''}`);
              close(text);
              return;
            }
          }
          await new Promise(r => setTimeout(r, 60));
        }
      }

      // Licht an über torch. Licht aus NICHT über torch:false (brachte in AgrarOpen den Kamera-Dienst des WebViews zum
      // Absturz) – stattdessen Kamera schließen und ohne Licht neu öffnen. Knopf gesperrt, bis die Kamera wieder läuft.
      async function toggleLight() {
        if (lightBusy || stopped) return;
        const track = stream?.getVideoTracks()[0]; if (!track) return;
        lightBusy = true; lightBtn.disabled = true;
        try {
          if (!light) { await track.applyConstraints({ advanced: [{ torch: true }] }); light = true; return; }
          run++; light = false; camOff();
          await new Promise(r => setTimeout(r, 150));
          if (stopped || !await camera()) return;
          read(await reader(), ++run);
        } catch { lightBtn.hidden = true; }
        finally { lightBusy = false; lightBtn.disabled = false; lightBtn.textContent = light ? T('Licht aus') : T('Licht an'); }
      }

      start();
    });
  }

  // Zurück-Taste (main.js): offenen Scanner schließen
  const back = () => { if (!open) return false; open.close(null); return true; };

  return { scan, back, TIPPEN };
})();
