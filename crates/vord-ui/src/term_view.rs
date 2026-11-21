//! Convierte el grid de una terminal en instancias de GPU, con caché por fila
//! apoyada en `Term::damage()`.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::selection::SelectionRange;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{TermDamage, TermMode, point_to_viewport};
use alacritty_terminal::vte::ansi::{Color as AColor, CursorShape, NamedColor, Rgb};
use vord_core::theme::{Color, Theme};
use vord_render::{FontStyle, Glyph, Layer, Rgba, TextSystem};
use vord_term::alacritty_terminal::term::Term;
use vord_term::palette::Palette;
use vord_term::reactor::Listener;

pub fn pack(c: Rgb, a: u8) -> Rgba {
    c.r as u32 | (c.g as u32) << 8 | (c.b as u32) << 16 | (a as u32) << 24
}

pub struct Ctx<'a> {
    pub theme: &'a Theme,
    pub palette: &'a Palette,
    pub cell_w: f32,
    pub cell_h: f32,
    pub baseline: f32,
    pub underline_pos: f32,
    pub underline_th: f32,
    pub scale: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CacheKey {
    ox: u32,
    oy: u32,
    cols: usize,
    lines: usize,
    display_offset: usize,
    focused: bool,
    window_focused: bool,
    ts_gen: u64,
}

/// Caché incremental de instancias GPU por fila de un pane.
#[derive(Default)]
pub struct PaneCache {
    rows: Vec<Layer>,
    cursor: Layer,
    /// Última posición conocida del cursor en el grid `(col, line)` (para IME).
    pub cursor_cell: Option<(usize, usize)>,
    key: Option<CacheKey>,
    block_cursor_row: Option<usize>,
    had_selection: bool,
    full_dirty: bool,
}

impl PaneCache {
    /// Fuerza reconstrucción completa en el próximo `update` (p. ej. cambio de tema).
    pub fn invalidate(&mut self) {
        self.full_dirty = true;
    }

    /// Comprueba si la caché sigue vigente para estos parámetros sin bloquear `Term`.
    pub fn is_valid(
        &self,
        ox: f32,
        oy: f32,
        focused: bool,
        window_focused: bool,
        ts_gen: u64,
    ) -> bool {
        !self.full_dirty
            && self.key.is_some_and(|k| {
                k.ox == ox.to_bits()
                    && k.oy == oy.to_bits()
                    && k.focused == focused
                    && k.window_focused == window_focused
                    && k.ts_gen == ts_gen
            })
    }

    /// Copia las instancias cacheadas (todas las filas + cursor) a `out`.
    pub fn emit(&self, out: &mut Layer) {
        for r in &self.rows {
            out.extend(r);
        }
        out.extend(&self.cursor);
    }
}

fn resolve(
    term_colors: &alacritty_terminal::term::color::Colors,
    palette: &Palette,
    c: AColor,
) -> Rgb {
    match c {
        AColor::Spec(rgb) => rgb,
        AColor::Named(n) => term_colors[n].unwrap_or_else(|| palette.get(n as usize)),
        AColor::Indexed(i) => term_colors[i as usize].unwrap_or_else(|| palette.get(i as usize)),
    }
}

fn dim_named(c: AColor) -> AColor {
    match c {
        AColor::Named(n) => AColor::Named(n.to_dim()),
        AColor::Indexed(i) if i < 8 => AColor::Named(NamedColor::DimBlack.to_dim_from(i)),
        other => other,
    }
}

trait DimFrom {
    fn to_dim_from(self, i: u8) -> NamedColor;
}

impl DimFrom for NamedColor {
    fn to_dim_from(self, i: u8) -> NamedColor {
        match i {
            0 => NamedColor::DimBlack,
            1 => NamedColor::DimRed,
            2 => NamedColor::DimGreen,
            3 => NamedColor::DimYellow,
            4 => NamedColor::DimBlue,
            5 => NamedColor::DimMagenta,
            6 => NamedColor::DimCyan,
            _ => NamedColor::DimWhite,
        }
    }
}

