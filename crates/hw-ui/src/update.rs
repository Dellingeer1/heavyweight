use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use hw_core::paths;
use hw_core::update::{FEED_URL_ENV, UpdateState, Version, app_bundle_of, should_auto_check};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::ModifiersState;

use crate::{App, UpdateStatus, UserEvent, links, macos};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpdateIndicatorAction {
    Install,
    Restart,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UpdateIndicator {
    pub(crate) text: String,
    pub(crate) tooltip: String,
    pub(crate) action: Option<UpdateIndicatorAction>,
    pub(crate) accent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StartupPendingRestart {
    None,
    ClearState,
    ShowRestart(String),
}

pub(crate) fn update_indicator(status: Option<&UpdateStatus>) -> Option<UpdateIndicator> {
    let status = status?;
    let version = status
        .latest
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())?;
    match status.state.as_str() {
        "available" => Some(UpdateIndicator {
            text: format!("Actualización {version}"),
            tooltip: format!("Instalar Heavyweight {version}"),
            action: Some(UpdateIndicatorAction::Install),
            accent: false,
        }),
        "installing" => Some(UpdateIndicator {
            text: format!("Instalando {version}…"),
            tooltip: format!("Descargando e instalando Heavyweight {version}…"),
            action: None,
            accent: false,
        }),
        "installed" => Some(UpdateIndicator {
            text: format!("Reiniciar para usar {version}"),
            tooltip: format!("Reiniciar Heavyweight para usar {version}"),
            action: Some(UpdateIndicatorAction::Restart),
            accent: true,
        }),
        _ => None,
    }
}

pub(crate) fn openable_notes_url(status: &UpdateStatus) -> Option<&str> {
    status
        .notes_url
        .as_deref()
        .map(str::trim)
        .filter(|url| links::openable(url))
}

pub(crate) fn evaluate_pending_restart(
    current: &str,
    pending: Option<&str>,
) -> StartupPendingRestart {
    let Some(pending_raw) = pending.map(str::trim).filter(|s| !s.is_empty()) else {
        return StartupPendingRestart::None;
    };
    let (Ok(cur), Ok(pend)) = (Version::parse(current), Version::parse(pending_raw)) else {
        return StartupPendingRestart::None;
    };
    if pend > cur {
        StartupPendingRestart::ShowRestart(pend.to_string())
    } else {
        StartupPendingRestart::ClearState
    }
}

pub(crate) const UPDATE_CHECK_TIMEOUT: Duration = Duration::from_secs(2 * 60);
pub(crate) const AUTO_CHECK_RETRY_INTERVAL: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutoCheckTrigger {
    Startup,
    Focus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpdateCheckOrigin {
    Auto,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UpdateCheck {
    pub(crate) origin: UpdateCheckOrigin,
    pub(crate) started_at: Instant,
}

impl UpdateCheck {
    pub(crate) fn new(origin: UpdateCheckOrigin, now: Instant) -> Self {
        Self {
            origin,
            started_at: now,
        }
    }

    pub(crate) fn is_expired(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started_at) >= UPDATE_CHECK_TIMEOUT
    }
}

pub(crate) fn clear_expired_check(check: &mut Option<UpdateCheck>, now: Instant) {
    if check.is_some_and(|c| c.is_expired(now)) {
        *check = None;
    }
}

pub(crate) struct AutoCheckContext<'a> {
    pub(crate) trigger: AutoCheckTrigger,
    pub(crate) check_updates: bool,
    pub(crate) in_flight: bool,
    pub(crate) exe: Option<&'a Path>,
    pub(crate) feed_override: Option<&'a str>,
    pub(crate) last_check: Option<SystemTime>,
    pub(crate) last_auto_attempt: Option<SystemTime>,
    pub(crate) now: SystemTime,
}

fn should_retry_auto_check(last_attempt: Option<SystemTime>, now: SystemTime) -> bool {
    let Some(last) = last_attempt else {
        return true;
    };
    match now.duration_since(last) {
        Ok(elapsed) => elapsed >= AUTO_CHECK_RETRY_INTERVAL,
        Err(_) => true,
    }
}

pub(crate) fn should_launch_auto_check(ctx: &AutoCheckContext<'_>) -> bool {
    if !ctx.check_updates || ctx.in_flight {
        return false;
    }
    let has_feed_override = ctx.feed_override.is_some_and(|v| !v.trim().is_empty());
    if !has_feed_override && ctx.exe.and_then(app_bundle_of).is_none() {
        return false;
    }
    match ctx.trigger {
        AutoCheckTrigger::Startup => true,
        AutoCheckTrigger::Focus => {
            should_retry_auto_check(ctx.last_auto_attempt, ctx.now)
                && should_auto_check(ctx.last_check, ctx.now)
        }
    }
}

pub(crate) fn update_toast(
    status: &UpdateStatus,
    manual: bool,
    notified_version: Option<&str>,
) -> Option<String> {
    match status.state.as_str() {
        "available" => {
            let version = status.latest.as_deref().unwrap_or(&status.current);
            if !manual && notified_version == Some(version) {
                return None;
            }
            Some(format!("Hay una versión nueva: {version}"))
        }
        "up_to_date" if manual => Some(format!("Heavyweight está al día ({})", status.current)),
        "error" if manual => Some(
            status
                .message
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("No se pudo buscar actualizaciones")
                .to_string(),
        ),
        "installed" => {
            let version = status.latest.as_deref().unwrap_or(&status.current);
            Some(format!(
                "Heavyweight {version} instalado. Reinicia para usarlo."
            ))
        }
        _ => None,
    }
}

fn spawn_detached_update(exe: &Path, check_only: bool) -> Result<(), String> {
    let (script, action) = if check_only {
        (
            r#""$1" update --check --json --notify </dev/null >/dev/null 2>&1 &"#,
            "la búsqueda de actualizaciones",
        )
    } else {
        (
            r#""$1" update --json --notify </dev/null >/dev/null 2>&1 &"#,
            "la instalación de la actualización",
        )
    };
    let status = Command::new("/bin/sh")
        .args(["-c", script, "sh"])
        .arg(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("no se pudo lanzar {action}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("no se pudo lanzar {action} (estado {status})"))
    }
}

pub(crate) fn spawn_restart_helper(pid: u32, app_bundle: &Path) -> Result<(), String> {
    let pid_arg = pid.to_string();
    let status = Command::new("/bin/sh")
        .args([
            "-c",
            r#"(while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; /usr/bin/open "$2") </dev/null >/dev/null 2>&1 &"#,
            "sh",
            &pid_arg,
        ])
        .arg(app_bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("no se pudo lanzar el ayudante de reinicio: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "no se pudo lanzar el ayudante de reinicio (estado {status})"
        ))
    }
}

impl App {
    fn is_update_locked(&self) -> bool {
        self.update_status
            .as_ref()
            .is_some_and(|s| matches!(s.state.as_str(), "installing" | "installed"))
    }

    pub(crate) fn sync_pending_restart_on_startup(&mut self) {
        let path = paths::update_file();
        let mut state = UpdateState::load(&path);
        let current = env!("CARGO_PKG_VERSION");
        match evaluate_pending_restart(current, state.pending_restart_version.as_deref()) {
            StartupPendingRestart::None => {}
            StartupPendingRestart::ClearState => {
                state.pending_restart_version = None;
                if let Err(e) = state.save(&path) {
                    log::warn!("no se pudo limpiar el estado de actualización: {e}");
                }
            }
            StartupPendingRestart::ShowRestart(version) => {
                self.update_status = Some(UpdateStatus {
                    state: "installed".into(),
                    current: current.into(),
                    latest: Some(version),
                    notes_url: None,
                    message: None,
                });
                self.needs_redraw = true;
            }
        }
    }

    pub(crate) fn maybe_auto_check_updates(&mut self, trigger: AutoCheckTrigger) {
        let now_mono = Instant::now();
        clear_expired_check(&mut self.update_check, now_mono);
        let exe = std::env::current_exe().ok();
        let feed = std::env::var(FEED_URL_ENV).ok();
        let last_check = match trigger {
            AutoCheckTrigger::Startup => None,
            AutoCheckTrigger::Focus => UpdateState::load(&paths::update_file()).last_check_time(),
        };
        let now = SystemTime::now();
        let ctx = AutoCheckContext {
            trigger,
            check_updates: self.config.check_updates,
            in_flight: self.update_check.is_some() || self.is_update_locked(),
            exe: exe.as_deref(),
            feed_override: feed.as_deref(),
            last_check,
            last_auto_attempt: self.last_auto_update_attempt,
            now,
        };
        if !should_launch_auto_check(&ctx) {
            return;
        }
        let Some(exe) = exe else {
            return;
        };
        self.last_auto_update_attempt = Some(now);
        match spawn_detached_update(&exe, true) {
            Ok(()) => {
                self.update_check = Some(UpdateCheck::new(UpdateCheckOrigin::Auto, now_mono));
            }
            Err(e) => {
                log::warn!("actualización automática: {e}");
            }
        }
    }

    pub(crate) fn check_updates_manual(&mut self) {
        let now_mono = Instant::now();
        clear_expired_check(&mut self.update_check, now_mono);
        self.toast("Buscando actualizaciones…");
        if let Some(check) = &mut self.update_check {
            check.origin = UpdateCheckOrigin::Manual;
            return;
        }
        let exe = match std::env::current_exe() {
            Ok(path) => path,
            Err(e) => {
                log::warn!("actualización manual: no se pudo determinar el ejecutable: {e}");
                self.toast(format!("No se pudo buscar actualizaciones: {e}"));
                return;
            }
        };
        match spawn_detached_update(&exe, true) {
            Ok(()) => {
                self.update_check = Some(UpdateCheck::new(UpdateCheckOrigin::Manual, now_mono));
            }
            Err(e) => {
                log::warn!("actualización manual: {e}");
                self.toast(e);
            }
        }
    }

    pub(crate) fn request_install_update(&mut self) {
        if self.confirming_update || self.confirming_quit {
            return;
        }
        let Some(status) = self.update_status.as_ref() else {
            self.toast("No hay actualizaciones pendientes");
            return;
        };
        if status.state == "installing" {
            let version = status.latest.as_deref().unwrap_or(&status.current);
            self.toast(format!("Descargando Heavyweight {version}…"));
            return;
        }
        if status.state != "available" {
            self.toast("No hay actualizaciones pendientes");
            return;
        }
        let Some(version) = status
            .latest
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
        else {
            self.toast("No hay actualizaciones pendientes");
            return;
        };
        let has_notes = openable_notes_url(status).is_some();
        if let Some(w) = &self.window
            && let Ok(RawWindowHandle::AppKit(h)) = w.window_handle().map(|h| h.as_raw())
        {
            w.set_minimized(false);
            self.confirming_update = true;
            self.modifiers = ModifiersState::empty();
            let proxy = self.event_proxy.clone();
            macos::confirm_install_update(h.ns_view, &version, has_notes, move |choice| {
                let _ = proxy.send_event(UserEvent::UpdateInstallConfirm(choice));
            });
        }
    }

    pub(crate) fn handle_update_install_choice(&mut self, choice: macos::UpdateDialogChoice) {
        self.confirming_update = false;
        self.modifiers = ModifiersState::empty();
        match choice {
            macos::UpdateDialogChoice::Install => self.start_install_update(),
            macos::UpdateDialogChoice::OpenNotes => {
                if let Some(url) = self.update_status.as_ref().and_then(openable_notes_url) {
                    macos::open_url(url);
                }
            }
            macos::UpdateDialogChoice::Cancel => {}
        }
    }

    fn start_install_update(&mut self) {
        let Some(prev) = self.update_status.clone() else {
            self.toast("No hay actualizaciones pendientes");
            return;
        };
        if prev.state != "available" {
            self.toast("No hay actualizaciones pendientes");
            return;
        }
        let Some(version) = prev
            .latest
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
        else {
            self.toast("No hay actualizaciones pendientes");
            return;
        };
        let exe = match std::env::current_exe() {
            Ok(path) => path,
            Err(e) => {
                log::warn!(
                    "instalación de actualización: no se pudo determinar el ejecutable: {e}"
                );
                self.toast(format!("No se pudo instalar la actualización: {e}"));
                return;
            }
        };
        match spawn_detached_update(&exe, false) {
            Ok(()) => {
                self.update_install_prev = Some(prev.clone());
                self.update_status = Some(UpdateStatus {
                    state: "installing".into(),
                    ..prev
                });
                self.toast(format!("Descargando Heavyweight {version}…"));
                self.needs_redraw = true;
            }
            Err(e) => {
                log::warn!("instalación de actualización: {e}");
                self.toast(e);
            }
        }
    }

    pub(crate) fn request_restart(&mut self, el: &ActiveEventLoop) {
        if self.confirming_quit || self.confirming_update {
            return;
        }
        let bundle = std::env::current_exe()
            .ok()
            .as_deref()
            .and_then(app_bundle_of);
        let Some(app_bundle) = bundle else {
            self.toast("El reinicio automático solo funciona desde la app instalada (.app).");
            return;
        };
        self.pending_restart_app = Some(app_bundle);
        self.quit(el);
    }

    pub(crate) fn click_update_indicator(&mut self, el: &ActiveEventLoop) {
        let Some(ind) = update_indicator(self.update_status.as_ref()) else {
            return;
        };
        match ind.action {
            Some(UpdateIndicatorAction::Install) => self.request_install_update(),
            Some(UpdateIndicatorAction::Restart) => self.request_restart(el),
            None => {}
        }
    }

    pub(crate) fn handle_update_status(&mut self, status: UpdateStatus) {
        let origin = self.update_check.take().map(|c| c.origin);
        let manual = origin == Some(UpdateCheckOrigin::Manual);
        let version = status.latest.as_deref().unwrap_or(&status.current);
        let installing_prev = self.update_install_prev.take();
        if status.state == "error" {
            let detail = status
                .message
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("error desconocido");
            log::warn!("actualización: estado=error mensaje={detail}");
            if let Some(prev) = installing_prev {
                let msg = status
                    .message
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("No se pudo instalar la actualización");
                self.toast(msg);
                self.update_status = Some(prev);
                self.needs_redraw = true;
                return;
            }
        } else {
            log::info!("actualización: estado={} versión={version}", status.state);
        }
        if let Some(prev) = installing_prev
            && status.state != "installed"
        {
            self.update_install_prev = Some(prev);
            return;
        }
        if let Some(msg) = update_toast(&status, manual, self.notified_update_version.as_deref()) {
            if status.state == "available" {
                self.notified_update_version = Some(version.to_string());
            }
            self.toast(msg);
        }
        self.update_status = Some(status);
        self.needs_redraw = true;
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, UNIX_EPOCH};

    use hw_core::update::AUTO_CHECK_INTERVAL;

    use super::*;

    fn status(
        state: &str,
        current: &str,
        latest: Option<&str>,
        message: Option<&str>,
    ) -> UpdateStatus {
        UpdateStatus {
            state: state.into(),
            current: current.into(),
            latest: latest.map(str::to_string),
            notes_url: None,
            message: message.map(str::to_string),
        }
    }

    #[test]
    fn marca_en_curso_vence_tras_el_tiempo_limite() {
        let start = Instant::now();
        let mut check = Some(UpdateCheck::new(UpdateCheckOrigin::Auto, start));

        clear_expired_check(&mut check, start);
        assert!(check.is_some());

        clear_expired_check(
            &mut check,
            start + UPDATE_CHECK_TIMEOUT - Duration::from_secs(1),
        );
        assert!(check.is_some());

        clear_expired_check(&mut check, start + UPDATE_CHECK_TIMEOUT);
        assert!(check.is_none());

        let mut manual = Some(UpdateCheck::new(UpdateCheckOrigin::Manual, start));
        clear_expired_check(
            &mut manual,
            start + UPDATE_CHECK_TIMEOUT + Duration::from_secs(30),
        );
        assert!(manual.is_none());
    }

    #[test]
    fn decide_cuando_lanzar_revision_automatica() {
        let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let recent = Some(now - Duration::from_secs(60));
        let stale = Some(now - AUTO_CHECK_INTERVAL);
        let app_exe = PathBuf::from("/Applications/Heavyweight.app/Contents/MacOS/heavyweight");
        let dev_exe = PathBuf::from("/tmp/target/release/heavyweight");
        let base = AutoCheckContext {
            trigger: AutoCheckTrigger::Startup,
            check_updates: true,
            in_flight: false,
            exe: Some(&app_exe),
            feed_override: None,
            last_check: None,
            last_auto_attempt: None,
            now,
        };

        assert!(should_launch_auto_check(&AutoCheckContext {
            last_check: recent,
            ..base
        }));
        assert!(!should_launch_auto_check(&AutoCheckContext {
            check_updates: false,
            ..base
        }));
        assert!(!should_launch_auto_check(&AutoCheckContext {
            in_flight: true,
            ..base
        }));
        assert!(!should_launch_auto_check(&AutoCheckContext {
            exe: Some(&dev_exe),
            ..base
        }));
        assert!(!should_launch_auto_check(&AutoCheckContext {
            exe: Some(&dev_exe),
            feed_override: Some("   "),
            ..base
        }));
        assert!(should_launch_auto_check(&AutoCheckContext {
            exe: Some(&dev_exe),
            feed_override: Some("file:///tmp/release.json"),
            last_check: recent,
            ..base
        }));
        assert!(!should_launch_auto_check(&AutoCheckContext {
            trigger: AutoCheckTrigger::Focus,
            last_check: recent,
            ..base
        }));
        assert!(should_launch_auto_check(&AutoCheckContext {
            trigger: AutoCheckTrigger::Focus,
            last_check: stale,
            ..base
        }));
        assert!(should_launch_auto_check(&AutoCheckContext {
            trigger: AutoCheckTrigger::Focus,
            ..base
        }));
    }

    #[test]
    fn foco_no_reintenta_antes_de_una_hora_desde_el_ultimo_intento() {
        let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let stale = Some(now - AUTO_CHECK_INTERVAL);
        let app_exe = PathBuf::from("/Applications/Heavyweight.app/Contents/MacOS/heavyweight");
        let base = AutoCheckContext {
            trigger: AutoCheckTrigger::Focus,
            check_updates: true,
            in_flight: false,
            exe: Some(&app_exe),
            feed_override: None,
            last_check: None,
            last_auto_attempt: None,
            now,
        };

        assert!(!should_launch_auto_check(&AutoCheckContext {
            last_auto_attempt: Some(now - Duration::from_secs(60)),
            ..base
        }));
        assert!(!should_launch_auto_check(&AutoCheckContext {
            last_check: stale,
            last_auto_attempt: Some(now - AUTO_CHECK_RETRY_INTERVAL + Duration::from_secs(1)),
            ..base
        }));
        assert!(should_launch_auto_check(&AutoCheckContext {
            last_auto_attempt: Some(now - AUTO_CHECK_RETRY_INTERVAL),
            ..base
        }));
        assert!(should_launch_auto_check(&AutoCheckContext {
            last_check: stale,
            last_auto_attempt: Some(now - AUTO_CHECK_RETRY_INTERVAL - Duration::from_secs(60)),
            ..base
        }));
        assert!(!should_launch_auto_check(&AutoCheckContext {
            last_check: Some(now - Duration::from_secs(60)),
            last_auto_attempt: Some(now - AUTO_CHECK_RETRY_INTERVAL),
            ..base
        }));
        assert!(should_launch_auto_check(&AutoCheckContext {
            last_auto_attempt: Some(now + Duration::from_secs(60)),
            ..base
        }));
    }

    #[test]
    fn elige_toast_segun_estado_y_origen() {
        let up_to_date = status("up_to_date", "1.1.0", None, None);
        assert_eq!(
            update_toast(&up_to_date, true, None).as_deref(),
            Some("Heavyweight está al día (1.1.0)")
        );
        assert_eq!(update_toast(&up_to_date, false, None), None);

        let available = status("available", "1.1.0", Some("1.2.0"), None);
        assert_eq!(
            update_toast(&available, true, None).as_deref(),
            Some("Hay una versión nueva: 1.2.0")
        );
        assert_eq!(
            update_toast(&available, true, Some("1.2.0")).as_deref(),
            Some("Hay una versión nueva: 1.2.0")
        );
        assert_eq!(
            update_toast(&available, false, None).as_deref(),
            Some("Hay una versión nueva: 1.2.0")
        );
        assert_eq!(update_toast(&available, false, Some("1.2.0")), None);
        assert_eq!(
            update_toast(&available, false, Some("1.1.9")).as_deref(),
            Some("Hay una versión nueva: 1.2.0")
        );

        let err = status("error", "1.1.0", None, Some("Sin conexión a GitHub"));
        assert_eq!(
            update_toast(&err, true, None).as_deref(),
            Some("Sin conexión a GitHub")
        );
        assert_eq!(update_toast(&err, false, None), None);

        let empty_err = status("error", "1.1.0", None, Some("  "));
        assert_eq!(
            update_toast(&empty_err, true, None).as_deref(),
            Some("No se pudo buscar actualizaciones")
        );

        let installed = status("installed", "1.1.0", Some("1.2.0"), None);
        assert_eq!(
            update_toast(&installed, false, None).as_deref(),
            Some("Heavyweight 1.2.0 instalado. Reinicia para usarlo.")
        );
        assert_eq!(
            update_toast(&installed, true, None).as_deref(),
            Some("Heavyweight 1.2.0 instalado. Reinicia para usarlo.")
        );
    }

    #[test]
    fn indicador_segun_estado_de_actualizacion() {
        assert_eq!(update_indicator(None), None);
        assert_eq!(
            update_indicator(Some(&status("up_to_date", "1.1.0", None, None))),
            None
        );
        assert_eq!(
            update_indicator(Some(&status("error", "1.1.0", Some("1.2.0"), Some("err")))),
            None
        );
        assert_eq!(
            update_indicator(Some(&status("available", "1.1.0", None, None))),
            None
        );
        assert_eq!(
            update_indicator(Some(&status("available", "1.1.0", Some("  "), None))),
            None
        );

        let avail = update_indicator(Some(&status("available", "1.1.0", Some("1.2.0"), None)))
            .expect("indicador disponible");
        assert_eq!(avail.text, "Actualización 1.2.0");
        assert_eq!(avail.action, Some(UpdateIndicatorAction::Install));
        assert!(!avail.accent);

        let installing =
            update_indicator(Some(&status("installing", "1.1.0", Some("1.2.0"), None)))
                .expect("indicador instalando");
        assert_eq!(installing.text, "Instalando 1.2.0…");
        assert_eq!(installing.action, None);
        assert!(!installing.accent);

        let installed = update_indicator(Some(&status("installed", "1.1.0", Some("1.2.0"), None)))
            .expect("indicador instalado");
        assert_eq!(installed.text, "Reiniciar para usar 1.2.0");
        assert_eq!(installed.action, Some(UpdateIndicatorAction::Restart));
        assert!(installed.accent);
    }

    #[test]
    fn decision_al_arrancar_segun_pending_restart_version() {
        assert_eq!(
            evaluate_pending_restart("1.1.0", None),
            StartupPendingRestart::None
        );
        assert_eq!(
            evaluate_pending_restart("1.1.0", Some("  ")),
            StartupPendingRestart::None
        );
        assert_eq!(
            evaluate_pending_restart("1.1.0", Some("no-es-version")),
            StartupPendingRestart::None
        );
        assert_eq!(
            evaluate_pending_restart("1.1.0", Some("1.1.0")),
            StartupPendingRestart::ClearState
        );
        assert_eq!(
            evaluate_pending_restart("1.1.0", Some("v1.1.0")),
            StartupPendingRestart::ClearState
        );
        assert_eq!(
            evaluate_pending_restart("1.1.0", Some("1.0.9")),
            StartupPendingRestart::ClearState
        );
        assert_eq!(
            evaluate_pending_restart("1.1.0", Some("1.2.0")),
            StartupPendingRestart::ShowRestart("1.2.0".into())
        );
        assert_eq!(
            evaluate_pending_restart("1.1.0", Some("v1.2.0")),
            StartupPendingRestart::ShowRestart("1.2.0".into())
        );
    }

    #[test]
    fn notes_url_solo_acepta_enlaces_abribles() {
        let mut s = status("available", "1.1.0", Some("1.2.0"), None);
        assert_eq!(openable_notes_url(&s), None);

        s.notes_url = Some("https://github.com/Dellingeer1/heavyweight/releases/tag/v1.2.0".into());
        assert_eq!(
            openable_notes_url(&s),
            Some("https://github.com/Dellingeer1/heavyweight/releases/tag/v1.2.0")
        );

        s.notes_url = Some("file:///etc/passwd".into());
        assert_eq!(openable_notes_url(&s), None);

        s.notes_url = Some("  ".into());
        assert_eq!(openable_notes_url(&s), None);
    }
}
