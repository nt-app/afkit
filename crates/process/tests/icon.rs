//! `icon_png` on system executables, and a GDI/USER handle leak check.

use std::path::PathBuf;

use afkit_process::{ProcessError, icon_png};
use parking_lot::Mutex;
use windows::Win32::System::Threading::{
    GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
};

/// Serialises the tests: the leak check counts handles of the whole process.
static GDI: Mutex<()> = Mutex::new(());

fn system32(file: &str) -> String {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    PathBuf::from(root)
        .join("System32")
        .join(file)
        .to_string_lossy()
        .into_owned()
}

/// Decodes a PNG: (width, height, RGBA pixels).
fn decode(png: &[u8]) -> (u32, u32, Vec<u8>) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .expect("PNG header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("buffer size")];
    let frame = reader.next_frame(&mut pixels).expect("PNG data");
    assert_eq!(frame.color_type, png::ColorType::Rgba);
    assert_eq!(frame.bit_depth, png::BitDepth::Eight);
    pixels.truncate(frame.buffer_size());
    (frame.width, frame.height, pixels)
}

fn gui_objects() -> (u32, u32) {
    // SAFETY: plain queries on the current-process pseudo handle.
    unsafe {
        let process = GetCurrentProcess();
        (
            GetGuiResources(process, GR_GDIOBJECTS),
            GetGuiResources(process, GR_USEROBJECTS),
        )
    }
}

#[test]
fn notepad_icon_at_16_and_32_px() {
    let _gdi = GDI.lock();
    for size in [16, 32] {
        let png = icon_png(&system32("notepad.exe"), size).expect("notepad icon");
        let (width, height, pixels) = decode(&png);
        assert_eq!((width, height), (size, size));
        let alphas: Vec<u8> = pixels.chunks_exact(4).map(|p| p[3]).collect();
        assert!(alphas.contains(&255), "some opaque pixels at {size} px");
        assert!(
            alphas.iter().any(|&a| a < 255),
            "some transparent pixels at {size} px"
        );
        assert!(
            pixels.chunks_exact(4).any(|p| p[0] != p[1] || p[1] != p[2]),
            "colored at {size} px"
        );
    }
}

#[test]
fn other_sizes_are_honoured() {
    let _gdi = GDI.lock();
    for size in [1, 20, 24, 48, 64, 256] {
        let png = icon_png(&system32("notepad.exe"), size).expect("notepad icon");
        let (width, height, _) = decode(&png);
        assert_eq!((width, height), (size, size));
    }
}

#[test]
fn executables_without_icons_get_the_stock_application_icon() {
    let _gdi = GDI.lock();
    // Rust test binaries carry no icon resource.
    let exe = std::env::current_exe().unwrap();
    let png = icon_png(&exe.to_string_lossy(), 32).expect("stock icon");
    let (width, height, pixels) = decode(&png);
    assert_eq!((width, height), (32, 32));
    assert!(pixels.chunks_exact(4).any(|p| p[3] != 0));
}

#[test]
fn dll_and_padded_paths_work() {
    let _gdi = GDI.lock();
    let png = icon_png(&format!("  {}  ", system32("shell32.dll")), 16).expect("shell32 icon");
    assert_eq!(decode(&png).0, 16);
}

#[test]
fn bad_input_is_rejected() {
    assert!(matches!(
        icon_png(&system32("notepad.exe"), 0),
        Err(ProcessError::InvalidArgument(_))
    ));
    assert!(matches!(
        icon_png(&system32("notepad.exe"), 257),
        Err(ProcessError::InvalidArgument(_))
    ));
    assert!(matches!(
        icon_png("", 16),
        Err(ProcessError::InvalidArgument(_))
    ));
    let missing = icon_png("C:\\definitely\\not\\here\\nothing.exe", 16);
    assert_eq!(
        missing,
        Err(ProcessError::NoIcon {
            path: "C:\\definitely\\not\\here\\nothing.exe".into()
        })
    );
}

#[test]
fn no_gdi_or_user_handles_leak() {
    let _gdi = GDI.lock();
    let notepad = system32("notepad.exe");
    let own = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    // Warm up: the shell caches some objects on first use.
    for _ in 0..3 {
        icon_png(&notepad, 32).unwrap();
        icon_png(&own, 16).unwrap();
    }
    let before = gui_objects();
    for round in 0..100 {
        icon_png(&notepad, if round % 2 == 0 { 16 } else { 32 }).unwrap();
        icon_png(&own, 32).unwrap();
        let _ = icon_png("C:\\definitely\\not\\here\\nothing.exe", 16);
    }
    let after = gui_objects();
    assert!(
        after.0 <= before.0,
        "GDI objects grew from {} to {}",
        before.0,
        after.0
    );
    assert!(
        after.1 <= before.1,
        "USER objects grew from {} to {}",
        before.1,
        after.1
    );
}