fn cell_style(flags: Flags) -> FontStyle {
    match (flags.contains(Flags::BOLD), flags.contains(Flags::ITALIC)) {
        (true, true) => FontStyle::BoldItalic,
        (true, false) => FontStyle::Bold,
        (false, true) => FontStyle::Italic,
        _ => FontStyle::Regular,
    }
}

fn cell_glyph(ts: &mut TextSystem, cell: &Cell, style: FontStyle) -> Option<Glyph> {
    match cell.zerowidth() {
        Some(extra) if !extra.is_empty() => {
            let mut s = String::with_capacity(8);
            s.push(cell.c);
            s.extend(extra.iter());
            ts.cluster(&s, style)
        }
        _ => ts.glyph(cell.c, style),
    }
}

/// Actualiza `cache` reconstruyendo solo las filas dañadas según `term.damage()`
/// (o todas si cambió geometría, foco, scroll, selección, fuente o tema).
#[allow(clippy::too_many_arguments)]
pub fn update(
    cache: &mut PaneCache,
    ts: &mut TextSystem,
    term: &mut Term<Listener>,
    ox: f32,
    oy: f32,
    ctx: &Ctx,
    focused: bool,
    window_focused: bool,
    ts_gen: u64,
) {
    let cols = term.columns();
    let lines = term.screen_lines();
    let display_offset = term.grid().display_offset();
    let key = CacheKey {
        ox: ox.to_bits(),
        oy: oy.to_bits(),
        cols,
        lines,
        display_offset,
        focused,
        window_focused,
        ts_gen,
    };

    let mut damaged_rows: Vec<usize> = Vec::new();
    let mut term_full = false;
    match term.damage() {
        TermDamage::Full => term_full = true,
        TermDamage::Partial(iter) => {
            for b in iter {
                if b.line < lines {
                    damaged_rows.push(b.line);
                }
            }
        }
    }
    term.reset_damage();

    let content = term.renderable_content();
    let colors = content.colors;
    let selection = content.selection;
    let default_bg = resolve(colors, ctx.palette, AColor::Named(NamedColor::Background));
    let cursor_vp = if content.mode.contains(TermMode::SHOW_CURSOR)
        || content.cursor.shape != CursorShape::Hidden
    {
        point_to_viewport(display_offset, content.cursor.point)
    } else {
        None
    };
    let cursor_shape = content.cursor.shape;
    let block_cursor = if cursor_shape == CursorShape::Block && focused && window_focused {
        cursor_vp
    } else {
        None
    };
    let block_cursor_row = block_cursor.map(|p| p.line);

    let cur_pt = term.grid().cursor.point;
    cache.cursor_cell = Some((cur_pt.column.0, cur_pt.line.0.max(0) as usize));

    let need_full = cache.full_dirty
        || term_full
        || cache.key != Some(key)
        || cache.rows.len() != lines
        || selection.is_some()
        || cache.had_selection;

    if need_full {
        cache.rows.resize_with(lines, Layer::default);
        for (row, row_layer) in cache.rows.iter_mut().enumerate() {
            let bc = block_cursor.filter(|p| p.line == row).map(|p| p.column.0);
            build_row(
                row_layer,
                ts,
                term,
                row,
                display_offset,
                selection,
                default_bg,
                ox,
                oy,
                ctx,
                bc,
            );
        }
    } else {
        if cache.block_cursor_row != block_cursor_row {
            if let Some(old) = cache.block_cursor_row
                && old < lines
            {
                damaged_rows.push(old);
            }
            if let Some(new) = block_cursor_row
                && new < lines
            {
                damaged_rows.push(new);
            }
        }
        damaged_rows.sort_unstable();
        damaged_rows.dedup();
        for row in damaged_rows {
            let bc = block_cursor.filter(|p| p.line == row).map(|p| p.column.0);
            build_row(
                &mut cache.rows[row],
                ts,
                term,
                row,
                display_offset,
                selection,
                default_bg,
                ox,
                oy,
                ctx,
                bc,
            );
        }
    }

    // Cursor (siempre se reconstruye en su capa aparte: 0–2 instancias).
    cache.cursor.clear();
    if let Some(p) = cursor_vp {
        let cw = ctx.cell_w;
        let chh = ctx.cell_h;
        let x = ox + p.column.0 as f32 * cw;
        let y = oy + p.line as f32 * chh;
        let cell = &term.grid()[Line(p.line as i32 - display_offset as i32)][Column(p.column.0)];
        let wide = cell.flags.contains(Flags::WIDE_CHAR);
        let w = if wide { cw * 2.0 } else { cw };
        let cursor_color = colors[NamedColor::Cursor]
            .unwrap_or_else(|| ctx.palette.get(NamedColor::Cursor as usize));
        let cc = pack(cursor_color, 255);
        let hollow = !focused || !window_focused;
        match cursor_shape {
            CursorShape::Hidden => {}
            _ if hollow => {
                let t = (1.0 * ctx.scale).max(1.0);
                cache.cursor.bordered(x, y, w, chh, 0.0, 0, t, cc);
            }
            CursorShape::Block => {
                cache.cursor.rect(x, y, w, chh, cc);
                if cell.c != ' ' && cell.c != '\t' && !cell.flags.contains(Flags::HIDDEN) {
                    let style = cell_style(cell.flags);
                    let inv = pack(default_bg, 255);
                    if !draw_box(&mut cache.cursor, cell.c, x, y, cw, chh, ctx.scale, inv)
                        && let Some(g) = cell_glyph(ts, cell, style)
                    {
                        cache.cursor.glyph(&g, x, y + ctx.baseline, inv);
                    }
                }
            }
            CursorShape::Beam => cache
                .cursor
                .rect(x, y, (2.0 * ctx.scale).round(), chh, cc),
            CursorShape::Underline => {
                let t = (2.0 * ctx.scale).round();
                cache.cursor.rect(x, y + chh - t, w, t, cc);
            }
            CursorShape::HollowBlock => {
                let t = (1.0 * ctx.scale).max(1.0);
                cache.cursor.bordered(x, y, w, chh, 0.0, 0, t, cc);
            }
        }
    }

    cache.key = Some(key);
    cache.block_cursor_row = block_cursor_row;
    cache.had_selection = selection.is_some();
    cache.full_dirty = false;
}

