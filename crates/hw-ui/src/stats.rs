//! Contadores de render y latencia de entrada para `vord stats`.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use hw_core::PaneId;
use serde_json::{Value, json};

use crate::App;

/// Contadores de render para `vord stats` (sin costo apreciable).
#[derive(Default)]
pub(crate) struct UiStats {
    frames: u64,
    build_us_total: u64,
    build_us_max: u64,
    render_us_total: u64,
    render_us_max: u64,
    instances_last: u64,
    pub(crate) reactor_events: u64,
    pub(crate) menu_events: u64,
    /// Espera máxima de la UI por el lock del `Term` al dibujar un pane.
    lock_wait_us_max: u64,
    /// Últimas muestras de latencia de entrada (µs) y total de muestras.
    input_latency: VecDeque<u32>,
    input_latency_count: u64,
    /// Pasadas de la barra de búsqueda: celdas y µs de la última, máximo y
    /// cantidad.
    find_cells_last: u64,
    find_us_last: u64,
    find_us_max: u64,
    find_passes: u64,
    picker_us_max: u64,
    tree_us_max: u64,
    search_us_max: u64,
}

/// Cuántas muestras de latencia de entrada se guardan para calcular percentiles.
const INPUT_LATENCY_SAMPLES: usize = 512;

/// Una entrada sin salida visible en este tiempo no se mide (p. ej. una tecla
/// que el programa no muestra).
pub(crate) const INPUT_PROBE_TTL: Duration = Duration::from_secs(1);

/// Medición en curso de la latencia de entrada: desde que se escribe en el pane
/// enfocado (teclado, IME o `vord send`) hasta el primer frame que muestra
/// salida nueva de ese pane.
#[derive(Clone, Copy)]
pub(crate) struct InputProbe {
    pub(crate) pane: PaneId,
    pub(crate) at: Instant,
    pub(crate) output_seen: bool,
}

impl UiStats {
    pub(crate) fn record_frame(&mut self, build_us: u64, render_us: u64, instances: u64) {
        self.frames += 1;
        self.build_us_total += build_us;
        self.build_us_max = self.build_us_max.max(build_us);
        self.render_us_total += render_us;
        self.render_us_max = self.render_us_max.max(render_us);
        self.instances_last = instances;
    }

    /// Una pasada de búsqueda: `cells` son las celdas que recorrió al contar
    /// (`None` si fue un paso de navegación sin recuento, que no cambia
    /// `find_cells_last`).
    pub(crate) fn record_find_pass(&mut self, cells: Option<u64>, us: u64) {
        if let Some(cells) = cells {
            self.find_cells_last = cells;
        }
        self.find_us_last = us;
        self.find_us_max = self.find_us_max.max(us);
        self.find_passes += 1;
    }

    pub(crate) fn record_picker(&mut self, us: u64) {
        self.picker_us_max = self.picker_us_max.max(us);
    }

    pub(crate) fn record_tree(&mut self, us: u64) {
        self.tree_us_max = self.tree_us_max.max(us);
    }

    pub(crate) fn record_search(&mut self, us: u64) {
        self.search_us_max = self.search_us_max.max(us);
    }

    pub(crate) fn record_lock_wait(&mut self, us: u64) {
        self.lock_wait_us_max = self.lock_wait_us_max.max(us);
    }

    pub(crate) fn record_input_latency(&mut self, us: u64) {
        if self.input_latency.len() == INPUT_LATENCY_SAMPLES {
            self.input_latency.pop_front();
        }
        self.input_latency.push_back(us.min(u32::MAX as u64) as u32);
        self.input_latency_count += 1;
    }

    /// (p50, p95, máx.) de las muestras guardadas, en µs.
    pub(crate) fn input_latency_summary(&self) -> (u32, u32, u32) {
        let mut v: Vec<u32> = self.input_latency.iter().copied().collect();
        if v.is_empty() {
            return (0, 0, 0);
        }
        v.sort_unstable();
        // Rango más cercano: el menor valor que cubre al menos el p % de las muestras.
        let pct = |p: usize| v[(v.len() * p).div_ceil(100).saturating_sub(1)];
        (pct(50), pct(95), v[v.len() - 1])
    }

    pub(crate) fn reset_maxima(&mut self) {
        self.build_us_max = 0;
        self.render_us_max = 0;
        self.lock_wait_us_max = 0;
        self.find_us_max = 0;
        self.picker_us_max = 0;
        self.tree_us_max = 0;
        self.search_us_max = 0;
        self.input_latency.clear();
    }
}

