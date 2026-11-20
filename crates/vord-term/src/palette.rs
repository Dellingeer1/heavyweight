//! Paleta completa de 256 colores + especiales, derivada del tema.

use alacritty_terminal::vte::ansi::{NamedColor, Rgb};
use vord_core::theme::{Color, Theme};

/// Índices 0..256 (xterm), 256 = foreground, 257 = background, 258 = cursor,
/// 259..267 = dim de los 8 colores base, 267 = bright foreground, 268 = dim foreground.
#[derive(Clone, Debug)]
pub struct Palette(pub [Rgb; 269]);

fn rgb(c: Color) -> Rgb {
    let f = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    Rgb {
        r: f(c.r),
        g: f(c.g),
        b: f(c.b),
    }
}

impl Palette {
    pub fn from_theme(t: &Theme) -> Self {
        let mut p = [Rgb { r: 0, g: 0, b: 0 }; 269];
        for (i, c) in t.ansi.iter().enumerate() {
            p[i] = rgb(*c);
        }
        // Cubo 6x6x6.
        let steps = [0u8, 95, 135, 175, 215, 255];
        for r in 0..6 {
            for g in 0..6 {
                for b in 0..6 {
                    p[16 + r * 36 + g * 6 + b] = Rgb {
                        r: steps[r],
                        g: steps[g],
                        b: steps[b],
                    };
                }
            }
        }
        // Escala de grises.
        for i in 0..24 {
            let v = (8 + i * 10) as u8;
            p[232 + i] = Rgb { r: v, g: v, b: v };
        }
        p[NamedColor::Foreground as usize] = rgb(t.term_fg);
        p[NamedColor::Background as usize] = rgb(t.term_bg);
        p[NamedColor::Cursor as usize] = rgb(t.cursor);
        // Dim: mezcla hacia el fondo.
        for i in 0..8 {
            p[NamedColor::DimBlack as usize + i] = rgb(t.ansi[i].lerp(t.term_bg, 0.35));
        }
        p[NamedColor::BrightForeground as usize] = rgb(t.text_bright);
        p[NamedColor::DimForeground as usize] = rgb(t.term_fg.lerp(t.term_bg, 0.35));
        Self(p)
    }

    pub fn get(&self, idx: usize) -> Rgb {
        self.0
            .get(idx)
            .copied()
            .unwrap_or(self.0[NamedColor::Foreground as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_matches_named_colors() {
        assert_eq!(NamedColor::Foreground as usize, 256);
        assert_eq!(NamedColor::Background as usize, 257);
        assert_eq!(NamedColor::Cursor as usize, 258);
        assert_eq!(NamedColor::DimBlack as usize, 259);
        assert_eq!(NamedColor::DimForeground as usize, 268);
        let p = Palette::from_theme(&Theme::one_dark());
        assert_eq!(
            p.get(257),
            Rgb {
                r: 0x28,
                g: 0x2c,
                b: 0x34
            }
        );
        assert_eq!(p.get(16 + 5 * 36), Rgb { r: 255, g: 0, b: 0 });
    }
}
