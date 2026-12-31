fn is_combining_mark(c: char) -> bool {
    ('\u{0300}'..='\u{036F}').contains(&c)
}

fn fold(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        'ý' | 'ÿ' => 'y',
        other => other,
    }
}

fn push_normalized(out: &mut String, c: char) {
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
    } else if !is_combining_mark(c) {
        for lower in c.to_lowercase() {
            if !is_combining_mark(lower) {
                out.push(fold(lower));
            }
        }
    }
}

fn push_str_normalized(out: &mut String, text: &str) {
    if text.is_ascii() {
        out.reserve(text.len());
        for byte in text.bytes() {
            out.push(byte.to_ascii_lowercase() as char);
        }
    } else {
        for c in text.chars() {
            push_normalized(out, c);
        }
    }
}

pub fn normalize(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        push_normalized(&mut out, c);
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FuzzyQuery {
    terms: Vec<String>,
}

impl FuzzyQuery {
    pub fn new(text: &str) -> Self {
        let terms = normalize(text)
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        Self { terms }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    pub fn narrows(&self, previous: &FuzzyQuery) -> bool {
        previous.terms.len() <= self.terms.len()
            && previous
                .terms
                .iter()
                .zip(&self.terms)
                .all(|(prev, curr)| curr.starts_with(prev.as_str()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    start: u32,
    name: u32,
    end: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FuzzyHits {
    pub all: Vec<u32>,
    pub top: Vec<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct FuzzyIndex {
    text: String,
    entries: Vec<Entry>,
}

impl FuzzyIndex {
    pub fn with_capacity(items: usize, bytes: usize) -> Self {
        Self {
            text: String::with_capacity(bytes),
            entries: Vec::with_capacity(items),
        }
    }

    pub fn push_label(&mut self, label: &str) {
        let start = self.text.len() as u32;
        push_str_normalized(&mut self.text, label);
        let end = self.text.len() as u32;
        self.entries.push(Entry {
            start,
            name: start,
            end,
        });
    }

    pub fn push_path(&mut self, path: &str) {
        let start = self.text.len() as u32;
        push_str_normalized(&mut self.text, path);
        let end = self.text.len() as u32;
        let slice = &self.text[start as usize..end as usize];
        let name = slice.rfind('/').map_or(start, |pos| start + pos as u32 + 1);
        self.entries.push(Entry { start, name, end });
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn score_entry(&self, entry: Entry, query: &FuzzyQuery) -> Option<i64> {
        let bytes = &self.text.as_bytes()[entry.start as usize..entry.end as usize];
        let name = (entry.name - entry.start) as usize;
        let mut total = 0i64;
        for term in &query.terms {
            total += find_term(bytes, name, term.as_bytes())?.points;
        }
        Some(total * 4096 - bytes.len().min(4095) as i64)
    }

    pub fn search(&self, query: &FuzzyQuery, within: Option<&[u32]>, limit: usize) -> FuzzyHits {
        if query.is_empty() {
            let all: Vec<u32> = match within {
                Some(indices) => indices
                    .iter()
                    .copied()
                    .filter(|&index| (index as usize) < self.entries.len())
                    .collect(),
                None => (0..self.entries.len() as u32).collect(),
            };
            let top = all.iter().copied().take(limit).collect();
            return FuzzyHits { all, top };
        }

        let mut all = Vec::new();
        let mut scored = Vec::new();

        match within {
            Some(indices) => {
                for &index in indices {
                    let Some(&entry) = self.entries.get(index as usize) else {
                        continue;
                    };
                    if let Some(score) = self.score_entry(entry, query) {
                        all.push(index);
                        if limit > 0 {
                            scored.push((score, index));
                        }
                    }
                }
            }
            None => {
                for (idx, &entry) in self.entries.iter().enumerate() {
                    if let Some(score) = self.score_entry(entry, query) {
                        let index = idx as u32;
                        all.push(index);
                        if limit > 0 {
                            scored.push((score, index));
                        }
                    }
                }
            }
        }

        let cmp = |a: &(i64, u32), b: &(i64, u32)| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1));
        if scored.len() > limit {
            scored.select_nth_unstable_by(limit, cmp);
            scored.truncate(limit);
        }
        scored.sort_unstable_by(cmp);
        let top = scored.into_iter().map(|(_, index)| index).collect();

        FuzzyHits { all, top }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Found {
    points: i64,
    spot: Spot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Range { from: usize, to: usize },
    Scattered { from: usize },
}

fn is_word_start(text: &[u8], at: usize) -> bool {
    if at == 0 {
        return true;
    }
    let prev = text[at - 1];
    prev.is_ascii() && !prev.is_ascii_alphanumeric()
}

fn best_occurrence(text: &[u8], term: &[u8], base: usize) -> Option<(usize, bool)> {
    let (&first, rest) = term.split_first()?;
    let last_start = text.len().checked_sub(term.len())?;
    let mut pos = base;
    let mut fallback = None;

    while pos <= last_start {
        let Some(rel) = text[pos..=last_start].iter().position(|&b| b == first) else {
            break;
        };
        let at = pos + rel;
        if text[at + 1..at + term.len()] == *rest {
            if is_word_start(text, at) {
                return Some((at, true));
            }
            if fallback.is_none() {
                fallback = Some(at);
            }
        }
        pos = at + 1;
    }

    fallback.map(|at| (at, false))
}

fn scattered(text: &[u8], term: &[u8], base: usize) -> Option<(usize, usize)> {
    if term.is_empty() || base >= text.len() {
        return None;
    }

    let mut matched = 0;
    let mut end = None;
    for (offset, &byte) in text[base..].iter().enumerate() {
        if byte == term[matched] {
            matched += 1;
            if matched == term.len() {
                end = Some(base + offset + 1);
                break;
            }
        }
    }
    let end = end?;

    let mut remaining = term.len();
    let mut start = base;
    for pos in (base..end).rev() {
        if text[pos] == term[remaining - 1] {
            remaining -= 1;
            if remaining == 0 {
                start = pos;
                break;
            }
        }
    }

    Some((start, end))
}

fn find_term(text: &[u8], name: usize, term: &[u8]) -> Option<Found> {
    if term.is_empty() || term.len() > text.len() {
        return None;
    }

    if text[name..].starts_with(term) {
        return Some(Found {
            points: 1000,
            spot: Spot::Range {
                from: name,
                to: name + term.len(),
            },
        });
    }

    if let Some((from, word_start)) = best_occurrence(text, term, name) {
        return Some(Found {
            points: if word_start { 900 } else { 800 },
            spot: Spot::Range {
                from,
                to: from + term.len(),
            },
        });
    }

    if let Some((from, word_start)) = best_occurrence(text, term, 0) {
        return Some(Found {
            points: if word_start { 600 } else { 500 },
            spot: Spot::Range {
                from,
                to: from + term.len(),
            },
        });
    }

    if let Some((from, to)) = scattered(text, term, name) {
        let penalty = ((to - from) - term.len()).min(99) as i64;
        return Some(Found {
            points: 300 - penalty,
            spot: Spot::Scattered { from },
        });
    }

    if let Some((from, to)) = scattered(text, term, 0) {
        let penalty = ((to - from) - term.len()).min(99) as i64;
        return Some(Found {
            points: 100 - penalty,
            spot: Spot::Scattered { from },
        });
    }

    None
}

pub fn match_positions(query: &FuzzyQuery, text: &str, is_path: bool) -> Vec<usize> {
    if query.is_empty() {
        return Vec::new();
    }

    let mut normalized = String::with_capacity(text.len());
    let mut byte_to_char = Vec::with_capacity(text.len());
    for (char_idx, c) in text.chars().enumerate() {
        push_normalized(&mut normalized, c);
        byte_to_char.resize(normalized.len(), char_idx);
    }

    let name = if is_path {
        normalized.rfind('/').map_or(0, |pos| pos + 1)
    } else {
        0
    };
    let bytes = normalized.as_bytes();
    let mut positions = Vec::new();

    for term in &query.terms {
        let term_bytes = term.as_bytes();
        let Some(found) = find_term(bytes, name, term_bytes) else {
            return Vec::new();
        };
        match found.spot {
            Spot::Range { from, to } => {
                positions.extend_from_slice(&byte_to_char[from..to]);
            }
            Spot::Scattered { from } => {
                let mut term_idx = 0;
                for (offset, &byte) in bytes[from..].iter().enumerate() {
                    if byte == term_bytes[term_idx] {
                        positions.push(byte_to_char[from + offset]);
                        term_idx += 1;
                        if term_idx == term_bytes.len() {
                            break;
                        }
                    }
                }
            }
        }
    }

    positions.sort_unstable();
    positions.dedup();
    positions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normaliza_tildes_enie_mayusculas_y_marcas_combinantes() {
        assert_eq!(normalize("Hola Mundo"), "hola mundo");
        assert_eq!(normalize("ÁÉÍÓÚ ÜÑ ÇÝ"), "aeiou un cy");
        assert_eq!(
            normalize("àâãäå èêë ìîï òôõö ùûü ÿ"),
            "aaaaa eee iii oooo uuu y"
        );
        assert_eq!(normalize("Cami\u{301}on"), "camion");
        assert_eq!(normalize("İndex"), "index");
    }

    #[test]
    fn consulta_con_espacios_de_mas() {
        let consulta = FuzzyQuery::new("   Árbol   de\tPruebas \n ");
        assert!(!consulta.is_empty());
        assert_eq!(consulta.terms, vec!["arbol", "de", "pruebas"]);

        let vacia = FuzzyQuery::new("   \t\n  ");
        assert!(vacia.is_empty());
        assert!(vacia.terms.is_empty());
    }

    #[test]
    fn narrows_casos() {
        let vacia = FuzzyQuery::new("");
        let base = FuzzyQuery::new("src fuz");
        let igual = FuzzyQuery::new("SRC  FUZ");
        let letra_agregada = FuzzyQuery::new("src fuzzy");
        let termino_agregado = FuzzyQuery::new("src fuz rs");
        let letra_borrada = FuzzyQuery::new("src fu");
        let distinto = FuzzyQuery::new("src bar");

        assert!(base.narrows(&vacia));
        assert!(vacia.narrows(&vacia));
        assert!(igual.narrows(&base));
        assert!(letra_agregada.narrows(&base));
        assert!(termino_agregado.narrows(&base));
        assert!(!letra_borrada.narrows(&base));
        assert!(!distinto.narrows(&base));
        assert!(!vacia.narrows(&base));
    }

    #[test]
    fn entradas_de_etiqueta_y_rutas() {
        let mut indice = FuzzyIndex::with_capacity(3, 64);
        assert!(indice.is_empty());
        assert_eq!(indice.len(), 0);

        indice.push_label("Abrir Archivo");
        indice.push_path("crates/hw-core/src/Fúzzy.rs");
        indice.push_path("README.md");

        assert!(!indice.is_empty());
        assert_eq!(indice.len(), 3);

        let etiqueta = indice.entries[0];
        assert_eq!(
            etiqueta,
            Entry {
                start: 0,
                name: 0,
                end: 13
            }
        );
        assert_eq!(
            &indice.text[etiqueta.start as usize..etiqueta.end as usize],
            "abrir archivo"
        );

        let con_carpetas = indice.entries[1];
        assert_eq!(
            con_carpetas,
            Entry {
                start: 13,
                name: 32,
                end: 40,
            }
        );
        assert_eq!(
            &indice.text[con_carpetas.start as usize..con_carpetas.end as usize],
            "crates/hw-core/src/fuzzy.rs"
        );
        assert_eq!(
            &indice.text[con_carpetas.name as usize..con_carpetas.end as usize],
            "fuzzy.rs"
        );

        let sin_carpetas = indice.entries[2];
        assert_eq!(
            sin_carpetas,
            Entry {
                start: 40,
                name: 40,
                end: 49,
            }
        );
        assert_eq!(
            &indice.text[sin_carpetas.start as usize..sin_carpetas.end as usize],
            "readme.md"
        );
    }

    #[test]
    fn find_term_casos_y_orden_de_puntos() {
        let ruta = b"crates/hw-ui/src/keys.rs";
        let nombre = 17;
        assert_eq!(&ruta[nombre..], b"keys.rs");

        let prefijo_nombre = find_term(ruta, nombre, b"keys").unwrap();
        assert_eq!(
            prefijo_nombre,
            Found {
                points: 1000,
                spot: Spot::Range { from: 17, to: 21 },
            }
        );

        let inicio_palabra_nombre = find_term(ruta, nombre, b"rs").unwrap();
        assert_eq!(
            inicio_palabra_nombre,
            Found {
                points: 900,
                spot: Spot::Range { from: 22, to: 24 },
            }
        );

        let dentro_de_nombre = find_term(ruta, nombre, b"ys").unwrap();
        assert_eq!(
            dentro_de_nombre,
            Found {
                points: 800,
                spot: Spot::Range { from: 19, to: 21 },
            }
        );

        let inicio_palabra_ruta = find_term(ruta, nombre, b"ui").unwrap();
        assert_eq!(
            inicio_palabra_ruta,
            Found {
                points: 600,
                spot: Spot::Range { from: 10, to: 12 },
            }
        );

        let dentro_de_ruta = find_term(ruta, nombre, b"tes").unwrap();
        assert_eq!(
            dentro_de_ruta,
            Found {
                points: 500,
                spot: Spot::Range { from: 3, to: 6 },
            }
        );

        let disperso_en_nombre = find_term(ruta, nombre, b"ks").unwrap();
        assert_eq!(
            disperso_en_nombre,
            Found {
                points: 298,
                spot: Spot::Scattered { from: 17 },
            }
        );

        let disperso_en_ruta = find_term(ruta, nombre, b"huk").unwrap();
        assert_eq!(
            disperso_en_ruta,
            Found {
                points: 92,
                spot: Spot::Scattered { from: 7 },
            }
        );

        let puntos = [
            prefijo_nombre.points,
            inicio_palabra_nombre.points,
            dentro_de_nombre.points,
            inicio_palabra_ruta.points,
            dentro_de_ruta.points,
            disperso_en_nombre.points,
            disperso_en_ruta.points,
        ];
        assert!(puntos.windows(2).all(|par| par[0] > par[1]));
    }

    #[test]
    fn elige_inicio_de_palabra_aunque_haya_aparicion_previa() {
        assert_eq!(best_occurrence(b"foobar/bar", b"bar", 0), Some((7, true)));
        assert_eq!(best_occurrence(b"foobar/xbar", b"bar", 0), Some((3, false)));

        let en_nombre = find_term(b"src/foobar_bar.rs", 4, b"bar").unwrap();
        assert_eq!(
            en_nombre,
            Found {
                points: 900,
                spot: Spot::Range { from: 11, to: 14 },
            }
        );

        let en_ruta = find_term(b"foobar/bar/baz.rs", 11, b"bar").unwrap();
        assert_eq!(
            en_ruta,
            Found {
                points: 600,
                spot: Spot::Range { from: 7, to: 10 },
            }
        );

        assert!(is_word_start(b"abc", 0));
        assert!(is_word_start(b"a-b", 2));
        assert!(!is_word_start(b"ab", 1));
        assert!(!is_word_start("áa".as_bytes(), 2));
    }

    #[test]
    fn scattered_devuelve_el_tramo_mas_corto() {
        assert_eq!(scattered(b"a_b_ab_c", b"abc", 0), Some((4, 8)));
        assert_eq!(scattered(b"dir/a_b_ab_c", b"abc", 4), Some((8, 12)));

        let mut texto_largo = vec![b'x'; 120];
        texto_largo[0] = b'a';
        texto_largo[119] = b'b';
        let acotado_en_nombre = find_term(&texto_largo, 0, b"ab").unwrap();
        assert_eq!(
            acotado_en_nombre,
            Found {
                points: 201,
                spot: Spot::Scattered { from: 0 },
            }
        );

        let acotado_en_ruta = find_term(&texto_largo, 120, b"ab").unwrap();
        assert_eq!(
            acotado_en_ruta,
            Found {
                points: 1,
                spot: Spot::Scattered { from: 0 },
            }
        );
    }

    #[test]
    fn find_term_sin_coincidencia() {
        let ruta = b"crates/hw-ui/src/keys.rs";
        let nombre = 17;

        assert_eq!(find_term(ruta, nombre, b""), None);
        assert_eq!(find_term(ruta, nombre, b"zzz"), None);
        assert_eq!(find_term(b"keys.rs", 0, b"keys.rs.bak"), None);
        assert_eq!(find_term(b"abc", 0, b"cba"), None);
        assert_eq!(best_occurrence(ruta, b"", 0), None);
        assert_eq!(scattered(ruta, b"", 0), None);
    }

    #[test]
    fn buscar_varios_terminos_en_cualquier_orden_y_todos_obligatorios() {
        let mut indice = FuzzyIndex::default();
        indice.push_path("crates/hw-ui/src/keys.rs");
        indice.push_path("crates/hw-core/src/keys.rs");
        indice.push_path("crates/hw-ui/src/app.rs");

        let orden_directo = indice.search(&FuzzyQuery::new("ui keys"), None, 10);
        let orden_invertido = indice.search(&FuzzyQuery::new("keys ui"), None, 10);
        assert_eq!(orden_directo.all, vec![0]);
        assert_eq!(orden_directo.top, vec![0]);
        assert_eq!(orden_invertido, orden_directo);

        let sin_coincidencia = indice.search(&FuzzyQuery::new("keys ui missing"), None, 10);
        assert_eq!(sin_coincidencia, FuzzyHits::default());
    }

    #[test]
    fn desempate_por_largo_y_luego_por_indice() {
        let mut indice = FuzzyIndex::default();
        indice.push_label("alpha_largo");
        indice.push_label("alpha_bb");
        indice.push_label("alpha_aa");
        indice.push_label("alpha");

        let resultado = indice.search(&FuzzyQuery::new("alpha"), None, 10);
        assert_eq!(resultado.all, vec![0, 1, 2, 3]);
        assert_eq!(resultado.top, vec![3, 1, 2, 0]);
    }

    #[test]
    fn limite_cero_y_menor_que_coincidencias() {
        let mut indice = FuzzyIndex::default();
        indice.push_label("item_largo");
        indice.push_label("item_medio");
        indice.push_label("item");
        indice.push_label("item_a");

        let consulta = FuzzyQuery::new("item");

        let sin_top = indice.search(&consulta, None, 0);
        assert_eq!(sin_top.all, vec![0, 1, 2, 3]);
        assert!(sin_top.top.is_empty());

        let parcial = indice.search(&consulta, None, 2);
        assert_eq!(parcial.all, vec![0, 1, 2, 3]);
        assert_eq!(parcial.top, vec![2, 3]);
    }

    #[test]
    fn consulta_vacia_con_y_sin_within() {
        let mut indice = FuzzyIndex::default();
        indice.push_label("uno");
        indice.push_label("dos");
        indice.push_label("tres");

        let vacia = FuzzyQuery::new("   ");

        let todos = indice.search(&vacia, None, 2);
        assert_eq!(todos.all, vec![0, 1, 2]);
        assert_eq!(todos.top, vec![0, 1]);

        let acotado = indice.search(&vacia, Some(&[1, 2, 99]), 1);
        assert_eq!(acotado.all, vec![1, 2]);
        assert_eq!(acotado.top, vec![1]);

        let sin_top = indice.search(&vacia, None, 0);
        assert_eq!(sin_top.all, vec![0, 1, 2]);
        assert!(sin_top.top.is_empty());
    }

    #[test]
    fn filtrar_con_within_equivale_a_buscar_en_todo() {
        let mut indice = FuzzyIndex::default();
        indice.push_path("crates/hw-ui/src/keys.rs");
        indice.push_path("crates/hw-core/src/keybind.rs");
        indice.push_path("crates/hw-core/src/fuzzy.rs");
        indice.push_path("docs/keep.md");
        indice.push_path("crates/hw-ui/src/hotkey.rs");

        let primero = indice.search(&FuzzyQuery::new("ke"), None, 10);
        let segundo = FuzzyQuery::new("key");

        let en_todo = indice.search(&segundo, None, 2);
        let con_within = indice.search(&segundo, Some(&primero.all), 2);
        assert_eq!(con_within, en_todo);

        let con_fuera_de_rango = indice.search(&segundo, Some(&[0, 1, 4, 50]), 10);
        assert_eq!(con_fuera_de_rango.all, vec![0, 1, 4]);
    }

    #[test]
    fn match_positions_casos() {
        assert_eq!(
            match_positions(&FuzzyQuery::new("ys"), "keys.rs", false),
            vec![2, 3]
        );
        assert_eq!(
            match_positions(&FuzzyQuery::new("ks"), "keys.rs", false),
            vec![0, 3]
        );
        assert_eq!(
            match_positions(&FuzzyQuery::new("camion"), "El camión", false),
            vec![3, 4, 5, 6, 7, 8]
        );
        assert_eq!(
            match_positions(&FuzzyQuery::new("camion"), "El camio\u{0301}n", false),
            vec![3, 4, 5, 6, 7, 9]
        );
        assert_eq!(
            match_positions(
                &FuzzyQuery::new("keys ui"),
                "crates/hw-ui/src/keys.rs",
                true
            ),
            vec![10, 11, 17, 18, 19, 20]
        );
        assert_eq!(
            match_positions(&FuzzyQuery::new("key ys"), "keys.rs", false),
            vec![0, 1, 2, 3]
        );
        assert!(match_positions(&FuzzyQuery::new(""), "keys.rs", false).is_empty());
        assert!(match_positions(&FuzzyQuery::new("keys zzz"), "keys.rs", false).is_empty());
    }
}