impl App {
    /// Respuesta de `vord stats`. Con `reset`, después de armarla pone en cero
    /// los máximos y las muestras de latencia.
    pub(crate) fn stats_json(&mut self, reset: bool) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        let st = &self.stats;
        m.insert("term_lock_wait_us_max".into(), json!(st.lock_wait_us_max));
        let (p50, p95, max) = st.input_latency_summary();
        m.insert(
            "input_latency_samples".into(),
            json!(st.input_latency_count),
        );
        m.insert("input_latency_window".into(), json!(st.input_latency.len()));
        m.insert("input_latency_us_p50".into(), json!(p50));
        m.insert("input_latency_us_p95".into(), json!(p95));
        m.insert("input_latency_us_max".into(), json!(max));
        m.insert(
            "uptime_ms".into(),
            json!(self.startup.elapsed().as_millis() as u64),
        );
        m.insert("frames".into(), json!(st.frames));
        m.insert("build_us_total".into(), json!(st.build_us_total));
        m.insert("build_us_max".into(), json!(st.build_us_max));
        m.insert("render_us_total".into(), json!(st.render_us_total));
        m.insert("render_us_max".into(), json!(st.render_us_max));
        m.insert("instances_last_frame".into(), json!(st.instances_last));
        m.insert("ui_reactor_events".into(), json!(st.reactor_events));
        m.insert("ui_menu_events".into(), json!(st.menu_events));
        m.insert("occluded".into(), json!(self.occluded));
        m.insert("screens_asleep".into(), json!(self.screens_asleep));
        m.insert("window_focused".into(), json!(self.window_focused));
        for (k, v) in self.reactor.stats() {
            m.insert(k.into(), json!(v));
        }
        if let Some(r) = &self.renderer {
            let (aw, ah, ch, glyphs, fonts) = r.text.atlas_stats();
            m.insert("atlas_mono_w".into(), json!(aw));
            m.insert("atlas_mono_h".into(), json!(ah));
            m.insert("atlas_color_h".into(), json!(ch));
            m.insert("glyphs_cached".into(), json!(glyphs));
            m.insert("fonts_loaded".into(), json!(fonts));
            m.insert("atlas_resets".into(), json!(r.text.atlas_resets()));
            let mt = r.text.metrics;
            m.insert("cell_w".into(), json!(mt.width));
            m.insert("cell_h".into(), json!(mt.height));
        }
        let (mut lines, mut cells) = (0u64, 0u64);
        for pu in self.panes.values() {
            let term = pu.handle.term.lock();
            let g = term.grid();
            lines += g.total_lines() as u64;
            cells += (g.total_lines() * g.columns()) as u64;
        }
        m.insert("panes_model".into(), json!(self.session.all_panes().len()));
        m.insert("panes_spawned".into(), json!(self.panes.len()));
        m.insert("workspaces".into(), json!(self.session.workspaces.len()));
        m.insert("grid_lines_total".into(), json!(lines));
        m.insert("grid_cells_total".into(), json!(cells));
        let bar = self.find.as_ref();
        m.insert("find_open".into(), json!(bar.is_some()));
        m.insert(
            "find_state".into(),
            json!(bar.map_or("closed", |b| b.state.as_str())),
        );
        m.insert(
            "find_query".into(),
            json!(bar.map_or("", |b| b.line.text())),
        );
        m.insert("find_regex".into(), json!(bar.is_some_and(|b| b.regex)));
        m.insert("find_index".into(), json!(bar.and_then(|b| b.index)));
        m.insert("find_total".into(), json!(bar.map_or(0, |b| b.total)));
        m.insert("find_exact".into(), json!(bar.is_some_and(|b| b.exact)));
        m.insert("find_spans".into(), json!(bar.map_or(0, |b| b.spans.len())));
        // Hay coincidencia actual (se pierde si la salida no deja seguirla).
        m.insert(
            "find_current".into(),
            json!(bar.is_some_and(|b| b.focus.is_some())),
        );
        m.insert("find_cells_last".into(), json!(self.stats.find_cells_last));
        m.insert("find_us_last".into(), json!(self.stats.find_us_last));
        m.insert("find_us_max".into(), json!(self.stats.find_us_max));
        m.insert("find_passes".into(), json!(self.stats.find_passes));
        m.insert("picker_us_max".into(), json!(self.stats.picker_us_max));
        m.insert("tree_us_max".into(), json!(self.stats.tree_us_max));
        m.insert("search_us_max".into(), json!(self.stats.search_us_max));
        m.insert(
            "focused_display_offset".into(),
            json!(
                self.session
                    .focused_pane()
                    .and_then(|p| self.panes.get(&p))
                    .map_or(0, |pu| pu.handle.term.lock().grid().display_offset())
            ),
        );
        m.insert(
            "agents".into(),
            json!(self.panes.values().filter(|p| p.agent.is_some()).count()),
        );
        if reset {
            self.stats.reset_maxima();
            self.reactor.reset_maxima();
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_latency_percentiles_window_and_reset() {
        let mut st = UiStats::default();
        assert_eq!(st.input_latency_summary(), (0, 0, 0));
        for us in 1..=100 {
            st.record_input_latency(us);
        }
        assert_eq!(st.input_latency_summary(), (50, 95, 100));
        // La ventana se limita a las últimas muestras; el total sigue contando.
        for _ in 0..INPUT_LATENCY_SAMPLES {
            st.record_input_latency(7);
        }
        assert_eq!(st.input_latency.len(), INPUT_LATENCY_SAMPLES);
        assert_eq!(st.input_latency_summary(), (7, 7, 7));
        assert_eq!(st.input_latency_count, 100 + INPUT_LATENCY_SAMPLES as u64);
        st.build_us_max = 9;
        st.lock_wait_us_max = 3;
        st.record_picker(15);
        st.record_picker(4);
        assert_eq!(st.picker_us_max, 15);
        st.record_tree(21);
        st.record_tree(6);
        assert_eq!(st.tree_us_max, 21);
        st.record_search(33);
        st.record_search(8);
        assert_eq!(st.search_us_max, 33);
        st.reset_maxima();
        assert_eq!(st.input_latency_summary(), (0, 0, 0));
        assert_eq!(
            (
                st.build_us_max,
                st.lock_wait_us_max,
                st.picker_us_max,
                st.tree_us_max,
                st.search_us_max
            ),
            (0, 0, 0, 0, 0)
        );
        assert_eq!(st.input_latency_count, 100 + INPUT_LATENCY_SAMPLES as u64);
    }
}
