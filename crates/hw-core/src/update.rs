use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize};

pub const DEFAULT_FEED_URL: &str =
    "https://api.github.com/repos/Dellingeer1/heavyweight/releases/latest";
pub const FEED_URL_ENV: &str = "HEAVYWEIGHT_UPDATE_FEED";
pub const AUTO_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        let stripped = raw.strip_prefix('v').unwrap_or(raw);
        let mut parts = stripped.split('.');
        let major = parse_component(parts.next(), raw)?;
        let minor = parse_component(parts.next(), raw)?;
        let patch = parse_component(parts.next(), raw)?;
        if parts.next().is_some() {
            return Err(format!("versión inválida: {raw}"));
        }
        Ok(Self {
            major,
            minor,
            patch,
        })
    }
}

fn parse_component(part: Option<&str>, raw: &str) -> Result<u64, String> {
    let s = part.ok_or_else(|| format!("versión inválida: {raw}"))?;
    if s.is_empty() || (s.len() > 1 && s.starts_with('0')) || !s.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(format!("versión inválida: {raw}"));
    }
    s.parse::<u64>()
        .map_err(|_| format!("versión inválida: {raw}"))
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl FromStr for Version {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Release {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub tag_name: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub draft: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub prerelease: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub html_url: String,
    pub body: Option<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Asset {
    #[serde(deserialize_with = "deserialize_null_default")]
    pub name: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub browser_download_url: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: Version,
    pub asset_url: String,
    pub notes_url: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Evaluation {
    UpToDate,
    Available(AvailableUpdate),
    Invalid(String),
}

pub fn asset_name(version: &Version) -> String {
    format!("Heavyweight-{version}-macos-arm64.zip")
}

pub fn evaluate(current: &str, release: &Release) -> Evaluation {
    let current = match Version::parse(current) {
        Ok(v) => v,
        Err(_) => {
            return Evaluation::Invalid(format!("la versión actual no es válida: {current}"));
        }
    };
    if release.draft || release.prerelease {
        return Evaluation::UpToDate;
    }
    let remote = match Version::parse(&release.tag_name) {
        Ok(v) => v,
        Err(_) => {
            return Evaluation::Invalid(format!(
                "la etiqueta del release no es una versión válida: {}",
                release.tag_name
            ));
        }
    };
    if remote <= current {
        return Evaluation::UpToDate;
    }
    let expected = asset_name(&remote);
    let mut matches = release.assets.iter().filter(|a| a.name == expected);
    let Some(asset) = matches.next() else {
        return Evaluation::Invalid(format!(
            "el release {remote} no incluye el archivo {expected}"
        ));
    };
    if matches.next().is_some() {
        return Evaluation::Invalid(format!(
            "el release {remote} tiene más de un archivo {expected}"
        ));
    }
    if asset.browser_download_url.trim().is_empty() {
        return Evaluation::Invalid(format!(
            "el archivo {expected} del release {remote} no tiene URL de descarga"
        ));
    }
    Evaluation::Available(AvailableUpdate {
        version: remote,
        asset_url: asset.browser_download_url.clone(),
        notes_url: release.html_url.clone(),
        size: asset.size,
    })
}

pub fn should_auto_check(last_check: Option<SystemTime>, now: SystemTime) -> bool {
    let Some(last) = last_check else {
        return true;
    };
    match now.duration_since(last) {
        Ok(elapsed) => elapsed >= AUTO_CHECK_INTERVAL,
        Err(_) => true,
    }
}

pub fn feed_url() -> String {
    let custom = std::env::var(FEED_URL_ENV).ok();
    feed_url_from(custom.as_deref())
}

pub fn feed_url_from(override_url: Option<&str>) -> String {
    override_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_FEED_URL)
        .to_string()
}

pub fn app_bundle_of(exe: &Path) -> Option<PathBuf> {
    exe.file_name()?;
    let macos = exe.parent()?;
    if macos.file_name() != Some(OsStr::new("MacOS")) {
        return None;
    }
    let contents = macos.parent()?;
    if contents.file_name() != Some(OsStr::new("Contents")) {
        return None;
    }
    let app = contents.parent()?;
    if app.extension() != Some(OsStr::new("app")) {
        return None;
    }
    Some(app.to_path_buf())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_check_unix: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_available: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_restart_version: Option<String>,
}

impl UpdateState {
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        json.push('\n');
        crate::config::write_atomic(path, &json)
    }

    pub fn last_check_time(&self) -> Option<SystemTime> {
        self.last_check_unix
            .and_then(|secs| UNIX_EPOCH.checked_add(Duration::from_secs(secs)))
    }

    pub fn set_last_check(&mut self, time: SystemTime) {
        self.last_check_unix = time.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_asset(version: &str) -> Asset {
        Asset {
            name: format!("Heavyweight-{version}-macos-arm64.zip"),
            browser_download_url: format!(
                "https://github.com/Dellingeer1/heavyweight/releases/download/v{version}/Heavyweight-{version}-macos-arm64.zip"
            ),
            size: 12_345_678,
        }
    }

    fn sample_release(tag: &str, assets: Vec<Asset>) -> Release {
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            html_url: format!("https://github.com/Dellingeer1/heavyweight/releases/tag/{tag}"),
            body: Some("Notas".into()),
            assets,
        }
    }

    #[test]
    fn version_parse_y_orden() {
        assert_eq!(Version::parse("1.2.3").unwrap(), Version::new(1, 2, 3));
        assert_eq!(Version::parse("v1.2.3").unwrap(), Version::new(1, 2, 3));
        assert_eq!("1.2.3".parse::<Version>().unwrap(), Version::new(1, 2, 3));
        assert_eq!(Version::parse("0.0.0").unwrap(), Version::new(0, 0, 0));
        assert_eq!(
            Version::parse("v10.20.300").unwrap(),
            Version::new(10, 20, 300)
        );
        assert_eq!(Version::new(1, 2, 3).to_string(), "1.2.3");

        let mut versions = [
            Version::new(2, 0, 0),
            Version::new(1, 1, 9),
            Version::new(1, 2, 0),
            Version::new(1, 1, 0),
            Version::new(1, 1, 1),
        ];
        versions.sort();
        assert_eq!(
            versions,
            [
                Version::new(1, 1, 0),
                Version::new(1, 1, 1),
                Version::new(1, 1, 9),
                Version::new(1, 2, 0),
                Version::new(2, 0, 0),
            ]
        );

        for invalid in [
            "",
            "v",
            "1",
            "1.2",
            "1.2.3.4",
            "V1.2.3",
            "vv1.2.3",
            "1.2.3-beta",
            "1.2.3-rc1",
            "1.2.3+meta",
            "01.2.3",
            "1.02.3",
            "1.2.03",
            " 1.2.3",
            "1.2.3 ",
            "+1.2.3",
            "-1.2.3",
            "1.a.3",
            "abc",
        ] {
            assert!(
                Version::parse(invalid).is_err(),
                "debió rechazar {invalid:?}"
            );
        }
    }

    #[test]
    fn asset_name_formato() {
        assert_eq!(
            asset_name(&Version::new(1, 1, 0)),
            "Heavyweight-1.1.0-macos-arm64.zip"
        );
    }

    #[test]
    fn release_serde_tolera_campos_ausentes_y_nulos() {
        let empty: Release = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, Release::default());

        let all_nulls: Release = serde_json::from_str(
            r#"{
                "tag_name": null,
                "draft": null,
                "prerelease": null,
                "html_url": null,
                "body": null,
                "assets": null,
                "extra": 123
            }"#,
        )
        .unwrap();
        assert_eq!(all_nulls, Release::default());

        let asset_nulls: Release = serde_json::from_str(
            r#"{
                "tag_name": "v1.2.0",
                "assets": [{"name": null, "browser_download_url": null, "size": null}]
            }"#,
        )
        .unwrap();
        assert_eq!(asset_nulls.tag_name, "v1.2.0");
        assert_eq!(asset_nulls.assets, vec![Asset::default()]);
    }

    #[test]
    fn evaluate_ignora_borrador_y_preliminar() {
        let mut draft = sample_release("v1.2.0", vec![sample_asset("1.2.0")]);
        draft.draft = true;
        assert_eq!(evaluate("1.1.0", &draft), Evaluation::UpToDate);

        let mut pre = sample_release("v1.2.0", vec![sample_asset("1.2.0")]);
        pre.prerelease = true;
        assert_eq!(evaluate("1.1.0", &pre), Evaluation::UpToDate);
    }

    #[test]
    fn evaluate_version_igual_menor_y_mayor() {
        let same = sample_release("v1.2.0", vec![sample_asset("1.2.0")]);
        assert_eq!(evaluate("1.2.0", &same), Evaluation::UpToDate);

        let older = sample_release("v1.1.9", vec![sample_asset("1.1.9")]);
        assert_eq!(evaluate("1.2.0", &older), Evaluation::UpToDate);

        let extra_asset = Asset {
            name: "SHA256SUMS.txt".into(),
            browser_download_url: "https://example.invalid/SHA256SUMS.txt".into(),
            size: 128,
        };
        let newer = sample_release("v1.3.0", vec![extra_asset, sample_asset("1.3.0")]);
        assert_eq!(
            evaluate("1.2.0", &newer),
            Evaluation::Available(AvailableUpdate {
                version: Version::new(1, 3, 0),
                asset_url: sample_asset("1.3.0").browser_download_url,
                notes_url: "https://github.com/Dellingeer1/heavyweight/releases/tag/v1.3.0".into(),
                size: 12_345_678,
            })
        );
    }

    #[test]
    fn evaluate_casos_invalidos() {
        let no_asset = sample_release("v1.2.0", vec![]);
        assert!(matches!(
            evaluate("1.1.0", &no_asset),
            Evaluation::Invalid(_)
        ));

        let wrong_asset = sample_release(
            "v1.2.0",
            vec![Asset {
                name: "Heavyweight-1.2.0-macos-x86_64.zip".into(),
                browser_download_url: "https://example.invalid/x.zip".into(),
                size: 1,
            }],
        );
        assert!(matches!(
            evaluate("1.1.0", &wrong_asset),
            Evaluation::Invalid(_)
        ));

        let dup_asset =
            sample_release("v1.2.0", vec![sample_asset("1.2.0"), sample_asset("1.2.0")]);
        assert!(matches!(
            evaluate("1.1.0", &dup_asset),
            Evaluation::Invalid(_)
        ));

        let empty_url = sample_release(
            "v1.2.0",
            vec![Asset {
                name: asset_name(&Version::new(1, 2, 0)),
                browser_download_url: "  ".into(),
                size: 10,
            }],
        );
        assert!(matches!(
            evaluate("1.1.0", &empty_url),
            Evaluation::Invalid(_)
        ));

        let bad_tag = sample_release("v1.2.0-beta", vec![sample_asset("1.2.0")]);
        assert!(matches!(
            evaluate("1.1.0", &bad_tag),
            Evaluation::Invalid(_)
        ));

        let valid_release = sample_release("v1.2.0", vec![sample_asset("1.2.0")]);
        assert!(matches!(
            evaluate("1.1-dev", &valid_release),
            Evaluation::Invalid(_)
        ));
    }

    #[test]
    fn should_auto_check_reglas() {
        let base = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let one_hour = Duration::from_secs(60 * 60);

        assert!(should_auto_check(None, base));
        assert!(!should_auto_check(Some(base), base));
        assert!(!should_auto_check(Some(base), base + one_hour));
        assert!(!should_auto_check(
            Some(base),
            base + AUTO_CHECK_INTERVAL - Duration::from_secs(1)
        ));
        assert!(should_auto_check(Some(base), base + AUTO_CHECK_INTERVAL));
        assert!(should_auto_check(
            Some(base),
            base + AUTO_CHECK_INTERVAL + one_hour
        ));
        assert!(should_auto_check(Some(base), base - Duration::from_secs(1)));
    }

    #[test]
    fn feed_url_usa_constante_o_override() {
        assert_eq!(feed_url_from(None), DEFAULT_FEED_URL);
        assert_eq!(feed_url_from(Some("")), DEFAULT_FEED_URL);
        assert_eq!(feed_url_from(Some("   ")), DEFAULT_FEED_URL);
        assert_eq!(
            feed_url_from(Some("file:///tmp/release.json")),
            "file:///tmp/release.json"
        );
    }

    #[test]
    fn update_state_ida_y_vuelta_ausente_y_corrupto() {
        let dir = std::env::temp_dir().join(format!("hw-update-state-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("update.json");

        assert_eq!(UpdateState::load(&path), UpdateState::default());

        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "{ corrupto").unwrap();
        assert_eq!(UpdateState::load(&path), UpdateState::default());

        let check_time = UNIX_EPOCH + Duration::from_secs(1_700_000_123);
        let mut state = UpdateState {
            last_check_unix: None,
            latest_available: Some("1.2.0".into()),
            pending_restart_version: Some("1.2.0".into()),
        };
        state.set_last_check(check_time);
        state.save(&path).unwrap();

        let loaded = UpdateState::load(&path);
        assert_eq!(loaded, state);
        assert_eq!(loaded.last_check_time(), Some(check_time));
        assert!(!dir.join("update.json.tmp").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn app_bundle_of_extrae_bundle_o_devuelve_none() {
        assert_eq!(
            app_bundle_of(Path::new(
                "/Applications/Heavyweight.app/Contents/MacOS/heavyweight"
            )),
            Some(PathBuf::from("/Applications/Heavyweight.app"))
        );
        assert_eq!(
            app_bundle_of(Path::new(
                "/Users/test/Mi Carpeta/Heavyweight.app/Contents/MacOS/heavyweight"
            )),
            Some(PathBuf::from("/Users/test/Mi Carpeta/Heavyweight.app"))
        );
        assert_eq!(app_bundle_of(Path::new("/usr/local/bin/heavyweight")), None);
        assert_eq!(
            app_bundle_of(Path::new(
                "/Users/dev/heavyweight/target/release/heavyweight"
            )),
            None
        );
        assert_eq!(
            app_bundle_of(Path::new(
                "/Applications/Heavyweight.app/Contents/Resources/heavyweight"
            )),
            None
        );
        assert_eq!(
            app_bundle_of(Path::new("/Applications/Heavyweight.app/heavyweight")),
            None
        );
        assert_eq!(
            app_bundle_of(Path::new(
                "/Applications/Heavyweight/Contents/MacOS/heavyweight"
            )),
            None
        );
        assert_eq!(
            app_bundle_of(Path::new("/Applications/.app/Contents/MacOS/heavyweight")),
            None
        );
        assert_eq!(app_bundle_of(Path::new("heavyweight")), None);
    }
}
