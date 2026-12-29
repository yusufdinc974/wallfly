//! Hand-offs to the rest of the computer.
use std::path::{Path, PathBuf};
use std::process::Command;

/// Opens the photo in whatever app the computer uses for photos.
pub fn open(path: &Path) {
    #[cfg(windows)]
    let c = Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let c = Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let c = Command::new("xdg-open").arg(path).spawn();
    reap(c);
}

/// Shows the file in the file manager.
pub fn reveal(path: &Path) {
    #[cfg(windows)]
    let c = {
        use std::os::windows::process::CommandExt;
        // Explorer wants the quotes around the path only, not the whole switch.
        // A Windows path cannot itself contain a quote.
        Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn()
    };
    #[cfg(target_os = "macos")]
    let c = Command::new("open").arg("-R").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let c = Command::new("xdg-open").arg(path.parent().unwrap_or(path)).spawn();
    reap(c);
}

fn reap(c: std::io::Result<std::process::Child>) {
    if let Ok(mut c) = c {
        std::thread::spawn(move || c.wait());
    }
}

/// Puts the picture itself on the clipboard, ready to paste into a chat.
pub fn copy_image(path: PathBuf) {
    std::thread::spawn(move || {
        let Ok(b) = std::fs::read(&path) else { return };
        let Ok(d) = crate::decode::decode(&b, crate::meta::read(&b).orientation, None) else { return };
        let rgba: Vec<u8> = d.img.px.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
        let img = arboard::ImageData { width: d.img.w as usize, height: d.img.h as usize, bytes: rgba.into() };
        if let Ok(mut c) = arboard::Clipboard::new() {
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                // On Linux the clipboard lives only as long as its owner.
                use arboard::SetExtLinux;
                let _ = c.set().wait().image(img);
            }
            #[cfg(not(all(unix, not(target_os = "macos"))))]
            let _ = c.set_image(img);
        }
    });
}
