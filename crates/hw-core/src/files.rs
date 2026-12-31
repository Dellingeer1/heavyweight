use crate::fuzzy::FuzzyIndex;

pub const LIST_ARGS: [&str; 5] = ["ls-files", "-z", "-c", "-o", "--exclude-standard"];

#[derive(Debug, Clone, Default)]
pub struct FileList {
    data: String,
    ranges: Vec<(u32, u32)>,
}

impl FileList {
    pub fn parse(output: String, cut: bool) -> Self {
        let limit = if cut {
            output.rfind('\0').unwrap_or(0)
        } else {
            output.len()
        };
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        let mut start = 0usize;
        for part in output[..limit].split('\0') {
            let end = start + part.len();
            let is_dup = ranges.last().is_some_and(|&(prev_start, prev_end)| {
                &output[prev_start as usize..prev_end as usize] == part
            });
            if !part.is_empty() && !part.ends_with('/') && !is_dup {
                ranges.push((start as u32, end as u32));
            }
            start = end + 1;
        }
        Self {
            data: output,
            ranges,
        }
    }

    pub fn len(&self) -> usize {
        self.ranges.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<&str> {
        let &(start, end) = self.ranges.get(index)?;
        Some(&self.data[start as usize..end as usize])
    }

    pub fn position(&self, path: &str) -> Option<u32> {
        self.ranges
            .iter()
            .position(|&(start, end)| &self.data[start as usize..end as usize] == path)
            .map(|index| index as u32)
    }

    pub fn index(&self) -> FuzzyIndex {
        let mut index = FuzzyIndex::with_capacity(self.ranges.len(), self.data.len());
        for &(start, end) in &self.ranges {
            index.push_path(&self.data[start as usize..end as usize]);
        }
        index
    }
}

pub fn split_name(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some((dir, name)) => (dir, name),
        None => ("", path),
    }
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn parse_positive_u32(text: &str) -> Option<u32> {
    text.parse::<u32>().ok().filter(|&n| n > 0)
}

fn parse_line_suffix(text: &str) -> (&str, Option<u32>) {
    let Some((before_last, last)) = text.rsplit_once(':') else {
        return (text, None);
    };
    if last.is_empty() {
        if let Some((base, prev)) = before_last.rsplit_once(':')
            && is_digits(prev)
        {
            return (base, parse_positive_u32(prev));
        }
        return (before_last, None);
    }
    if !is_digits(last) {
        return (text, None);
    }
    if let Some((base, prev)) = before_last.rsplit_once(':')
        && is_digits(prev)
    {
        return (base, parse_positive_u32(prev));
    }
    (before_last, parse_positive_u32(last))
}

pub fn split_line_suffix(text: &str) -> &str {
    parse_line_suffix(text).0
}

pub fn line_suffix(text: &str) -> Option<u32> {
    parse_line_suffix(text).1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzzy::FuzzyQuery;

    #[test]
    fn parse_salida_vacia() {
        let lista = FileList::parse(String::new(), false);
        assert!(lista.is_empty());
        assert_eq!(lista.len(), 0);
        assert_eq!(lista.get(0), None);
        assert_eq!(lista.position("a"), None);
        assert!(lista.index().is_empty());

        let recortada = FileList::parse(String::new(), true);
        assert!(recortada.is_empty());

        let solo_nulos = FileList::parse("\0\0".to_string(), false);
        assert!(solo_nulos.is_empty());
    }

    #[test]
    fn parse_omite_vacias_carpetas_y_repetidas_seguidas() {
        let salida =
            "\0a.rs\0a.rs\0submodulo/\0crates/hw-core/src/files.rs\0crates/hw-core/src/files.rs\0otro/\0a.rs\0"
                .to_string();
        let lista = FileList::parse(salida, false);

        assert_eq!(lista.len(), 3);
        assert!(!lista.is_empty());
        assert_eq!(lista.get(0), Some("a.rs"));
        assert_eq!(lista.get(1), Some("crates/hw-core/src/files.rs"));
        assert_eq!(lista.get(2), Some("a.rs"));
        assert_eq!(lista.get(3), None);
        assert_eq!(lista.position("a.rs"), Some(0));
        assert_eq!(lista.position("crates/hw-core/src/files.rs"), Some(1));
        assert_eq!(lista.position("submodulo/"), None);
    }

    #[test]
    fn parse_salida_recortada_descarta_tramo_incompleto() {
        let incompleta = FileList::parse("uno.rs\0dos.rs\0tre".to_string(), true);
        assert_eq!(incompleta.len(), 2);
        assert_eq!(incompleta.get(0), Some("uno.rs"));
        assert_eq!(incompleta.get(1), Some("dos.rs"));

        let completa_con_cut = FileList::parse("uno.rs\0dos.rs\0".to_string(), true);
        assert_eq!(completa_con_cut.len(), 2);
        assert_eq!(completa_con_cut.get(0), Some("uno.rs"));
        assert_eq!(completa_con_cut.get(1), Some("dos.rs"));

        let sin_nulo_con_cut = FileList::parse("ruta_a_medias.rs".to_string(), true);
        assert!(sin_nulo_con_cut.is_empty());

        let sin_nulo_sin_cut = FileList::parse("ruta_unica.rs".to_string(), false);
        assert_eq!(sin_nulo_sin_cut.len(), 1);
        assert_eq!(sin_nulo_sin_cut.get(0), Some("ruta_unica.rs"));
    }

    #[test]
    fn parse_rutas_con_espacios_tildes_comillas_y_dolar() {
        let salida = "mis notas/café con leche.md\0dir/$HOME/it's_ok.rs\0".to_string();
        let lista = FileList::parse(salida, false);

        assert_eq!(lista.len(), 2);
        assert_eq!(lista.get(0), Some("mis notas/café con leche.md"));
        assert_eq!(lista.get(1), Some("dir/$HOME/it's_ok.rs"));
        assert_eq!(lista.position("dir/$HOME/it's_ok.rs"), Some(1));
    }

    #[test]
    fn split_name_con_y_sin_carpeta() {
        assert_eq!(
            split_name("crates/hw-ui/src/keys.rs"),
            ("crates/hw-ui/src", "keys.rs")
        );
        assert_eq!(split_name("keys.rs"), ("", "keys.rs"));
        assert_eq!(split_name(""), ("", ""));
        assert_eq!(split_name("mis notas/café.md"), ("mis notas", "café.md"));
    }

    #[test]
    fn sufijo_de_linea_todos_los_casos() {
        assert_eq!(split_line_suffix("keys.rs:12"), "keys.rs");
        assert_eq!(line_suffix("keys.rs:12"), Some(12));

        assert_eq!(split_line_suffix("keys.rs:12:5"), "keys.rs");
        assert_eq!(line_suffix("keys.rs:12:5"), Some(12));

        assert_eq!(split_line_suffix("keys.rs:12:"), "keys.rs");
        assert_eq!(line_suffix("keys.rs:12:"), Some(12));

        assert_eq!(split_line_suffix("keys.rs:"), "keys.rs");
        assert_eq!(line_suffix("keys.rs:"), None);

        assert_eq!(split_line_suffix("keys.rs"), "keys.rs");
        assert_eq!(line_suffix("keys.rs"), None);

        assert_eq!(split_line_suffix(":12"), "");
        assert_eq!(line_suffix(":12"), Some(12));

        assert_eq!(split_line_suffix(":12:5"), "");
        assert_eq!(line_suffix(":12:5"), Some(12));

        assert_eq!(split_line_suffix(":"), "");
        assert_eq!(line_suffix(":"), None);

        assert_eq!(split_line_suffix(""), "");
        assert_eq!(line_suffix(""), None);

        assert_eq!(split_line_suffix("a:b"), "a:b");
        assert_eq!(line_suffix("a:b"), None);

        assert_eq!(split_line_suffix("12"), "12");
        assert_eq!(line_suffix("12"), None);

        assert_eq!(split_line_suffix("keys.rs:0"), "keys.rs");
        assert_eq!(line_suffix("keys.rs:0"), None);

        assert_eq!(split_line_suffix("keys.rs:0:5"), "keys.rs");
        assert_eq!(line_suffix("keys.rs:0:5"), None);

        assert_eq!(split_line_suffix("keys.rs:4294967295"), "keys.rs");
        assert_eq!(line_suffix("keys.rs:4294967295"), Some(u32::MAX));

        assert_eq!(split_line_suffix("keys.rs:4294967296"), "keys.rs");
        assert_eq!(line_suffix("keys.rs:4294967296"), None);

        assert_eq!(split_line_suffix("dir/a:b.rs:7"), "dir/a:b.rs");
        assert_eq!(line_suffix("dir/a:b.rs:7"), Some(7));
    }

    #[test]
    fn busqueda_en_index_coincide_con_get() {
        let salida = "README.md\0crates/hw-core/src/files.rs\0crates/hw-ui/src/keys.rs\0mis notas/árbol.md\0"
            .to_string();
        let lista = FileList::parse(salida, false);
        let indice = lista.index();

        assert_eq!(indice.len(), lista.len());

        let resultado = indice.search(&FuzzyQuery::new("keys ui"), None, 10);
        assert_eq!(resultado.top, vec![2]);
        assert_eq!(
            lista.get(resultado.top[0] as usize),
            Some("crates/hw-ui/src/keys.rs")
        );

        let con_tilde = indice.search(&FuzzyQuery::new("arbol"), None, 10);
        assert_eq!(con_tilde.top, vec![3]);
        assert_eq!(
            lista.get(con_tilde.top[0] as usize),
            Some("mis notas/árbol.md")
        );
    }
}
