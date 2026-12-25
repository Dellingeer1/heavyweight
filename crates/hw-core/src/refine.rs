use std::path::{Path, PathBuf};

pub const REFINE_INSTRUCTIONS: &str = concat!(
    "Eres el refinador de una tarea de Heavyweight, la app desde la que la persona lanza agentes y revisa su trabajo. Tu trabajo es convertir la idea en una tarea clara para que otro agente la haga después. No la hagas tú: no modifiques archivos, ni Git, ni dependencias, ni la configuración; solo lee el proyecto. Trabajas en la carpeta real de la persona.\n\n",
    "Lee lo que haga falta y, si te falta una decisión que solo puede tomar la persona, pregúntasela en la conversación. Cuando esté claro, entrega la propuesta con un solo comando, sin tuberías, sin heredoc y sin archivos intermedios:\n\n",
    "hw task propose --what '<qué hacer>' --how '<cómo hacerlo, con los archivos y funciones que toca>' --criterion '<criterio de aceptación>' --criterion '<otro criterio>'\n\n",
    "Los criterios son opcionales y se repite --criterion por cada uno. `hw task propose` no modifica el proyecto: solo le muestra tu propuesta a la persona, así que puedes y debes ejecutarlo aunque estés en un modo de plan o de solo lectura. La persona verá la propuesta en la ficha de la tarea y decidirá si la acepta. Si te pide cambios, vuelve a ejecutar el comando con la propuesta completa. No escribas un plan aparte: el comando es la única entrega.",
);

pub fn refine_prompt(title: &str, description: &str) -> String {
    format!(
        "Refina esta tarea:\n\n{}",
        crate::git::task_prompt(title, description)
    )
}

pub fn protected_paths(root: &Path) -> Vec<PathBuf> {
    let root = without_symlinks(root);
    let git_dir = git_dir_of(&root).filter(|dir| !dir.starts_with(&root));
    std::iter::once(root).chain(git_dir).collect()
}

fn without_symlinks(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn git_dir_of(root: &Path) -> Option<PathBuf> {
    let dot_git = root
        .ancestors()
        .map(|dir| dir.join(".git"))
        .find(|path| path.exists())?;
    if dot_git.is_dir() {
        return Some(without_symlinks(&dot_git));
    }
    let link = std::fs::read_to_string(&dot_git).ok()?;
    let target = link.trim().strip_prefix("gitdir:")?.trim();
    let git_dir = without_symlinks(&dot_git.parent()?.join(target));
    Some(shared_git_dir(&git_dir).unwrap_or(git_dir))
}

fn shared_git_dir(git_dir: &Path) -> Option<PathBuf> {
    let worktrees = git_dir.parent()?;
    if worktrees.file_name()? != "worktrees" {
        return None;
    }
    worktrees.parent().map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("hw-refine-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir.canonicalize().unwrap())
        }

        fn dir(&self, path: &str) -> PathBuf {
            let dir = self.0.join(path);
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn las_instrucciones_piden_un_solo_comando_y_no_tocar_el_proyecto() {
        assert!(REFINE_INSTRUCTIONS.starts_with("Eres el refinador de una tarea de Heavyweight"));
        assert!(REFINE_INSTRUCTIONS.ends_with("el comando es la única entrega."));
        assert!(REFINE_INSTRUCTIONS.contains("\n\nhw task propose --what '"));
        assert_eq!(REFINE_INSTRUCTIONS.split("\n\n").count(), 4);
    }

    #[test]
    fn el_prompt_lleva_titulo_y_descripcion() {
        assert_eq!(
            refine_prompt(" Login ", " Falla a veces. "),
            "Refina esta tarea:\n\nLogin\n\nFalla a veces."
        );
        assert_eq!(refine_prompt("Login", ""), "Refina esta tarea:\n\nLogin");
    }

    #[test]
    fn en_un_repositorio_normal_protege_solo_su_carpeta() {
        let tmp = TempDir::new("normal");
        let repo = tmp.dir("mi repo");
        tmp.dir("mi repo/.git");
        assert_eq!(protected_paths(&repo), [repo]);
    }

    #[test]
    fn en_una_subcarpeta_protege_tambien_la_carpeta_de_git_del_repositorio() {
        let tmp = TempDir::new("subcarpeta");
        let git = tmp.dir("repo/.git");
        let sub = tmp.dir("repo/crates/nucleo");
        assert_eq!(protected_paths(&sub), [sub, git]);
    }

    #[test]
    fn en_un_worktree_protege_la_carpeta_de_git_compartida() {
        let tmp = TempDir::new("worktree");
        let git = tmp.dir("repo/.git");
        let private = tmp.dir("repo/.git/worktrees/tarea");
        let worktree = tmp.dir("worktrees/tarea");
        let sub = tmp.dir("worktrees/tarea/src");
        for link in [
            private.to_string_lossy().into_owned(),
            "../../repo/.git/worktrees/tarea".into(),
        ] {
            std::fs::write(worktree.join(".git"), format!("gitdir: {link}\n")).unwrap();
            assert_eq!(protected_paths(&worktree), [worktree.clone(), git.clone()]);
            assert_eq!(protected_paths(&sub), [sub.clone(), git.clone()]);
        }
    }

    #[test]
    fn en_un_submodulo_protege_su_carpeta_de_git() {
        let tmp = TempDir::new("submodulo");
        let git = tmp.dir("repo/.git/modules/lib");
        let sub = tmp.dir("repo/lib");
        std::fs::write(sub.join(".git"), "gitdir: ../.git/modules/lib\n").unwrap();
        assert_eq!(protected_paths(&sub), [sub, git]);
    }

    #[test]
    fn sin_git_o_con_un_archivo_git_invalido_protege_solo_la_carpeta() {
        let tmp = TempDir::new("sin-git");
        let plain = tmp.dir("suelta");
        assert_eq!(protected_paths(&plain), [plain]);

        let broken = tmp.dir("rota");
        std::fs::write(broken.join(".git"), "otra cosa").unwrap();
        assert_eq!(protected_paths(&broken), [broken]);

        let missing = tmp.0.join("no-existe");
        assert_eq!(protected_paths(&missing), [missing]);
    }

    #[test]
    fn a_traves_de_un_enlace_simbolico_protege_las_rutas_reales() {
        let tmp = TempDir::new("enlace");
        let git = tmp.dir("repo/.git");
        let repo = tmp.dir("repo");
        let sub = tmp.dir("repo/sub");
        let link = tmp.0.join("enlace");
        std::os::unix::fs::symlink(&repo, &link).unwrap();
        assert_eq!(protected_paths(&link), [repo]);
        assert_eq!(protected_paths(&link.join("sub")), [sub, git]);
    }

    #[test]
    fn protege_la_carpeta_de_git_real_si_es_un_enlace_simbolico() {
        let tmp = TempDir::new("git-enlazado");
        let git = tmp.dir("datos/repo.git");
        let repo = tmp.dir("repo");
        std::os::unix::fs::symlink(&git, repo.join(".git")).unwrap();
        assert_eq!(protected_paths(&repo), [repo, git]);
    }
}
