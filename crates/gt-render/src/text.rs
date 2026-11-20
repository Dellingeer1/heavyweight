//! Fuentes (Core Text), rasterizado de glifos y atlas en GPU.

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::{CFRange, CFRetained, CFString, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGImageByteOrderInfo,
};
use objc2_core_text::{CTFont, CTFontOrientation, CTFontSymbolicTraits, CTFontUIFontType};
use objc2_metal::{
    MTLDevice, MTLOrigin, MTLPixelFormat, MTLRegion, MTLSize, MTLStorageMode, MTLTexture,
    MTLTextureDescriptor, MTLTextureUsage,
};
use rustc_hash::FxHashMap;

/// Estilo de fuente. Los cuatro primeros son de terminal; `Ui*` usan la del sistema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontStyle {
    Regular = 0,
    Bold = 1,
    Italic = 2,
    BoldItalic = 3,
    Ui = 4,
    UiBold = 5,
    UiSmall = 6,
    UiSmallBold = 7,
}

const BASE_FONTS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellMetrics {
    pub width: f32,
    pub height: f32,
    /// Distancia desde el tope de la celda hasta la línea base.
    pub baseline: f32,
    pub underline_pos: f32,
    pub underline_thickness: f32,
}

#[derive(Debug, Clone)]
pub struct FontConfig {
    pub family: String,
    pub size: f32,
    pub ui_size: f32,
    pub line_height: f32,
    pub scale: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Glyph {
    /// Posición en el atlas (px).
    pub uv: [u16; 4],
    /// Desplazamiento desde el punto de la pluma (x) y la línea base (y, hacia abajo positivo).
    pub left: f32,
    pub top: f32,
    pub advance: f32,
    pub color: bool,
}

impl Glyph {
    pub fn is_empty(&self) -> bool {
        self.uv[2] == 0 || self.uv[3] == 0
    }
}

/// Atlas con empaquetado por estantes. Crece en alto (nunca invalida coordenadas).
struct Atlas {
    texture: Retained<ProtocolObject<dyn MTLTexture>>,
    format: MTLPixelFormat,
    bpp: usize,
    width: usize,
    height: usize,
    shadow: Vec<u8>,
    shelf_x: usize,
    shelf_y: usize,
    shelf_h: usize,
}

const MAX_ATLAS_H: usize = 8192;

impl Atlas {
    fn new(
        device: &ProtocolObject<dyn MTLDevice>,
        format: MTLPixelFormat,
        bpp: usize,
        width: usize,
        height: usize,
    ) -> Self {
        Self {
            texture: make_texture(device, format, width, height),
            format,
            bpp,
            width,
            height,
            shadow: vec![0; width * height * bpp],
            shelf_x: 1,
            shelf_y: 1,
            shelf_h: 0,
        }
    }

    fn alloc(
        &mut self,
        device: &ProtocolObject<dyn MTLDevice>,
        w: usize,
        h: usize,
    ) -> Option<(usize, usize)> {
        if w + 2 > self.width {
            return None;
        }
        if self.shelf_x + w + 1 > self.width {
            self.shelf_y += self.shelf_h + 1;
            self.shelf_x = 1;
            self.shelf_h = 0;
        }
        while self.shelf_y + h + 1 > self.height {
            if self.height >= MAX_ATLAS_H {
                return None;
            }
            self.grow(device);
        }
        let pos = (self.shelf_x, self.shelf_y);
        self.shelf_x += w + 1;
        self.shelf_h = self.shelf_h.max(h);
        Some(pos)
    }

    fn grow(&mut self, device: &ProtocolObject<dyn MTLDevice>) {
        let new_h = (self.height * 2).min(MAX_ATLAS_H);
        self.shadow.resize(self.width * new_h * self.bpp, 0);
        self.height = new_h;
        self.texture = make_texture(device, self.format, self.width, self.height);
        let shadow = std::mem::take(&mut self.shadow);
        self.upload(0, 0, self.width, self.height, &shadow);
        self.shadow = shadow;
        log::debug!("atlas creció a {}x{}", self.width, self.height);
    }

    fn write(&mut self, x: usize, y: usize, w: usize, h: usize, data: &[u8]) {
        let row = w * self.bpp;
        for r in 0..h {
            let dst = ((y + r) * self.width + x) * self.bpp;
            self.shadow[dst..dst + row].copy_from_slice(&data[r * row..(r + 1) * row]);
        }
        self.upload(x, y, w, h, data);
    }

