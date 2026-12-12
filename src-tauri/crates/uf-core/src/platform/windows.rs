// Windows: Vorschaubilder ueber die Shell (IShellItemImageFactory). Das ist derselbe Weg wie im Explorer:
// nutzt die installierten Codecs (HEIC ueber die HEIF-Erweiterung, Videos ueber Media Foundation),
// beachtet die EXIF-Drehung und kann den Thumbnail-Cache von Windows mitbenutzen.
use anyhow::{anyhow, Result};
use image::{DynamicImage, RgbImage};
use std::cell::Cell;
use std::ffi::c_void;
use std::path::Path;
use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    HBITMAP, HGDIOBJ,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::UI::Shell::{
    ISharedBitmap, IShellItem, IShellItemImageFactory, IThumbnailCache, LocalThumbnailCache, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK,
    SIIGBF_RESIZETOFIT, WTS_EXTRACT, WTS_FORCEEXTRACTION, WTS_SCALETOREQUESTEDSIZE,
};

// ---------- Teilen-Fenster von Windows („Teilen“ an andere Apps: Mail, WhatsApp, Nearby Share …) ----------
/// Vorbereitete Dateien. StorageFile ist ein „agiles“ WinRT-Objekt (darf zwischen Threads wandern),
/// windows-rs kennzeichnet das nur nicht als Send.
pub struct ShareFiles(Vec<windows::Storage::StorageFile>);
unsafe impl Send for ShareFiles {}

/// Dateien fuer das Teilen vorbereiten (ausserhalb des UI-Threads, kann dauern)
pub fn share_load(paths: &[std::path::PathBuf]) -> Result<ShareFiles> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut v = vec![];
    for p in paths {
        let f = windows::Storage::StorageFile::GetFileFromPathAsync(&HSTRING::from(p.as_os_str()))?.join()?;
        v.push(f);
    }
    if v.is_empty() {
        return Err(anyhow!("Keine Datei zum Teilen"));
    }
    Ok(ShareFiles(v))
}

/// Teilen-Fenster fuer ein Fenster zeigen (im UI-Thread aufrufen). Der vorige Handler wird entfernt.
pub fn share_show(hwnd: isize, files: ShareFiles, title: &str) -> Result<()> {
    use std::sync::atomic::{AtomicI64, Ordering};
    use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::IStorageItem;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::IDataTransferManagerInterop;
    static TOKEN: AtomicI64 = AtomicI64::new(0);
    let interop = windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    let hwnd = HWND(hwnd as *mut c_void);
    let mgr: DataTransferManager = unsafe { interop.GetForWindow(hwnd)? };
    let prev = TOKEN.swap(0, Ordering::SeqCst);
    if prev != 0 {
        let _ = mgr.RemoveDataRequested(prev);
    }
    let title = HSTRING::from(title);
    let items = std::sync::Mutex::new(Some(files));
    let token = mgr.DataRequested(&TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(move |_, args| {
        let args = args.ok()?;
        let data = args.Request()?.Data()?;
        data.Properties()?.SetTitle(&title)?;
        if let Some(files) = items.lock().ok().and_then(|mut x| x.take()) {
            let list: Vec<Option<IStorageItem>> = files.0.iter().filter_map(|f| f.cast::<IStorageItem>().ok()).map(Some).collect();
            data.SetStorageItems(&windows_collections::IIterable::<IStorageItem>::from(list), true)?;
        }
        Ok(())
    }))?;
    TOKEN.store(token, Ordering::SeqCst);
    unsafe { interop.ShowShareUIForWindow(hwnd)? };
    Ok(())
}

/// Grafikkarten in DXGI-Reihenfolge (= DirectML device_id), ohne Software-Adapter
pub fn gpus() -> Vec<(i32, String)> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
    let mut out = Vec::new();
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return out };
        let mut i = 0u32;
        while let Ok(a) = f.EnumAdapters1(i) {
            if let Ok(d) = a.GetDesc1() {
                if d.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) == 0 {
                    let n = d.Description.iter().position(|&c| c == 0).unwrap_or(d.Description.len());
                    out.push((i as i32, String::from_utf16_lossy(&d.Description[..n])));
                }
            }
            i += 1;
        }
    }
    out
}

thread_local! {
    static COM: Cell<bool> = const { Cell::new(false) };
}

fn com_init() {
    COM.with(|c| {
        if !c.get() {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            c.set(true);
        }
    });
}

