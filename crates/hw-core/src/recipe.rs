use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path};

use serde::Deserialize;

const MAX_FILE_BYTES: u64 = 1024 * 1024;
const MAKEFILE_NAMES: [&str; 3] = ["GNUmakefile", "makefile", "Makefile"];

const BUNDLED: &[&str] = &[
    include_str!("../../../assets/recipes/rust.toml"),
    include_str!("../../../assets/recipes/node.toml"),
    include_str!("../../../assets/recipes/go.toml"),
    include_str!("../../../assets/recipes/python.toml"),
    include_str!("../../../assets/recipes/make.toml"),
    include_str!("../../../assets/recipes/ci.toml"),
];

pub fn load_recipes(user_dir: &Path) -> Vec<Recipe> {
    let mut recipes = Vec::with_capacity(BUNDLED.len());
    for raw in BUNDLED {
        match Recipe::parse(raw) {
            Ok(recipe) => recipes.push(recipe),
            Err(err) => log::error!("receta incluida inválida: {err}"),
        }
    }

    let Ok(entries) = fs::read_dir(user_dir) else {
        return recipes;
    };

    let mut paths: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("toml"))
        .collect();
    paths.sort();

    for path in paths {
        let content = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(err) => {
                log::warn!("no se pudo leer la receta {}: {err}", path.display());
                continue;
            }
        };
        match Recipe::parse(&content) {
            Ok(recipe) => {
                if let Some(existing) = recipes.iter_mut().find(|r| r.name == recipe.name) {
                    *existing = recipe;
                } else {
                    recipes.push(recipe);
                }
            }
            Err(err) => log::warn!("receta inválida en {}: {err}", path.display()),
        }
    }

    recipes
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckKind {
    Format,
    Lint,
    Tests,
    Ci,
}

impl CheckKind {
    pub const ALL: [CheckKind; 4] = [
        CheckKind::Tests,
        CheckKind::Lint,
        CheckKind::Format,
        CheckKind::Ci,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tests => "Tests",
            Self::Lint => "Linter",
            Self::Format => "Formateador",
            Self::Ci => "CI",
        }
    }

    pub fn step_name(self) -> &'static str {
        match self {
            Self::Tests => "Tests",
            Self::Lint => "Lint",
            Self::Format => "Formato",
            Self::Ci => "CI",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Condition {
    File(String),
    Key {
        file: String,
        path: String,
    },
    Value {
        file: String,
        path: String,
        contains: String,
    },
    Target(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Runner {
    when: Vec<Condition>,
    value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Check {
    kind: CheckKind,
    name: String,
    command: String,
    when: Vec<Condition>,
    unless: Vec<Condition>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipe {
    pub name: String,
    markers: Vec<String>,
    fallback: bool,
    runners: Vec<Runner>,
    checks: Vec<Check>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRecipe {
    name: String,
    #[serde(default)]
    markers: Vec<String>,
    #[serde(default)]
    fallback: bool,
    #[serde(default)]
    runner: Vec<RawRunner>,
    #[serde(default)]
    check: Vec<RawCheck>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRunner {
    #[serde(default)]
    when: Vec<String>,
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCheck {
    kind: CheckKind,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    command: String,
    #[serde(default)]
    when: Vec<String>,
    #[serde(default)]
    unless: Vec<String>,
}

impl Recipe {
    pub fn parse(text: &str) -> Result<Self, String> {
        let raw: RawRecipe =
            toml::from_str(text).map_err(|err| format!("receta inválida: {err}"))?;

        let name = raw.name.trim().to_string();
        if name.is_empty() {
            return Err("receta sin nombre".to_string());
        }

        if raw.check.is_empty() {
            return Err(format!("receta '{name}': debe definir al menos un check"));
        }

        for marker in &raw.markers {
            validate_path(&name, marker, true, "marcador")?;
        }

        let mut runners = Vec::with_capacity(raw.runner.len());
        for raw_runner in raw.runner {
            let when = parse_conditions(&name, &raw_runner.when)?;
            runners.push(Runner {
                when,
                value: raw_runner.value,
            });
        }

        let mut checks = Vec::with_capacity(raw.check.len());
        for raw_check in raw.check {
            let check_name = raw_check
                .name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| raw_check.kind.step_name().to_string());

            let command_empty = raw_check.command.trim().is_empty();
            if raw_check.kind == CheckKind::Ci && !command_empty {
                return Err(format!(
                    "receta '{name}': el check ci '{check_name}' no debe tener command"
                ));
            }
            if raw_check.kind != CheckKind::Ci && command_empty {
                return Err(format!(
                    "receta '{name}': el check '{check_name}' requiere un command"
                ));
            }

            let when = parse_conditions(&name, &raw_check.when)?;
            let unless = parse_conditions(&name, &raw_check.unless)?;

            checks.push(Check {
                kind: raw_check.kind,
                name: check_name,
                command: raw_check.command,
                when,
                unless,
            });
        }

        Ok(Self {
            name,
            markers: raw.markers,
            fallback: raw.fallback,
            runners,
            checks,
        })
    }
}

fn parse_conditions(recipe: &str, raw: &[String]) -> Result<Vec<Condition>, String> {
    raw.iter()
        .map(|entry| parse_condition(recipe, entry))
        .collect()
}

fn parse_condition(recipe: &str, raw: &str) -> Result<Condition, String> {
    let Some((prefix, rest)) = raw.split_once(':') else {
        return Err(format!(
            "receta '{recipe}': condición inválida '{raw}', falta el prefijo"
        ));
    };

    match prefix {
        "file" => {
            validate_path(recipe, rest, true, "patrón")?;
            Ok(Condition::File(rest.to_string()))
        }
        "key" => {
            let Some((file, path)) = rest.split_once(':') else {
                return Err(format!(
                    "receta '{recipe}': condición key inválida '{raw}', falta ':'"
                ));
            };
            validate_path(recipe, file, false, "archivo")?;
            if path.trim().is_empty() {
                return Err(format!(
                    "receta '{recipe}': condición key '{raw}' tiene la ruta vacía"
                ));
            }
            Ok(Condition::Key {
                file: file.to_string(),
                path: path.to_string(),
            })
        }
        "value" => {
            let Some((target, contains)) = rest.split_once('=') else {
                return Err(format!(
                    "receta '{recipe}': condición value inválida '{raw}', falta '='"
                ));
            };
            let Some((file, path)) = target.split_once(':') else {
                return Err(format!(
                    "receta '{recipe}': condición value inválida '{raw}', falta ':'"
                ));
            };
            validate_path(recipe, file, false, "archivo")?;
            if path.trim().is_empty() {
                return Err(format!(
                    "receta '{recipe}': condición value '{raw}' tiene la ruta vacía"
                ));
            }
            if contains.trim().is_empty() {
                return Err(format!(
                    "receta '{recipe}': condición value '{raw}' tiene el valor vacío"
                ));
            }
            Ok(Condition::Value {
                file: file.to_string(),
                path: path.to_string(),
                contains: contains.to_string(),
            })
        }
        "target" => {
            if rest.trim().is_empty() {
                return Err(format!(
                    "receta '{recipe}': condición target '{raw}' tiene el nombre vacío"
                ));
            }
            Ok(Condition::Target(rest.to_string()))
        }
        _ => Err(format!(
            "receta '{recipe}': prefijo de condición desconocido '{prefix}'"
        )),
    }
}

fn validate_path(
    recipe: &str,
    value: &str,
    allow_wildcard: bool,
    label: &str,
) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("receta '{recipe}': {label} vacío"));
    }

    let path = Path::new(value);
    if path.is_absolute() {
        return Err(format!(
            "receta '{recipe}': {label} '{value}' no puede ser una ruta absoluta"
        ));
    }

    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(format!(
            "receta '{recipe}': {label} '{value}' no puede contener '..'"
        ));
    }

    let stars = value.bytes().filter(|&b| b == b'*').count();
    if !allow_wildcard && stars > 0 {
        return Err(format!(
            "receta '{recipe}': {label} '{value}' no admite '*'"
        ));
    }
    if stars > 1 {
        return Err(format!(
            "receta '{recipe}': {label} '{value}' no puede tener más de un '*'"
        ));
    }
    if stars == 1 {
        let mut segments = value.split('/');
        let _ = segments.next_back();
        if segments.any(|segment| segment.contains('*')) {
            return Err(format!(
                "receta '{recipe}': {label} '{value}' solo admite '*' en el último componente"
            ));
        }
    }

    Ok(())
}

fn find_file(root: &Path, pattern: &str) -> Option<String> {
    if pattern.is_empty() {
        return None;
    }

    if !pattern.contains('*') {
        return root.join(pattern).exists().then(|| pattern.to_string());
    }

    let (dir_prefix, file_pattern) = match pattern.rsplit_once('/') {
        Some((dir, file)) => (Some(dir), file),
        None => (None, pattern),
    };

    if dir_prefix.is_some_and(|dir| dir.contains('*')) {
        return None;
    }

    let (prefix, suffix) = file_pattern.split_once('*')?;
    if suffix.contains('*') {
        return None;
    }

    let search_dir = match dir_prefix {
        Some(dir) if !dir.is_empty() => root.join(dir),
        _ => root.to_path_buf(),
    };

    let entries = fs::read_dir(&search_dir).ok()?;
    let mut best: Option<String> = None;

    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if matches_wildcard(&name, prefix, suffix)
            && best.as_ref().is_none_or(|current| name < *current)
        {
            best = Some(name);
        }
    }

    let matched = best?;
    match dir_prefix {
        Some(dir) if !dir.is_empty() => Some(format!("{dir}/{matched}")),
        _ => Some(matched),
    }
}

fn matches_wildcard(name: &str, prefix: &str, suffix: &str) -> bool {
    name.len() >= prefix.len() + suffix.len() && name.starts_with(prefix) && name.ends_with(suffix)
}

fn read_text_file(path: &Path) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn read_structured_file(root: &Path, file: &str) -> Option<serde_json::Value> {
    let extension = Path::new(file).extension()?.to_str()?;
    let content = read_text_file(&root.join(file))?;
    if extension.eq_ignore_ascii_case("json") {
        serde_json::from_str(&content).ok()
    } else if extension.eq_ignore_ascii_case("toml") {
        toml::from_str(&content).ok()
    } else {
        None
    }
}

fn lookup_key<'a>(value: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    if path.is_empty() {
        return None;
    }
    let mut current = value;
    for segment in path.split('.') {
        current = current.get(segment)?;
    }
    Some(current)
}