    fn upload(&self, x: usize, y: usize, w: usize, h: usize, data: &[u8]) {
        if w == 0 || h == 0 {
            return;
        }
        let region = MTLRegion {
            origin: MTLOrigin {
                x: x as _,
                y: y as _,
                z: 0,
            },
            size: MTLSize {
                width: w as _,
                height: h as _,
                depth: 1,
            },
        };
        unsafe {
            self.texture
                .replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                    region,
                    0,
                    NonNull::new(data.as_ptr() as *mut c_void).unwrap(),
                    w * self.bpp,
                );
        }
    }
}

fn make_texture(
    device: &ProtocolObject<dyn MTLDevice>,
    format: MTLPixelFormat,
    w: usize,
    h: usize,
) -> Retained<ProtocolObject<dyn MTLTexture>> {
    unsafe {
        let desc = MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            format, w, h, false,
        );
        desc.setUsage(MTLTextureUsage::ShaderRead);
        desc.setStorageMode(MTLStorageMode::Shared);
        device
            .newTextureWithDescriptor(&desc)
            .expect("crear textura del atlas")
    }
}

pub struct TextSystem {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    /// 0..8 = estilos base; después, fuentes de respaldo descubiertas.
    fonts: Vec<CFRetained<CTFont>>,
    font_is_color: Vec<bool>,
    char_cache: FxHashMap<(char, FontStyle), (u16, u16)>,
    glyph_cache: FxHashMap<(u16, u16), Glyph>,
    fallback_cache: FxHashMap<(String, u16), u16>,
    mono: Atlas,
    color: Option<Atlas>,
    pub metrics: CellMetrics,
    pub config: FontConfig,
    ui_ascent: [f32; 4],
    ui_height: [f32; 4],
    generation: u64,
}

impl TextSystem {
    pub fn new(device: Retained<ProtocolObject<dyn MTLDevice>>, config: FontConfig) -> Self {
        let mono = Atlas::new(&device, MTLPixelFormat::R8Unorm, 1, 2048, 512);
        let mut s = Self {
            device,
            fonts: Vec::new(),
            font_is_color: Vec::new(),
            char_cache: FxHashMap::default(),
            glyph_cache: FxHashMap::default(),
            fallback_cache: FxHashMap::default(),
            mono,
            color: None,
            metrics: CellMetrics {
                width: 8.0,
                height: 16.0,
                baseline: 12.0,
                underline_pos: 14.0,
                underline_thickness: 1.0,
            },
            config: config.clone(),
            ui_ascent: [0.0; 4],
            ui_height: [0.0; 4],
            generation: 0,
        };
        s.load_fonts(config);
        s
    }

    /// Cambia fuentes/tamaño/escala: limpia cachés y atlas.
    pub fn set_config(&mut self, config: FontConfig) {
        self.mono = Atlas::new(&self.device, MTLPixelFormat::R8Unorm, 1, 2048, 512);
        self.color = None;
        self.char_cache.clear();
        self.glyph_cache.clear();
        self.fallback_cache.clear();
        self.load_fonts(config);
        self.generation += 1;
    }

    /// (ancho, alto) del atlas mono, alto del atlas de color (0 si no existe),
    /// glifos rasterizados y fuentes cargadas (incluye las de respaldo).
    pub fn atlas_stats(&self) -> (usize, usize, usize, usize, usize) {
        (
            self.mono.width,
            self.mono.height,
            self.color.as_ref().map_or(0, |a| a.height),
            self.glyph_cache.len(),
            self.fonts.len(),
        )
    }