// ---------- Dateien (Ordnen) ----------
fn wide0(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

/// Hat das Laufwerk einen Papierkorb? Nur fest eingebaute Laufwerke. Netzlaufwerke und USB-Sticks loeschen
/// sonst ohne Papierkorb (endgueltig) – das darf nie unbemerkt passieren.
pub fn has_recycle_bin(p: &Path) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumePathNameW};
    let mut buf = [0u16; 1024];
    unsafe {
        if GetVolumePathNameW(PCWSTR(wide0(p).as_ptr()), &mut buf).is_err() {
            return false;
        }
        GetDriveTypeW(PCWSTR(buf.as_ptr())) == 3 // DRIVE_FIXED
    }
}

/// Datei in den Papierkorb legen (nur aufrufen, wenn has_recycle_bin)
pub fn recycle(p: &Path) -> Result<()> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW};
    let mut w = wide0(p);
    w.push(0); // Liste mit doppelter Null
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(w.as_ptr()),
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_NOERRORUI.0 | FOF_SILENT.0) as u16,
        ..Default::default()
    };
    let r = unsafe { SHFileOperationW(&mut op) };
    if r != 0 || op.fAnyOperationsAborted.as_bool() || p.exists() {
        return Err(anyhow!("Papierkorb: Fehler {r}"));
    }
    Ok(())
}

/// Freier Platz fuer diesen Benutzer im Ordner (auch Netzwerkfreigabe); der Ordner muss nicht existieren
pub fn free_space(dir: &Path) -> Option<u64> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let p = dir.ancestors().find(|a| a.exists())?;
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide0(p).as_ptr()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// Frei und gesamt (Bytes) des Laufwerks
pub fn disk_space(dir: &Path) -> Option<(u64, u64)> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let p = dir.ancestors().find(|a| a.exists())?;
    let (mut free, mut total) = (0u64, 0u64);
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide0(p).as_ptr()), Some(&mut free), Some(&mut total), None) }.ok()?;
    Some((free, total))
}

/// Umbenennen/Verschieben auf demselben Laufwerk, ohne eine vorhandene Datei zu ueberschreiben
/// (std::fs::rename wuerde auf Windows ueberschreiben). Anderes Laufwerk -> Fehler, dann wird kopiert.
pub fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};
    unsafe { MoveFileExW(PCWSTR(wide0(from).as_ptr()), PCWSTR(wide0(to).as_ptr()), MOVE_FILE_FLAGS(0)) }.map_err(|e| std::io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
}

