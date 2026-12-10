use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use hw_core::ipc::Request;
use hw_core::paths;
use hw_core::update::{
    AvailableUpdate, Evaluation, Release, UpdateState, app_bundle_of, evaluate, feed_url,
};
use serde_json::{Map, Value};

const TARGET_APP_ENV: &str = "HEAVYWEIGHT_UPDATE_TARGET";
const PERMISSION_DENIED_MESSAGE: &str = "macOS no dejó reemplazar la app. Permite a Heavyweight en Configuración del Sistema → Privacidad y seguridad → Gestión de apps y vuelve a intentarlo.";
const SIGNATURE_MISMATCH_MESSAGE: &str =
    "La actualización no está firmada igual que esta app; no se instaló.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateReportState {
    UpToDate,
    Available,
    Installed,
    Error,
}

impl UpdateReportState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UpToDate => "up_to_date",
            Self::Available => "available",
            Self::Installed => "installed",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateReport {
    pub state: UpdateReportState,
    pub current: String,
    pub latest: Option<String>,
    pub notes_url: Option<String>,
    pub message: String,
}

impl UpdateReport {
    pub fn to_json_line(&self) -> String {
        let mut map = Map::new();
        map.insert(
            "state".into(),
            Value::String(self.state.as_str().to_string()),
        );
        map.insert("current".into(), Value::String(self.current.clone()));
        if let Some(latest) = &self.latest {
            map.insert("latest".into(), Value::String(latest.clone()));
        }
        if let Some(notes_url) = &self.notes_url {
            map.insert("notes_url".into(), Value::String(notes_url.clone()));
        }
        map.insert("message".into(), Value::String(self.message.clone()));
        serde_json::to_string(&Value::Object(map)).unwrap_or_default()
    }

    pub fn to_ipc_request(&self) -> Request {
        Request::UpdateStatus {
            state: self.state.as_str().to_string(),
            current: self.current.clone(),
            latest: self.latest.clone(),
            notes_url: self.notes_url.clone(),
            message: (!self.message.is_empty()).then(|| self.message.clone()),
        }
    }
}

pub fn resolve_target_app(
    override_target: Option<&str>,
    current_exe: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(raw) = override_target.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(raw));
    }
    current_exe.and_then(app_bundle_of)
}

pub fn staging_dir_path(target: &Path, pid: u32) -> Option<PathBuf> {
    let parent = target.parent()?;
    if parent.as_os_str().is_empty() {
        return None;
    }
    Some(parent.join(format!(".Heavyweight-update-{pid}")))
}

pub fn lock_file_path(state_path: &Path) -> PathBuf {
    state_path.with_file_name("update.lock")
}