    /// Cambia cada vez que se invalidan los glifos (para cachés de la UI).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn load_fonts(&mut self, config: FontConfig) {
        let px = (config.size * config.scale) as CGFloat;
        let ui_px = (config.ui_size * config.scale) as CGFloat;
        let small_px = ((config.ui_size - 2.0).max(8.0) * config.scale) as CGFloat;
        let regular = open_mono(&config.family, px);
        let bold = with_traits(&regular, px, CTFontSymbolicTraits::TraitBold);
        let italic = with_traits(&regular, px, CTFontSymbolicTraits::TraitItalic);
        let bold_italic = with_traits(
            &regular,
            px,
            CTFontSymbolicTraits(
                CTFontSymbolicTraits::TraitBold.0 | CTFontSymbolicTraits::TraitItalic.0,
            ),
        );
        let ui = unsafe { CTFont::new_ui_font_for_language(CTFontUIFontType::System, ui_px, None) }
            .unwrap_or_else(|| regular.clone());
        let ui_bold = unsafe {
            CTFont::new_ui_font_for_language(CTFontUIFontType::EmphasizedSystem, ui_px, None)
        }
        .unwrap_or_else(|| ui.clone());
        let ui_small =
            unsafe { CTFont::new_ui_font_for_language(CTFontUIFontType::System, small_px, None) }
                .unwrap_or_else(|| ui.clone());
        let ui_small_bold = unsafe {
            CTFont::new_ui_font_for_language(CTFontUIFontType::EmphasizedSystem, small_px, None)
        }
        .unwrap_or_else(|| ui_small.clone());

        self.fonts = vec![
            regular,
            bold,
            italic,
            bold_italic,
            ui,
            ui_bold,
            ui_small,
            ui_small_bold,
        ];
        self.font_is_color = self.fonts.iter().map(|f| is_color_font(f)).collect();

