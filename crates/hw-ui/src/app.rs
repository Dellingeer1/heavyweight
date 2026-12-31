//! Ciclo de eventos de la ventana y del frame: despacho de eventos de
//! winit, redibujo, toasts y cierre de la app.

use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::event::WindowSize;
use hw_core::ipc::Response;
use hw_core::verify::waiting_message;
use hw_core::{AgentStatus, Rect};
use hw_render::{FontConfig, Renderer};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{Ime, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::keyboard::ModifiersState;
use winit::platform::macos::WindowAttributesExtMacOS;
use winit::window::{Window, WindowId};

use crate::mouse::Press;
use crate::update::AutoCheckTrigger;
use crate::verify::phase_progress;
use crate::{App, Toast, UserEvent, macos, menu, option_as_alt};

const EXIT_WAIT: Duration = Duration::from_secs(1);

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Heavyweight")
            .with_inner_size(LogicalSize::new(1280.0, 820.0))
            .with_min_inner_size(LogicalSize::new(640.0, 400.0))
            .with_titlebar_transparent(true)
            .with_fullsize_content_view(true)
            .with_title_hidden(true)
            .with_option_as_alt(option_as_alt(self.config.option_as_alt));
        log::debug!("resumed en {:?}", self.startup.elapsed());
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                log::error!("no se pudo crear la ventana: {e}");
                el.exit();
                return;
            }
        };
        window.set_ime_allowed(true);
        self.scale = window.scale_factor() as f32;
        let size = window.inner_size();
        self.size = (size.width.max(1), size.height.max(1));
        let ns_view = match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::AppKit(h)) => h.ns_view,
            _ => {
                log::error!("handle de ventana no soportado");
                el.exit();
                return;
            }
        };
        let fonts = self.font_config();
        log::debug!("ventana creada en {:?}", self.startup.elapsed());
        match unsafe { Renderer::new(ns_view, self.size.0, self.size.1, fonts) } {
            Ok(r) => self.renderer = Some(r),
            Err(e) => {
                log::error!("render: {e}");
                el.exit();
                return;
            }
        }
        log::debug!("renderer listo en {:?}", self.startup.elapsed());
        self.menu = Some(menu::build(&self.keymap));
        let proxy = self.event_proxy.clone();
        macos::observe_screens(move |asleep| {
            let _ = proxy.send_event(UserEvent::ScreensAsleep(asleep));
        });
        self.window = Some(window.clone());
        if !self.pending_open.is_empty() {
            let paths = std::mem::take(&mut self.pending_open);
            self.open_folders(paths);
        }
        self.prune_task_list();
        self.record_place();
        self.refresh_git_on_view_change();
        self.refresh_pr_states();
        log::info!("ventana lista en {:?}", self.startup.elapsed());
        self.sync_pending_restart_on_startup();
        self.maybe_auto_check_updates(AutoCheckTrigger::Startup);
        window.request_redraw();
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Reactor => {
                self.stats.reactor_events += 1;
                self.drain_reactor();
                if let Some(error) = self.reactor_error.take() {
                    self.reactor_died(el, &error);
                    return;
                }
                self.run_pending_input(el);
            }
            UserEvent::Menu(id) => {
                self.stats.menu_events += 1;
                if let Some(a) = self.menu.as_ref().and_then(|m| m.actions.get(&id).copied()) {
                    self.action(a, el);
                }
            }
            UserEvent::QuitConfirm(confirmed) => {
                self.confirming_quit = false;
                self.modifiers = ModifiersState::empty();
                if confirmed {
                    self.force_quit(el);
                } else {
                    self.pending_restart_app = None;
                }
            }
            UserEvent::UpdateInstallConfirm(choice) => {
                self.handle_update_install_choice(choice);
            }
            UserEvent::FatalAck => el.exit(),
            UserEvent::ScreensAsleep(asleep) => {
                log::debug!(
                    "pantallas {}",
                    if asleep { "apagadas" } else { "encendidas" }
                );
                self.screens_asleep = asleep;
                if asleep {
                    self.input_probe = None;
                } else if !self.occluded {
                    self.invalidate_all();
                }
            }
            UserEvent::OpenFolders(paths) => self.open_folders(paths),
        }
        self.maybe_redraw();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.quit(el),
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::Resized(size) => {
                self.size = (size.width.max(1), size.height.max(1));
                let scale = self.scale;
                if let Some(r) = &mut self.renderer {
                    r.resize(self.size.0, self.size.1, scale);
                }
                self.invalidate_all();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = scale_factor as f32;
                let size = self
                    .window
                    .as_ref()
                    .map(|w| w.inner_size())
                    .unwrap_or(PhysicalSize::new(1, 1));
                self.size = (size.width.max(1), size.height.max(1));
                let scale = self.scale;
                if let Some(r) = &mut self.renderer {
                    r.resize(self.size.0, self.size.1, scale);
                }
                self.invalidate_all();
            }
            WindowEvent::Focused(f) => {
                self.window_focused = f;
                if f {
                    self.check_config_changed();
                    self.check_projects_changed();
                    self.mark_seen_visible();
                    self.refresh_review();
                    self.refresh_tree();
                    self.refresh_pr_states();
                    self.refresh_git();
                    self.refresh_active_diagnosis();
                    self.refresh_open_task_tree();
                    self.maybe_auto_check_updates(AutoCheckTrigger::Focus);
                } else {
                    // Al irse a otra app con ⌘ apretado puede no llegar el
                    // ModifiersChanged que lo suelta.
                    self.link_hover = None;
                    if self.tab_edit.is_some() {
                        self.commit_tab_edit();
                    }
                    if matches!(self.press, Some(Press::WorkspaceDrag { .. })) {
                        self.press = None;
                        self.needs_redraw = true;
                    }
                }
                self.invalidate_visible();
                self.send_focus_report(f);
            }
            WindowEvent::Occluded(o) => {
                self.occluded = o;
                if o {
                    // Sin frames no hay latencia que medir.
                    self.input_probe = None;
                } else if !self.screens_asleep {
                    self.invalidate_all();
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                self.update_link_hover();
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => self.key(event, el),
            WindowEvent::Ime(ime)
                if self.settings.as_ref().is_none_or(|m| m.edit.is_some())
                    && !self.keyboard_captured() =>
            {
                match ime {
                    Ime::Preedit(text, _) => {
                        if self.settings.is_none()
                            && self
                                .task_modal
                                .as_ref()
                                .is_none_or(|m| m.focus_accepts_text())
                        {
                            self.preedit = (!text.is_empty()).then_some(text);
                            self.needs_redraw = true;
                        }
                    }
                    Ime::Commit(text) => {
                        self.preedit = None;
                        if self.text_field_active() {
                            self.text_field_insert(&text);
                        } else if let Some(p) = self.session.focused_pane() {
                            self.scroll_to_bottom(p);
                            self.write_input(p, text.into_bytes());
                        }
                        self.needs_redraw = true;
                    }
                    _ => {}
                }
            }
            WindowEvent::CursorMoved { position, .. } => self.mouse_moved(position),
            WindowEvent::CursorLeft { .. } => {
                if self.press.is_none() {
                    self.mouse = (-1.0, -1.0);
                }
                if self.hover.take().is_some() {
                    self.needs_redraw = true;
                }
            }
            WindowEvent::MouseInput { state, button, .. } => self.mouse_input(state, button, el),
            WindowEvent::MouseWheel { delta, .. } => self.wheel(delta),
            WindowEvent::DroppedFile(path)
                if self.settings.is_none()
                    && self.task_modal.is_none()
                    && self.picker.is_none() =>
            {
                if let Some(p) = self.session.focused_pane() {
                    let s = shell_quote(&path.display().to_string());
                    self.reactor.write(p, format!("{s} ").into_bytes());
                }
            }
            _ => {}
        }
        self.maybe_redraw();
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        if !self.reactor.shutdown_and_wait(EXIT_WAIT) {
            log::warn!("el reactor no terminó a tiempo al salir");
        }
        self.remove_review_copies_on_exit();
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        let mut next: Option<Instant> = None;
        let mut at = |t: Instant| next = Some(next.map_or(t, |n: Instant| n.min(t)));

        if self.animating() {
            self.needs_redraw = true;
            at(now + Duration::from_millis(16));
        } else if self.sidebar_anim.is_some() {
            self.sidebar_anim = None;
            self.invalidate_all();
        }
        if let Some(t) = self.project_refresh_at {
            if t <= now {
                self.refresh_projects();
            } else {
                at(t);
            }
        }
        if let Some(t) = self.save_at {
            if t <= now {
                self.save_session();
            } else {
                at(t);
            }
        }
        if let Some(t) = self.tick_select_scroll(now) {
            at(t);
        }
        if let Some(toast) = &self.toast {
            if toast.until <= now {
                self.toast = None;
                self.needs_redraw = true;
            } else {
                at(toast.until);
            }
        }
        if let Some(until) = self.close_guard.task_deadline() {
            if until <= now {
                self.needs_redraw = true;
            } else {
                at(until);
            }
        }
        self.close_guard.expire(now);
        for (client, task_id) in self.verify_gate.expired(now) {
            let progress = phase_progress(self.verify.runs.phase(task_id).as_ref());
            self.reactor
                .ipc_reply(client, Response::error(waiting_message(&progress)));
        }
        if let Some(deadline) = self.verify_gate.next_deadline() {
            at(deadline);
        }
        // Spinner y tiempos del panel: solo si hay agentes trabajando y la ventana se ve.
        if !self.hidden() && self.config.animations && !self.session.sidebar_collapsed {
            let any_working = self.panes.values().any(|p| {
                p.agent
                    .as_ref()
                    .is_some_and(|a| a.status() == AgentStatus::Working)
            });
            if any_working {
                let ms = 250 - (now.duration_since(self.started).as_millis() % 250) as u64;
                let tick = now + Duration::from_millis(ms.max(1));
                if self.last_tick.is_none_or(|t| t <= now) {
                    self.needs_redraw = true;
                    self.last_tick = Some(tick);
                }
                at(tick);
            }
        }
        self.maybe_redraw();
        el.set_control_flow(match next {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }
}

fn shell_quote(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

impl App {
    pub(crate) fn font_config(&self) -> FontConfig {
        FontConfig {
            family: self.config.font_family.clone(),
            size: self.config.font_size,
            ui_size: self.config.ui_font_size,
            line_height: self.config.line_height,
            scale: self.scale,
        }
    }

    /// La ventana no se ve: está tapada o minimizada, o las pantallas están
    /// apagadas. No se dibuja ni se anima.
    pub(crate) fn hidden(&self) -> bool {
        self.occluded || self.screens_asleep
    }

    /// Activa la app, desminimiza la ventana si hacía falta y la trae al frente.
    pub(crate) fn raise_window(&self) {
        macos::activate_app();
        if let Some(w) = &self.window {
            w.set_minimized(false);
            w.focus_window();
        }
    }

    /// Abre una o más carpetas en la sesión (vía servicio de Finder o IPC) y
    /// trae la ventana al frente. Si llega antes de `resumed`, las guarda para
    /// aplicarlas apenas se cree la ventana.
    pub(crate) fn open_folders(&mut self, paths: Vec<std::path::PathBuf>) {
        if self.window.is_none() {
            self.pending_open.extend(paths);
            return;
        }
        self.sync_pane_cwds();
        let mut opened = false;
        for raw in paths {
            let path = std::fs::canonicalize(&raw).unwrap_or(raw);
            if !path.is_dir() {
                log::warn!("se ignora ruta que no es carpeta: {}", path.display());
                continue;
            }
            self.session.open_folder(path);
            opened = true;
        }
        if opened {
            self.after_layout_change();
            self.raise_window();
        }
    }

    fn maybe_redraw(&mut self) {
        if self.needs_redraw
            && !self.hidden()
            && let Some(w) = &self.window
        {
            w.request_redraw();
        }
    }

    pub(crate) fn invalidate_all(&mut self) {
        for p in self.panes.values_mut() {
            p.cache.invalidate();
            p.dirty = true;
        }
        self.needs_redraw = true;
    }

    fn invalidate_visible(&mut self) {
        for (p, _) in self.visible_panes() {
            if let Some(pu) = self.panes.get_mut(&p) {
                pu.dirty = true;
            }
        }
        self.needs_redraw = true;
    }

    fn redraw(&mut self) {
        self.needs_redraw = false;
        if self.hidden() || self.renderer.is_none() {
            return;
        }
        let t0 = Instant::now();
        let generation = self.renderer.as_ref().map(|r| r.text.generation());
        let mut scene = self.build_scene();
        if self.renderer.as_ref().map(|r| r.text.generation()) != generation {
            // Un atlas se vació a mitad del frame: lo armado antes apunta al viejo.
            scene = self.build_scene();
        }
        let t1 = Instant::now();
        let bg = self.theme.window_bg;
        if let Some(r) = &mut self.renderer {
            r.render(&scene, [bg.r, bg.g, bg.b, 1.0]);
        }
        let build_us = t1.duration_since(t0).as_micros() as u64;
        let render_us = t1.elapsed().as_micros() as u64;
        let instances = scene
            .layers
            .iter()
            .map(|l| l.rects.len() + l.glyphs.len() + l.color_glyphs.len())
            .sum::<usize>() as u64;
        let st = &mut self.stats;
        st.record_frame(build_us, render_us, instances);
        if let Some(probe) = self.input_probe
            && probe.output_seen
        {
            self.input_probe = None;
            st.record_input_latency(probe.at.elapsed().as_micros() as u64);
        }
        if !self.first_frame_logged {
            self.first_frame_logged = true;
            log::info!("primer frame en {:?}", self.startup.elapsed());
        }
        self.update_ime_area();
    }

    fn update_ime_area(&mut self) {
        if let Some(caret) = self.picker.as_ref().and_then(|p| p.caret) {
            self.set_ime_area(caret.x, caret.y, caret.w, caret.h);
            return;
        }
        // Con la barra de búsqueda (y sin renombre de tab), la ventana de
        // candidatos va junto a su caret.
        if self.tab_edit.is_none()
            && let Some(caret) = self.find.as_ref().and_then(|b| b.caret)
        {
            self.set_ime_area(caret.x, caret.y, caret.w, caret.h);
            return;
        }
        if self.tab_edit.is_none()
            && let Some(caret) = self.search.as_ref().and_then(|search| search.caret)
        {
            self.set_ime_area(caret.x, caret.y, caret.w, caret.h);
            return;
        }
        let (Some(p), Some(r)) = (self.session.focused_pane(), &self.renderer) else {
            return;
        };
        let Some((_, island)) = self.visible_panes().into_iter().find(|(id, _)| *id == p) else {
            return;
        };
        let Some(pu) = self.panes.get(&p) else { return };
        let content = self.content_rect(island);
        let m = r.text.metrics;
        let (col, line) = pu.cache.cursor_cell.unwrap_or_else(|| {
            let cur = pu.handle.term.lock().grid().cursor.point;
            (cur.column.0, cur.line.0.max(0) as usize)
        });
        let x = content.x + col as f32 * m.width;
        let y = content.y + line as f32 * m.height;
        self.set_ime_area(x, y, m.width, m.height);
    }

    fn set_ime_area(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let key = (
            x.round() as i32,
            y.round() as i32,
            w.round() as i32,
            h.round() as i32,
        );
        if self.last_ime_area == Some(key) {
            return;
        }
        self.last_ime_area = Some(key);
        if let Some(win) = &self.window {
            win.set_ime_cursor_area(
                PhysicalPosition::new(x as f64, y as f64),
                PhysicalSize::new(w as f64, h as f64),
            );
        }
    }

    pub(crate) fn cell_metrics(&self) -> (f32, f32) {
        self.renderer.as_ref().map_or((8.0, 16.0), |r| {
            (r.text.metrics.width, r.text.metrics.height)
        })
    }

    pub(crate) fn window_size_for(&self, content: Rect) -> WindowSize {
        let (cw, ch) = self.cell_metrics();
        let cols = (((content.w + 0.5) / cw).floor() as u16).max(2);
        let lines = (((content.h + 0.5) / ch).floor() as u16).max(1);
        WindowSize {
            num_lines: lines,
            num_cols: cols,
            cell_width: cw as u16,
            cell_height: ch as u16,
        }
    }

    pub(crate) fn toast(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        log::info!("aviso: {}", msg);
        self.toast = Some(Toast {
            msg,
            until: Instant::now() + Duration::from_millis(2500),
            accent: None,
        });
        self.needs_redraw = true;
    }

    pub(crate) fn toast_accent(
        &mut self,
        msg: impl Into<String>,
        accent: hw_core::theme::Color,
        duration: Duration,
    ) {
        let msg = msg.into();
        log::info!("aviso: {}", msg);
        self.toast = Some(Toast {
            msg,
            until: Instant::now() + duration,
            accent: Some(accent),
        });
        self.needs_redraw = true;
    }

    /// Devuelve `true` si hay algún agente de IA abierto (en cualquier estado)
    /// o algún proceso ejecutándose en primer plano en algún pane.
    fn has_active_work(&self) -> bool {
        self.panes
            .values()
            .any(|pu| pu.agent.is_some() || pu.handle.has_foreground_process())
    }

    pub(crate) fn quit(&mut self, el: &ActiveEventLoop) {
        if self.confirming_quit || self.confirming_update {
            return;
        }
        if self.config.confirm_quit
            && self.has_active_work()
            && let Some(w) = &self.window
            && let Ok(RawWindowHandle::AppKit(h)) = w.window_handle().map(|h| h.as_raw())
        {
            w.set_minimized(false);
            self.confirming_quit = true;
            self.modifiers = ModifiersState::empty();
            let proxy = self.event_proxy.clone();
            macos::confirm_quit(h.ns_view, move |confirmed| {
                let _ = proxy.send_event(UserEvent::QuitConfirm(confirmed));
            });
            return;
        }
        self.force_quit(el);
    }

    fn force_quit(&mut self, el: &ActiveEventLoop) {
        self.save_session();
        self.reactor.shutdown();
        macos::set_badge(None);
        if let Some(app_bundle) = self.pending_restart_app.take()
            && let Err(e) = crate::update::spawn_restart_helper(std::process::id(), &app_bundle)
        {
            log::warn!("reinicio automático: {e}");
        }
        el.exit();
    }

    /// Sin reactor no hay terminales ni IPC: se guarda la sesión, se avisa y se
    /// cierra. Al salir el proceso se cierran los PTY y los shells reciben SIGHUP.
    fn reactor_died(&mut self, el: &ActiveEventLoop, error: &str) {
        log::error!("Heavyweight se cierra porque el reactor se detuvo: {error}");
        self.save_session();
        macos::set_badge(None);
        // Evita que ⌘Q abra otro diálogo mientras se muestra el aviso.
        self.confirming_quit = true;
        if let Some(w) = &self.window
            && let Ok(RawWindowHandle::AppKit(h)) = w.window_handle().map(|h| h.as_raw())
        {
            w.set_minimized(false);
            let proxy = self.event_proxy.clone();
            macos::fatal_alert(h.ns_view, move || {
                let _ = proxy.send_event(UserEvent::FatalAck);
            });
            return;
        }
        el.exit();
    }
}