pub fn designated_requirement(codesign_stderr: &str) -> Option<String> {
    for line in codesign_stderr.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("designated => ") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub fn curl_args(url: &str, version: &str) -> Vec<String> {
    vec![
        "-fsSL".into(),
        "--max-time".into(),
        "30".into(),
        "-H".into(),
        "Accept: application/vnd.github+json".into(),
        "-H".into(),
        format!("User-Agent: Heavyweight/{version}"),
        "-H".into(),
        "Cache-Control: no-cache".into(),
        url.into(),
    ]
}

pub fn run(args: &[String]) -> i32 {
    let current = env!("CARGO_PKG_VERSION");
    let mut check = false;
    let mut json = false;
    let mut notify = false;
    for arg in args {
        match arg.as_str() {
            "--check" => check = true,
            "--json" => json = true,
            "--notify" => notify = true,
            other => {
                let message = format!("opción desconocida para update: {other}");
                return emit(
                    UpdateReport {
                        state: UpdateReportState::Error,
                        current: current.into(),
                        latest: None,
                        notes_url: None,
                        message,
                    },
                    json,
                    2,
                );
            }
        }
    }

    let (report, exit_code) = run_update(current, &feed_url(), &paths::update_file(), check);
    if notify {
        notify_app(&report);
    }
    emit(report, json, exit_code)
}

fn notify_app(report: &UpdateReport) {
    let _ = crate::request(&report.to_ipc_request(), Duration::from_secs(1));
}

fn error_report(current: &str, message: String) -> (UpdateReport, i32) {
    (
        UpdateReport {
            state: UpdateReportState::Error,
            current: current.into(),
            latest: None,
            notes_url: None,
            message,
        },
        1,
    )
}

fn run_update(
    current: &str,
    url: &str,
    state_path: &Path,
    check_only: bool,
) -> (UpdateReport, i32) {
    let raw = match fetch_feed(url, current) {
        Ok(bytes) => bytes,
        Err(message) => return error_report(current, message),
    };

    let release: Release = match serde_json::from_slice(&raw) {
        Ok(r) => r,
        Err(e) => return error_report(current, format!("respuesta del feed inválida: {e}")),
    };

    match evaluate(current, &release) {
        Evaluation::UpToDate => {
            save_check_state(state_path, None);
            (
                UpdateReport {
                    state: UpdateReportState::UpToDate,
                    current: current.into(),
                    latest: None,
                    notes_url: None,
                    message: format!("Heavyweight {current} está actualizado"),
                },
                0,
            )
        }
        Evaluation::Available(avail) => {
            let latest = avail.version.to_string();
            save_check_state(state_path, Some(latest.clone()));
            let notes_url = (!avail.notes_url.is_empty()).then_some(avail.notes_url.clone());
            if check_only {
                return (
                    UpdateReport {
                        state: UpdateReportState::Available,
                        current: current.into(),
                        latest: Some(latest.clone()),
                        notes_url,
                        message: format!("Actualización disponible: {latest} (actual: {current})"),
                    },
                    0,
                );
            }
            match install_update(current, &avail, state_path) {
                Ok(()) => (
                    UpdateReport {
                        state: UpdateReportState::Installed,
                        current: current.into(),
                        latest: Some(latest.clone()),
                        notes_url,
                        message: format!(
                            "Heavyweight {latest} instalado; se usará al reiniciar la app."
                        ),
                    },
                    0,
                ),
                Err(message) => error_report(current, message),
            }
        }
        Evaluation::Invalid(message) => error_report(current, message),
    }
}

fn install_update(current: &str, avail: &AvailableUpdate, state_path: &Path) -> Result<(), String> {
    let override_target = std::env::var(TARGET_APP_ENV).ok();
    let current_exe = std::env::current_exe().ok();
    let target = resolve_target_app(override_target.as_deref(), current_exe.as_deref())
        .ok_or_else(|| "Solo se puede actualizar la app instalada.".to_string())?;
    if !target.is_dir() {
        return Err(format!(
            "La app destino no existe o no es un paquete válido: {}",
            target.display()
        ));
    }

    let pid = std::process::id();
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "No se pudo determinar la carpeta de la app destino.".to_string())?;
    ensure_writable_dir(parent, pid)?;

    let _lock = UpdateLock::acquire(&lock_file_path(state_path), pid)?;

    let staging_path = staging_dir_path(&target, pid)
        .ok_or_else(|| "No se pudo determinar el directorio temporal.".to_string())?;
    let staging = StagingDir::create(staging_path)?;

    let zip_path = staging.path.join("update.zip");
    download_asset(&avail.asset_url, current, &zip_path)?;

    let extracted_dir = staging.path.join("extracted");
    extract_zip(&zip_path, &extracted_dir)?;

    let expected_version = avail.version.to_string();
    let new_app = find_single_app(&extracted_dir)?;
    validate_bundle(&target, &new_app, &expected_version)?;
    verify_signature(&target, &new_app)?;

    replace_app(&target, &new_app, &staging.path.join("old.app"))?;

    drop(staging);
    let _ = Command::new("/System/Library/CoreServices/pbs")
        .arg("-update")
        .output();
    save_pending_restart(state_path, &expected_version);

    Ok(())
}

struct UpdateLock {
    path: PathBuf,
}

impl UpdateLock {
    fn acquire(path: &Path, pid: u32) -> Result<Self, String> {
        Self::acquire_with(path, pid, is_pid_alive)
    }