        // Métricas de celda a partir de la fuente regular.
        let f = &self.fonts[0];
        let (ascent, descent, leading) = unsafe { (f.ascent(), f.descent(), f.leading()) };
        let mut glyph: u16 = 0;
        let m: u16 = 'M' as u16;
        let advance = unsafe {
            f.glyphs_for_characters(NonNull::from(&m), NonNull::from(&mut glyph), 1);
            let mut adv = CGSize {
                width: 0.0,
                height: 0.0,
            };
            f.advances_for_glyphs(
                CTFontOrientation::Horizontal,
                NonNull::from(&glyph),
                &mut adv,
                1,
            );
            adv.width
        };
        let extra = config.line_height * config.scale;
        let natural = (ascent + descent + leading).ceil() as f32;
        let height = (natural + extra).round().max(1.0);
        let baseline = ((extra / 2.0).round() + ascent.round() as f32).max(1.0);
        let (ul_pos, ul_th) = unsafe { (f.underline_position(), f.underline_thickness()) };
        self.metrics = CellMetrics {
            width: (advance as f32).round().max(1.0),
            height,
            baseline,
            underline_pos: (baseline - ul_pos as f32).round().min(height - 1.0),
            underline_thickness: (ul_th as f32).round().max(1.0),
        };
        log::info!(
            "celda {}x{} px (ascent {:.1}, descent {:.1}, leading {:.1}, extra {:.1}) fuente {}",
            self.metrics.width,
            self.metrics.height,
            ascent,
            descent,
            leading,
            extra,
            unsafe { f.post_script_name() }
        );
        for i in 0..4 {
            let f = &self.fonts[4 + i];
            let (a, d, l) = unsafe { (f.ascent(), f.descent(), f.leading()) };
            self.ui_ascent[i] = a.round() as f32;
            self.ui_height[i] = (a + d + l).ceil() as f32;
        }
        self.config = config;
    }

    /// Ascenso y alto de línea de una fuente de UI.
    pub fn ui_line(&self, style: FontStyle) -> (f32, f32) {
        let i = (style as usize).saturating_sub(4).min(3);
        (self.ui_ascent[i], self.ui_height[i])
    }

    pub fn mono_texture(&self) -> &ProtocolObject<dyn MTLTexture> {
        &self.mono.texture
    }

    pub fn color_texture(&self) -> Option<&ProtocolObject<dyn MTLTexture>> {
        self.color.as_ref().map(|a| &*a.texture)
    }

    /// Glifo de un carácter con fallback de fuentes. `None` si no hay ninguna fuente que lo tenga.
    pub fn glyph(&mut self, ch: char, style: FontStyle) -> Option<Glyph> {
        let (font, gid) = match self.char_cache.get(&(ch, style)) {
            Some(v) => *v,
            None => {
                let v = self.resolve(ch, style);
                self.char_cache.insert((ch, style), v);
                v
            }
        };
        if gid == 0 && font == u16::MAX {
            return None;
        }
        self.raster(font, gid)
    }

    /// Glifo de un clúster (carácter base + combinantes, p. ej. emoji con selector).
    pub fn cluster(&mut self, text: &str, style: FontStyle) -> Option<Glyph> {
        let mut chars = text.chars();
        let first = chars.next()?;
        if chars
            .as_str()
            .chars()
            .all(|c| c == '\u{FE0F}' || c == '\u{FE0E}')
            && text.len() <= 8
            && !text.contains('\u{FE0F}')
        {
            return self.glyph(first, style);
        }
        // Fuente de respaldo para la cadena completa; se usa el primer glifo.
        let key = (text.to_owned(), style as u16);
        let font = match self.fallback_cache.get(&key) {
            Some(f) => *f,
            None => {
                let f = self.fallback_for(text, style as usize);
                self.fallback_cache.insert(key, f);
                f
            }
        };
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut glyphs = vec![0u16; units.len()];
        let ok = unsafe {
            self.fonts[font as usize].glyphs_for_characters(
                NonNull::new(units.as_ptr() as *mut u16).unwrap(),
                NonNull::new(glyphs.as_mut_ptr()).unwrap(),
                units.len() as _,
            )
        };
        if !ok && glyphs[0] == 0 {
            return self.glyph(first, style);
        }
        self.raster(font, glyphs[0])
    }

    fn resolve(&mut self, ch: char, style: FontStyle) -> (u16, u16) {
        let base = style as usize;
        let mut buf = [0u16; 2];
        let units = ch.encode_utf16(&mut buf);
        let mut glyphs = [0u16; 2];
        let ok = unsafe {
            self.fonts[base].glyphs_for_characters(
                NonNull::new(units.as_mut_ptr()).unwrap(),
                NonNull::new(glyphs.as_mut_ptr()).unwrap(),
                units.len() as _,
            )
        };
        if ok && glyphs[0] != 0 {
            return (base as u16, glyphs[0]);
        }
        let s: String = ch.to_string();
        let fid = self.fallback_for(&s, base);
        let ok = unsafe {
            self.fonts[fid as usize].glyphs_for_characters(
                NonNull::new(units.as_mut_ptr()).unwrap(),
                NonNull::new(glyphs.as_mut_ptr()).unwrap(),
                units.len() as _,
            )
        };
        if ok && glyphs[0] != 0 {
            (fid, glyphs[0])
        } else {
            (u16::MAX, 0)
        }
    }

    fn fallback_for(&mut self, text: &str, base: usize) -> u16 {
        let cf = CFString::from_str(text);
        let len = text.encode_utf16().count();
        let font = unsafe { self.fonts[base].for_string(&cf, CFRange::new(0, len as _)) };
        let name = unsafe { font.post_script_name() }.to_string();
        for (i, f) in self.fonts.iter().enumerate() {
            if unsafe { f.post_script_name() }.to_string() == name && (i >= BASE_FONTS || i == base)
            {
                return i as u16;
            }
        }
        self.font_is_color.push(is_color_font(&font));
        self.fonts.push(font);
        (self.fonts.len() - 1) as u16
    }

    fn raster(&mut self, font: u16, gid: u16) -> Option<Glyph> {
        if let Some(g) = self.glyph_cache.get(&(font, gid)) {
            return Some(*g);
        }
        let g = self.rasterize(font, gid);
        self.glyph_cache.insert((font, gid), g);
        Some(g)
    }

    fn rasterize(&mut self, font_id: u16, gid: u16) -> Glyph {
        let font = self.fonts[font_id as usize].clone();
        let color = self.font_is_color[font_id as usize];
        let mut rect = CGRect::default();
        let mut adv = CGSize {
            width: 0.0,
            height: 0.0,
        };
        unsafe {
            font.bounding_rects_for_glyphs(
                CTFontOrientation::Horizontal,
                NonNull::from(&gid),
                &mut rect,
                1,
            );
            font.advances_for_glyphs(
                CTFontOrientation::Horizontal,
                NonNull::from(&gid),
                &mut adv,
                1,
            );
        }
        let pad = 1.0;
        let x0 = (rect.origin.x - pad).floor();
        let y0 = (rect.origin.y - pad).floor();
        let x1 = (rect.origin.x + rect.size.width + pad).ceil();
        let y1 = (rect.origin.y + rect.size.height + pad).ceil();
        let w = (x1 - x0).max(0.0) as usize;
        let h = (y1 - y0).max(0.0) as usize;
        let empty = Glyph {
            uv: [0; 4],
            left: 0.0,
            top: 0.0,
            advance: adv.width as f32,
            color,
        };
        if w == 0 || h == 0 || rect.size.width <= 0.0 || w > 1024 || h > 1024 {
            return empty;
        }

        // Se dibuja en BGRA con suavizado de fuentes activado (el "grosor"
        // nativo de macOS) y se toma un canal como cobertura.
        let mut pixels = vec![0u8; w * h * 4];
        let space = CGColorSpace::new_device_rgb();
        let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
        let ctx: Option<CFRetained<CGContext>> = unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                w,
                h,
                8,
                w * 4,
                space.as_deref(),
                info,
            )
        };
        let Some(ctx) = ctx else { return empty };
        let c = Some(&*ctx);
        CGContext::set_allows_antialiasing(c, true);
        CGContext::set_should_antialias(c, true);
        CGContext::set_allows_font_smoothing(c, !color);
        CGContext::set_should_smooth_fonts(c, !color);
        CGContext::set_allows_font_subpixel_positioning(c, false);
        CGContext::set_should_subpixel_position_fonts(c, false);
        if !color {
            CGContext::set_rgb_fill_color(c, 0.0, 0.0, 0.0, 1.0);
            CGContext::fill_rect(
                c,
                CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as _, h as _)),
            );
            CGContext::set_rgb_fill_color(c, 1.0, 1.0, 1.0, 1.0);
        }
        let pos = CGPoint::new(-x0, -y0);
        unsafe { font.draw_glyphs(NonNull::from(&gid), NonNull::from(&pos), 1, &ctx) };
        drop(ctx);

        let (data, atlas_is_color) = if color {
            (pixels, true)
        } else {
            // Canal verde (byte 1 en BGRA) como alfa.
            (
                pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| p[1])
                    .collect::<Vec<u8>>(),
                false,
            )
        };
        let device = self.device.clone();
        let atlas = if atlas_is_color {
            self.color.get_or_insert_with(|| {
                Atlas::new(&device, MTLPixelFormat::BGRA8Unorm, 4, 1024, 256)
            })
        } else {
            &mut self.mono
        };
        let Some((ax, ay)) = atlas.alloc(&device, w, h) else {
            log::warn!("atlas lleno; glifo omitido");
            return empty;
        };
        atlas.write(ax, ay, w, h, &data);
        Glyph {
            uv: [ax as u16, ay as u16, w as u16, h as u16],
            left: x0 as f32,
            top: y1 as f32,
            advance: adv.width as f32,
            color,
        }
    }

    /// Ancho de un texto con una fuente de UI (sin kerning: suficiente para etiquetas).
    pub fn measure(&mut self, text: &str, style: FontStyle) -> f32 {
        text.chars()
            .map(|c| self.glyph(c, style).map_or(0.0, |g| g.advance))
            .sum()
    }
}

