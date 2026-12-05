//! Integraciones con AppKit: portapapeles, diálogos, Dock, sonidos y estado de las pantallas.

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication, NSModalResponse, NSPasteboard,
    NSPasteboardTypeString, NSPasteboardURLReadingFileURLsOnlyKey, NSRequestUserAttentionType,
    NSSound, NSView, NSWorkspace, NSWorkspaceScreensDidSleepNotification,
    NSWorkspaceScreensDidWakeNotification,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSNotification, NSNumber, NSObject, NSOperationQueue, NSString, NSURL,
};
use winit::event_loop::EventLoopProxy;

use crate::UserEvent;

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

/// Activa la aplicación para traerla al primer plano (p. ej. cuando llega un
/// pedido desde Finder o el IPC).
pub fn activate_app() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    NSApplication::sharedApplication(mtm).activate();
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

struct ServicesIvars {
    proxy: EventLoopProxy<UserEvent>,
}

define_class!(
    // SAFETY:
    // - `NSObject` no tiene requisitos especiales de subclase.
    // - `ServicesProvider` no implementa `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ServicesIvars]
    struct ServicesProvider;

    impl ServicesProvider {
        /// Selector declarado en `Info.plist` (`NSMessage = openFolder`).
        /// Recibe las carpetas enviadas por Finder en el pasteboard.
        #[unsafe(method(openFolder:userData:error:))]
        fn open_folder(
            &self,
            pboard: Option<&NSPasteboard>,
            _user_data: Option<&NSString>,
            error: *mut *mut NSString,
        ) {
            let folders = pboard.map(read_folders_from_pasteboard).unwrap_or_default();
            if folders.is_empty() {
                if !error.is_null() {
                    // SAFETY: AppKit pasa un `NSString **` válido cuando pide el
                    // mensaje de error; la convención de NSServices espera un
                    // objeto autoreleased (+0).
                    unsafe {
                        *error = Retained::autorelease_ptr(NSString::from_str(
                            "No se recibieron carpetas para abrir en Heavyweight.",
                        ));
                    }
                }
                return;
            }
            if let Err(e) = self.ivars().proxy.send_event(UserEvent::OpenFolders(folders)) {
                log::warn!("no se pudo reenviar el servicio de Finder al event loop: {e}");
            }
        }
    }
);

impl ServicesProvider {
    fn new(mtm: MainThreadMarker, proxy: EventLoopProxy<UserEvent>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ServicesIvars { proxy });
        // SAFETY: `NSObject::init` siempre devuelve una instancia válida.
        unsafe { msg_send![super(this), init] }
    }
}

fn read_folders_from_pasteboard(pboard: &NSPasteboard) -> Vec<PathBuf> {
    let classes = NSArray::from_slice(&[NSURL::class()]);
    let yes = NSNumber::new_bool(true);
    let yes_obj: &AnyObject = yes.as_ref();
    // SAFETY: `NSPasteboardURLReadingFileURLsOnlyKey` es una constante global de AppKit.
    let key = unsafe { NSPasteboardURLReadingFileURLsOnlyKey };
    let options = NSDictionary::from_slices(&[key], &[yes_obj]);
    // SAFETY: `classes` contiene `NSURL` (que implementa `NSPasteboardReading`) y
    // `options` usa la clave de lectura documentada con un `NSNumber` booleano.
    let Some(objects) = (unsafe { pboard.readObjectsForClasses_options(&classes, Some(&options)) })
    else {
        return Vec::new();
    };
    let mut folders = Vec::new();
    for obj in objects {
        if let Ok(url) = obj.downcast::<NSURL>()
            && url.isFileURL()
        {
            let resolved = url.filePathURL();
            let target = resolved.as_deref().unwrap_or(&url);
            if let Some(p) = target.path() {
                let path = PathBuf::from(p.to_string());
                if path.is_dir() {
                    folders.push(path);
                } else {
                    log::warn!(
                        "el servicio de Finder ignoró una ruta que no es carpeta: {}",
                        path.display()
                    );
                }
            }
        }
    }
    folders
}

/// Mantiene vivo al proveedor de servicios de macOS mientras dure la aplicación.
pub struct ServicesRegistration {
    _provider: Retained<ServicesProvider>,
}

impl Drop for ServicesRegistration {
    fn drop(&mut self) {
        if let Some(mtm) = MainThreadMarker::new() {
            // SAFETY: pasar `None` desregistra el proveedor al salir.
            unsafe { NSApplication::sharedApplication(mtm).setServicesProvider(None) };
        }
    }
}

/// Registra el servicio de Finder "Abrir en Heavyweight" en `NSApplication`.
/// Debe llamarse en el hilo principal antes de `EventLoop::run_app` para atender
/// también lanzamientos en frío.
pub fn register_services_provider(
    proxy: EventLoopProxy<UserEvent>,
) -> Option<ServicesRegistration> {
    let mtm = MainThreadMarker::new()?;
    let provider = ServicesProvider::new(mtm, proxy);
    let app = NSApplication::sharedApplication(mtm);
    let obj: &AnyObject = provider.as_ref();
    // SAFETY: `provider` hereda de `NSObject`, implementa `openFolder:userData:error:`
    // y permanece vivo mientras exista el `ServicesRegistration` devuelto.
    unsafe { app.setServicesProvider(Some(obj)) };
    Some(ServicesRegistration {
        _provider: provider,
    })
}
