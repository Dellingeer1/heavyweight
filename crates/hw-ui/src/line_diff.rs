use std::ops::Range;

const MAX_LCS_TOKENS: usize = 160;
const MIN_SIMILARITY: f32 = 0.4;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LineDiff {
    pub old: Vec<Range<usize>>,
    pub new: Vec<Range<usize>>,
    pub similarity: f32,
}

struct Token<'a> {
    range: Range<usize>,
    text: &'a str,
    whitespace: bool,
}

pub(crate) fn diff_lines(old: &str, new: &str) -> Option<LineDiff> {
    if old == new {
        return None;
    }

    let old_non_ws = non_whitespace_chars(old);
    let new_non_ws = non_whitespace_chars(new);
    if old_non_ws == 0 || new_non_ws == 0 {
        return None;
    }

    let old_tokens = tokenize(old);
    let new_tokens = tokenize(new);

    let mut prefix = 0;
    while prefix < old_tokens.len()
        && prefix < new_tokens.len()
        && old_tokens[prefix].text == new_tokens[prefix].text
    {
        prefix += 1;
    }

    let mut suffix = 0;
    while suffix < old_tokens.len() - prefix
        && suffix < new_tokens.len() - prefix
        && old_tokens[old_tokens.len() - 1 - suffix].text
            == new_tokens[new_tokens.len() - 1 - suffix].text
    {
        suffix += 1;
    }

    let old_mid = &old_tokens[prefix..old_tokens.len() - suffix];
    let new_mid = &new_tokens[prefix..new_tokens.len() - suffix];

    let (old_common, new_common) = if old_mid.is_empty()
        || new_mid.is_empty()
        || old_mid.len() > MAX_LCS_TOKENS
        || new_mid.len() > MAX_LCS_TOKENS
    {
        (vec![false; old_mid.len()], vec![false; new_mid.len()])
    } else {
        lcs_common(old_mid, new_mid)
    };

    let prefix_common = count_token_non_ws(&old_tokens[..prefix]);
    let suffix_common = count_token_non_ws(&old_tokens[old_tokens.len() - suffix..]);
    let mid_common: usize = old_mid
        .iter()
        .zip(&old_common)
        .filter(|(_, common)| **common)
        .map(|(token, _)| token_non_ws(token))
        .sum();

    let common_non_ws = prefix_common + suffix_common + mid_common;
    let max_non_ws = old_non_ws.max(new_non_ws);
    let similarity = common_non_ws as f32 / max_non_ws as f32;
    if similarity < MIN_SIMILARITY {
        return None;
    }

    Some(LineDiff {
        old: changed_ranges(old_mid, &old_common),
        new: changed_ranges(new_mid, &new_common),
        similarity,
    })
}

fn non_whitespace_chars(text: &str) -> usize {
    text.chars().filter(|c| !c.is_whitespace()).count()
}

fn token_non_ws(token: &Token<'_>) -> usize {
    if token.whitespace {
        0
    } else {
        token.text.chars().count()
    }
}

fn count_token_non_ws(tokens: &[Token<'_>]) -> usize {
    tokens.iter().map(token_non_ws).sum()
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn tokenize(text: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();

    while let Some((start, ch)) = chars.next() {
        let mut end = start + ch.len_utf8();
        let whitespace = if is_word_char(ch) {
            while let Some(&(idx, next)) = chars.peek() {
                if !is_word_char(next) {
                    break;
                }
                end = idx + next.len_utf8();
                chars.next();
            }
            false
        } else if ch.is_whitespace() {
            while let Some(&(idx, next)) = chars.peek() {
                if !next.is_whitespace() {
                    break;
                }
                end = idx + next.len_utf8();
                chars.next();
            }
            true
        } else {
            false
        };

        tokens.push(Token {
            range: start..end,
            text: &text[start..end],
            whitespace,
        });
    }

    tokens
}

fn lcs_common(old: &[Token<'_>], new: &[Token<'_>]) -> (Vec<bool>, Vec<bool>) {
    let rows = old.len();
    let cols = new.len();
    let stride = cols + 1;
    let mut dp = vec![0u16; (rows + 1) * stride];

    for i in (0..rows).rev() {
        for j in (0..cols).rev() {
            dp[i * stride + j] = if old[i].text == new[j].text {
                dp[(i + 1) * stride + (j + 1)] + 1
            } else {
                dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
            };
        }
    }

    let mut old_common = vec![false; rows];
    let mut new_common = vec![false; cols];
    let mut i = 0;
    let mut j = 0;

    while i < rows && j < cols {
        if old[i].text == new[j].text {
            old_common[i] = true;
            new_common[j] = true;
            i += 1;
            j += 1;
        } else if dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)] {
            i += 1;
        } else {
            j += 1;
        }
    }

    (old_common, new_common)
}

