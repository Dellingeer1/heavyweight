use std::path::Path;

use crate::git::shell_quote;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
