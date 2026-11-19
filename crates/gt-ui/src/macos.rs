//! Integraciones con AppKit: portapapeles, selector de carpetas, Dock, sonidos.

use std::path::PathBuf;

use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSModalResponseOK, NSOpenPanel, NSPasteboard, NSPasteboardTypeString,
    NSRequestUserAttentionType, NSSound, NSWorkspace,
};
use objc2_foundation::{NSString, NSURL};

pub fn clipboard_get() -> Option<String> {
    let pb = NSPasteboard::generalPasteboard();
    pb.stringForType(unsafe { NSPasteboardTypeString })
        .map(|s| s.to_string())
}

pub fn clipboard_set(text: &str) {
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    pb.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
}

/// Selector modal de carpeta para abrir un proyecto.
pub fn pick_folder() -> Option<PathBuf> {
    let mtm = MainThreadMarker::new()?;
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseDirectories(true);
    panel.setCanChooseFiles(false);
    panel.setAllowsMultipleSelection(false);
    panel.setPrompt(Some(&NSString::from_str("Abrir proyecto")));
    panel.setMessage(Some(&NSString::from_str("Elige la carpeta del proyecto")));
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    let urls = panel.URLs();
    let url = urls.firstObject()?;
    url.path().map(|p| PathBuf::from(p.to_string()))
}

/// Badge del ícono en el Dock (`None` lo quita).
pub fn set_badge(label: Option<&str>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let tile = app.dockTile();
    tile.setBadgeLabel(label.map(NSString::from_str).as_deref());
}

/// Rebote del Dock (solo si la app no está activa).
pub fn request_attention() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    app.requestUserAttention(NSRequestUserAttentionType::InformationalRequest);
}

pub fn play_sound(name: &str) {
    if let Some(s) = NSSound::soundNamed(&NSString::from_str(name)) {
        s.play();
    }
}

/// Abre un archivo con la app por defecto.
pub fn open_path(path: &std::path::Path) {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.display().to_string()));
    NSWorkspace::sharedWorkspace().openURL(&url);
}

pub fn open_url(url: &str) {
    if let Some(u) = NSURL::URLWithString(&NSString::from_str(url)) {
        NSWorkspace::sharedWorkspace().openURL(&u);
    }
}
