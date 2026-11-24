//! Integraciones con AppKit: portapapeles, confirmación al salir, Dock, sonidos.

use std::ffi::c_void;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication, NSModalResponse, NSPasteboard,
    NSPasteboardTypeString, NSRequestUserAttentionType, NSSound, NSView, NSWorkspace,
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

/// Muestra un sheet nativo de confirmación al salir. Llama a `on_done(true)` si
/// el usuario confirma que quiere salir.
pub fn confirm_quit(ns_view: NonNull<c_void>, on_done: impl Fn(bool) + 'static) {
    let Some(mtm) = MainThreadMarker::new() else {
        on_done(true);
        return;
    };
    // SAFETY: `ns_view` proviene de `RawWindowHandle::AppKit` de la ventana viva.
    let view: &NSView = unsafe { &*(ns_view.as_ptr().cast()) };
    let Some(window) = view.window() else {
        on_done(true);
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    app.activate();
    window.makeKeyAndOrderFront(None);

    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.setMessageText(&NSString::from_str("¿Salir de Vord?"));
    alert.setInformativeText(&NSString::from_str(
        "Hay procesos ejecutándose. Si sales ahora se cerrarán.",
    ));
    alert.addButtonWithTitle(&NSString::from_str("Salir"));
    let cancel = alert.addButtonWithTitle(&NSString::from_str("Cancelar"));
    cancel.setKeyEquivalent(&NSString::from_str("\x1b"));

    let keep = alert.clone();
    let block = RcBlock::new(move |resp: NSModalResponse| {
        let _ = &keep;
        on_done(resp == NSAlertFirstButtonReturn);
    });
    alert.beginSheetModalForWindow_completionHandler(&window, Some(&block));
}