    fn acquire_with(path: &Path, pid: u32, is_alive: impl Fn(u32) -> bool) -> Result<Self, String> {
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
        {
            fs::create_dir_all(dir)
                .map_err(|e| format!("no se pudo crear el directorio del bloqueo: {e}"))?;
        }
        for attempt in 0..2 {
            match OpenOptions::new().write(true).create_new(true).open(path) {
                Ok(mut file) => {
                    let _ = writeln!(file, "{pid}");
                    return Ok(Self {
                        path: path.to_path_buf(),
                    });
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    let existing_pid = fs::read_to_string(path)
                        .ok()
                        .and_then(|s| s.trim().parse::<u32>().ok());
                    if let Some(other_pid) = existing_pid
                        && is_alive(other_pid)
                    {
                        return Err("Ya hay una actualización en curso.".into());
                    }
                    if attempt == 0 {
                        let _ = fs::remove_file(path);
                        continue;
                    }
                    return Err("Ya hay una actualización en curso.".into());
                }
                Err(e) => {
                    return Err(format!("no se pudo crear el bloqueo de actualización: {e}"));
                }
            }
        }
        Err("Ya hay una actualización en curso.".into())
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

struct StagingDir {
    path: PathBuf,
}

impl StagingDir {
    fn create(path: PathBuf) -> Result<Self, String> {
        if path.exists() {
            let _ = fs::remove_dir_all(&path);
        }
        fs::create_dir_all(&path)
            .map_err(|e| format!("no se pudo crear el directorio temporal: {e}"))?;
        Ok(Self { path })
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    match Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .output()
    {
        Ok(output) => {
            if output.status.success() {
                return true;
            }
            let stderr = String::from_utf8_lossy(&output.stderr);
            stderr.contains("Operation not permitted")
        }
        Err(_) => false,
    }
}

fn ensure_writable_dir(dir: &Path, pid: u32) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("La carpeta de la app no existe: {}", dir.display()));
    }
    let probe = dir.join(format!(".Heavyweight-write-check-{pid}"));
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(e) if is_permission_error(&e) => {
            Err("No se tiene permiso de escritura en la carpeta que contiene la app.".into())
        }
        Err(e) => Err(format!(
            "No se puede escribir en la carpeta que contiene la app: {e}"
        )),
    }
}

fn is_permission_error(err: &std::io::Error) -> bool {
    err.kind() == ErrorKind::PermissionDenied || matches!(err.raw_os_error(), Some(1 | 13))
}

fn download_asset(url: &str, version: &str, dest: &Path) -> Result<(), String> {
    let output = Command::new("/usr/bin/curl")
        .args(curl_args(url, version))
        .arg("-o")
        .arg(dest)
        .output()
        .map_err(|e| format!("no se pudo ejecutar curl: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        if detail.is_empty() {
            return Err(format!(
                "no se pudo descargar la actualización (curl: {})",
                output.status
            ));
        }
        return Err(format!("no se pudo descargar la actualización: {detail}"));
    }
    Ok(())
}

fn extract_zip(zip_path: &Path, extracted_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(extracted_dir)
        .map_err(|e| format!("no se pudo crear el directorio de extracción: {e}"))?;
    let output = Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(zip_path)
        .arg(extracted_dir)
        .output()
        .map_err(|e| format!("no se pudo ejecutar ditto: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        if detail.is_empty() {
            return Err(format!(
                "no se pudo descomprimir la actualización (ditto: {})",
                output.status
            ));
        }
        return Err(format!(
            "no se pudo descomprimir la actualización: {detail}"
        ));
    }
    Ok(())
}

fn find_single_app(extracted_dir: &Path) -> Result<PathBuf, String> {
    let entries = fs::read_dir(extracted_dir)
        .map_err(|e| format!("no se pudo leer el archivo descomprimido: {e}"))?;
    let mut apps = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("no se pudo leer el archivo descomprimido: {e}"))?;
        let path = entry.path();
        if path.extension() == Some(OsStr::new("app")) {
            apps.push(path);
        }
    }
    if apps.len() != 1 {
        return Err("El archivo descargado no contiene una única app (.app).".into());
    }
    let app = apps.pop().unwrap();
    if !app.is_dir() {
        return Err("El paquete .app descargado no es un directorio válido.".into());
    }
    Ok(app)
}

