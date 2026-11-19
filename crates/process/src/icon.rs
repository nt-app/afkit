//! Executable icons as PNG.
//!
//! The icon is extracted at the requested size (`SHDefExtractIconW` picks the closest image and scales it),
//! read back as 32-bit pixels with `GetDIBits`, and encoded with the `png` crate. Every GDI and USER object
//! created on the way (icon, its two bitmaps, the memory DC) is released by an RAII guard.

use std::path::Path;

use windows::Win32::Foundation::S_OK;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    GetDIBits, GetObjectW, HBITMAP, HDC,
};
use windows::Win32::UI::Shell::{
    SHDefExtractIconW, SHGSI_ICONLOCATION, SHGetStockIconInfo, SHSTOCKICONINFO, SIID_APPLICATION,
};
use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, HICON, ICONINFO};
use windows::core::{Owned, PCWSTR};

use crate::ProcessError;
use crate::sys::{to_wide, wide_to_string};

/// Largest supported icon edge in pixels (the largest image an icon resource holds).
const MAX_ICON_SIZE: u32 = 256;
/// Sanity limit for bitmap dimensions read back from an icon (monochrome masks are twice as tall).
const MAX_BITMAP_EDGE: i32 = 2 * MAX_ICON_SIZE as i32;

/// The icon of the executable (or `.dll` / `.ico`) at `path` as a `size`×`size` PNG with alpha.
///
/// The app uses 16 and 32 px (24 and 48 px suit 150 % displays); any size in `1..=256` is accepted. A file
/// without an icon resource gets the stock Windows application icon, like in Explorer.
///
/// # Errors
/// [`ProcessError::InvalidArgument`] for an empty path or a size outside `1..=256`; [`ProcessError::NoIcon`]
/// when the file does not exist or no icon can be read; [`ProcessError::Os`] / [`ProcessError::Encode`] when
/// converting the icon fails.
pub fn icon_png(path: &str, size: u32) -> Result<Vec<u8>, ProcessError> {
    if size == 0 || size > MAX_ICON_SIZE {
        return Err(ProcessError::InvalidArgument(format!(
            "icon size must be 1..={MAX_ICON_SIZE} px, got {size}"
        )));
    }
    let path = path.trim();
    if path.is_empty() {
        return Err(ProcessError::InvalidArgument("icon path is empty".into()));
    }
    let no_icon = || ProcessError::NoIcon {
        path: path.to_owned(),
    };
    let icon = match extract_icon(path, 0, size) {
        Some(icon) => icon,
        None if Path::new(path).is_file() => stock_application_icon(size).ok_or_else(no_icon)?,
        None => return Err(no_icon()),
    };
    let image = icon_to_rgba(*icon)?.resized(size);
    encode_png(&image)
}

/// Extracts icon number `index` (negative: resource id) of `path` at `size` px.
fn extract_icon(path: &str, index: i32, size: u32) -> Option<Owned<HICON>> {
    let wide_path = to_wide(path);
    let mut large = HICON::default();
    // SAFETY: `wide_path` is NUL-terminated and outlives the call; `large` is a valid out pointer. The low word
    // of the size is the large icon size; no small icon is requested.
    let result = unsafe {
        SHDefExtractIconW(
            PCWSTR(wide_path.as_ptr()),
            index,
            0,
            Some(&raw mut large),
            None,
            size,
        )
    };
    // SAFETY: when set, `large` is a new icon that we own; `Owned` destroys it exactly once (a null one is skipped).
    let icon = unsafe { Owned::new(large) };
    (result == S_OK && !icon.is_invalid()).then_some(icon)
}

/// The stock "application" icon Explorer shows for executables without one.
fn stock_application_icon(size: u32) -> Option<Owned<HICON>> {
    let mut info = SHSTOCKICONINFO {
        cbSize: size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is writable and its `cbSize` is set, as the API requires. SHGSI_ICONLOCATION returns no handle.
    unsafe { SHGetStockIconInfo(SIID_APPLICATION, SHGSI_ICONLOCATION, &mut info) }.ok()?;
    extract_icon(&wide_to_string(&info.szPath), info.iIcon, size)
}

/// A straight-alpha RGBA image.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RgbaImage {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl RgbaImage {
    /// The image scaled to `size`×`size` (nearest neighbour); unchanged when it already has that size.
    fn resized(self, size: u32) -> Self {
        if self.width == size && self.height == size {
            return self;
        }
        let mut pixels = Vec::with_capacity(size as usize * size as usize * 4);
        for y in 0..size {
            let source_y = (u64::from(y) * u64::from(self.height) / u64::from(size)) as usize;
            for x in 0..size {
                let source_x = (u64::from(x) * u64::from(self.width) / u64::from(size)) as usize;
                let at = (source_y * self.width as usize + source_x) * 4;
                pixels.extend_from_slice(&self.pixels[at..at + 4]);
            }
        }
        Self {
            width: size,
            height: size,
            pixels,
        }
    }
}

