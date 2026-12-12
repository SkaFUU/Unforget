// Android-versionCode aus der App-Version (APK und Google Play gleich; tools/android.mjs, tools/play-publish.mjs).
//   x.y.z         -> x*10000 + y*100 + z        (0.1.8 -> 108, 0.4.5 -> 405, 1.0.0 -> 10000)
//   x.y.0-rc.N    -> Code(x.y.0) - 100 + N      (1.0.0-rc.1 -> 9901: über allen 0.x, unter 1.0.0)
// Vorabstände nur für x.y.0 und N 1–99 – sonst würde der Code einen echten Stand treffen (1.0.1-rc.1 = 10001 - 99 …).
export function versionCode(v) {
  const m = /^(\d+)\.(\d+)\.(\d+)(?:-rc\.(\d+))?$/.exec(String(v).trim());
  if (!m) throw new Error(`Version „${v}“: erwartet x.y.z oder x.y.0-rc.N`);
  const [a, b, c, rc] = [m[1], m[2], m[3], m[4]].map(x => x === undefined ? undefined : Number(x));
  if (b > 99 || c > 99) throw new Error(`Version „${v}“: Teile über 99 passen nicht in den versionCode`);
  const base = a * 10000 + b * 100 + c;
  if (rc === undefined) return base;
  if (c !== 0 || rc < 1 || rc > 99 || base < 100) throw new Error(`Version „${v}“: Vorabstand nur als x.y.0-rc.1 … rc.99`);
  return base - 100 + rc;
}
