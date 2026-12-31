use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::git::shell_quote;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EditorProgram {
    #[default]
    Neovim,
    IntelliJ,
    Zed,
}

impl EditorProgram {
    pub const ALL: [EditorProgram; 3] = [
        EditorProgram::Neovim,
        EditorProgram::IntelliJ,
        EditorProgram::Zed,
    ];

    pub fn key(self) -> &'static str {
        match self {
            EditorProgram::Neovim => "neovim",
            EditorProgram::IntelliJ => "intellij",
            EditorProgram::Zed => "zed",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            EditorProgram::Neovim => "Neovim",
            EditorProgram::IntelliJ => "IntelliJ IDEA",
            EditorProgram::Zed => "Zed",
        }
    }
}

pub fn nvim_command(socket: &Path, file: &Path, line: Option<u32>) -> String {
    let socket = shell_quote(&socket.to_string_lossy());
    let file = shell_quote(&file.to_string_lossy());
    match line {
        Some(line) => format!("nvim --listen {socket} +{line} -- {file} && exit"),
        None => format!("nvim --listen {socket} -- {file} && exit"),
    }
}

fn vim_single_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for c in text.chars() {
        if c == '\'' {
            out.push_str("''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

pub fn nvim_open_expr(file: &Path, line: Option<u32>) -> String {
    let quoted = vim_single_quote(&file.to_string_lossy());
    match line {
        Some(line) => format!(
            "execute(['drop ' .. fnameescape({quoted}), 'call cursor({line}, 1)', 'normal! zvzz'])"
        ),
        None => format!("execute(['drop ' .. fnameescape({quoted})])"),
    }
}

pub fn app_names(program: EditorProgram) -> &'static [&'static str] {
    match program {
        EditorProgram::Zed => &["Zed.app", "Zed Preview.app"],
        EditorProgram::IntelliJ => &[
            "IntelliJ IDEA.app",
            "IntelliJ IDEA Ultimate.app",
            "IntelliJ IDEA CE.app",
            "IntelliJ IDEA Community Edition.app",
        ],
        EditorProgram::Neovim => &[],
    }
}

pub fn find_app(program: EditorProgram, dirs: &[PathBuf]) -> Option<PathBuf> {
    let names = app_names(program);
    for dir in dirs {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn app_open_command(
    program: EditorProgram,
    app: &Path,
    root: &Path,
    file: &Path,
    line: Option<u32>,
) -> Option<(String, Vec<String>)> {
    match program {
        EditorProgram::Zed => {
            let bin = app
                .join("Contents/MacOS/cli")
                .to_string_lossy()
                .into_owned();
            let file_arg = match line {
                Some(line) => format!("{}:{line}", file.to_string_lossy()),
                None => file.to_string_lossy().into_owned(),
            };
            Some((bin, vec![root.to_string_lossy().into_owned(), file_arg]))
        }
        EditorProgram::IntelliJ => {
            let mut args = vec![
                "-na".to_string(),
                app.to_string_lossy().into_owned(),
                "--args".to_string(),
                root.to_string_lossy().into_owned(),
            ];
            if let Some(line) = line {
                args.push("--line".to_string());
                args.push(line.to_string());
            }
            args.push(file.to_string_lossy().into_owned());
            Some(("open".to_string(), args))
        }
        EditorProgram::Neovim => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NvimConfig {
    None,
    LazyVim,
    Custom,
}

pub fn nvim_config(dir: &Path) -> NvimConfig {
    let Ok(entries) = fs::read_dir(dir) else {
        return NvimConfig::None;
    };
    let has_content = entries
        .flatten()
        .any(|entry| entry.file_name() != ".DS_Store");
    if !has_content {
        return NvimConfig::None;
    }
    if dir.join("lazyvim.json").is_file() {
        return NvimConfig::LazyVim;
    }
    if fs::read_to_string(dir.join("lua/config/lazy.lua"))
        .is_ok_and(|content| content.contains("LazyVim/LazyVim"))
    {
        return NvimConfig::LazyVim;
    }
    NvimConfig::Custom
}

pub const TOOLS: [(&str, &str); 3] = [
    ("tree-sitter", "tree-sitter-cli"),
    ("rg", "ripgrep"),
    ("fd", "fd"),
];

pub fn install_neovim_command(missing_tools: &[&str]) -> String {
    let mut cmd = String::from("brew install neovim");
    for tool in missing_tools {
        cmd.push(' ');
        cmd.push_str(tool);
    }
    cmd
}

pub fn install_lazyvim_command(missing_tools: &[&str], config_dir: &Path) -> String {
    let quoted_dir = shell_quote(&config_dir.to_string_lossy());
    let quoted_git = shell_quote(&config_dir.join(".git").to_string_lossy());
    let clone_cmd = format!(
        "git clone https://github.com/LazyVim/starter {quoted_dir} && rm -rf {quoted_git} && nvim"
    );
    if missing_tools.is_empty() {
        clone_cmd
    } else {
        let tools = missing_tools.join(" ");
        format!("brew install {tools} && {clone_cmd}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_program_variantes_claves_y_nombres() {
        assert_eq!(EditorProgram::default(), EditorProgram::Neovim);
        assert_eq!(
            EditorProgram::ALL,
            [
                EditorProgram::Neovim,
                EditorProgram::IntelliJ,
                EditorProgram::Zed,
            ]
        );
        assert_eq!(EditorProgram::Neovim.key(), "neovim");
        assert_eq!(EditorProgram::IntelliJ.key(), "intellij");
        assert_eq!(EditorProgram::Zed.key(), "zed");
        assert_eq!(EditorProgram::Neovim.name(), "Neovim");
        assert_eq!(EditorProgram::IntelliJ.name(), "IntelliJ IDEA");
        assert_eq!(EditorProgram::Zed.name(), "Zed");
    }

    #[test]
    fn nvim_command_con_y_sin_linea() {
        let socket = Path::new("/tmp/hw-nvim.sock");
        let archivo = Path::new("/repo/crates/hw-ui/src/keys.rs");

        assert_eq!(
            nvim_command(socket, archivo, None),
            "nvim --listen '/tmp/hw-nvim.sock' -- '/repo/crates/hw-ui/src/keys.rs' && exit"
        );
        assert_eq!(
            nvim_command(socket, archivo, Some(42)),
            "nvim --listen '/tmp/hw-nvim.sock' +42 -- '/repo/crates/hw-ui/src/keys.rs' && exit"
        );
    }

    #[test]
    fn nvim_command_con_espacios_tildes_comillas_y_dolar() {
        let socket = Path::new("/tmp/mi carpeta/o'clock/$sock");
        let archivo = Path::new("/repo/mis notas/café/it's $HOME.rs");

        assert_eq!(
            nvim_command(socket, archivo, Some(7)),
            "nvim --listen '/tmp/mi carpeta/o'\\''clock/$sock' +7 -- '/repo/mis notas/café/it'\\''s $HOME.rs' && exit"
        );
    }

    #[test]
    fn nvim_open_expr_con_y_sin_linea() {
        let archivo = Path::new("/repo/crates/hw-ui/src/keys.rs");

        assert_eq!(
            nvim_open_expr(archivo, None),
            "execute(['drop ' .. fnameescape('/repo/crates/hw-ui/src/keys.rs')])"
        );
        assert_eq!(
            nvim_open_expr(archivo, Some(12)),
            "execute(['drop ' .. fnameescape('/repo/crates/hw-ui/src/keys.rs'), 'call cursor(12, 1)', 'normal! zvzz'])"
        );
    }

    #[test]
    fn nvim_open_expr_con_espacios_tildes_comillas_y_dolar() {
        let archivo = Path::new("/repo/mis notas/café/it's $HOME.rs");

        assert_eq!(
            nvim_open_expr(archivo, None),
            "execute(['drop ' .. fnameescape('/repo/mis notas/café/it''s $HOME.rs')])"
        );
        assert_eq!(
            nvim_open_expr(archivo, Some(9)),
            "execute(['drop ' .. fnameescape('/repo/mis notas/café/it''s $HOME.rs'), 'call cursor(9, 1)', 'normal! zvzz'])"
        );
    }

    struct CarpetaTemporal {
        ruta: PathBuf,
    }

    impl CarpetaTemporal {
        fn nueva(etiqueta: &str) -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static CONTADOR: AtomicU64 = AtomicU64::new(0);
            let n = CONTADOR.fetch_add(1, Ordering::Relaxed);
            let ruta = std::env::temp_dir().join(format!(
                "hw-editor-test-{}-{}-{n}",
                std::process::id(),
                etiqueta
            ));
            let _ = fs::remove_dir_all(&ruta);
            fs::create_dir_all(&ruta).unwrap();
            Self { ruta }
        }

        fn ruta(&self) -> &Path {
            &self.ruta
        }
    }

    impl Drop for CarpetaTemporal {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.ruta);
        }
    }

    #[test]
    fn app_names_por_editor() {
        assert_eq!(
            app_names(EditorProgram::Zed),
            &["Zed.app", "Zed Preview.app"]
        );
        assert_eq!(
            app_names(EditorProgram::IntelliJ),
            &[
                "IntelliJ IDEA.app",
                "IntelliJ IDEA Ultimate.app",
                "IntelliJ IDEA CE.app",
                "IntelliJ IDEA Community Edition.app",
            ]
        );
        assert!(app_names(EditorProgram::Neovim).is_empty());
    }

    #[test]
    fn find_app_prefiere_primera_carpeta_y_primer_nombre() {
        let base = CarpetaTemporal::nueva("find-app");
        let primera = base.ruta().join("primera");
        let segunda = base.ruta().join("segunda");
        fs::create_dir_all(primera.join("Zed Preview.app")).unwrap();
        fs::create_dir_all(segunda.join("Zed.app")).unwrap();

        let dirs = vec![primera.clone(), segunda.clone()];
        assert_eq!(
            find_app(EditorProgram::Zed, &dirs),
            Some(primera.join("Zed Preview.app"))
        );

        fs::create_dir_all(primera.join("Zed.app")).unwrap();
        assert_eq!(
            find_app(EditorProgram::Zed, &dirs),
            Some(primera.join("Zed.app"))
        );
    }

    #[test]
    fn find_app_ignora_archivos_y_devuelve_none_para_neovim() {
        let base = CarpetaTemporal::nueva("find-app-archivos");
        let carpeta = base.ruta().join("apps");
        fs::create_dir_all(&carpeta).unwrap();
        fs::write(carpeta.join("IntelliJ IDEA.app"), "").unwrap();
        fs::create_dir_all(carpeta.join("IntelliJ IDEA CE.app")).unwrap();

        let dirs = vec![carpeta.clone()];
        assert_eq!(
            find_app(EditorProgram::IntelliJ, &dirs),
            Some(carpeta.join("IntelliJ IDEA CE.app"))
        );
        assert_eq!(find_app(EditorProgram::Neovim, &dirs), None);
        assert_eq!(find_app(EditorProgram::Zed, &dirs), None);
    }

    #[test]
    fn app_open_command_zed_intellij_y_neovim() {
        let zed = Path::new("/Applications/Zed.app");
        let idea = Path::new("/Applications/IntelliJ IDEA.app");
        let raiz = Path::new("/Users/ana/proyecto");
        let archivo = Path::new("/Users/ana/proyecto/src/main.rs");

        assert_eq!(
            app_open_command(EditorProgram::Zed, zed, raiz, archivo, Some(42)),
            Some((
                "/Applications/Zed.app/Contents/MacOS/cli".to_string(),
                vec![
                    "/Users/ana/proyecto".to_string(),
                    "/Users/ana/proyecto/src/main.rs:42".to_string(),
                ],
            ))
        );
        assert_eq!(
            app_open_command(EditorProgram::Zed, zed, raiz, archivo, None),
            Some((
                "/Applications/Zed.app/Contents/MacOS/cli".to_string(),
                vec![
                    "/Users/ana/proyecto".to_string(),
                    "/Users/ana/proyecto/src/main.rs".to_string(),
                ],
            ))
        );

        assert_eq!(
            app_open_command(EditorProgram::IntelliJ, idea, raiz, archivo, Some(15)),
            Some((
                "open".to_string(),
                vec![
                    "-na".to_string(),
                    "/Applications/IntelliJ IDEA.app".to_string(),
                    "--args".to_string(),
                    "/Users/ana/proyecto".to_string(),
                    "--line".to_string(),
                    "15".to_string(),
                    "/Users/ana/proyecto/src/main.rs".to_string(),
                ],
            ))
        );
        assert_eq!(
            app_open_command(EditorProgram::IntelliJ, idea, raiz, archivo, None),
            Some((
                "open".to_string(),
                vec![
                    "-na".to_string(),
                    "/Applications/IntelliJ IDEA.app".to_string(),
                    "--args".to_string(),
                    "/Users/ana/proyecto".to_string(),
                    "/Users/ana/proyecto/src/main.rs".to_string(),
                ],
            ))
        );

        assert_eq!(
            app_open_command(EditorProgram::Neovim, zed, raiz, archivo, Some(1)),
            None
        );
    }

    #[test]
    fn app_open_command_con_espacios_y_tildes() {
        let zed = Path::new("/Applications/Mis Apps/Zed Preview.app");
        let idea = Path::new("/Applications/Mis Apps/IntelliJ IDEA Community Edition.app");
        let raiz = Path::new("/Users/josé/mis proyectos/café exprés");
        let archivo = Path::new("/Users/josé/mis proyectos/café exprés/código/año.rs");

        assert_eq!(
            app_open_command(EditorProgram::Zed, zed, raiz, archivo, Some(8)),
            Some((
                "/Applications/Mis Apps/Zed Preview.app/Contents/MacOS/cli".to_string(),
                vec![
                    "/Users/josé/mis proyectos/café exprés".to_string(),
                    "/Users/josé/mis proyectos/café exprés/código/año.rs:8".to_string(),
                ],
            ))
        );
        assert_eq!(
            app_open_command(EditorProgram::IntelliJ, idea, raiz, archivo, Some(8)),
            Some((
                "open".to_string(),
                vec![
                    "-na".to_string(),
                    "/Applications/Mis Apps/IntelliJ IDEA Community Edition.app".to_string(),
                    "--args".to_string(),
                    "/Users/josé/mis proyectos/café exprés".to_string(),
                    "--line".to_string(),
                    "8".to_string(),
                    "/Users/josé/mis proyectos/café exprés/código/año.rs".to_string(),
                ],
            ))
        );
    }

    #[test]
    fn nvim_config_detecta_none_lazyvim_y_custom() {
        let base = CarpetaTemporal::nueva("nvim-config");

        let inexistente = base.ruta().join("no-existe");
        assert_eq!(nvim_config(&inexistente), NvimConfig::None);

        let vacia = base.ruta().join("vacia");
        fs::create_dir_all(&vacia).unwrap();
        assert_eq!(nvim_config(&vacia), NvimConfig::None);

        let solo_ds_store = base.ruta().join("solo-ds-store");
        fs::create_dir_all(&solo_ds_store).unwrap();
        fs::write(solo_ds_store.join(".DS_Store"), "").unwrap();
        assert_eq!(nvim_config(&solo_ds_store), NvimConfig::None);

        let con_json = base.ruta().join("con-json");
        fs::create_dir_all(&con_json).unwrap();
        fs::write(con_json.join("lazyvim.json"), "{}").unwrap();
        assert_eq!(nvim_config(&con_json), NvimConfig::LazyVim);

        let con_lua = base.ruta().join("con-lua");
        fs::create_dir_all(con_lua.join("lua/config")).unwrap();
        fs::write(
            con_lua.join("lua/config/lazy.lua"),
            r#"require("lazy").setup({ { "LazyVim/LazyVim", import = "lazyvim.plugins" } })"#,
        )
        .unwrap();
        assert_eq!(nvim_config(&con_lua), NvimConfig::LazyVim);

        let propia = base.ruta().join("propia");
        fs::create_dir_all(propia.join("lua/config")).unwrap();
        fs::write(propia.join("init.lua"), "vim.opt.number = true").unwrap();
        fs::write(
            propia.join("lua/config/lazy.lua"),
            r#"require("lazy").setup({})"#,
        )
        .unwrap();
        assert_eq!(nvim_config(&propia), NvimConfig::Custom);
    }

    #[test]
    fn install_neovim_command_con_y_sin_herramientas() {
        assert_eq!(
            TOOLS,
            [
                ("tree-sitter", "tree-sitter-cli"),
                ("rg", "ripgrep"),
                ("fd", "fd"),
            ]
        );
        assert_eq!(install_neovim_command(&[]), "brew install neovim");
        assert_eq!(
            install_neovim_command(&["ripgrep"]),
            "brew install neovim ripgrep"
        );
        assert_eq!(
            install_neovim_command(&["tree-sitter-cli", "ripgrep", "fd"]),
            "brew install neovim tree-sitter-cli ripgrep fd"
        );
    }

    #[test]
    fn install_lazyvim_command_con_y_sin_herramientas_y_rutas_con_espacios_y_tildes() {
        let simple = Path::new("/Users/ana/.config/nvim");
        assert_eq!(
            install_lazyvim_command(&[], simple),
            "git clone https://github.com/LazyVim/starter '/Users/ana/.config/nvim' && rm -rf '/Users/ana/.config/nvim/.git' && nvim"
        );
        assert_eq!(
            install_lazyvim_command(&["tree-sitter-cli", "ripgrep"], simple),
            "brew install tree-sitter-cli ripgrep && git clone https://github.com/LazyVim/starter '/Users/ana/.config/nvim' && rm -rf '/Users/ana/.config/nvim/.git' && nvim"
        );

        let con_espacios = Path::new("/Users/josé/mi carpeta/café's/nvim");
        assert_eq!(
            install_lazyvim_command(&["fd"], con_espacios),
            "brew install fd && git clone https://github.com/LazyVim/starter '/Users/josé/mi carpeta/café'\\''s/nvim' && rm -rf '/Users/josé/mi carpeta/café'\\''s/nvim/.git' && nvim"
        );
    }
}