/// HBITMAP (32 bit, BGRA) -> Bild; Teiltransparentes (PNG) ist vormultipliziert: auf Schwarz, wie in der Vorschau
unsafe fn hbitmap_image(hbmp: HBITMAP) -> Result<DynamicImage> {
    let obj = HGDIOBJ(hbmp.0);
    let mut bm = BITMAP::default();
    if GetObjectW(obj, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void)) == 0 {
        return Err(anyhow!("GetObject"));
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    if w <= 0 || h <= 0 {
        return Err(anyhow!("leeres Bild"));
    }
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // von oben nach unten
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let dc = CreateCompatibleDC(None);
    let n = GetDIBits(dc, hbmp, 0, h as u32, Some(buf.as_mut_ptr() as *mut c_void), &mut bi, DIB_RGB_COLORS);
    let _ = DeleteDC(dc);
    if n == 0 {
        return Err(anyhow!("GetDIBits"));
    }
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for px in buf.chunks_exact(4) {
        rgb.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    let img = RgbImage::from_raw(w as u32, h as u32, rgb).ok_or_else(|| anyhow!("Puffer"))?;
    Ok(DynamicImage::ImageRgb8(img))
}

/// Bild mit der laengeren Seite hoechstens box_px, so wie der Explorer es zeigt (Codecs fuer HEIC, Videos usw.).
/// Immer frisch berechnet (WTS_FORCEEXTRACTION): Der Windows-Cache kennt nur Pfad und Aenderungsdatum und zeigt
/// sonst nach dem Drehen (Datum bleibt gleich) das alte Bild. Unforget hat ohnehin einen eigenen Cache nach Inhalt.
pub fn shell_image(path: &Path, box_px: u32) -> Result<DynamicImage> {
    com_init();
    unsafe {
        let p = HSTRING::from(path.as_os_str());
        let item: IShellItem = SHCreateItemFromParsingName(&p, None)?;
        let fresh = (|| -> Result<DynamicImage> {
            let tc: IThumbnailCache = CoCreateInstance(&LocalThumbnailCache, None, CLSCTX_INPROC_SERVER)?;
            let mut bmp: Option<ISharedBitmap> = None;
            tc.GetThumbnail(&item, box_px, WTS_EXTRACT | WTS_FORCEEXTRACTION | WTS_SCALETOREQUESTEDSIZE, Some(&mut bmp), None, None)?;
            let hb = bmp.ok_or_else(|| anyhow!("kein Bild"))?.GetSharedBitmap()?;
            hbitmap_image(hb)
        })();
        if let Ok(img) = fresh {
            return Ok(img);
        }
        // Rueckfall: der Weg ueber die Bild-Fabrik (kann den Windows-Cache benutzen)
        let factory: IShellItemImageFactory = item.cast()?;
        let size = SIZE { cx: box_px as i32, cy: box_px as i32 };
        let hbmp = factory.GetImage(size, SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK)?;
        let res = hbitmap_image(hbmp);
        let _ = DeleteObject(HGDIOBJ(hbmp.0));
        res
    }
}

/// Bild in voller Groesse ueber WIC (Windows Imaging Component: HEIC, AVIF, Raw-Formate mit installierter
/// Erweiterung). Ohne Thumbnail-Cache. Drehungen aus dem Container wendet WIC nicht an – das macht der Aufrufer.
pub fn wic_image(path: &Path) -> Result<DynamicImage> {
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat24bppRGB, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
        WICDecodeMetadataCacheOnDemand,
    };
    com_init();
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let p = HSTRING::from(path.as_os_str());
        let dec = f.CreateDecoderFromFilename(&p, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = dec.GetFrame(0)?;
        let conv = f.CreateFormatConverter()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat24bppRGB, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 {
            return Err(anyhow!("leeres Bild"));
        }
        let stride = w * 3;
        let mut buf = vec![0u8; (stride * h) as usize];
        conv.CopyPixels(std::ptr::null(), stride, &mut buf)?;
        let img = RgbImage::from_raw(w, h, buf).ok_or_else(|| anyhow!("Puffer"))?;
        Ok(DynamicImage::ImageRgb8(img))
    }
}

/// Akku vorhanden? Netzteil angesteckt? (None = unbekannt)
pub fn power() -> Option<crate::schedule::Power> {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    // BatteryFlag 128 = kein Akku, 255 = unbekannt; ACLineStatus 1 = am Netz
    let battery = s.BatteryFlag != 128 && s.BatteryFlag != 255;
    Some(crate::schedule::Power { battery, ac: s.ACLineStatus == 1 || !battery })
}

/// Netzlaufwerk (auch verbundenes Laufwerk wie Z:)?
pub fn is_remote_drive(p: &Path) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumePathNameW};
    let mut buf = [0u16; 1024];
    unsafe {
        if GetVolumePathNameW(PCWSTR(wide0(p).as_ptr()), &mut buf).is_err() {
            // Ordner gibt es noch nicht: Laufwerk aus dem Pfad
            let s = p.to_string_lossy();
            let root: Vec<u16> = format!("{}\\", &s[..s.find(':').map(|i| i + 1).unwrap_or(0)]).encode_utf16().chain([0]).collect();
            return GetDriveTypeW(PCWSTR(root.as_ptr())) == 4;
        }
        GetDriveTypeW(PCWSTR(buf.as_ptr())) == 4 // DRIVE_REMOTE
    }
}
/// ONNX-Sitzung ueber DirectML auf Grafikkarte id (DXGI-Reihenfolge wie gpus())
pub fn gpu_provider(b: ort::session::builder::SessionBuilder, id: i32) -> Result<ort::session::builder::SessionBuilder> {
    let e = |x: ort::Error<ort::session::builder::SessionBuilder>| anyhow!("ONNX Runtime: {x}");
    b.with_execution_providers([ort::ep::DirectML::default().with_device_id(id).build()])
        .map_err(e)?
        .with_memory_pattern(false)
        .map_err(e)?
        .with_parallel_execution(false)
        .map_err(e)
}

/// HEIC/AVIF ueber WIC (HEIF-Erweiterung aus dem Store)
pub fn heif_image(path: &Path) -> Option<Result<DynamicImage>> {
    Some(wic_image(path))
}

/// M23: Hintergrund-Thread „unter normal“ (Einlesen soll Anfragen nicht ausbremsen)
pub fn background_thread() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}