/// A memory device context, deleted on drop.
struct MemoryDc(HDC);

impl MemoryDc {
    fn new() -> Result<Self, ProcessError> {
        // SAFETY: plain FFI call; the DC is deleted in `Drop`.
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return Err(ProcessError::os(
                "CreateCompatibleDC",
                &windows::core::Error::from_thread(),
            ));
        }
        Ok(Self(dc))
    }
}

impl Drop for MemoryDc {
    fn drop(&mut self) {
        // SAFETY: the DC was created by CreateCompatibleDC and is deleted exactly once.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

/// Reads an icon's pixels (color + alpha, or the AND mask for icons without alpha).
fn icon_to_rgba(icon: HICON) -> Result<RgbaImage, ProcessError> {
    let mut info = ICONINFO::default();
    // SAFETY: `info` is a valid out structure; the icon handle is alive for the call.
    unsafe { GetIconInfo(icon, &mut info) }.map_err(|e| ProcessError::os("GetIconInfo", &e))?;
    // SAFETY: GetIconInfo hands us new copies of both bitmaps, which we must delete; `Owned` deletes each one
    // exactly once (and skips a null color bitmap).
    let (color, mask) = unsafe { (Owned::new(info.hbmColor), Owned::new(info.hbmMask)) };
    let dc = MemoryDc::new()?;
    if !color.is_invalid() {
        let (width, height) = bitmap_size(*color)?;
        let mut bgra = read_bgra(&dc, *color, width, height)?;
        if !has_alpha(&bgra) {
            let mask_bits = if mask.is_invalid() {
                None
            } else {
                read_bgra(&dc, *mask, width, height).ok()
            };
            apply_mask(&mut bgra, mask_bits.as_deref());
        }
        bgra_to_rgba(&mut bgra);
        Ok(RgbaImage {
            width,
            height,
            pixels: bgra,
        })
    } else if !mask.is_invalid() {
        // Monochrome icon: one bitmap, AND mask on top of the XOR mask.
        let (width, double_height) = bitmap_size(*mask)?;
        let height = double_height / 2;
        if height == 0 {
            return Err(ProcessError::InvalidArgument(
                "monochrome icon mask is too small".into(),
            ));
        }
        let bits = read_bgra(&dc, *mask, width, height * 2)?;
        Ok(RgbaImage {
            width,
            height,
            pixels: monochrome_to_rgba(&bits, width, height),
        })
    } else {
        Err(ProcessError::InvalidArgument("icon has no bitmaps".into()))
    }
}

/// Width and height of a bitmap.
fn bitmap_size(bitmap: HBITMAP) -> Result<(u32, u32), ProcessError> {
    let mut info = BITMAP::default();
    // SAFETY: `info` is a writable BITMAP whose size is passed.
    let written = unsafe {
        GetObjectW(
            bitmap.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut info).cast()),
        )
    };
    if written == 0 {
        return Err(ProcessError::os(
            "GetObjectW",
            &windows::core::Error::from_thread(),
        ));
    }
    let valid = 1..=MAX_BITMAP_EDGE;
    if !valid.contains(&info.bmWidth) || !valid.contains(&info.bmHeight) {
        return Err(ProcessError::InvalidArgument(format!(
            "unexpected icon bitmap size {}×{}",
            info.bmWidth, info.bmHeight
        )));
    }
    Ok((info.bmWidth as u32, info.bmHeight as u32))
}

/// A bitmap's pixels as top-down 32-bit BGRA.
fn read_bgra(
    dc: &MemoryDc,
    bitmap: HBITMAP,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, ProcessError> {
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32), // negative: top-down rows
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    // SAFETY: `pixels` has room for `height` rows of `width` 32-bit pixels, exactly the format described by
    // `info` (32 bpp BI_RGB writes no color table); the bitmap is not selected into any DC.
    let lines = unsafe {
        GetDIBits(
            dc.0,
            bitmap,
            0,
            height,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    if lines != height as i32 {
        return Err(ProcessError::os(
            "GetDIBits",
            &windows::core::Error::from_thread(),
        ));
    }
    Ok(pixels)
}

fn has_alpha(bgra: &[u8]) -> bool {
    bgra.chunks_exact(4).any(|pixel| pixel[3] != 0)
}

/// Derives alpha from the AND mask (black = opaque, white = transparent); no mask means fully opaque.
fn apply_mask(bgra: &mut [u8], mask: Option<&[u8]>) {
    match mask {
        Some(mask) => {
            for (pixel, bit) in bgra.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                pixel[3] = if bit[0] == 0 { 255 } else { 0 };
            }
        }
        None => bgra.chunks_exact_mut(4).for_each(|pixel| pixel[3] = 255),
    }
}

fn bgra_to_rgba(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
}

/// Renders a monochrome icon (AND mask rows `0..height`, XOR mask rows `height..2*height`, as BGRA).
fn monochrome_to_rgba(bits: &[u8], width: u32, height: u32) -> Vec<u8> {
    let (width, height) = (width as usize, height as usize);
    let mut pixels = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let and = bits[(y * width + x) * 4] != 0;
            let xor = bits[((y + height) * width + x) * 4] != 0;
            pixels.extend_from_slice(match (and, xor) {
                (false, false) => &[0, 0, 0, 255],
                (false, true) => &[255, 255, 255, 255],
                (true, false) => &[0, 0, 0, 0],
                // "Invert screen" pixels cannot be expressed in a PNG; draw them black.
                (true, true) => &[0, 0, 0, 255],
            });
        }
    }
    pixels
}

