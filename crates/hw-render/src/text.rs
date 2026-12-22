//! Fuentes (Core Text), rasterizado de glifos y atlas en GPU.

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::{
    CFAttributedString, CFDictionary, CFNumber, CFRange, CFRetained, CFSet, CFString, CFType,
    CGFloat, CGPoint, CGRect, CGSize, kCFBooleanTrue, kCFTypeSetCallBacks,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGImageByteOrderInfo,
};
use objc2_core_text::{
    CTFont, CTFontDescriptor, CTFontOrientation, CTFontStylisticClass, CTFontSymbolicTraits,
    CTFontUIFontType, CTLine, kCTFontAttributeName, kCTFontFamilyNameAttribute,
    kCTFontSymbolicTrait, kCTFontTraitsAttribute, kCTForegroundColorFromContextAttributeName,
};
use objc2_metal::{
    MTLBlitCommandEncoder, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue, MTLDevice,
    MTLOrigin, MTLPixelFormat, MTLRegion, MTLSize, MTLStorageMode, MTLTexture,
    MTLTextureDescriptor, MTLTextureUsage,
};
use rustc_hash::{FxHashMap, FxHashSet};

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

/// Atlas con empaquetado por estantes. Crece en alto sin invalidar coordenadas
/// hasta `MAX_ATLAS_H`; lleno, `TextSystem` lo reemplaza por uno vacío.
struct Atlas {
    texture: Retained<ProtocolObject<dyn MTLTexture>>,
    format: MTLPixelFormat,
    bpp: usize,
    width: usize,
    height: usize,
    shelf_x: usize,
    shelf_y: usize,
    shelf_h: usize,
}

const MAX_ATLAS_H: usize = 8192;

impl Atlas {
    /// Atlas de cobertura (un byte por píxel) para los glifos monocromos.
    fn mono(device: &ProtocolObject<dyn MTLDevice>) -> Self {
        Self::new(device, MTLPixelFormat::R8Unorm, 1, 2048, 512)
    }

    /// Atlas BGRA para emoji y otras fuentes de color.
    fn color(device: &ProtocolObject<dyn MTLDevice>) -> Self {
        Self::new(device, MTLPixelFormat::BGRA8Unorm, 4, 1024, 256)
    }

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
            shelf_x: 1,
            shelf_y: 1,
            shelf_h: 0,
        }
    }

    fn alloc(
        &mut self,
        device: &ProtocolObject<dyn MTLDevice>,
        queue: &ProtocolObject<dyn MTLCommandQueue>,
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
            if self.height >= MAX_ATLAS_H || !self.grow(device, queue) {
                return None;
            }
        }
        let pos = (self.shelf_x, self.shelf_y);
        self.shelf_x += w + 1;
        self.shelf_h = self.shelf_h.max(h);
        Some(pos)
    }

    /// Duplica el alto. El contenido se copia en la GPU: un buffer temporal en
    /// la CPU (hasta 8 MB) quedaría retenido por malloc después de liberarlo.
    /// Devuelve `false` si Metal no pudo hacer la copia.
    fn grow(
        &mut self,
        device: &ProtocolObject<dyn MTLDevice>,
        queue: &ProtocolObject<dyn MTLCommandQueue>,
    ) -> bool {
        let old_h = self.height;
        let new_h = (old_h * 2).min(MAX_ATLAS_H);
        let texture = make_texture(device, self.format, self.width, new_h);
        let Some(cb) = queue.commandBuffer() else {
            return false;
        };
        let Some(blit) = cb.blitCommandEncoder() else {
            return false;
        };
        let origin = MTLOrigin { x: 0, y: 0, z: 0 };
        let size = MTLSize {
            width: self.width as _,
            height: old_h as _,
            depth: 1,
        };
        // SAFETY: las dos texturas viven hasta que termina el command buffer
        // (se espera abajo) y la región está dentro de ambas.
        unsafe {
            blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                &self.texture,
                0,
                0,
                origin,
                size,
                &texture,
                0,
                0,
                origin,
            );
        }
        blit.endEncoding();
        cb.commit();
        // Los glifos nuevos se escriben desde la CPU: la copia no debe pisarlos.
        cb.waitUntilCompleted();
        self.texture = texture;
        self.height = new_h;
        log::debug!("atlas creció a {}x{}", self.width, self.height);
        true
    }

    fn write(&mut self, x: usize, y: usize, w: usize, h: usize, data: &[u8]) {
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
    /// Para copiar el atlas en la GPU cuando crece.
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    /// 0..8 = estilos base; después, fuentes de respaldo descubiertas.
    fonts: Vec<CFRetained<CTFont>>,
    font_names: Vec<String>,
    font_is_color: Vec<bool>,
    color_space: Option<CFRetained<CGColorSpace>>,
    ascii_cache: [[Option<Glyph>; 96]; 4],
    char_cache: FxHashMap<(char, FontStyle), (u16, u16)>,
    glyph_cache: FxHashMap<(u16, u16), Glyph>,
    fallback_cache: FxHashMap<(String, u16), u16>,
    cluster_cache: FxHashMap<(String, u16), Glyph>,
    mono: Atlas,
    color: Option<Atlas>,
    pub metrics: CellMetrics,
    pub config: FontConfig,
    ui_ascent: [f32; 4],
    ui_height: [f32; 4],
    generation: u64,
    atlas_resets: u64,
}