fn open_mono(family: &str, px: CGFloat) -> CFRetained<CTFont> {
    let candidates = [family, "MesloLGS Nerd Font Mono", "SF Mono", "Menlo"];
    for name in candidates {
        if name.is_empty() {
            continue;
        }
        let cf = CFString::from_str(name);
        let font = unsafe { CTFont::with_name(&cf, px, std::ptr::null()) };
        let got = unsafe { font.family_name() }.to_string();
        let ps = unsafe { font.post_script_name() }.to_string();
        if got.eq_ignore_ascii_case(name) || ps.eq_ignore_ascii_case(name) || got.starts_with(name)
        {
            return font;
        }
        log::warn!("fuente {name:?} no encontrada (Core Text devolvió {got:?})");
    }
    unsafe { CTFont::new_ui_font_for_language(CTFontUIFontType::UserFixedPitch, px, None) }
        .unwrap_or_else(|| unsafe {
            CTFont::with_name(&CFString::from_str("Menlo"), px, std::ptr::null())
        })
}

fn with_traits(font: &CTFont, px: CGFloat, traits: CTFontSymbolicTraits) -> CFRetained<CTFont> {
    unsafe { font.copy_with_symbolic_traits(px, std::ptr::null(), traits, traits) }.unwrap_or_else(
        || {
            // Sin variante: se reutiliza la regular.
            unsafe {
                font.copy_with_symbolic_traits(
                    px,
                    std::ptr::null(),
                    CTFontSymbolicTraits(0),
                    CTFontSymbolicTraits(0),
                )
            }
            .expect("copiar fuente")
        },
    )
}

fn is_color_font(font: &CTFont) -> bool {
    let t = unsafe { font.symbolic_traits() };
    t.0 & CTFontSymbolicTraits::TraitColorGlyphs.0 != 0
}