fn encode_png(image: &RgbaImage) -> Result<Vec<u8>, ProcessError> {
    let encode_error = |e: png::EncodingError| ProcessError::Encode(e.to_string());
    let mut out = Vec::with_capacity(image.pixels.len() / 2 + 128);
    let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(encode_error)?;
    writer
        .write_image_data(&image.pixels)
        .map_err(encode_error)?;
    writer.finish().map_err(encode_error)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_sets_alpha() {
        let mut bgra = vec![10, 20, 30, 0, 40, 50, 60, 0];
        let mask = [0, 0, 0, 0, 255, 255, 255, 0];
        apply_mask(&mut bgra, Some(&mask));
        assert_eq!(bgra, vec![10, 20, 30, 255, 40, 50, 60, 0]);
        let mut opaque = vec![1, 2, 3, 0];
        apply_mask(&mut opaque, None);
        assert_eq!(opaque, vec![1, 2, 3, 255]);
    }

    #[test]
    fn alpha_detection() {
        assert!(!has_alpha(&[1, 2, 3, 0, 4, 5, 6, 0]));
        assert!(has_alpha(&[1, 2, 3, 0, 4, 5, 6, 1]));
        assert!(!has_alpha(&[]));
    }

    #[test]
    fn swaps_blue_and_red() {
        let mut pixels = vec![1, 2, 3, 4, 5, 6, 7, 8];
        bgra_to_rgba(&mut pixels);
        assert_eq!(pixels, vec![3, 2, 1, 4, 7, 6, 5, 8]);
    }

    #[test]
    fn monochrome_icons_render_all_four_cases() {
        // 4×1 icon: AND row then XOR row, as 32-bit pixels (only the blue byte matters).
        let and = [0u8, 0, 255, 255];
        let xor = [0u8, 255, 0, 255];
        let mut bits = Vec::new();
        for value in and.iter().chain(xor.iter()) {
            bits.extend_from_slice(&[*value, *value, *value, 0]);
        }
        let rgba = monochrome_to_rgba(&bits, 4, 1);
        assert_eq!(&rgba[0..4], &[0, 0, 0, 255]);
        assert_eq!(&rgba[4..8], &[255, 255, 255, 255]);
        assert_eq!(&rgba[8..12], &[0, 0, 0, 0]);
        assert_eq!(&rgba[12..16], &[0, 0, 0, 255]);
    }

    #[test]
    fn resize_keeps_or_scales() {
        let image = RgbaImage {
            width: 2,
            height: 2,
            pixels: (0u8..16).collect(),
        };
        assert_eq!(image.clone().resized(2), image);
        let up = image.clone().resized(4);
        assert_eq!((up.width, up.height, up.pixels.len()), (4, 4, 64));
        assert_eq!(&up.pixels[0..4], &[0, 1, 2, 3]);
        assert_eq!(&up.pixels[60..64], &[12, 13, 14, 15]);
        let down = image.resized(1);
        assert_eq!(down.pixels, vec![0, 1, 2, 3]);
        let tall = RgbaImage {
            width: 1,
            height: 2,
            pixels: vec![1, 1, 1, 1, 2, 2, 2, 2],
        };
        let square = tall.resized(2);
        assert_eq!(
            square.pixels,
            vec![1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2]
        );
    }

    #[test]
    fn encodes_valid_png() {
        let image = RgbaImage {
            width: 3,
            height: 2,
            pixels: vec![200; 24],
        };
        let png = encode_png(&image).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let decoder = png::Decoder::new(std::io::Cursor::new(png));
        let reader = decoder.read_info().unwrap();
        let info = reader.info();
        assert_eq!((info.width, info.height), (3, 2));
        assert_eq!(info.color_type, png::ColorType::Rgba);
    }

    #[test]
    fn rejects_bad_arguments() {
        assert!(matches!(
            icon_png("C:\\Windows\\notepad.exe", 0),
            Err(ProcessError::InvalidArgument(_))
        ));
        assert!(matches!(
            icon_png("C:\\Windows\\notepad.exe", 257),
            Err(ProcessError::InvalidArgument(_))
        ));
        assert!(matches!(
            icon_png("   ", 16),
            Err(ProcessError::InvalidArgument(_))
        ));
        assert!(matches!(
            icon_png("C:\\definitely\\not\\here\\nothing.exe", 16),
            Err(ProcessError::NoIcon { .. })
        ));
    }
}