impl TextSystem {
    pub fn new(
        device: Retained<ProtocolObject<dyn MTLDevice>>,
        queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
        config: FontConfig,
    ) -> Self {
        let mono = Atlas::mono(&device);
        let mut s = Self {
            device,
            queue,
            fonts: Vec::new(),
            font_names: Vec::new(),
            font_is_color: Vec::new(),
            color_space: CGColorSpace::new_device_rgb(),
            ascii_cache: [[None; 96]; 4],
            char_cache: FxHashMap::default(),
            glyph_cache: FxHashMap::default(),
            fallback_cache: FxHashMap::default(),
            cluster_cache: FxHashMap::default(),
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
            atlas_resets: 0,
        };
        s.load_fonts(config);
        s
    }

    /// Cambia fuentes/tamaño/escala: limpia cachés y atlas.
    pub fn set_config(&mut self, config: FontConfig) {
        self.mono = Atlas::mono(&self.device);
        self.color = None;
        self.ascii_cache = [[None; 96]; 4];
        self.char_cache.clear();
        self.glyph_cache.clear();
        self.fallback_cache.clear();
        self.cluster_cache.clear();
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

    /// Cambia cada vez que se invalidan los glifos (para cachés de la UI). Si
    /// cambia mientras se arma un frame, lo armado antes usa el atlas viejo.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Veces que un atlas se llenó y se vació.
    pub fn atlas_resets(&self) -> u64 {
        self.atlas_resets
    }

    fn atlas(&mut self, color: bool) -> &mut Atlas {
        if color {
            let device = &self.device;
            self.color.get_or_insert_with(|| Atlas::color(device))
        } else {
            &mut self.mono
        }
    }

    /// Un atlas llegó a su alto máximo: se reemplaza por uno vacío (que además
    /// libera la textura grande) y se olvidan los glifos que estaban en él. Lo
    /// visible se vuelve a rasterizar en el próximo frame.
    fn reset_atlas(&mut self, color: bool) {
        if color {
            self.color = Some(Atlas::color(&self.device));
        } else {
            self.mono = Atlas::mono(&self.device);
        }
        let keep = |g: &Glyph| g.is_empty() || g.color != color;
        for g in self.ascii_cache.iter_mut().flatten() {
            if g.is_some_and(|g| !keep(&g)) {
                *g = None;
            }
        }
        self.glyph_cache.retain(|_, g| keep(g));
        self.cluster_cache.retain(|_, g| keep(g));
        self.atlas_resets += 1;
        self.generation += 1;
        log::info!(
            "atlas {} lleno: se vació",
            if color { "de color" } else { "mono" }
        );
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
        self.font_names = self
            .fonts
            .iter()
            .map(|f| unsafe { f.post_script_name() }.to_string())
            .collect();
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
        let si = style as usize;
        let cp = ch as u32;
        if si < 4 && (0x20..0x80).contains(&cp) {
            let idx = (cp - 0x20) as usize;
            if let Some(g) = self.ascii_cache[si][idx] {
                return Some(g);
            }
            let g = self.glyph_slow(ch, style)?;
            self.ascii_cache[si][idx] = Some(g);
            return Some(g);
        }
        self.glyph_slow(ch, style)
    }

    fn glyph_slow(&mut self, ch: char, style: FontStyle) -> Option<Glyph> {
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

    /// Glifo de un clúster: carácter base más combinantes (acentos, selectores
    /// de variación…). Core Text aplica el shaping y el clúster se rasteriza
    /// como una sola imagen.
    pub fn cluster(&mut self, text: &str, style: FontStyle) -> Option<Glyph> {
        let mut chars = text.chars();
        let first = chars.next()?;
        // Selector de texto (FE0E) o nada que componer: el glifo simple basta.
        if chars.as_str().chars().all(|c| c == '\u{FE0E}') {
            return self.glyph(first, style);
        }
        let key = (text.to_owned(), style as u16);
        if let Some(g) = self.cluster_cache.get(&key) {
            return Some(*g);
        }
        let font = match self.fallback_cache.get(&key) {
            Some(f) => *f,
            None => {
                let f = self.fallback_for(text, style as usize);
                self.fallback_cache.insert(key.clone(), f);
                f
            }
        };
        let g = self.rasterize_cluster(font, text);
        self.cluster_cache.insert(key, g);
        Some(g)
    }

    fn rasterize_cluster(&mut self, font_id: u16, text: &str) -> Glyph {
        let font = self.fonts[font_id as usize].clone();
        let color = self.font_is_color[font_id as usize];
        let cf = CFString::from_str(text);
        let font_ty: &CFType = &font;
        let yes: &CFType = unsafe { kCFBooleanTrue }.expect("kCFBooleanTrue");
        let keys: [&CFString; 2] = unsafe {
            [
                kCTFontAttributeName,
                kCTForegroundColorFromContextAttributeName,
            ]
        };
        let attrs = CFDictionary::<CFString, CFType>::from_slices(&keys, &[font_ty, yes]);
        let Some(astr) =
            (unsafe { CFAttributedString::new(None, Some(&cf), Some(attrs.as_opaque())) })
        else {
            return Glyph {
                uv: [0; 4],
                left: 0.0,
                top: 0.0,
                advance: 0.0,
                color,
            };
        };
        let line = unsafe { CTLine::with_attributed_string(&astr) };
        let advance = unsafe {
            line.typographic_bounds(
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        let rect = unsafe { line.image_bounds(None) };

        // Si la fuente no sabe posicionar la marca sobre esta base (p. ej. X +
        // acento en Meslo), Core Text la deja después de la letra y caería en
        // la celda siguiente: en ese caso se centra cada marca sobre la base.
        if !color && let Some(g) = self.compose_marks(font_id, text, rect, advance) {
            return g;
        }
        self.render_to_atlas(rect, advance as f32, color, |ctx, dx, dy| unsafe {
            CGContext::set_text_position(Some(ctx), dx, dy);
            line.draw(ctx);
        })
    }

    /// Composición manual (base + marcas centradas). `None` si el shaping de
    /// Core Text ya dejó todo dentro del ancho de la base.
    fn compose_marks(
        &mut self,
        font_id: u16,
        text: &str,
        shaped: CGRect,
        shaped_adv: f64,
    ) -> Option<Glyph> {
        let font = self.fonts[font_id as usize].clone();
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut glyphs = vec![0u16; units.len()];
        let ok = unsafe {
            font.glyphs_for_characters(
                NonNull::new(units.as_ptr() as *mut u16).unwrap(),
                NonNull::new(glyphs.as_mut_ptr()).unwrap(),
                units.len() as _,
            )
        };
        let glyphs: Vec<u16> = glyphs.into_iter().filter(|g| *g != 0).collect();
        if !ok || glyphs.len() < 2 {
            return None;
        }
        let mut base_adv = CGSize {
            width: 0.0,
            height: 0.0,
        };
        unsafe {
            font.advances_for_glyphs(
                CTFontOrientation::Horizontal,
                NonNull::from(&glyphs[0]),
                &mut base_adv,
                1,
            );
        }
        let base_w = base_adv.width.max(1.0);
        // ¿El resultado del shaping se sale de la celda de la base?
        let spills =
            shaped.origin.x + shaped.size.width > base_w * 1.15 || shaped_adv > base_w * 1.15;
        if !spills {
            return None;
        }
        let mut rects = vec![CGRect::default(); glyphs.len()];
        unsafe {
            font.bounding_rects_for_glyphs(
                CTFontOrientation::Horizontal,
                NonNull::new(glyphs.as_ptr() as *mut u16).unwrap(),
                rects.as_mut_ptr(),
                glyphs.len() as _,
            );
        }
        // Posiciones: base en 0; cada marca centrada horizontalmente sobre la base.
        let mut positions = vec![CGPoint::new(0.0, 0.0); glyphs.len()];
        let mut union = rects[0];
        for i in 1..glyphs.len() {
            let r = rects[i];
            let dx = base_w / 2.0 - (r.origin.x + r.size.width / 2.0);
            positions[i] = CGPoint::new(dx, 0.0);
            let moved = CGRect::new(CGPoint::new(r.origin.x + dx, r.origin.y), r.size);
            union = rect_union(union, moved);
        }
        let n = glyphs.len();
        Some(
            self.render_to_atlas(union, base_w as f32, false, |ctx, dx, dy| unsafe {
                let pos: Vec<CGPoint> = positions
                    .iter()
                    .map(|p| CGPoint::new(p.x + dx, p.y + dy))
                    .collect();
                font.draw_glyphs(
                    NonNull::new(glyphs.as_ptr() as *mut u16).unwrap(),
                    NonNull::new(pos.as_ptr() as *mut CGPoint).unwrap(),
                    n,
                    ctx,
                );
            }),
        )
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
        for (i, existing) in self.font_names.iter().enumerate() {
            if *existing == name && (i >= BASE_FONTS || i == base) {
                return i as u16;
            }
        }
        self.font_is_color.push(is_color_font(&font));
        self.font_names.push(name);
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
        self.render_to_atlas(rect, adv.width as f32, color, |ctx, dx, dy| unsafe {
            let pos = CGPoint::new(dx, dy);
            font.draw_glyphs(NonNull::from(&gid), NonNull::from(&pos), 1, ctx);
        })
    }

    /// Dibuja (con `draw`, que recibe el desplazamiento al origen) en un bitmap
    /// BGRA del tamaño de `rect` y lo sube al atlas que corresponda.
    fn render_to_atlas(
        &mut self,
        rect: CGRect,
        advance: f32,
        color: bool,
        draw: impl FnOnce(&CGContext, CGFloat, CGFloat),
    ) -> Glyph {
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
            advance,
            color,
        };
        if w == 0 || h == 0 || rect.size.width <= 0.0 || w > 1024 || h > 1024 {
            return empty;
        }

        // Se dibuja en BGRA con suavizado de fuentes activado (el "grosor"
        // nativo de macOS) y se toma un canal como cobertura.
        let mut pixels = vec![0u8; w * h * 4];
        let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
        let ctx: Option<CFRetained<CGContext>> = unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                w,
                h,
                8,
                w * 4,
                self.color_space.as_deref(),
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
        draw(&ctx, -x0, -y0);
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
        let (device, queue) = (self.device.clone(), self.queue.clone());
        let pos = match self.atlas(atlas_is_color).alloc(&device, &queue, w, h) {
            Some(pos) => Some(pos),
            // Si el glifo cabe a lo ancho, lo que falta es alto: vaciar sirve.
            None if w + 2 <= self.atlas(atlas_is_color).width => {
                self.reset_atlas(atlas_is_color);
                self.atlas(atlas_is_color).alloc(&device, &queue, w, h)
            }
            None => None,
        };
        let Some((ax, ay)) = pos else {
            log::warn!("glifo de {w}x{h} px más ancho que el atlas; omitido");
            return empty;
        };
        self.atlas(atlas_is_color).write(ax, ay, w, h, &data);
        Glyph {
            uv: [ax as u16, ay as u16, w as u16, h as u16],
            left: x0 as f32,
            top: y1 as f32,
            advance,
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

fn rect_union(a: CGRect, b: CGRect) -> CGRect {
    if a.size.width <= 0.0 || a.size.height <= 0.0 {
        return b;
    }
    if b.size.width <= 0.0 || b.size.height <= 0.0 {
        return a;
    }
    let x0 = a.origin.x.min(b.origin.x);
    let y0 = a.origin.y.min(b.origin.y);
    let x1 = (a.origin.x + a.size.width).max(b.origin.x + b.size.width);
    let y1 = (a.origin.y + a.size.height).max(b.origin.y + b.size.height);
    CGRect::new(CGPoint::new(x0, y0), CGSize::new(x1 - x0, y1 - y0))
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

pub fn monospaced_families() -> Vec<String> {
    let mono_trait = CFNumber::new_i32(CTFontSymbolicTraits::TraitMonoSpace.0 as i32);
    let mono_ty: &CFType = &mono_trait;
    let trait_key: [&CFString; 1] = [unsafe { kCTFontSymbolicTrait }];
    let traits_dict = CFDictionary::<CFString, CFType>::from_slices(&trait_key, &[mono_ty]);
    let traits_ty: &CFType = &traits_dict;
    let attr_key: [&CFString; 1] = [unsafe { kCTFontTraitsAttribute }];
    let attrs = CFDictionary::<CFString, CFType>::from_slices(&attr_key, &[traits_ty]);
    let query = unsafe { CTFontDescriptor::with_attributes(attrs.as_opaque()) };
    let mut mandatory_key: [*const c_void; 1] = [std::ptr::from_ref(attr_key[0]).cast::<c_void>()];
    let mandatory =
        unsafe { CFSet::new(None, mandatory_key.as_mut_ptr(), 1, &kCFTypeSetCallBacks) };
    let Some(matches) = (unsafe { query.matching_font_descriptors(mandatory.as_deref()) }) else {
        return Vec::new();
    };

    let count = matches.count();
    let mut seen = FxHashSet::default();
    let mut families = Vec::new();
    for i in 0..count {
        let Some(ptr) = NonNull::new(unsafe { matches.value_at_index(i) } as *mut CTFontDescriptor)
        else {
            continue;
        };
        let desc = unsafe { ptr.as_ref() };
        let Some(family_val) = (unsafe { desc.attribute(kCTFontFamilyNameAttribute) }) else {
            continue;
        };
        let Ok(cf_name) = family_val.downcast::<CFString>() else {
            continue;
        };
        let name = cf_name.to_string();
        if name.starts_with('.') || !seen.insert(name.clone()) {
            continue;
        }
        let font = unsafe { CTFont::with_font_descriptor(desc, 12.0, std::ptr::null()) };
        if is_usable_monospaced_font(&font) {
            families.push(name);
        }
    }
    families.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    families
}

fn is_usable_monospaced_font(font: &CTFont) -> bool {
    let traits = unsafe { font.symbolic_traits() };
    if traits.0 & CTFontSymbolicTraits::ClassMaskTrait.0 == CTFontStylisticClass::SymbolicClass.0 {
        return false;
    }
    let sample_chars: [u16; 3] = ['i' as u16, 'M' as u16, '0' as u16];
    let mut glyphs = [0u16; 3];
    let mapped_all = unsafe {
        font.glyphs_for_characters(
            NonNull::new(sample_chars.as_ptr() as *mut u16).unwrap(),
            NonNull::new(glyphs.as_mut_ptr()).unwrap(),
            sample_chars.len() as _,
        )
    };
    mapped_all && !glyphs.contains(&0)
}

#[cfg(test)]
mod tests {
    use super::monospaced_families;

    #[test]
    fn monospaced_families_filters_and_sorts() {
        let families = monospaced_families();
        assert!(families.iter().any(|name| name == "Menlo"));
        assert!(!families.iter().any(|name| name == "Helvetica"));
        assert!(!families.iter().any(|name| name == "Apple Color Emoji"));
        assert!(!families.iter().any(|name| name == "Webdings"));
        assert!(families.iter().all(|name| !name.starts_with('.')));
        for pair in families.windows(2) {
            let left = pair[0].to_lowercase();
            let right = pair[1].to_lowercase();
            assert!(left < right || (left == right && pair[0] < pair[1]));
        }
    }
}