#[allow(clippy::too_many_arguments)]
fn build_row(
    layer: &mut Layer,
    ts: &mut TextSystem,
    term: &Term<Listener>,
    row: usize,
    display_offset: usize,
    selection: Option<SelectionRange>,
    default_bg: Rgb,
    ox: f32,
    oy: f32,
    ctx: &Ctx,
    block_cursor_col: Option<usize>,
) {
    layer.clear();
    let colors = term.colors();
    let cols = term.columns();
    let cw = ctx.cell_w;
    let chh = ctx.cell_h;
    let y = oy + row as f32 * chh;
    let line = Line(row as i32 - display_offset as i32);
    let grid_row = &term.grid()[line];

    let mut run: Option<(usize, usize, Rgb)> = None; // (col0, col1, color)
    let flush = |layer: &mut Layer, run: &mut Option<(usize, usize, Rgb)>| {
        if let Some((c0, c1, color)) = run.take() {
            layer.rect(
                ox + c0 as f32 * cw,
                y,
                (c1 - c0) as f32 * cw,
                chh,
                pack(color, 255),
            );
        }
    };

    struct Deco {
        x: f32,
        y: f32,
        w: f32,
        color: Rgba,
        strike: bool,
        double: bool,
    }
    let mut decos: Vec<Deco> = Vec::new();
    let mut fg_rects = Layer::default();

    for col in 0..cols {
        let cell = &grid_row[Column(col)];
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER)
            || cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let wide = cell.flags.contains(Flags::WIDE_CHAR);
        let span = if wide { 2 } else { 1 };

        let mut fg_c = cell.fg;
        if cell.flags.contains(Flags::DIM) {
            fg_c = dim_named(fg_c);
        }
        let mut fg = resolve(colors, ctx.palette, fg_c);
        let mut bg = resolve(colors, ctx.palette, cell.bg);
        if cell.flags.contains(Flags::DIM) && matches!(cell.fg, AColor::Spec(_)) {
            fg = Rgb {
                r: (fg.r as u16 * 2 / 3) as u8,
                g: (fg.g as u16 * 2 / 3) as u8,
                b: (fg.b as u16 * 2 / 3) as u8,
            };
        }
        if cell.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if cell.flags.contains(Flags::HIDDEN) {
            fg = bg;
        }
        let selected = selection.is_some_and(|s| s.contains(Point::new(line, Column(col))));
        if selected {
            bg = rgb_of(ctx.theme.selection);
        }

        // Fondo.
        if bg != default_bg {
            match &mut run {
                Some((_, c1, color)) if *c1 == col && *color == bg => *c1 = col + span,
                _ => {
                    flush(layer, &mut run);
                    run = Some((col, col + span, bg));
                }
            }
        } else {
            flush(layer, &mut run);
        }

        if block_cursor_col == Some(col) {
            continue;
        }

        let x = ox + col as f32 * cw;
        let style = cell_style(cell.flags);
        let c = cell.c;
        if c != ' ' && c != '\t' && !cell.flags.contains(Flags::HIDDEN) {
            let color = pack(fg, 255);
            if !draw_box(&mut fg_rects, c, x, y, cw, chh, ctx.scale, color)
                && let Some(g) = cell_glyph(ts, cell, style)
            {
                layer.glyph(&g, x, y + ctx.baseline, color);
            }
        }

        if cell.flags.intersects(Flags::ALL_UNDERLINES) {
            let ucolor = cell
                .underline_color()
                .map_or(fg, |c| resolve(colors, ctx.palette, c));
            decos.push(Deco {
                x,
                y: y + ctx.underline_pos,
                w: cw * span as f32,
                color: pack(ucolor, 255),
                strike: false,
                double: cell.flags.contains(Flags::DOUBLE_UNDERLINE),
            });
        }
        if cell.flags.contains(Flags::STRIKEOUT) {
            decos.push(Deco {
                x,
                y: y + (chh / 2.0).round(),
                w: cw * span as f32,
                color: pack(fg, 255),
                strike: true,
                double: false,
            });
        }
    }
    flush(layer, &mut run);
    // Primer plano procedural (cajas/bloques) siempre sobre los fondos de la fila.
    layer.rects.extend_from_slice(&fg_rects.rects);

    for d in decos {
        let th = ctx.underline_th;
        layer.rect(d.x, d.y, d.w, th, d.color);
        if d.double && !d.strike {
            layer.rect(d.x, d.y + th * 2.0, d.w, th, d.color);
        }
    }
}