fn find_makefile(root: &Path) -> Option<String> {
    let entries: Vec<String> = fs::read_dir(root)
        .ok()?
        .flatten()
        .filter(|entry| fs::metadata(entry.path()).is_ok_and(|meta| meta.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();

    for candidate in MAKEFILE_NAMES {
        if let Some(real_name) = entries.iter().find(|name| name.as_str() == candidate) {
            return Some(real_name.clone());
        }
    }

    None
}

fn makefile_defines_target(content: &str, target: &str) -> bool {
    for line in content.lines() {
        if line.is_empty() || line.starts_with(['\t', ' ', '#', '.']) {
            continue;
        }
        let Some((before_colon, after_colon)) = line.split_once(':') else {
            continue;
        };
        if after_colon.trim_start_matches(':').starts_with('=') {
            continue;
        }
        if before_colon.split_whitespace().any(|word| word == target) {
            return true;
        }
    }
    false
}

impl Condition {
    fn matched(&self, root: &Path) -> Option<String> {
        match self {
            Self::File(pattern) => find_file(root, pattern),
            Self::Key { file, path } => {
                let value = read_structured_file(root, file)?;
                let entry = lookup_key(&value, path)?;
                let present = match entry {
                    serde_json::Value::Null => false,
                    serde_json::Value::String(text) => !text.trim().is_empty(),
                    _ => true,
                };
                present.then(|| file.clone())
            }
            Self::Value {
                file,
                path,
                contains,
            } => {
                let value = read_structured_file(root, file)?;
                let text = lookup_key(&value, path)?.as_str()?;
                text.contains(contains.as_str()).then(|| file.clone())
            }
            Self::Target(target) => {
                let makefile = find_makefile(root)?;
                let content = read_text_file(&root.join(&makefile))?;
                makefile_defines_target(&content, target).then_some(makefile)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedCheck {
    pub kind: CheckKind,
    pub name: String,
    pub ecosystem: String,
    pub command: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diagnosis {
    pub ecosystems: Vec<String>,
    pub checks: Vec<DetectedCheck>,
}

impl Diagnosis {
    pub fn missing(&self) -> Vec<CheckKind> {
        CheckKind::ALL
            .into_iter()
            .filter(|kind| !self.checks.iter().any(|check| check.kind == *kind))
            .collect()
    }
}

fn resolve_runner<'a>(recipe: &'a Recipe, root: &Path) -> &'a str {
    recipe
        .runners
        .iter()
        .find(|runner| {
            runner.when.is_empty() || runner.when.iter().any(|cond| cond.matched(root).is_some())
        })
        .map_or("", |runner| runner.value.as_str())
}

fn evaluate_recipe(
    recipe_idx: usize,
    recipe: &Recipe,
    matched_marker: Option<&str>,
    root: &Path,
    covered_kinds: Option<&HashSet<CheckKind>>,
    out: &mut Vec<(usize, DetectedCheck)>,
) {
    let runner = resolve_runner(recipe, root);
    let mut seen: HashSet<(CheckKind, &str)> = HashSet::new();

    for check in &recipe.checks {
        if covered_kinds.is_some_and(|kinds| kinds.contains(&check.kind)) {
            continue;
        }
        if seen.contains(&(check.kind, check.name.as_str())) {
            continue;
        }
        if check.unless.iter().any(|cond| cond.matched(root).is_some()) {
            continue;
        }

        let source = if check.when.is_empty() {
            matched_marker.unwrap_or("").to_string()
        } else {
            let Some(found) = check.when.iter().find_map(|cond| cond.matched(root)) else {
                continue;
            };
            found
        };

        seen.insert((check.kind, check.name.as_str()));

        let command = if check.kind == CheckKind::Ci {
            None
        } else {
            Some(check.command.replace("{run}", runner).trim().to_string())
        };

        out.push((
            recipe_idx,
            DetectedCheck {
                kind: check.kind,
                name: check.name.clone(),
                ecosystem: recipe.name.clone(),
                command,
                source,
            },
        ));
    }
}

fn disambiguate_names(entries: &mut [(usize, DetectedCheck)]) {
    let mut owner_by_name: HashMap<&str, Option<usize>> = HashMap::new();
    for (recipe_idx, check) in entries.iter() {
        if check.kind == CheckKind::Ci {
            continue;
        }
        owner_by_name
            .entry(check.name.as_str())
            .and_modify(|owner| {
                if *owner != Some(*recipe_idx) {
                    *owner = None;
                }
            })
            .or_insert(Some(*recipe_idx));
    }

    let ambiguous: HashSet<String> = owner_by_name
        .into_iter()
        .filter(|&(_, owner)| owner.is_none())
        .map(|(name, _)| name.to_string())
        .collect();

    if ambiguous.is_empty() {
        return;
    }

    for (_, check) in entries.iter_mut() {
        if check.kind != CheckKind::Ci && ambiguous.contains(&check.name) {
            check.name = format!("{} ({})", check.name, check.ecosystem);
        }
    }
}

pub fn diagnose(recipes: &[Recipe], root: &Path) -> Diagnosis {
    if !root.is_dir() {
        return Diagnosis::default();
    }

    let mut applied: Vec<(usize, &Recipe, Option<String>)> = Vec::new();
    let mut ecosystems = Vec::new();

    for (idx, recipe) in recipes.iter().enumerate() {
        if recipe.markers.is_empty() {
            applied.push((idx, recipe, None));
        } else if let Some(marker) = recipe
            .markers
            .iter()
            .find_map(|pattern| find_file(root, pattern))
        {
            ecosystems.push(recipe.name.clone());
            applied.push((idx, recipe, Some(marker)));
        }
    }

    let mut entries: Vec<(usize, DetectedCheck)> = Vec::new();
    let mut covered_kinds: HashSet<CheckKind> = HashSet::new();

    for &(idx, recipe, ref marker) in &applied {
        if recipe.fallback {
            continue;
        }
        let start = entries.len();
        evaluate_recipe(idx, recipe, marker.as_deref(), root, None, &mut entries);
        for (_, check) in &entries[start..] {
            covered_kinds.insert(check.kind);
        }
    }

    for &(idx, recipe, ref marker) in &applied {
        if !recipe.fallback {
            continue;
        }
        evaluate_recipe(
            idx,
            recipe,
            marker.as_deref(),
            root,
            Some(&covered_kinds),
            &mut entries,
        );
    }

    disambiguate_names(&mut entries);

    let mut checks: Vec<DetectedCheck> = entries.into_iter().map(|(_, check)| check).collect();
    checks.sort_by_key(|check| check.kind);

    Diagnosis { ecosystems, checks }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("hw-recipe-test-{}-{}", std::process::id(), id));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }

        fn write(&self, rel: &str, content: impl AsRef<[u8]>) {
            let full = self.path.join(rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(full, content).unwrap();
        }

        fn mkdir(&self, rel: &str) {
            fs::create_dir_all(self.path.join(rel)).unwrap();
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn lee_receta_de_ejemplo() {
        let toml = r#"
name = "Node"
markers = ["package.json"]
fallback = false

[[runner]]
when = ["file:pnpm-lock.yaml"]
value = "pnpm"

[[check]]
kind = "tests"
command = "{run} run test"
when = ["key:package.json:scripts.test"]
unless = ["value:package.json:scripts.test=no test specified"]
"#;

        let recipe = Recipe::parse(toml).unwrap();
        assert_eq!(recipe.name, "Node");
        assert_eq!(recipe.markers, vec!["package.json"]);
        assert!(!recipe.fallback);
        assert_eq!(
            recipe.runners,
            vec![Runner {
                when: vec![Condition::File("pnpm-lock.yaml".to_string())],
                value: "pnpm".to_string(),
            }]
        );
        assert_eq!(
            recipe.checks,
            vec![Check {
                kind: CheckKind::Tests,
                name: "Tests".to_string(),
                command: "{run} run test".to_string(),
                when: vec![Condition::Key {
                    file: "package.json".to_string(),
                    path: "scripts.test".to_string(),
                }],
                unless: vec![Condition::Value {
                    file: "package.json".to_string(),
                    path: "scripts.test".to_string(),
                    contains: "no test specified".to_string(),
                }],
            }]
        );
    }

    #[test]
    fn etiquetas_y_nombres_de_paso_por_tipo() {
        assert_eq!(
            CheckKind::ALL,
            [
                CheckKind::Tests,
                CheckKind::Lint,
                CheckKind::Format,
                CheckKind::Ci,
            ]
        );
        assert_eq!(CheckKind::Tests.label(), "Tests");
        assert_eq!(CheckKind::Lint.label(), "Linter");
        assert_eq!(CheckKind::Format.label(), "Formateador");
        assert_eq!(CheckKind::Ci.label(), "CI");
        assert_eq!(CheckKind::Tests.step_name(), "Tests");
        assert_eq!(CheckKind::Lint.step_name(), "Lint");
        assert_eq!(CheckKind::Format.step_name(), "Formato");
        assert_eq!(CheckKind::Ci.step_name(), "CI");
    }

    #[test]
    fn lee_todos_los_tipos_de_condicion_y_ruta_con_dos_puntos() {
        let toml = r#"
name = "Node"
markers = ["dir/*.json"]

[[check]]
kind = "format"
name = "Prettier"
command = "npm run format:check"
when = [
    "file:.github/*.yml",
    "key:package.json:scripts.format:check",
    "value:package.json:scripts.format:check=prettier --check=all",
    "target:fmt",
]

[[check]]
kind = "ci"
when = ["file:.github/workflows/*.yml"]
"#;

        let recipe = Recipe::parse(toml).unwrap();
        assert_eq!(recipe.checks.len(), 2);
        assert_eq!(recipe.checks[0].name, "Prettier");
        assert_eq!(
            recipe.checks[0].when,
            vec![
                Condition::File(".github/*.yml".to_string()),
                Condition::Key {
                    file: "package.json".to_string(),
                    path: "scripts.format:check".to_string(),
                },
                Condition::Value {
                    file: "package.json".to_string(),
                    path: "scripts.format:check".to_string(),
                    contains: "prettier --check=all".to_string(),
                },
                Condition::Target("fmt".to_string()),
            ]
        );
        assert_eq!(recipe.checks[1].kind, CheckKind::Ci);
        assert_eq!(recipe.checks[1].name, "CI");
        assert_eq!(recipe.checks[1].command, "");
    }

    #[test]
    fn rechaza_nombre_vacio() {
        let toml = r#"
name = "   "

[[check]]
kind = "tests"
command = "cargo test"
"#;
        let err = Recipe::parse(toml).unwrap_err();
        assert!(err.contains("nombre"), "{err}");
    }

    #[test]
    fn rechaza_receta_sin_checks() {
        let toml = r#"
name = "Vacia"
"#;
        let err = Recipe::parse(toml).unwrap_err();
        assert!(err.contains("Vacia"), "{err}");
        assert!(err.contains("check"), "{err}");
    }

    #[test]
    fn rechaza_campo_desconocido() {
        let toml = r#"
name = "Rust"
extra = true

[[check]]
kind = "tests"
command = "cargo test"
"#;
        assert!(Recipe::parse(toml).is_err());
    }

    #[test]
    fn rechaza_prefijo_de_condicion_desconocido_y_partes_vacias() {
        let casos = [
            "env:CI",
            "sin_prefijo",
            "file:",
            "key:package.json",
            "key::scripts.test",
            "key:package.json:",
            "value:package.json:scripts.test",
            "value:package.json=abc",
            "value::scripts.test=abc",
            "value:package.json:=abc",
            "value:package.json:scripts.test=",
            "target:",
        ];

        for cond in casos {
            let toml = format!(
                r#"
name = "Prueba"

[[check]]
kind = "tests"
command = "test"
when = ["{cond}"]
"#
            );
            let err = Recipe::parse(&toml).unwrap_err();
            assert!(err.contains("Prueba"), "condición '{cond}': {err}");
        }
    }

    #[test]
    fn rechaza_rutas_absolutas_vacias_o_con_padre() {
        let marcadores = ["", "/etc/passwd", "../Cargo.toml", "a/../b"];
        for marcador in marcadores {
            let toml = format!(
                r#"
name = "Rutas"
markers = ["{marcador}"]

[[check]]
kind = "tests"
command = "test"
"#
            );
            let err = Recipe::parse(&toml).unwrap_err();
            assert!(err.contains("Rutas"), "marcador '{marcador}': {err}");
        }

        let condiciones = [
            "file:/tmp/a",
            "file:../a",
            "file:a/../b",
            "key:/etc/a.json:k",
            "key:../a.json:k",
            "value:/etc/a.json:k=v",
            "value:a/../b.json:k=v",
        ];
        for cond in condiciones {
            let toml = format!(
                r#"
name = "Rutas"

[[check]]
kind = "tests"
command = "test"
when = ["{cond}"]
"#
            );
            let err = Recipe::parse(&toml).unwrap_err();
            assert!(err.contains("Rutas"), "condición '{cond}': {err}");
        }
    }

    #[test]
    fn rechaza_comodines_invalidos() {
        let marcadores = ["*/*.rs", "src/*/lib.rs", "src/*/", "**"];
        for marcador in marcadores {
            let toml = format!(
                r#"
name = "Comodines"
markers = ["{marcador}"]

[[check]]
kind = "tests"
command = "test"
"#
            );
            let err = Recipe::parse(&toml).unwrap_err();
            assert!(err.contains("Comodines"), "marcador '{marcador}': {err}");
        }

        let condiciones = [
            "file:*/*.yml",
            "file:.github/*/ci.yml",
            "file:.github/*/",
            "key:*.json:scripts.test",
            "value:*.json:scripts.test=jest",
        ];
        for cond in condiciones {
            let toml = format!(
                r#"
name = "Comodines"

[[check]]
kind = "tests"
command = "test"
when = ["{cond}"]
"#
            );
            let err = Recipe::parse(&toml).unwrap_err();
            assert!(err.contains("Comodines"), "condición '{cond}': {err}");
        }
    }

    #[test]
    fn rechaza_command_vacio_en_no_ci_y_no_vacio_en_ci() {
        let sin_command = r#"
name = "Comandos"

[[check]]
kind = "lint"
"#;
        let err = Recipe::parse(sin_command).unwrap_err();
        assert!(err.contains("Comandos"), "{err}");

        let ci_con_command = r#"
name = "Comandos"

[[check]]
kind = "ci"
command = "gh run list"
"#;
        let err = Recipe::parse(ci_con_command).unwrap_err();
        assert!(err.contains("Comandos"), "{err}");
    }

    #[test]
    fn find_file_exacto_archivo_y_carpeta() {
        let dir = TempDir::new();
        dir.write("Cargo.toml", "[package]\n");
        dir.mkdir("src/nested");

        assert_eq!(
            find_file(dir.path(), "Cargo.toml"),
            Some("Cargo.toml".to_string())
        );
        assert_eq!(find_file(dir.path(), "src"), Some("src".to_string()));
        assert_eq!(
            find_file(dir.path(), "src/nested"),
            Some("src/nested".to_string())
        );
        assert_eq!(find_file(dir.path(), "missing.toml"), None);
    }

    #[test]
    fn find_file_comodin_orden_alfabetico_vacio_y_sin_solapamiento() {
        let dir = TempDir::new();
        dir.write(".github/workflows/zeta.yml", "");
        dir.write(".github/workflows/ci.yml", "");
        dir.write(".github/workflows/build.yml", "");
        dir.write("tests/test_.py", "");
        dir.write("tests/test_alpha.py", "");
        dir.write("overlap/abc", "");

        assert_eq!(
            find_file(dir.path(), ".github/workflows/*.yml"),
            Some(".github/workflows/build.yml".to_string())
        );
        assert_eq!(
            find_file(dir.path(), "tests/test_*.py"),
            Some("tests/test_.py".to_string())
        );
        assert_eq!(find_file(dir.path(), "overlap/ab*bc"), None);

        dir.write("overlap/abbc", "");
        assert_eq!(
            find_file(dir.path(), "overlap/ab*bc"),
            Some("overlap/abbc".to_string())
        );
        assert_eq!(find_file(dir.path(), "no_existe/*.yml"), None);
    }

    #[test]
    fn condicion_file_delega_en_find_file() {
        let dir = TempDir::new();
        dir.write("pnpm-lock.yaml", "");
        dir.write("configs/b.json", "{}");
        dir.write("configs/a.json", "{}");

        assert_eq!(
            Condition::File("pnpm-lock.yaml".to_string()).matched(dir.path()),
            Some("pnpm-lock.yaml".to_string())
        );
        assert_eq!(
            Condition::File("configs/*.json".to_string()).matched(dir.path()),
            Some("configs/a.json".to_string())
        );
        assert_eq!(
            Condition::File("yarn.lock".to_string()).matched(dir.path()),
            None
        );
    }

    #[test]
    fn condicion_key_en_json_y_toml() {
        let dir = TempDir::new();
        dir.write(
            "package.json",
            r#"{
                "scripts": {
                    "test": "vitest",
                    "format:check": "prettier --check .",
                    "empty": "",
                    "blank": "   ",
                    "nothing": null
                },
                "private": false,
                "count": 0,
                "tags": [],
                "meta": {}
            }"#,
        );
        dir.write(
            "pyproject.toml",
            r#"
[tool.ruff]
line-length = 100

[tool.empty]
text = ""
"#,
        );
        dir.write("config.yaml", "key: value\n");

        assert_eq!(
            Condition::Key {
                file: "package.json".to_string(),
                path: "scripts.test".to_string(),
            }
            .matched(dir.path()),
            Some("package.json".to_string())
        );
        assert_eq!(
            Condition::Key {
                file: "package.json".to_string(),
                path: "scripts.format:check".to_string(),
            }
            .matched(dir.path()),
            Some("package.json".to_string())
        );
        for key in ["private", "count", "tags", "meta"] {
            assert_eq!(
                Condition::Key {
                    file: "package.json".to_string(),
                    path: key.to_string(),
                }
                .matched(dir.path()),
                Some("package.json".to_string())
            );
        }
        for key in [
            "scripts.empty",
            "scripts.blank",
            "scripts.nothing",
            "scripts.missing",
            "scripts.test.deep",
        ] {
            assert_eq!(
                Condition::Key {
                    file: "package.json".to_string(),
                    path: key.to_string(),
                }
                .matched(dir.path()),
                None
            );
        }

        assert_eq!(
            Condition::Key {
                file: "pyproject.toml".to_string(),
                path: "tool.ruff.line-length".to_string(),
            }
            .matched(dir.path()),
            Some("pyproject.toml".to_string())
        );
        assert_eq!(
            Condition::Key {
                file: "pyproject.toml".to_string(),
                path: "tool.ruff".to_string(),
            }
            .matched(dir.path()),
            Some("pyproject.toml".to_string())
        );
        assert_eq!(
            Condition::Key {
                file: "pyproject.toml".to_string(),
                path: "tool.empty.text".to_string(),
            }
            .matched(dir.path()),
            None
        );
        assert_eq!(
            Condition::Key {
                file: "config.yaml".to_string(),
                path: "key".to_string(),
            }
            .matched(dir.path()),
            None
        );
    }

    #[test]
    fn condicion_value_en_json_y_toml() {
        let dir = TempDir::new();
        dir.write(
            "package.json",
            r#"{
                "scripts": {
                    "test": "echo \"Error: no test specified\" && exit 1"
                },
                "count": 42
            }"#,
        );
        dir.write(
            "Cargo.toml",
            r#"
[package]
name = "heavyweight"
edition = "2024"
"#,
        );

        assert_eq!(
            Condition::Value {
                file: "package.json".to_string(),
                path: "scripts.test".to_string(),
                contains: "no test specified".to_string(),
            }
            .matched(dir.path()),
            Some("package.json".to_string())
        );
        assert_eq!(
            Condition::Value {
                file: "package.json".to_string(),
                path: "scripts.test".to_string(),
                contains: "jest".to_string(),
            }
            .matched(dir.path()),
            None
        );
        assert_eq!(
            Condition::Value {
                file: "package.json".to_string(),
                path: "count".to_string(),
                contains: "42".to_string(),
            }
            .matched(dir.path()),
            None
        );
        assert_eq!(
            Condition::Value {
                file: "Cargo.toml".to_string(),
                path: "package.name".to_string(),
                contains: "weight".to_string(),
            }
            .matched(dir.path()),
            Some("Cargo.toml".to_string())
        );
    }

    #[test]
    fn condicion_target_reglas_y_nombre_real() {
        let dir = TempDir::new();
        dir.write(
            "Makefile",
            "\
.PHONY: ignored
# comment: ignored
 indented: deps
\ttabbed: deps
assign := x
posix ::= y
test lint: deps
\tcargo test
double:: deps
\techo ok
",
        );

        assert_eq!(
            Condition::Target("test".to_string()).matched(dir.path()),
            Some("Makefile".to_string())
        );
        assert_eq!(
            Condition::Target("lint".to_string()).matched(dir.path()),
            Some("Makefile".to_string())
        );
        assert_eq!(
            Condition::Target("double".to_string()).matched(dir.path()),
            Some("Makefile".to_string())
        );
        for missing in [
            "ignored", "comment", "indented", "tabbed", "assign", "posix", "deps",
        ] {
            assert_eq!(
                Condition::Target(missing.to_string()).matched(dir.path()),
                None
            );
        }
    }

    #[test]
    fn condicion_target_prioridad_de_makefiles() {
        let dir = TempDir::new();
        dir.write("Makefile", "test:\n\techo from makefile\n");
        dir.write("GNUmakefile", "build:\n\techo from gnu\n");

        assert_eq!(
            Condition::Target("build".to_string()).matched(dir.path()),
            Some("GNUmakefile".to_string())
        );
        assert_eq!(
            Condition::Target("test".to_string()).matched(dir.path()),
            None
        );

        let dir_lower = TempDir::new();
        dir_lower.write("makefile", "check:\n\techo ok\n");
        assert_eq!(
            Condition::Target("check".to_string()).matched(dir_lower.path()),
            Some("makefile".to_string())
        );
    }

    #[test]
    fn casos_borde_sin_panico() {
        let dir = TempDir::new();
        let missing_root = dir.path().join("no_existe");

        assert_eq!(find_file(&missing_root, "Cargo.toml"), None);
        assert_eq!(find_file(&missing_root, "*.toml"), None);
        assert_eq!(
            Condition::Key {
                file: "package.json".to_string(),
                path: "scripts.test".to_string(),
            }
            .matched(&missing_root),
            None
        );
        assert_eq!(
            Condition::Value {
                file: "package.json".to_string(),
                path: "scripts.test".to_string(),
                contains: "test".to_string(),
            }
            .matched(&missing_root),
            None
        );
        assert_eq!(
            Condition::Target("test".to_string()).matched(&missing_root),
            None
        );

        let oversized_json = format!("{{\"k\":\"{}\"}}", "a".repeat(MAX_FILE_BYTES as usize + 1));
        dir.write("big.json", oversized_json);
        assert_eq!(
            Condition::Key {
                file: "big.json".to_string(),
                path: "k".to_string(),
            }
            .matched(dir.path()),
            None
        );
        assert_eq!(
            Condition::Value {
                file: "big.json".to_string(),
                path: "k".to_string(),
                contains: "a".to_string(),
            }
            .matched(dir.path()),
            None
        );

        let exact_limit_prefix = "{\"k\":\"";
        let exact_limit_suffix = "\"}";
        let exact_fill =
            MAX_FILE_BYTES as usize - exact_limit_prefix.len() - exact_limit_suffix.len();
        let exact_json = format!(
            "{exact_limit_prefix}{}{exact_limit_suffix}",
            "a".repeat(exact_fill)
        );
        assert_eq!(exact_json.len() as u64, MAX_FILE_BYTES);
        dir.write("exact.json", exact_json);
        assert_eq!(
            Condition::Key {
                file: "exact.json".to_string(),
                path: "k".to_string(),
            }
            .matched(dir.path()),
            Some("exact.json".to_string())
        );

        let dir_big_make = TempDir::new();
        let oversized_make = format!("test:\n\t{}\n", "x".repeat(MAX_FILE_BYTES as usize + 1));
        dir_big_make.write("Makefile", oversized_make);
        assert_eq!(
            Condition::Target("test".to_string()).matched(dir_big_make.path()),
            None
        );

        dir.write("invalid_utf8.json", [0xff, 0xfe, 0x00]);
        assert_eq!(
            Condition::Key {
                file: "invalid_utf8.json".to_string(),
                path: "k".to_string(),
            }
            .matched(dir.path()),
            None
        );

        let dir_utf8_make = TempDir::new();
        dir_utf8_make.write("Makefile", b"test:\n\t\xff\xfe\n");
        assert_eq!(
            Condition::Target("test".to_string()).matched(dir_utf8_make.path()),
            None
        );

        dir.write("bad.json", "{not valid json");
        dir.write("bad.toml", "[broken");
        assert_eq!(
            Condition::Key {
                file: "bad.json".to_string(),
                path: "k".to_string(),
            }
            .matched(dir.path()),
            None
        );
        assert_eq!(
            Condition::Key {
                file: "bad.toml".to_string(),
                path: "k".to_string(),
            }
            .matched(dir.path()),
            None
        );
    }

    #[test]
    fn regla_1_aplica_por_marcadores_o_sin_marcadores() {
        let dir = TempDir::new();
        dir.write("Cargo.toml", "[package]\nname = \"demo\"\n");
        dir.write(".github/workflows/ci.yml", "name: CI\n");

        let rust = Recipe::parse(
            r#"
name = "Rust"
markers = ["missing.toml", "Cargo.toml"]

[[check]]
kind = "tests"
command = "cargo test"
"#,
        )
        .unwrap();

        let python = Recipe::parse(
            r#"
name = "Python"
markers = ["pyproject.toml"]

[[check]]
kind = "tests"
command = "pytest"
"#,
        )
        .unwrap();

        let ci = Recipe::parse(
            r#"
name = "GitHub Actions"

[[check]]
kind = "ci"
when = ["file:.github/workflows/*.yml"]
"#,
        )
        .unwrap();

        let diagnosis = diagnose(&[rust, python, ci], dir.path());
        assert_eq!(diagnosis.ecosystems, vec!["Rust"]);
        assert_eq!(diagnosis.checks.len(), 2);
        assert_eq!(diagnosis.checks[0].ecosystem, "Rust");
        assert_eq!(diagnosis.checks[1].ecosystem, "GitHub Actions");
    }

    #[test]
    fn regla_2_check_aplica_segun_when_y_unless() {
        let dir = TempDir::new();
        dir.write(
            "package.json",
            r#"{"scripts": {"test": "no test specified", "lint": "eslint ."}}"#,
        );

        let recipe = Recipe::parse(
            r#"
name = "Node"
markers = ["package.json"]

[[check]]
kind = "format"
name = "Siempre"
command = "prettier --check ."

[[check]]
kind = "lint"
name = "ESLint"
command = "npm run lint"
when = ["file:missing.rc", "key:package.json:scripts.lint"]

[[check]]
kind = "tests"
name = "Bloqueado"
command = "npm test"
when = ["key:package.json:scripts.test"]
unless = ["value:package.json:scripts.test=no test specified"]

[[check]]
kind = "ci"
name = "NoCumpleWhen"
when = ["file:no-existe.yml"]
"#,
        )
        .unwrap();

        let diagnosis = diagnose(&[recipe], dir.path());
        let names: Vec<&str> = diagnosis.checks.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["Siempre", "ESLint"]);
    }

    #[test]
    fn regla_3_primer_check_que_aplica_gana_por_kind_y_nombre() {
        let dir = TempDir::new();
        dir.write("Cargo.toml", "[package]\nname = \"demo\"\n");
        dir.write("second.flag", "");
        dir.write("third.flag", "");

        let recipe = Recipe::parse(
            r#"
name = "Rust"
markers = ["Cargo.toml"]

[[check]]
kind = "tests"
name = "Tests"
command = "first"
when = ["file:first.flag"]

[[check]]
kind = "tests"
name = "Tests"
command = "second"
when = ["file:second.flag"]

[[check]]
kind = "tests"
name = "Tests"
command = "third"
when = ["file:third.flag"]

[[check]]
kind = "lint"
name = "Tests"
command = "lint-same-name"

[[check]]
kind = "tests"
name = "Extra"
command = "extra-tests"
"#,
        )
        .unwrap();

        let diagnosis = diagnose(&[recipe], dir.path());
        assert_eq!(
            diagnosis.checks,
            vec![
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Tests".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("lint-same-name".to_string()),
                    source: "Cargo.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Tests".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("second".to_string()),
                    source: "second.flag".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Extra".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("extra-tests".to_string()),
                    source: "Cargo.toml".to_string(),
                },
            ]
        );
    }

    #[test]
    fn regla_4_fallback_despues_y_solo_tipos_no_cubiertos() {
        let dir = TempDir::new();
        dir.write("Makefile", "test:\n\techo test\nlint:\n\techo lint\n");
        dir.write("Cargo.toml", "[package]\nname = \"demo\"\n");

        let make = Recipe::parse(
            r#"
name = "Make"
markers = ["Makefile"]
fallback = true

[[check]]
kind = "tests"
command = "make test"
when = ["target:test"]

[[check]]
kind = "lint"
command = "make lint"
when = ["target:lint"]
"#,
        )
        .unwrap();

        let rust = Recipe::parse(
            r#"
name = "Rust"
markers = ["Cargo.toml"]

[[check]]
kind = "tests"
command = "cargo test"
"#,
        )
        .unwrap();

        let diagnosis = diagnose(&[make, rust], dir.path());
        assert_eq!(
            diagnosis.checks,
            vec![
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Lint".to_string(),
                    ecosystem: "Make".to_string(),
                    command: Some("make lint".to_string()),
                    source: "Makefile".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Tests".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("cargo test".to_string()),
                    source: "Cargo.toml".to_string(),
                },
            ]
        );
    }

    #[test]
    fn regla_5_reemplazo_de_runner_recorte_y_ci_sin_comando() {
        let dir = TempDir::new();
        dir.write("pyproject.toml", "[project]\nname = \"app\"\n");
        dir.write("pnpm-lock.yaml", "");
        dir.write("package.json", "{}");
        dir.write(".github/workflows/ci.yml", "");

        let python_sin_runner = Recipe::parse(
            r#"
name = "Python"
markers = ["pyproject.toml"]

[[runner]]
when = ["file:uv.lock"]
value = "uv run"

[[check]]
kind = "tests"
name = "Pytest"
command = "{run} pytest"
"#,
        )
        .unwrap();

        let node_con_runner = Recipe::parse(
            r#"
name = "Node"
markers = ["package.json"]

[[runner]]
when = ["file:bun.lock"]
value = "bun"

[[runner]]
when = ["file:pnpm-lock.yaml"]
value = "pnpm"

[[runner]]
value = "npm"

[[check]]
kind = "lint"
name = "ESLint"
command = "  {run} run lint  "
"#,
        )
        .unwrap();

        let ci = Recipe::parse(
            r#"
name = "CI"

[[check]]
kind = "ci"
when = ["file:.github/workflows/*.yml"]
"#,
        )
        .unwrap();

        let diagnosis = diagnose(&[python_sin_runner, node_con_runner, ci], dir.path());
        assert_eq!(
            diagnosis.checks[0].command.as_deref(),
            Some("pnpm run lint")
        );
        assert_eq!(diagnosis.checks[1].command.as_deref(), Some("pytest"));
        assert_eq!(diagnosis.checks[2].command, None);
    }

    #[test]
    fn regla_6_source_segun_when_marcador_o_vacio() {
        let dir = TempDir::new();
        dir.write("Cargo.toml", "[package]\nname = \"demo\"\n");
        dir.write("clippy.toml", "");

        let con_marcador = Recipe::parse(
            r#"
name = "Rust"
markers = ["Cargo.toml"]

[[check]]
kind = "format"
command = "cargo fmt --check"

[[check]]
kind = "lint"
command = "cargo clippy"
when = ["file:clippy.toml"]
"#,
        )
        .unwrap();

        let sin_marcador = Recipe::parse(
            r#"
name = "Generico"

[[check]]
kind = "tests"
command = "echo ok"
"#,
        )
        .unwrap();

        let diagnosis = diagnose(&[con_marcador, sin_marcador], dir.path());
        assert_eq!(diagnosis.checks[0].source, "Cargo.toml");
        assert_eq!(diagnosis.checks[1].source, "clippy.toml");
        assert_eq!(diagnosis.checks[2].source, "");
    }

    #[test]
    fn regla_7_ecosystems_solo_recetas_con_marcadores_en_orden_recibido() {
        let dir = TempDir::new();
        dir.write("Makefile", "test:\n\techo ok\n");
        dir.write("Cargo.toml", "[package]\n");
        dir.write("package.json", "{}");

        let sin_marcador = Recipe::parse(
            r#"
name = "Global"

[[check]]
kind = "ci"
"#,
        )
        .unwrap();

        let make = Recipe::parse(
            r#"
name = "Make"
markers = ["Makefile"]
fallback = true

[[check]]
kind = "lint"
command = "make lint"
when = ["target:lint"]
"#,
        )
        .unwrap();

        let go = Recipe::parse(
            r#"
name = "Go"
markers = ["go.mod"]

[[check]]
kind = "tests"
command = "go test ./..."
"#,
        )
        .unwrap();

        let node = Recipe::parse(
            r#"
name = "Node"
markers = ["package.json"]

[[check]]
kind = "tests"
command = "npm test"
"#,
        )
        .unwrap();

        let rust = Recipe::parse(
            r#"
name = "Rust"
markers = ["Cargo.toml"]

[[check]]
kind = "tests"
command = "cargo test"
"#,
        )
        .unwrap();

        let diagnosis = diagnose(&[sin_marcador, make, go, node, rust], dir.path());
        assert_eq!(diagnosis.ecosystems, vec!["Make", "Node", "Rust"]);
    }

    #[test]
    fn regla_8_desambiguacion_de_nombres_no_ci_entre_recetas() {
        let dir = TempDir::new();
        dir.write("Cargo.toml", "[package]\n");
        dir.write("package.json", "{}");

        let rust = Recipe::parse(
            r#"
name = "Rust"
markers = ["Cargo.toml"]

[[check]]
kind = "tests"
name = "Tests"
command = "cargo test"

[[check]]
kind = "lint"
name = "Unico"
command = "cargo clippy"

[[check]]
kind = "format"
name = "Unico"
command = "cargo fmt --check"

[[check]]
kind = "ci"
name = "CI"
"#,
        )
        .unwrap();

        let node = Recipe::parse(
            r#"
name = "Node"
markers = ["package.json"]

[[check]]
kind = "tests"
name = "Tests"
command = "npm test"

[[check]]
kind = "ci"
name = "CI"
"#,
        )
        .unwrap();

        let diagnosis = diagnose(&[rust, node], dir.path());
        let summary: Vec<(CheckKind, &str)> = diagnosis
            .checks
            .iter()
            .map(|c| (c.kind, c.name.as_str()))
            .collect();
        assert_eq!(
            summary,
            vec![
                (CheckKind::Format, "Unico"),
                (CheckKind::Lint, "Unico"),
                (CheckKind::Tests, "Tests (Rust)"),
                (CheckKind::Tests, "Tests (Node)"),
                (CheckKind::Ci, "CI"),
                (CheckKind::Ci, "CI"),
            ]
        );
    }

    #[test]
    fn regla_9_orden_estable_por_kind() {
        let dir = TempDir::new();
        dir.write("a.flag", "");

        let first = Recipe::parse(
            r#"
name = "Primero"
markers = ["a.flag"]

[[check]]
kind = "ci"
name = "CI 1"

[[check]]
kind = "tests"
name = "Tests 1"
command = "t1"

[[check]]
kind = "lint"
name = "Lint 1"
command = "l1"

[[check]]
kind = "format"
name = "Fmt 1"
command = "f1"
"#,
        )
        .unwrap();

        let second = Recipe::parse(
            r#"
name = "Segundo"
markers = ["a.flag"]

[[check]]
kind = "tests"
name = "Tests 2"
command = "t2"

[[check]]
kind = "format"
name = "Fmt 2"
command = "f2"

[[check]]
kind = "ci"
name = "CI 2"

[[check]]
kind = "lint"
name = "Lint 2"
command = "l2"
"#,
        )
        .unwrap();

        let diagnosis = diagnose(&[first, second], dir.path());
        let ordered: Vec<(CheckKind, &str)> = diagnosis
            .checks
            .iter()
            .map(|c| (c.kind, c.name.as_str()))
            .collect();
        assert_eq!(
            ordered,
            vec![
                (CheckKind::Format, "Fmt 1"),
                (CheckKind::Format, "Fmt 2"),
                (CheckKind::Lint, "Lint 1"),
                (CheckKind::Lint, "Lint 2"),
                (CheckKind::Tests, "Tests 1"),
                (CheckKind::Tests, "Tests 2"),
                (CheckKind::Ci, "CI 1"),
                (CheckKind::Ci, "CI 2"),
            ]
        );
    }

    #[test]
    fn regla_10_missing_en_orden_de_check_kind_all() {
        let vacio = Diagnosis::default();
        assert_eq!(
            vacio.missing(),
            vec![
                CheckKind::Tests,
                CheckKind::Lint,
                CheckKind::Format,
                CheckKind::Ci,
            ]
        );

        let parcial = Diagnosis {
            ecosystems: vec!["Rust".to_string()],
            checks: vec![
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Clippy".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("cargo clippy".to_string()),
                    source: "Cargo.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Ci,
                    name: "CI".to_string(),
                    ecosystem: "GitHub".to_string(),
                    command: None,
                    source: ".github/workflows/ci.yml".to_string(),
                },
            ],
        };
        assert_eq!(parcial.missing(), vec![CheckKind::Tests, CheckKind::Format]);
    }

    #[test]
    fn raiz_inexistente_devuelve_diagnostico_vacio() {
        let dir = TempDir::new();
        let missing_root = dir.path().join("no_existe");

        let sin_marcador = Recipe::parse(
            r#"
name = "Global"

[[check]]
kind = "tests"
command = "echo ok"
"#,
        )
        .unwrap();

        let diagnosis = diagnose(&[sin_marcador], &missing_root);
        assert_eq!(diagnosis, Diagnosis::default());
    }

    fn bundled_recipes() -> Vec<Recipe> {
        let dir = TempDir::new();
        load_recipes(&dir.path().join("no_existe"))
    }

    #[test]
    fn recetas_incluidas_son_validas_y_en_orden() {
        assert_eq!(BUNDLED.len(), 6);
        let parsed: Vec<Recipe> = BUNDLED
            .iter()
            .map(|raw| Recipe::parse(raw).expect("receta incluida válida"))
            .collect();
        let names: Vec<&str> = parsed.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, vec!["Rust", "Node", "Go", "Python", "Make", "CI"]);

        let loaded = bundled_recipes();
        assert_eq!(loaded, parsed);
    }

    #[test]
    fn diagnostico_rust_con_github_actions() {
        let dir = TempDir::new();
        dir.write("Cargo.toml", "[package]\nname = \"demo\"\n");
        dir.write(".github/workflows/ci.yml", "name: CI\n");

        let diagnosis = diagnose(&bundled_recipes(), dir.path());
        assert_eq!(diagnosis.ecosystems, vec!["Rust"]);
        assert_eq!(
            diagnosis.checks,
            vec![
                DetectedCheck {
                    kind: CheckKind::Format,
                    name: "Formato".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("cargo fmt --all --check".to_string()),
                    source: "Cargo.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Lint".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some(
                        "cargo clippy --workspace --all-targets -- -D warnings".to_string()
                    ),
                    source: "Cargo.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Tests".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("cargo test --workspace".to_string()),
                    source: "Cargo.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Ci,
                    name: "GitHub Actions".to_string(),
                    ecosystem: "CI".to_string(),
                    command: None,
                    source: ".github/workflows/ci.yml".to_string(),
                },
            ]
        );
    }

    #[test]
    fn diagnostico_node_con_pnpm() {
        let dir = TempDir::new();
        dir.write("pnpm-lock.yaml", "lockfileVersion: '9.0'\n");
        dir.write(
            "package.json",
            r#"{
                "scripts": {
                    "format:check": "prettier --check .",
                    "lint": "eslint .",
                    "typecheck": "tsc --noEmit",
                    "test": "vitest run"
                }
            }"#,
        );

        let diagnosis = diagnose(&bundled_recipes(), dir.path());
        assert_eq!(diagnosis.ecosystems, vec!["Node"]);
        assert_eq!(
            diagnosis.checks,
            vec![
                DetectedCheck {
                    kind: CheckKind::Format,
                    name: "Formato".to_string(),
                    ecosystem: "Node".to_string(),
                    command: Some("pnpm run format:check".to_string()),
                    source: "package.json".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Lint".to_string(),
                    ecosystem: "Node".to_string(),
                    command: Some("pnpm run lint".to_string()),
                    source: "package.json".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Tipos".to_string(),
                    ecosystem: "Node".to_string(),
                    command: Some("pnpm run typecheck".to_string()),
                    source: "package.json".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Tests".to_string(),
                    ecosystem: "Node".to_string(),
                    command: Some("pnpm run test".to_string()),
                    source: "package.json".to_string(),
                },
            ]
        );
    }

    #[test]
    fn diagnostico_node_npm_init_sin_lockfile_sin_tests() {
        let dir = TempDir::new();
        dir.write(
            "package.json",
            r#"{
                "scripts": {
                    "lint": "eslint .",
                    "test": "echo \"Error: no test specified\" && exit 1"
                }
            }"#,
        );

        let diagnosis = diagnose(&bundled_recipes(), dir.path());
        assert_eq!(diagnosis.ecosystems, vec!["Node"]);
        assert_eq!(
            diagnosis.checks,
            vec![DetectedCheck {
                kind: CheckKind::Lint,
                name: "Lint".to_string(),
                ecosystem: "Node".to_string(),
                command: Some("npm run lint".to_string()),
                source: "package.json".to_string(),
            }]
        );
    }

    #[test]
    fn diagnostico_go_con_y_sin_golangci() {
        let dir = TempDir::new();
        dir.write("go.mod", "module example.com/demo\n");

        let recipes = bundled_recipes();
        let sin_golangci = diagnose(&recipes, dir.path());
        assert_eq!(sin_golangci.ecosystems, vec!["Go"]);
        assert_eq!(
            sin_golangci.checks,
            vec![
                DetectedCheck {
                    kind: CheckKind::Format,
                    name: "Formato".to_string(),
                    ecosystem: "Go".to_string(),
                    command: Some(
                        r#"out=$(gofmt -l .) && [ -z "$out" ] || { echo "$out"; exit 1; }"#
                            .to_string()
                    ),
                    source: "go.mod".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Lint".to_string(),
                    ecosystem: "Go".to_string(),
                    command: Some("go vet ./...".to_string()),
                    source: "go.mod".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Tests".to_string(),
                    ecosystem: "Go".to_string(),
                    command: Some("go test ./...".to_string()),
                    source: "go.mod".to_string(),
                },
            ]
        );

        dir.write(".golangci.yml", "version: \"2\"\n");
        let con_golangci = diagnose(&recipes, dir.path());
        assert_eq!(con_golangci.ecosystems, vec!["Go"]);
        assert_eq!(
            con_golangci.checks,
            vec![
                DetectedCheck {
                    kind: CheckKind::Format,
                    name: "Formato".to_string(),
                    ecosystem: "Go".to_string(),
                    command: Some(
                        r#"out=$(gofmt -l .) && [ -z "$out" ] || { echo "$out"; exit 1; }"#
                            .to_string()
                    ),
                    source: "go.mod".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Lint".to_string(),
                    ecosystem: "Go".to_string(),
                    command: Some("golangci-lint run".to_string()),
                    source: ".golangci.yml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Tests".to_string(),
                    ecosystem: "Go".to_string(),
                    command: Some("go test ./...".to_string()),
                    source: "go.mod".to_string(),
                },
            ]
        );
    }

    #[test]
    fn diagnostico_python_con_uv_y_ruff_en_pyproject() {
        let dir = TempDir::new();
        dir.write("uv.lock", "version = 1\n");
        dir.write(
            "pyproject.toml",
            r#"
[project]
name = "demo"

[tool.ruff]
line-length = 100

[tool.pytest.ini_options]
addopts = "-q"
"#,
        );

        let diagnosis = diagnose(&bundled_recipes(), dir.path());
        assert_eq!(diagnosis.ecosystems, vec!["Python"]);
        assert_eq!(
            diagnosis.checks,
            vec![
                DetectedCheck {
                    kind: CheckKind::Format,
                    name: "Formato".to_string(),
                    ecosystem: "Python".to_string(),
                    command: Some("uv run ruff format --check .".to_string()),
                    source: "pyproject.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Lint".to_string(),
                    ecosystem: "Python".to_string(),
                    command: Some("uv run ruff check .".to_string()),
                    source: "pyproject.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Tests".to_string(),
                    ecosystem: "Python".to_string(),
                    command: Some("uv run pytest".to_string()),
                    source: "pyproject.toml".to_string(),
                },
            ]
        );
    }

    #[test]
    fn diagnostico_makefile_solo() {
        let dir = TempDir::new();
        dir.write(
            "Makefile",
            "fmt-check:\n\techo fmt\nlint:\n\techo lint\ntests:\n\techo tests\n",
        );

        let diagnosis = diagnose(&bundled_recipes(), dir.path());
        assert_eq!(diagnosis.ecosystems, vec!["Make"]);
        assert_eq!(
            diagnosis.checks,
            vec![
                DetectedCheck {
                    kind: CheckKind::Format,
                    name: "Formato".to_string(),
                    ecosystem: "Make".to_string(),
                    command: Some("make fmt-check".to_string()),
                    source: "Makefile".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Lint".to_string(),
                    ecosystem: "Make".to_string(),
                    command: Some("make lint".to_string()),
                    source: "Makefile".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Tests".to_string(),
                    ecosystem: "Make".to_string(),
                    command: Some("make tests".to_string()),
                    source: "Makefile".to_string(),
                },
            ]
        );
    }

    #[test]
    fn diagnostico_rust_con_makefile_no_aporta_nada() {
        let dir = TempDir::new();
        dir.write("Cargo.toml", "[package]\nname = \"demo\"\n");
        dir.write("Makefile", "test:\n\techo desde make\n");

        let diagnosis = diagnose(&bundled_recipes(), dir.path());
        assert_eq!(diagnosis.ecosystems, vec!["Rust", "Make"]);
        assert_eq!(
            diagnosis.checks,
            vec![
                DetectedCheck {
                    kind: CheckKind::Format,
                    name: "Formato".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("cargo fmt --all --check".to_string()),
                    source: "Cargo.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Lint".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some(
                        "cargo clippy --workspace --all-targets -- -D warnings".to_string()
                    ),
                    source: "Cargo.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Tests".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("cargo test --workspace".to_string()),
                    source: "Cargo.toml".to_string(),
                },
            ]
        );
    }

    #[test]
    fn diagnostico_rust_y_node_con_ecosistema_en_el_nombre() {
        let dir = TempDir::new();
        dir.write("Cargo.toml", "[package]\nname = \"demo\"\n");
        dir.write("pnpm-lock.yaml", "");
        dir.write(
            "package.json",
            r#"{
                "scripts": {
                    "format:check": "prettier --check .",
                    "lint": "eslint .",
                    "typecheck": "tsc --noEmit",
                    "test": "vitest run"
                }
            }"#,
        );

        let diagnosis = diagnose(&bundled_recipes(), dir.path());
        assert_eq!(diagnosis.ecosystems, vec!["Rust", "Node"]);
        assert_eq!(
            diagnosis.checks,
            vec![
                DetectedCheck {
                    kind: CheckKind::Format,
                    name: "Formato (Rust)".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("cargo fmt --all --check".to_string()),
                    source: "Cargo.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Format,
                    name: "Formato (Node)".to_string(),
                    ecosystem: "Node".to_string(),
                    command: Some("pnpm run format:check".to_string()),
                    source: "package.json".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Lint (Rust)".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some(
                        "cargo clippy --workspace --all-targets -- -D warnings".to_string()
                    ),
                    source: "Cargo.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Lint (Node)".to_string(),
                    ecosystem: "Node".to_string(),
                    command: Some("pnpm run lint".to_string()),
                    source: "package.json".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Tipos".to_string(),
                    ecosystem: "Node".to_string(),
                    command: Some("pnpm run typecheck".to_string()),
                    source: "package.json".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Tests (Rust)".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("cargo test --workspace".to_string()),
                    source: "Cargo.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Tests (Node)".to_string(),
                    ecosystem: "Node".to_string(),
                    command: Some("pnpm run test".to_string()),
                    source: "package.json".to_string(),
                },
            ]
        );
    }

    #[test]
    fn load_recipes_reemplaza_agrega_en_orden_e_ignora_invalida() {
        let user_dir = TempDir::new();
        user_dir.write(
            "01_rust.toml",
            r#"
name = "Rust"
markers = ["Cargo.toml"]

[[check]]
kind = "tests"
command = "cargo nextest run"
"#,
        );
        user_dir.write("02_invalida.toml", "name = \"Rota\"\n");
        user_dir.write(
            "03_zeta.toml",
            r#"
name = "Zeta"
markers = ["zeta.cfg"]

[[check]]
kind = "tests"
command = "zeta test"
"#,
        );
        user_dir.write(
            "00_alfa.toml",
            r#"
name = "Alfa"
markers = ["alfa.cfg"]

[[check]]
kind = "tests"
command = "alfa test"
"#,
        );
        user_dir.write("ignorar.txt", "no es toml");

        let recipes = load_recipes(user_dir.path());
        let names: Vec<&str> = recipes.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["Rust", "Node", "Go", "Python", "Make", "CI", "Alfa", "Zeta"]
        );

        let project = TempDir::new();
        project.write("Cargo.toml", "[package]\nname = \"demo\"\n");
        let diagnosis = diagnose(&recipes, project.path());
        assert_eq!(
            diagnosis.checks,
            vec![DetectedCheck {
                kind: CheckKind::Tests,
                name: "Tests".to_string(),
                ecosystem: "Rust".to_string(),
                command: Some("cargo nextest run".to_string()),
                source: "Cargo.toml".to_string(),
            }]
        );
    }
}
