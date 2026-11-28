//! Integraciones con AppKit: portapapeles, diálogos, Dock, sonidos y estado de las pantallas.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication, NSModalResponse, NSPasteboard,
    NSPasteboardTypeString, NSRequestUserAttentionType, NSSound, NSView, NSWorkspace,
    NSWorkspaceScreensDidSleepNotification, NSWorkspaceScreensDidWakeNotification,
};
use objc2_foundation::{NSNotification, NSOperationQueue, NSString, NSURL};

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
    show_sheet(
        ns_view,
        NSAlertStyle::Warning,
        "¿Salir de Heavyweight?",
        "Hay procesos ejecutándose. Si sales ahora se cerrarán.",
        &["Salir", "Cancelar"],
        on_done,
    );
}

/// Avisa que Heavyweight se cerrará por un error interno. Llama a `on_done` al
/// cerrar el aviso.
pub fn fatal_alert(ns_view: NonNull<c_void>, on_done: impl Fn() + 'static) {
    show_sheet(
        ns_view,
        NSAlertStyle::Critical,
        "Heavyweight tuvo un error interno y se cerrará",
        "La sesión quedó guardada: al abrir Heavyweight vuelven tus proyectos y pestañas. \
         Los procesos de las terminales se cerrarán. El detalle está en \
         ~/.config/heavyweight/heavyweight.log.",
        &["Cerrar"],
        move |_| on_done(),
    );
}

/// Sheet de `NSAlert` sobre la ventana de `ns_view`. `on_done(true)` si se eligió
/// el primer botón; el último, si hay más de uno, también responde a `Esc`. Sin
/// ventana llama a `on_done(true)` de inmediato.
fn show_sheet(
    ns_view: NonNull<c_void>,
    style: NSAlertStyle,
    title: &str,
    text: &str,
    buttons: &[&str],
    on_done: impl Fn(bool) + 'static,
) {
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
    alert.setAlertStyle(style);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(text));
    for (i, b) in buttons.iter().enumerate() {
        let button = alert.addButtonWithTitle(&NSString::from_str(b));
        if i > 0 && i == buttons.len() - 1 {
            button.setKeyEquivalent(&NSString::from_str("\x1b"));
        }
    }

    let keep = alert.clone();
    let block = RcBlock::new(move |resp: NSModalResponse| {
        let _ = &keep;
        on_done(resp == NSAlertFirstButtonReturn);
    });
    alert.beginSheetModalForWindow_completionHandler(&window, Some(&block));
}

/// Llama a `on_change(true)` cuando las pantallas se apagan y a
/// `on_change(false)` cuando se encienden. AppKit no marca la ventana como
/// oculta en ese caso, y sin esto Heavyweight seguiría dibujando sin que nadie la vea.
pub fn observe_screens(on_change: impl Fn(bool) + 'static) {
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let queue = NSOperationQueue::mainQueue();
    let on_change = Rc::new(on_change);
    // SAFETY: constantes de AppKit, siempre inicializadas.
    let names = unsafe {
        [
            (NSWorkspaceScreensDidSleepNotification, true),
            (NSWorkspaceScreensDidWakeNotification, false),
        ]
    };
    for (name, asleep) in names {
        let f = on_change.clone();
        let block = RcBlock::new(move |_: NonNull<NSNotification>| f(asleep));
        // SAFETY: con la cola principal el bloque corre siempre en el hilo
        // principal, así que no necesita ser `Send`.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(name),
                None,
                Some(&queue),
                &block,
            )
        };
        // El observador vive lo que la app.
        std::mem::forget(token);
    }
}
