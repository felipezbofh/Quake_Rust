//! Embedded cross-platform application icon (`winit` window icon + macOS Dock icon).

use winit::window::Icon;

pub const ICON_PNG_256: &[u8] = include_bytes!("../../../assets/icons/librequake-rs-256.png");
#[cfg(any(target_os = "macos", test))]
pub const ICON_PNG_512: &[u8] = include_bytes!("../../../assets/icons/librequake-rs.png");

/// Decode the embedded `256x256` RGBA PNG for the cross-platform `winit` window/taskbar icon.
pub fn load_window_icon() -> Option<Icon> {
    let img = image::load_from_memory_with_format(ICON_PNG_256, image::ImageFormat::Png).ok()?;
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    Icon::from_rgba(rgba.into_raw(), w, h).ok()
}

/// Set the native macOS Dock and Cmd+Tab application icon at runtime.
#[cfg(target_os = "macos")]
pub fn apply_platform_app_icon() {
    use objc2::ClassType;
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::{MainThreadMarker, NSData};

    if let Some(mtm) = MainThreadMarker::new() {
        let data = NSData::with_bytes(ICON_PNG_512);
        if let Some(img) = NSImage::initWithData(NSImage::alloc(), &data) {
            let app = NSApplication::sharedApplication(mtm);
            unsafe {
                app.setApplicationIconImage(Some(&img));
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn apply_platform_app_icon() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_app_icon_decodes_cleanly() {
        assert!(load_window_icon().is_some(), "256x256 window icon must decode");

        let img256 = image::load_from_memory_with_format(ICON_PNG_256, image::ImageFormat::Png)
            .expect("decode 256 PNG")
            .into_rgba8();
        assert_eq!(img256.dimensions(), (256, 256));

        let img512 = image::load_from_memory_with_format(ICON_PNG_512, image::ImageFormat::Png)
            .expect("decode 512 PNG")
            .into_rgba8();
        assert_eq!(img512.dimensions(), (512, 512));
        assert_eq!(img512.get_pixel(0, 0)[3], 0, "outer corner must be transparent");
        assert_eq!(img512.get_pixel(256, 256)[3], 255, "center emblem must be opaque");
    }
}
