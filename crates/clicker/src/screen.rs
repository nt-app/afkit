//! Screen helpers: cursor position, virtual-screen bounds, monitor hit-testing and pixel grabs
//! for the loupe. All coordinates are physical pixels in virtual-screen space, independent of the
//! process DPI awareness (every call runs under a per-monitor-v2 [`DpiScope`]).

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GdiFlush, GetDC, HBITMAP, HDC, HGDIOBJ, MONITOR_DEFAULTTONULL, MonitorFromPoint, ReleaseDC, SRCCOPY,
    SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::error::ClickerError;
use crate::types::{PixelGrab, Point, Rect};
use crate::win::DpiScope;

/// Largest `half` accepted by [`grab_rgba`] (a 1025 × 1025 pixel square).
pub const MAX_GRAB_HALF: u32 = 512;

/// Last successfully read cursor position, packed by [`pack_point`].
static LAST_CURSOR: AtomicU64 = AtomicU64::new(0);

pub(crate) fn pack_point(p: Point) -> u64 {
    (u64::from(p.x as u32) << 32) | u64::from(p.y as u32)
}

pub(crate) fn unpack_point(v: u64) -> Point {
    Point { x: (v >> 32) as u32 as i32, y: v as u32 as i32 }
}

/// Current cursor position in physical virtual-screen pixels.
///
/// When Windows cannot report it (secure desktop, locked session) the last known position is
/// returned instead, never a made-up `(0, 0)` in the middle of a run.
pub fn cursor_position() -> Point {
    try_cursor_position().unwrap_or_else(|| unpack_point(LAST_CURSOR.load(Ordering::Relaxed)))
}

/// Cursor position, or `None` when Windows refuses to report it.
pub(crate) fn try_cursor_position() -> Option<Point> {
    let _dpi = DpiScope::per_monitor_v2();
    let mut pt = POINT::default();
    // SAFETY: `pt` is a valid, writable POINT for the duration of the call.
    match unsafe { GetCursorPos(&mut pt) } {
        Ok(()) => {
            let p = Point::new(pt.x, pt.y);
            LAST_CURSOR.store(pack_point(p), Ordering::Relaxed);
            Some(p)
        }
        Err(err) => {
            log::trace!("GetCursorPos failed: {err}");
            None
        }
    }
}