fn plist_string(app: &Path, key: &str) -> Result<String, String> {
    let plist = app.join("Contents/Info.plist");
    let output = Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(&plist)
        .output()
        .map_err(|e| format!("no se pudo ejecutar plutil: {e}"))?;
    if !output.status.success() {
        return Err(format!("no se pudo leer {key} en {}", plist.display()));
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if value.is_empty() {
        return Err(format!("{key} está vacío en {}", plist.display()));
    }
    Ok(value)
}

fn validate_bundle(target: &Path, new_app: &Path, expected_version: &str) -> Result<(), String> {
    let target_id = plist_string(target, "CFBundleIdentifier")?;
    let new_id = plist_string(new_app, "CFBundleIdentifier")?;
    if target_id != new_id {
        return Err(format!(
            "El identificador de la actualización ({new_id}) no coincide con la app instalada ({target_id})."
        ));
    }
    let new_version = plist_string(new_app, "CFBundleShortVersionString")?;
    if new_version != expected_version {
        return Err(format!(
            "La versión del paquete ({new_version}) no coincide con la anunciada ({expected_version})."
        ));
    }
    Ok(())
}

fn verify_signature(target: &Path, new_app: &Path) -> Result<(), String> {
    let output = Command::new("/usr/bin/codesign")
        .args(["-d", "-r-"])
        .arg(target)
        .output()
        .map_err(|e| format!("no se pudo ejecutar codesign: {e}"))?;
    if !output.status.success() {
        return Err(SIGNATURE_MISMATCH_MESSAGE.into());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let requirement = designated_requirement(&stderr)
        .or_else(|| designated_requirement(&stdout))
        .ok_or_else(|| SIGNATURE_MISMATCH_MESSAGE.to_string())?;

    let verify = Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", "--deep", "-R"])
        .arg(format!("={requirement}"))
        .arg(new_app)
        .output()
        .map_err(|e| format!("no se pudo ejecutar codesign: {e}"))?;
    if !verify.status.success() {
        return Err(SIGNATURE_MISMATCH_MESSAGE.into());
    }
    Ok(())
}

fn replace_app(target: &Path, new_app: &Path, backup: &Path) -> Result<(), String> {
    if let Err(e) = fs::rename(target, backup) {
        if is_permission_error(&e) {
            return Err(PERMISSION_DENIED_MESSAGE.into());
        }
        return Err(format!("no se pudo mover la app actual: {e}"));
    }
    if let Err(e) = fs::rename(new_app, target) {
        let _ = fs::rename(backup, target);
        if is_permission_error(&e) {
            return Err(PERMISSION_DENIED_MESSAGE.into());
        }
        return Err(format!("no se pudo instalar la nueva app: {e}"));
    }
    Ok(())
}

fn save_pending_restart(path: &Path, version: &str) {
    let mut state = UpdateState::load(path);
    state.pending_restart_version = Some(version.to_string());
    let _ = state.save(path);
}

fn fetch_feed(url: &str, version: &str) -> Result<Vec<u8>, String> {
    let output = Command::new("/usr/bin/curl")
        .args(curl_args(url, version))
        .output()
        .map_err(|e| format!("no se pudo ejecutar curl: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        if detail.is_empty() {
            return Err(format!(
                "no se pudo consultar actualizaciones (curl: {})",
                output.status
            ));
        }
        return Err(format!("no se pudo consultar actualizaciones: {detail}"));
    }
    Ok(output.stdout)
}

fn save_check_state(path: &Path, latest_available: Option<String>) {
    let mut state = UpdateState::load(path);
    state.set_last_check(SystemTime::now());
    state.latest_available = latest_available;
    let _ = state.save(path);
}

fn emit(report: UpdateReport, json: bool, exit_code: i32) -> i32 {
    if json {
        println!("{}", report.to_json_line());
    } else if exit_code == 0 {
        println!("{}", report.message);
        if let Some(notes_url) = &report.notes_url {
            println!("Notas: {notes_url}");
        }
    } else {
        eprintln!("hw: {}", report.message);
    }
    exit_code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn designated_requirement_extrae_requisito() {
        let stderr = "\
Executable=/Applications/Heavyweight.app/Contents/MacOS/heavyweight
designated => identifier \"io.github.dellingeer1.heavyweight\" and certificate leaf = H\"198131c943a452da7087241328cae52a21e06a25\"
";
        assert_eq!(
            designated_requirement(stderr),
            Some(
                "identifier \"io.github.dellingeer1.heavyweight\" and certificate leaf = H\"198131c943a452da7087241328cae52a21e06a25\""
                    .into()
            )
        );
        assert_eq!(
            designated_requirement("  designated => anchor apple generic  \n"),
            Some("anchor apple generic".into())
        );
        assert_eq!(designated_requirement("designated =>    "), None);
        assert_eq!(designated_requirement("sin requisito"), None);
        assert_eq!(designated_requirement(""), None);
    }

    #[test]
    fn curl_args_incluye_flags_cabeceras_y_url_al_final() {
        let args = curl_args("https://example.invalid/releases/latest", "1.1.0");
        assert_eq!(args.first().map(String::as_str), Some("-fsSL"));
        assert_eq!(
            args.last().map(String::as_str),
            Some("https://example.invalid/releases/latest")
        );
        assert!(args.windows(2).any(|w| w == ["--max-time", "30"]));
        assert!(
            args.windows(2)
                .any(|w| w == ["-H", "Accept: application/vnd.github+json"])
        );
        assert!(
            args.windows(2)
                .any(|w| w == ["-H", "User-Agent: Heavyweight/1.1.0"])
        );
        assert!(
            args.windows(2)
                .any(|w| w == ["-H", "Cache-Control: no-cache"])
        );
    }

    #[test]
    fn update_report_serializa_json_en_una_linea() {
        let available = UpdateReport {
            state: UpdateReportState::Available,
            current: "1.1.0".into(),
            latest: Some("1.2.0".into()),
            notes_url: Some(
                "https://github.com/Dellingeer1/heavyweight/releases/tag/v1.2.0".into(),
            ),
            message: "Actualización disponible: 1.2.0 (actual: 1.1.0)".into(),
        };
        let line = available.to_json_line();
        assert!(!line.contains('\n'));
        let parsed: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed["state"], "available");
        assert_eq!(parsed["current"], "1.1.0");
        assert_eq!(parsed["latest"], "1.2.0");
        assert_eq!(
            parsed["notes_url"],
            "https://github.com/Dellingeer1/heavyweight/releases/tag/v1.2.0"
        );
        assert_eq!(
            parsed["message"],
            "Actualización disponible: 1.2.0 (actual: 1.1.0)"
        );

        let up_to_date = UpdateReport {
            state: UpdateReportState::UpToDate,
            current: "1.1.0".into(),
            latest: None,
            notes_url: None,
            message: "Heavyweight 1.1.0 está actualizado".into(),
        };
        let line = up_to_date.to_json_line();
        assert!(!line.contains('\n'));
        let parsed: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed["state"], "up_to_date");
        assert_eq!(parsed["current"], "1.1.0");
        assert!(parsed.get("latest").is_none());
        assert!(parsed.get("notes_url").is_none());

        assert_eq!(UpdateReportState::Installed.as_str(), "installed");
        assert_eq!(UpdateReportState::Error.as_str(), "error");
    }

    #[test]
    fn update_report_construye_peticion_ipc() {
        let available = UpdateReport {
            state: UpdateReportState::Available,
            current: "1.1.0".into(),
            latest: Some("1.2.0".into()),
            notes_url: Some("https://example.invalid/v1.2.0".into()),
            message: "Actualización disponible".into(),
        };
        assert_eq!(
            available.to_ipc_request(),
            Request::UpdateStatus {
                state: "available".into(),
                current: "1.1.0".into(),
                latest: Some("1.2.0".into()),
                notes_url: Some("https://example.invalid/v1.2.0".into()),
                message: Some("Actualización disponible".into()),
            }
        );

        let err = UpdateReport {
            state: UpdateReportState::Error,
            current: "1.1.0".into(),
            latest: None,
            notes_url: None,
            message: String::new(),
        };
        assert_eq!(
            err.to_ipc_request(),
            Request::UpdateStatus {
                state: "error".into(),
                current: "1.1.0".into(),
                latest: None,
                notes_url: None,
                message: None,
            }
        );
    }

    fn temp_test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hw-update-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn resolve_target_app_prioriza_override_o_bundle_actual() {
        let bundled = Path::new("/Applications/Heavyweight.app/Contents/MacOS/heavyweight");
        let standalone = Path::new("/usr/local/bin/heavyweight");

        assert_eq!(
            resolve_target_app(Some("/tmp/Custom.app"), Some(standalone)),
            Some(PathBuf::from("/tmp/Custom.app"))
        );
        assert_eq!(
            resolve_target_app(Some("  /tmp/Custom.app  "), Some(bundled)),
            Some(PathBuf::from("/tmp/Custom.app"))
        );
        assert_eq!(
            resolve_target_app(Some("   "), Some(bundled)),
            Some(PathBuf::from("/Applications/Heavyweight.app"))
        );
        assert_eq!(
            resolve_target_app(None, Some(bundled)),
            Some(PathBuf::from("/Applications/Heavyweight.app"))
        );
        assert_eq!(resolve_target_app(None, Some(standalone)), None);
        assert_eq!(resolve_target_app(None, None), None);
    }

    #[test]
    fn staging_dir_path_y_lock_file_path() {
        assert_eq!(
            staging_dir_path(Path::new("/Applications/Heavyweight.app"), 4242),
            Some(PathBuf::from("/Applications/.Heavyweight-update-4242"))
        );
        assert_eq!(staging_dir_path(Path::new("Heavyweight.app"), 1), None);
        assert_eq!(
            lock_file_path(Path::new("/Users/test/.config/heavyweight/update.json")),
            PathBuf::from("/Users/test/.config/heavyweight/update.lock")
        );
    }

    #[test]
    fn update_lock_adquiere_bloquea_limpia_huerfano_y_libera() {
        let dir = temp_test_dir("lock");
        let lock_path = dir.join("update.lock");

        {
            let _lock = UpdateLock::acquire_with(&lock_path, 100, |_| false).unwrap();
            assert_eq!(fs::read_to_string(&lock_path).unwrap().trim(), "100");

            let busy = UpdateLock::acquire_with(&lock_path, 200, |pid| pid == 100);
            assert_eq!(
                busy.err().as_deref(),
                Some("Ya hay una actualización en curso.")
            );
        }
        assert!(!lock_path.exists());

        fs::write(&lock_path, "999\n").unwrap();
        {
            let _lock = UpdateLock::acquire_with(&lock_path, 300, |_| false).unwrap();
            assert_eq!(fs::read_to_string(&lock_path).unwrap().trim(), "300");
        }
        assert!(!lock_path.exists());

        fs::write(&lock_path, "basura").unwrap();
        {
            let _lock = UpdateLock::acquire_with(&lock_path, 400, |_| true).unwrap();
            assert_eq!(fs::read_to_string(&lock_path).unwrap().trim(), "400");
        }
        assert!(!lock_path.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_single_app_valida_cantidad_de_bundles() {
        let dir = temp_test_dir("find-app");
        assert!(find_single_app(&dir).is_err());

        fs::create_dir_all(dir.join("__MACOSX")).unwrap();
        fs::create_dir_all(dir.join("Heavyweight.app")).unwrap();
        assert_eq!(find_single_app(&dir).unwrap(), dir.join("Heavyweight.app"));

        fs::create_dir_all(dir.join("Otra.app")).unwrap();
        assert!(find_single_app(&dir).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_app_reemplaza_y_hace_rollback_si_falla_segundo_paso() {
        let dir = temp_test_dir("replace");
        let target = dir.join("Heavyweight.app");
        let new_app = dir.join("new.app");
        let backup = dir.join("old.app");

        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("version"), "1.0.0").unwrap();
        fs::create_dir_all(&new_app).unwrap();
        fs::write(new_app.join("version"), "1.1.0").unwrap();

        replace_app(&target, &new_app, &backup).unwrap();
        assert_eq!(fs::read_to_string(target.join("version")).unwrap(), "1.1.0");
        assert_eq!(fs::read_to_string(backup.join("version")).unwrap(), "1.0.0");
        assert!(!new_app.exists());

        let missing_new = dir.join("missing.app");
        let backup2 = dir.join("old2.app");
        assert!(replace_app(&target, &missing_new, &backup2).is_err());
        assert_eq!(fs::read_to_string(target.join("version")).unwrap(), "1.1.0");
        assert!(!backup2.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
