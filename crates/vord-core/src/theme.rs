//! Tema "Islands" con paleta One Dark.

use serde::{Deserialize, Serialize};

/// Color RGBA lineal en 0..=1 (sRGB, sin conversión).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn hex(rgb: u32) -> Self {
        Self {
            r: ((rgb >> 16) & 0xff) as f32 / 255.0,
            g: ((rgb >> 8) & 0xff) as f32 / 255.0,
            b: (rgb & 0xff) as f32 / 255.0,
            a: 1.0,
        }
    }

    pub const fn rgb8(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
    }

    pub const fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }

    pub fn lerp(self, o: Color, t: f32) -> Color {
        Color {
            r: self.r + (o.r - self.r) * t,
            g: self.g + (o.g - self.g) * t,
            b: self.b + (o.b - self.b) * t,
            a: self.a + (o.a - self.a) * t,
        }
    }

    /// Empaqueta en RGBA8 (para instancias de GPU).
    pub fn pack(self) -> u32 {
        let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        c(self.r) | (c(self.g) << 8) | (c(self.b) << 16) | (c(self.a) << 24)
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches('#');
        if s.len() != 6 {
            return None;
        }
        u32::from_str_radix(s, 16).ok().map(Self::hex)
    }
}

#[derive(Debug, Clone)]
pub struct Theme {
    /// Fondo de la ventana (entre islas).
    pub window_bg: Color,
    /// Fondo de la isla de terminales (y fondo por defecto de la terminal).
    pub term_bg: Color,
    pub term_fg: Color,
    /// Fondo de la isla lateral.
    pub sidebar_bg: Color,
    pub hover_bg: Color,
    pub active_bg: Color,
    pub border: Color,
    pub text: Color,
    pub text_dim: Color,
    pub text_bright: Color,
    pub accent: Color,
    pub cursor: Color,
    pub selection: Color,
    /// Coincidencias de la búsqueda (⌘F), translúcidas sobre el fondo de la
    /// celda. No configurables.
    pub search_match: Color,
    /// Coincidencia actual de la búsqueda; se dibuja con borde
    /// `search_focus_border`.
    pub search_focus: Color,
    pub search_focus_border: Color,
    pub working: Color,
    pub blocked: Color,
    pub idle: Color,
    pub done: Color,
    /// 16 colores ANSI.
    pub ansi: [Color; 16],
    /// Colores para avatares de proyectos.
    pub avatars: [Color; 6],
}

impl Theme {
    pub fn one_dark() -> Self {
        Self {
            window_bg: Color::hex(0x16181d),
            term_bg: Color::hex(0x282c34),
            term_fg: Color::hex(0xabb2bf),
            sidebar_bg: Color::hex(0x21252b),
            hover_bg: Color::hex(0x2c313a),
            active_bg: Color::hex(0x323844),
            border: Color::hex(0x2c313a),
            text: Color::hex(0xabb2bf),
            text_dim: Color::hex(0x5c6370),
            text_bright: Color::hex(0xe6e9ef),
            accent: Color::hex(0x61afef),
            cursor: Color::hex(0x528bff),
            selection: Color::hex(0x3e4451),
            search_match: Color::hex(0xe5c07b).with_alpha(0.3),
            search_focus: Color::hex(0xd19a66).with_alpha(0.6),
            search_focus_border: Color::hex(0xffb86c),
            working: Color::hex(0x61afef),
            blocked: Color::hex(0xe5c07b),
            idle: Color::hex(0x5c6370),
            done: Color::hex(0x98c379),
            ansi: [
                Color::hex(0x3f4451),
                Color::hex(0xe06c75),
                Color::hex(0x98c379),
                Color::hex(0xe5c07b),
                Color::hex(0x61afef),
                Color::hex(0xc678dd),
                Color::hex(0x56b6c2),
                Color::hex(0xabb2bf),
                Color::hex(0x5c6370),
                Color::hex(0xff7b86),
                Color::hex(0xb5e890),
                Color::hex(0xffd68a),
                Color::hex(0x8cc6ff),
                Color::hex(0xde9bf0),
                Color::hex(0x7fd5e0),
                Color::hex(0xe6e9ef),
            ],
            avatars: [
                Color::hex(0x61afef),
                Color::hex(0x98c379),
                Color::hex(0xc678dd),
                Color::hex(0xe5c07b),
                Color::hex(0x56b6c2),
                Color::hex(0xe06c75),
            ],
        }
    }

    pub fn apply(&mut self, o: &ColorOverrides) {
        let set = |dst: &mut Color, src: &Option<String>| {
            if let Some(c) = src.as_deref().and_then(Color::parse) {
                *dst = c;
            }
        };
        set(&mut self.term_bg, &o.background);
        set(&mut self.term_fg, &o.foreground);
        set(&mut self.window_bg, &o.window);
        set(&mut self.sidebar_bg, &o.sidebar);
        set(&mut self.accent, &o.accent);
        set(&mut self.cursor, &o.cursor);
        set(&mut self.selection, &o.selection);
        for (i, c) in o.ansi.iter().enumerate().take(16) {
            if let Some(c) = Color::parse(c) {
                self.ansi[i] = c;
            }
        }
    }

    /// Color estable para el avatar de un proyecto según su nombre.
    pub fn avatar_color(&self, name: &str) -> Color {
        let mut h: u32 = 2166136261;
        for b in name.bytes() {
            h ^= b as u32;
            h = h.wrapping_mul(16777619);
        }
        self.avatars[(h % self.avatars.len() as u32) as usize]
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::one_dark()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorOverrides {
    pub background: Option<String>,
    pub foreground: Option<String>,
    pub window: Option<String>,
    pub sidebar: Option<String>,
    pub accent: Option<String>,
    pub cursor: Option<String>,
    pub selection: Option<String>,
    pub ansi: Vec<String>,
}