fn changed_ranges(tokens: &[Token<'_>], common: &[bool]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut i = 0;

    while i < tokens.len() {
        if common[i] {
            i += 1;
            continue;
        }

        let start = tokens[i].range.start;
        let mut end = tokens[i].range.end;
        i += 1;

        loop {
            while i < tokens.len() && !common[i] {
                end = tokens[i].range.end;
                i += 1;
            }
            let ws_start = i;
            while i < tokens.len() && common[i] && tokens[i].whitespace {
                i += 1;
            }
            if i > ws_start && i < tokens.len() && !common[i] {
                continue;
            }
            break;
        }

        ranges.push(start..end);
    }

    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_rangos_validos(text: &str, ranges: &[Range<usize>]) {
        let mut prev_end = 0;
        for range in ranges {
            assert!(range.start < range.end);
            assert!(range.end <= text.len());
            assert!(range.start >= prev_end);
            assert!(text.is_char_boundary(range.start));
            assert!(text.is_char_boundary(range.end));
            prev_end = range.end;
        }
    }

    fn textos_cambiados<'a>(text: &'a str, ranges: &[Range<usize>]) -> Vec<&'a str> {
        ranges.iter().map(|r| &text[r.clone()]).collect()
    }

    #[test]
    fn textos_iguales() {
        assert_eq!(diff_lines("let x = 1;", "let x = 1;"), None);
        assert_eq!(diff_lines("", ""), None);
    }

    #[test]
    fn una_palabra_distinta_en_medio() {
        let old = "let total = suma(a, b);";
        let new = "let total = resta(a, b);";
        let diff = diff_lines(old, new).unwrap();

        assert_rangos_validos(old, &diff.old);
        assert_rangos_validos(new, &diff.new);
        assert_eq!(textos_cambiados(old, &diff.old), vec!["suma"]);
        assert_eq!(textos_cambiados(new, &diff.new), vec!["resta"]);
        assert!((0.0..=1.0).contains(&diff.similarity));
        assert!(diff.similarity >= MIN_SIMILARITY);
    }

    #[test]
    fn agregar_un_argumento() {
        let old = "calcular(a, b);";
        let new = "calcular(a, b, c);";
        let diff = diff_lines(old, new).unwrap();

        assert_rangos_validos(old, &diff.old);
        assert_rangos_validos(new, &diff.new);
        assert!(diff.old.is_empty());
        assert_eq!(textos_cambiados(new, &diff.new), vec![", c"]);
    }

    #[test]
    fn quitar_un_argumento() {
        let old = "calcular(a, b, c);";
        let new = "calcular(a, b);";
        let diff = diff_lines(old, new).unwrap();

        assert_rangos_validos(old, &diff.old);
        assert_rangos_validos(new, &diff.new);
        assert_eq!(textos_cambiados(old, &diff.old), vec![", c"]);
        assert!(diff.new.is_empty());
    }

    #[test]
    fn dos_cambios_separados_por_codigo_igual() {
        let old = "let a = primero(x) + segundo(y);";
        let new = "let a = inicio(x) + final(y);";
        let diff = diff_lines(old, new).unwrap();

        assert_rangos_validos(old, &diff.old);
        assert_rangos_validos(new, &diff.new);
        assert_eq!(textos_cambiados(old, &diff.old), vec!["primero", "segundo"]);
        assert_eq!(textos_cambiados(new, &diff.new), vec!["inicio", "final"]);
    }

    #[test]
    fn dos_palabras_cambiadas_separadas_por_un_espacio() {
        let old = "let mensaje = hola mundo;";
        let new = "let mensaje = adios planeta;";
        let diff = diff_lines(old, new).unwrap();

        assert_rangos_validos(old, &diff.old);
        assert_rangos_validos(new, &diff.new);
        assert_eq!(textos_cambiados(old, &diff.old), vec!["hola mundo"]);
        assert_eq!(textos_cambiados(new, &diff.new), vec!["adios planeta"]);
    }

    #[test]
    fn linea_casi_distinta_por_completo() {
        assert_eq!(diff_lines("fn abrir_ventana() {", "return 42;"), None);
    }

    #[test]
    fn solo_cambia_la_sangria() {
        let old = "  let x = 1;";
        let new = "    let x = 1;";
        let diff = diff_lines(old, new).unwrap();

        assert_rangos_validos(old, &diff.old);
        assert_rangos_validos(new, &diff.new);
        assert_eq!(textos_cambiados(old, &diff.old), vec!["  "]);
        assert_eq!(textos_cambiados(new, &diff.new), vec!["    "]);
        assert_eq!(diff.similarity, 1.0);

        let sin_sangria = "let x = 1;";
        let con_sangria = "    let x = 1;";
        let diff_agregada = diff_lines(sin_sangria, con_sangria).unwrap();
        assert_rangos_validos(sin_sangria, &diff_agregada.old);
        assert_rangos_validos(con_sangria, &diff_agregada.new);
        assert!(diff_agregada.old.is_empty());
        assert_eq!(
            textos_cambiados(con_sangria, &diff_agregada.new),
            vec!["    "]
        );
        assert_eq!(diff_agregada.similarity, 1.0);
    }

    #[test]
    fn tildes_enie_y_emojis_sin_partir_caracteres() {
        let old = "let título = \"niño 🚀 feliz\";";
        let new = "let título = \"niña 🦀 feliz\";";
        let diff = diff_lines(old, new).unwrap();

        assert_rangos_validos(old, &diff.old);
        assert_rangos_validos(new, &diff.new);
        assert_eq!(textos_cambiados(old, &diff.old), vec!["niño 🚀"]);
        assert_eq!(textos_cambiados(new, &diff.new), vec!["niña 🦀"]);
    }

    #[test]
    fn linea_vacia_o_solo_con_espacios() {
        assert_eq!(diff_lines("", "let x = 1;"), None);
        assert_eq!(diff_lines("let x = 1;", ""), None);
        assert_eq!(diff_lines("   \t ", "let x = 1;"), None);
        assert_eq!(diff_lines("let x = 1;", "   \t "), None);
        assert_eq!(diff_lines("   ", "     "), None);
    }

    #[test]
    fn mas_de_ciento_sesenta_tokens_en_el_medio() {
        let old_many: String = (0..180).map(|i| format!("a{i} ")).collect();
        let new_many: String = (0..180).map(|i| format!("b{i} ")).collect();
        assert_eq!(diff_lines(&old_many, &new_many), None);

        let prefijo = "x".repeat(1200);
        let medio_old: String = (0..90)
            .map(|i| {
                if i == 45 {
                    "comun".to_string()
                } else {
                    format!("v{i}")
                }
            })
            .collect::<Vec<_>>()
            .join("+");
        let medio_new: String = (0..90)
            .map(|i| {
                if i == 45 {
                    "comun".to_string()
                } else {
                    format!("w{i}")
                }
            })
            .collect::<Vec<_>>()
            .join("-");

        let old = format!("{prefijo} {medio_old} fin");
        let new = format!("{prefijo} {medio_new} fin");
        let diff = diff_lines(&old, &new).unwrap();

        assert_rangos_validos(&old, &diff.old);
        assert_rangos_validos(&new, &diff.new);
        assert_eq!(textos_cambiados(&old, &diff.old), vec![medio_old.as_str()]);
        assert_eq!(textos_cambiados(&new, &diff.new), vec![medio_new.as_str()]);
        assert!((0.0..=1.0).contains(&diff.similarity));
    }

    #[test]
    fn similitud_entre_cero_y_uno() {
        let casos = [
            ("let total = suma(a, b);", "let total = resta(a, b);"),
            ("  let x = 1;", "    let x = 1;"),
            ("fn uno(a: i32) -> i32", "fn uno(a: i32, b: i32) -> i32"),
            ("let a = foo + bar;", "let a = baz + bar;"),
        ];

        for (old, new) in casos {
            let diff = diff_lines(old, new).unwrap();
            assert!((0.0..=1.0).contains(&diff.similarity));
            assert!(diff.similarity >= MIN_SIMILARITY);
        }
    }
}