/// Bounding rectangle of all monitors (the virtual screen) in physical pixels.
pub fn virtual_screen() -> Rect {
    let _dpi = DpiScope::per_monitor_v2();
    // SAFETY: GetSystemMetrics takes no pointers and has no preconditions.
    unsafe {
        Rect {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            width: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

/// Whether `p` lies on a connected monitor (gaps between monitors do not count).
pub(crate) fn is_on_monitor(p: Point) -> bool {
    let _dpi = DpiScope::per_monitor_v2();
    // SAFETY: plain value arguments; MONITOR_DEFAULTTONULL makes the call return null off-screen.
    let monitor = unsafe { MonitorFromPoint(POINT { x: p.x, y: p.y }, MONITOR_DEFAULTTONULL) };
    !monitor.is_invalid()
}

/// Copies the `(2·half + 1)²` pixels centred on `center` from the screen.
///
/// Uses GDI `BitBlt` into a top-down 32-bit DIB section and converts BGRA to RGBA with opaque
/// alpha. Areas outside every monitor come back black. Layered windows (such as the click-through
/// loupe) are not captured. Every GDI object is released on all paths.
pub fn grab_rgba(center: Point, half: u32) -> Result<PixelGrab, ClickerError> {
    if half > MAX_GRAB_HALF {
        return Err(ClickerError::InvalidArgument(format!("half must be at most {MAX_GRAB_HALF}, got {half}")));
    }
    let side = 2 * half + 1; // ≤ 1025, so the conversions below are lossless
    let side_i = side as i32;
    let pixels = (side as usize) * (side as usize);
    let _dpi = DpiScope::per_monitor_v2();

    // Drop order (reverse of declaration) restores the selection, deletes the bitmap, deletes the
    // memory DC and finally releases the screen DC.
    let screen = ScreenDc::get()?;
    let memory = MemoryDc::compatible_with(screen.0)?;
    let dib = DibSection::new(memory.0, side_i)?;
    let _selection = Selection::select(memory.0, dib.bitmap.into())?;

    // SAFETY: both DCs are valid for the duration of the call; the destination bitmap is
    // `side × side` pixels, matching the copied extent.
    unsafe {
        BitBlt(memory.0, 0, 0, side_i, side_i, Some(screen.0), center.x - half as i32, center.y - half as i32, SRCCOPY)
    }
    .map_err(|err| ClickerError::Screen(format!("BitBlt failed: {err}")))?;
    // SAFETY: no arguments; makes sure GDI finished writing into the DIB before we read it.
    let _ = unsafe { GdiFlush() };

    // SAFETY: CreateDIBSection allocated `pixels` 32-bit pixels at `dib.bits`; the section stays
    // alive until `dib` drops at the end of this function and nothing else writes to it now.
    let bgra = unsafe { std::slice::from_raw_parts(dib.bits.cast::<u8>(), pixels * 4) };
    let mut rgba = Vec::with_capacity(pixels * 4);
    for px in bgra.chunks_exact(4) {
        rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
    }
    Ok(PixelGrab { width: side, height: side, rgba })
}

/// The screen DC from `GetDC(NULL)`, released on drop.
struct ScreenDc(HDC);

impl ScreenDc {
    fn get() -> Result<Self, ClickerError> {
        // SAFETY: GetDC(NULL) has no preconditions; the result is checked below.
        let dc = unsafe { GetDC(None) };
        if dc.is_invalid() {
            return Err(ClickerError::Screen("GetDC failed".into()));
        }
        Ok(Self(dc))
    }
}

impl Drop for ScreenDc {
    fn drop(&mut self) {
        // SAFETY: the DC came from GetDC(NULL) and is released exactly once.
        unsafe { ReleaseDC(None, self.0) };
    }
}

/// A memory DC from `CreateCompatibleDC`, deleted on drop.
struct MemoryDc(HDC);

impl MemoryDc {
    fn compatible_with(dc: HDC) -> Result<Self, ClickerError> {
        // SAFETY: `dc` is a valid DC owned by the caller; the result is checked below.
        let memory = unsafe { CreateCompatibleDC(Some(dc)) };
        if memory.is_invalid() {
            return Err(ClickerError::Screen("CreateCompatibleDC failed".into()));
        }
        Ok(Self(memory))
    }
}

impl Drop for MemoryDc {
    fn drop(&mut self) {
        // SAFETY: the DC came from CreateCompatibleDC and is deleted exactly once, after the
        // bitmap selected into it was deselected (see the drop order in `grab_rgba`).
        if !unsafe { DeleteDC(self.0) }.as_bool() {
            log::warn!("DeleteDC failed");
        }
    }
}

/// A top-down 32-bit DIB section, deleted on drop.
struct DibSection {
    bitmap: HBITMAP,
    bits: *mut c_void,
}

impl DibSection {
    fn new(dc: HDC, side: i32) -> Result<Self, ClickerError> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: side,
                biHeight: -side, // negative: top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        // SAFETY: `info` describes a valid 32-bit DIB and outlives the call; `bits` receives the
        // pixel pointer owned by the returned bitmap.
        let bitmap = unsafe { CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
            .map_err(|err| ClickerError::Screen(format!("CreateDIBSection failed: {err}")))?;
        let dib = Self { bitmap, bits };
        if dib.bits.is_null() {
            return Err(ClickerError::Screen("CreateDIBSection returned no pixel buffer".into()));
        }
        Ok(dib)
    }
}

impl Drop for DibSection {
    fn drop(&mut self) {
        // SAFETY: the bitmap was created by CreateDIBSection, is no longer selected into a DC
        // (the `Selection` guard drops first) and is deleted exactly once.
        if !unsafe { DeleteObject(self.bitmap.into()) }.as_bool() {
            log::warn!("DeleteObject failed for the capture bitmap");
        }
    }
}

/// A `SelectObject` that is undone on drop.
struct Selection {
    dc: HDC,
    previous: HGDIOBJ,
}

impl Selection {
    fn select(dc: HDC, object: HGDIOBJ) -> Result<Self, ClickerError> {
        // SAFETY: `dc` and `object` are valid GDI handles owned by the caller.
        let previous = unsafe { SelectObject(dc, object) };
        if previous.is_invalid() {
            return Err(ClickerError::Screen("SelectObject failed".into()));
        }
        Ok(Self { dc, previous })
    }
}

impl Drop for Selection {
    fn drop(&mut self) {
        // SAFETY: puts back the object that was selected before `select`.
        unsafe { SelectObject(self.dc, self.previous) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Threading::{GR_GDIOBJECTS, GetCurrentProcess, GetGuiResources};

    #[test]
    fn point_packing_roundtrips() {
        for p in [Point::new(0, 0), Point::new(-1, 1), Point::new(i32::MIN, i32::MAX), Point::new(-3840, -2160)] {
            assert_eq!(unpack_point(pack_point(p)), p);
        }
    }

    #[test]
    fn virtual_screen_contains_the_cursor() {
        let screen = virtual_screen();
        assert!(screen.width > 0 && screen.height > 0, "{screen:?}");
        let cursor = cursor_position();
        assert!(screen.contains(cursor), "cursor {cursor:?} outside {screen:?}");
        assert!(is_on_monitor(cursor));
        // The primary monitor always contains the origin.
        assert!(is_on_monitor(Point::new(0, 0)));
        assert!(!is_on_monitor(Point::new(screen.x - 10_000, screen.y - 10_000)));
    }

    #[test]
    fn grab_has_the_requested_size_and_opaque_alpha() {
        let center = cursor_position();
        for half in [0u32, 1, 7, 16] {
            let grab = grab_rgba(center, half).unwrap();
            let side = 2 * half + 1;
            assert_eq!((grab.width, grab.height), (side, side));
            assert_eq!(grab.rgba.len(), (side * side * 4) as usize);
            assert!(grab.rgba.chunks_exact(4).all(|px| px[3] == 255));
        }
    }

    #[test]
    fn grab_outside_every_monitor_is_black() {
        let screen = virtual_screen();
        let far = Point::new(screen.x - 5_000, screen.y - 5_000);
        let grab = grab_rgba(far, 2).unwrap();
        assert!(grab.rgba.chunks_exact(4).all(|px| px == [0, 0, 0, 255]), "{:?}", &grab.rgba[..8]);
    }

    #[test]
    fn grab_rejects_oversized_requests() {
        let err = grab_rgba(Point::new(0, 0), MAX_GRAB_HALF + 1).unwrap_err();
        assert_eq!(err.kind(), "invalidArgument");
        assert!(grab_rgba(Point::new(0, 0), MAX_GRAB_HALF).is_ok());
    }

    #[test]
    fn grab_does_not_leak_gdi_objects() {
        let gdi_objects = || {
            // SAFETY: the pseudo handle of the current process is always valid.
            unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) }
        };
        let center = cursor_position();
        // Warm up (GDI may lazily create per-thread or per-process objects).
        for _ in 0..5 {
            grab_rgba(center, 8).unwrap();
        }
        let before = gdi_objects();
        for _ in 0..300 {
            grab_rgba(center, 8).unwrap();
        }
        let after = gdi_objects();
        // Other tests run in parallel threads of this process and briefly own GDI objects too,
        // so allow some noise; a leak would add at least 300.
        assert!(after <= before + 32, "GDI objects grew from {before} to {after}");
    }
}