fn rgb_of(c: Color) -> Rgb {
    let f = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    Rgb {
        r: f(c.r),
        g: f(c.g),
        b: f(c.b),
    }
}

/// Dibujo procedural de líneas de caja y bloques: sin huecos entre líneas
/// aunque haya interlineado extra. Devuelve `false` si `c` no aplica.
#[allow(clippy::too_many_arguments)]
pub fn draw_box(
    layer: &mut Layer,
    c: char,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    color: Rgba,
) -> bool {
    let cp = c as u32;
    if !(0x2500..=0x259F).contains(&cp) {
        return false;
    }
    let light = (1.0 * scale).round().max(1.0);
    let heavy = (light * 2.0).round();
    let cx = (x + (w - light) / 2.0).round();
    let cy = (y + (h - light) / 2.0).round();
    let cxh = (x + (w - heavy) / 2.0).round();
    let cyh = (y + (h - heavy) / 2.0).round();
    let right = x + w;
    let bottom = y + h;

    // (izquierda, derecha, arriba, abajo): 0 = nada, 1 = fina, 2 = gruesa, 3 = doble
    let segs: Option<(u8, u8, u8, u8)> = match c {
        '─' => Some((1, 1, 0, 0)),
        '━' => Some((2, 2, 0, 0)),
        '│' => Some((0, 0, 1, 1)),
        '┃' => Some((0, 0, 2, 2)),
        '┌' | '╭' => Some((0, 1, 0, 1)),
        '┐' | '╮' => Some((1, 0, 0, 1)),
        '└' | '╰' => Some((0, 1, 1, 0)),
        '┘' | '╯' => Some((1, 0, 1, 0)),
        '┏' => Some((0, 2, 0, 2)),
        '┓' => Some((2, 0, 0, 2)),
        '┗' => Some((0, 2, 2, 0)),
        '┛' => Some((2, 0, 2, 0)),
        '├' => Some((0, 1, 1, 1)),
        '┤' => Some((1, 0, 1, 1)),
        '┬' => Some((1, 1, 0, 1)),
        '┴' => Some((1, 1, 1, 0)),
        '┼' => Some((1, 1, 1, 1)),
        '┣' => Some((0, 2, 2, 2)),
        '┫' => Some((2, 0, 2, 2)),
        '┳' => Some((2, 2, 0, 2)),
        '┻' => Some((2, 2, 2, 0)),
        '╋' => Some((2, 2, 2, 2)),
        '╴' => Some((1, 0, 0, 0)),
        '╶' => Some((0, 1, 0, 0)),
        '╵' => Some((0, 0, 1, 0)),
        '╷' => Some((0, 0, 0, 1)),
        '═' => Some((3, 3, 0, 0)),
        '║' => Some((0, 0, 3, 3)),
        '╔' => Some((0, 3, 0, 3)),
        '╗' => Some((3, 0, 0, 3)),
        '╚' => Some((0, 3, 3, 0)),
        '╝' => Some((3, 0, 3, 0)),
        '╠' => Some((0, 3, 3, 3)),
        '╣' => Some((3, 0, 3, 3)),
        '╦' => Some((3, 3, 0, 3)),
        '╩' => Some((3, 3, 3, 0)),
        '╬' => Some((3, 3, 3, 3)),
        _ => None,
    };
    if let Some((l, r, u, d)) = segs {
        if matches!(c, '╭' | '╮' | '╰' | '╯') {
            // Cuarto de arco real: borde SDF de un rect redondeado recortado a la celda.
            let t = light;
            let (qx0, qx1) = if matches!(c, '╭' | '╰') {
                (cx, right)
            } else {
                (x, cx + t)
            };
            let (qy0, qy1) = if matches!(c, '╭' | '╮') {
                (cy, bottom)
            } else {
                (y, cy + t)
            };
            let sw = 2.0 * (qx1 - qx0);
            let sh = 2.0 * (qy1 - qy0);
            let sx = if matches!(c, '╭' | '╰') {
                qx0
            } else {
                qx1 - sw
            };
            let sy = if matches!(c, '╭' | '╮') {
                qy0
            } else {
                qy1 - sh
            };
            let radius = (sw.min(sh) / 2.0).min(w.max(h));
            layer.clipped_border(
                [qx0, qy0, qx1 - qx0, qy1 - qy0],
                [sx, sy, sw, sh],
                radius,
                t,
                color,
            );
            return true;
        }
        let seg = |layer: &mut Layer, kind: u8, horiz: bool, from: f32, to: f32| {
            if kind == 0 || to <= from {
                return;
            }
            match (kind, horiz) {
                (1, true) => layer.rect(from, cy, to - from, light, color),
                (2, true) => layer.rect(from, cyh, to - from, heavy, color),
                (1, false) => layer.rect(cx, from, light, to - from, color),
                (2, false) => layer.rect(cxh, from, heavy, to - from, color),
                (_, true) => {
                    layer.rect(from, cy - light, to - from, light, color);
                    layer.rect(from, cy + light, to - from, light, color);
                }
                (_, false) => {
                    layer.rect(cx - light, from, light, to - from, color);
                    layer.rect(cx + light, from, light, to - from, color);
                }
            }
        };
        let vmax = cx + heavy.max(light * 2.0);
        let hmax = cy + heavy.max(light * 2.0);
        let vmin = (cx - light).min(cxh);
        let hmin = (cy - light).min(cyh);
        seg(
            layer,
            l,
            true,
            x,
            if u > 0 || d > 0 { vmax } else { cx + light },
        );
        seg(
            layer,
            r,
            true,
            if u > 0 || d > 0 { vmin } else { cx },
            right,
        );
        seg(
            layer,
            u,
            false,
            y,
            if l > 0 || r > 0 { hmax } else { cy + light },
        );
        seg(
            layer,
            d,
            false,
            if l > 0 || r > 0 { hmin } else { cy },
            bottom,
        );
        return true;
    }

    let alpha = |a: f32| (color & 0x00ff_ffff) | (((((color >> 24) as f32) * a) as u32) << 24);
    match c {
        '█' => layer.rect(x, y, w, h, color),
        '▀' => layer.rect(x, y, w, (h / 2.0).round(), color),
        '▄' => {
            let hh = (h / 2.0).round();
            layer.rect(x, bottom - hh, w, hh, color)
        }
        '▌' => layer.rect(x, y, (w / 2.0).round(), h, color),
        '▐' => {
            let hw = (w / 2.0).round();
            layer.rect(right - hw, y, hw, h, color)
        }
        '░' => layer.rect(x, y, w, h, alpha(0.25)),
        '▒' => layer.rect(x, y, w, h, alpha(0.5)),
        '▓' => layer.rect(x, y, w, h, alpha(0.75)),
        '▁'..='▇' => {
            let n = (cp - 0x2580) as f32; // ▁ = 1/8 … ▇ = 7/8
            let hh = (h * n / 8.0).round();
            layer.rect(x, bottom - hh, w, hh, color)
        }
        '▉'..='▏' => {
            let n = (0x2590 - cp) as f32; // ▉ = 7/8 … ▏ = 1/8
            layer.rect(x, y, (w * n / 8.0).round(), h, color)
        }
        '▔' => layer.rect(x, y, w, (h / 8.0).round().max(1.0), color),
        '▕' => {
            let ww = (w / 8.0).round().max(1.0);
            layer.rect(right - ww, y, ww, h, color)
        }
        // Cuadrantes (U+2596–U+259F): los usa, p. ej., el logo de Claude Code.
        '▖'..='▟' => {
            // Bits: 1 = arriba-izq, 2 = arriba-der, 4 = abajo-izq, 8 = abajo-der.
            let bits: u8 = match c {
                '▖' => 4,
                '▗' => 8,
                '▘' => 1,
                '▙' => 1 | 4 | 8,
                '▚' => 1 | 8,
                '▛' => 1 | 2 | 4,
                '▜' => 1 | 2 | 8,
                '▝' => 2,
                '▞' => 2 | 4,
                _ => 2 | 4 | 8, // ▟
            };
            let mx = x + (w / 2.0).round();
            let my = y + (h / 2.0).round();
            if bits & 1 != 0 {
                layer.rect(x, y, mx - x, my - y, color);
            }
            if bits & 2 != 0 {
                layer.rect(mx, y, right - mx, my - y, color);
            }
            if bits & 4 != 0 {
                layer.rect(x, my, mx - x, bottom - my, color);
            }
            if bits & 8 != 0 {
                layer.rect(mx, my, right - mx, bottom - my, color);
            }
        }
        _ => return false,
    }
    true
}
