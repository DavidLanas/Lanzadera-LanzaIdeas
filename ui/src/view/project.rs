use super::*;

impl SessionView {
    pub(super) fn config_dir() -> Option<std::path::PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config"))
            })?;
        Some(base.join("lanzadera"))
    }

    pub fn load_recent_projects() -> Vec<String> {
        let Some(dir) = Self::config_dir() else {
            return Vec::new();
        };
        std::fs::read_to_string(dir.join("recent.txt"))
            .ok()
            .map(|s| {
                s.lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .take(10)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn push_recent(&mut self, path: &str) {
        self.recent_projects.retain(|p| p != path);
        self.recent_projects.insert(0, path.to_string());
        self.recent_projects.truncate(10);
        if let Some(dir) = Self::config_dir() {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join("recent.txt"), self.recent_projects.join("\n"));
        }
    }

    pub fn project_name(&self) -> String {
        std::path::Path::new(&self.project_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("sin título")
            .to_string()
    }

    /// Guardar en dos tiempos: primero se pide al hilo principal el estado de los plugins
    /// (es quien los posee) y, cuando está listo, `project_tick` escribe el archivo.
    pub(super) fn project_save(&mut self, _shared: &SessionShared) {
        lanzadera_engine::state_ctl::request_capture();
        self.save_pending = true;
        if let Some(c) = &self.ctx_cache {
            c.request_repaint();
        }
    }

    /// Escritura real del proyecto. Devuelve true si se guardó bien.
    pub(super) fn project_save_now(&mut self, shared: &SessionShared) -> bool {
        self.sync_window_layout_to_state(shared);
        let path = self.project_path.clone();
        match shared.save_to_file(&path) {
            Ok(()) => {
                self.push_recent(&path);
                self.force_dirty = false;
                self.dirty = false;
                self.baseline_at = None;
                self.saved_fp = Some(shared.project_fingerprint());
                Self::clear_autosave();
                self.msg = format!("Guardado {}", path);
                true
            }
            Err(e) => {
                self.msg = format!("⚠ No se pudo guardar: {}", e);
                false
            }
        }
    }

    pub(super) fn write_autosave(&mut self, shared: &SessionShared) {
        self.sync_window_layout_to_state(shared);
        if let Some((a, o)) = Self::autosave_paths() {
            if let Some(dir) = a.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if shared.autosave_to_file(&a.to_string_lossy()).is_ok() {
                let _ = std::fs::write(&o, &self.project_path);
            }
        }
    }

    pub fn project_open(&mut self, shared: &SessionShared, path: String) {
        self.project_open_inner(shared, path, false);
    }

    /// Pantalla de bienvenida: proyecto nuevo con la disposición de fábrica.
    pub fn welcome_new(&mut self, shared: &SessionShared) {
        self.project_new(shared);
    }

    /// Pantalla de bienvenida: diálogo «Abrir…».
    pub fn welcome_open_dialog(&mut self, shared: &SessionShared) {
        self.request_action(shared, PendingAction::Open);
    }

    /// Pantalla de bienvenida: parte de una plantilla. Se carga como un proyecto cualquiera pero
    /// queda «sin título» (no se añade a recientes y Guardar pide un nombre nuevo).
    pub fn welcome_open_template(&mut self, shared: &SessionShared, path: String) {
        self.project_open_inner(shared, path, true);
    }

    fn project_open_inner(&mut self, shared: &SessionShared, path: String, as_template: bool) {
        self.msg = match shared.load_from_file(&path) {
            Ok(()) => {
                if as_template {
                    self.project_path = "sin_titulo.lanzadera".into();
                } else {
                    self.project_path = path.clone();
                    self.push_recent(&path);
                }
                self.window_layout_apply_frames = 3;
                self.apply_window_layout_from_state(shared);
                let groove_msg = self.apply_groove_samples_root_from_state(shared);
                // Reinicia el audio para cargar los plugins (instrumento, Note FX, FX) del proyecto.
                lanzadera_engine::state_ctl::skip_capture_on_next_restart();
                shared
                    .audio_restart
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                self.reset_dirty_baseline();
                let what = if as_template { "Plantilla" } else { "Abierto" };
                if groove_msg.is_empty() {
                    format!("{} {}", what, path)
                } else {
                    format!("{} {} — {}", what, path, groove_msg)
                }
            }
            Err(e) => format!("⚠ No se pudo abrir: {}", e),
        };
    }

    pub(super) fn project_new(&mut self, shared: &SessionShared) {
        shared.new_project();
        if let Some(tpl) = lanzadera_core::config::get().window_layout_template {
            shared.edit(|st| st.window_layout = tpl);
        }
        self.window_layout_apply_frames = 3;
        self.apply_window_layout_from_state(shared);
        lanzadera_engine::state_ctl::skip_capture_on_next_restart();
        shared
            .audio_restart
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.project_path = "sin_titulo.lanzadera".into();
        self.reset_dirty_baseline();
        self.msg = "Proyecto nuevo".into();
    }

    // ── Fase 2: cambios sin guardar, confirmaciones, autoguardado ──────────
    pub(super) fn autosave_paths() -> Option<(std::path::PathBuf, std::path::PathBuf)> {
        let dir = Self::config_dir()?.join("autosave");
        Some((dir.join("autosave.lanzadera"), dir.join("autosave.origin")))
    }

    /// Restaura la ruta de samples de Groove Machine guardada en el proyecto.
    /// Auto-cambia + avisa (historial se guarda en la config de Groove).
    pub fn apply_groove_samples_root_from_state(&mut self, shared: &SessionShared) -> String {
        let root = shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .groove_samples_root
            .clone();
        let root = root.trim().to_string();
        let lib = lanzadera_engine::caja_drums::library_state::shared();
        let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
        let current = if !g.root.is_empty() {
            g.root.clone()
        } else {
            g.root_request.clone()
        };

        if root.is_empty() {
            return "Proyecto sin ruta de samples Groove guardada (se mantiene la carpeta actual).".into();
        }

        if !std::path::Path::new(&root).is_dir() {
            g.push_recent_root(&root);
            g.save();
            return format!(
                "Ruta de samples del proyecto no existe: {} (se mantiene la carpeta actual).",
                root
            );
        }

        if current == root {
            g.push_recent_root(&root);
            g.save();
            return String::new();
        }

        g.set_root(&root);
        g.request_rescan();
        format!("Samples Groove: cambiados a la ruta del proyecto: {}", root)
    }

    /// Aplica el layout guardado en el proyecto. La visibilidad manda el
    /// proyecto; la geometría que falte (proyectos antiguos sin pos/tamaño)
    /// cae en la disposición por defecto de `WindowLayoutState`.
    pub fn apply_window_layout_from_state(&mut self, shared: &SessionShared) {
        let wl = {
            shared
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .window_layout
                .clone()
        };
        let def = lanzadera_core::session::WindowLayoutState::default();
        self.windows.clip_launch_visible = wl.clip_launch;
        self.windows.groove_machine_visible = wl.groove_machine;
        self.windows.inspector_visible = wl.inspector;
        self.windows.browser_visible = wl.browser;
        self.windows.mixer_visible = wl.mixer;
        let pos =
            |p: Option<[f32; 2]>, d: Option<[f32; 2]>| p.or(d).map(|p| egui::pos2(p[0], p[1]));
        let size =
            |s: Option<[f32; 2]>, d: Option<[f32; 2]>| s.or(d).map(|s| egui::vec2(s[0], s[1]));
        self.windows.clip_launch_pos = pos(wl.clip_launch_pos, def.clip_launch_pos);
        self.windows.groove_pos = pos(wl.groove_pos, def.groove_pos);
        self.windows.inspector_pos = pos(wl.inspector_pos, def.inspector_pos);
        self.windows.browser_pos = pos(wl.browser_pos, def.browser_pos);
        self.windows.mixer_pos = pos(wl.mixer_pos, def.mixer_pos);
        self.windows.clip_launch_size = size(wl.clip_launch_size, def.clip_launch_size);
        self.windows.groove_size = size(wl.groove_size, def.groove_size);
        self.windows.inspector_size = size(wl.inspector_size, def.inspector_size);
        self.windows.browser_size = size(wl.browser_size, def.browser_size);
        self.windows.mixer_size = size(wl.mixer_size, def.mixer_size);
        self.windows.browser_pinned_path = wl.browser_pinned_path.clone();
        if let Some(p) = &wl.browser_pinned_path {
            let pb = std::path::PathBuf::from(p);
            if pb.is_dir() {
                self.browser_path = pb;
            }
        }
        // El layout cargado manda: no restaurar vistas de una apertura anterior de GM.
        self.groove_restored_views = None;
        self.window_layout_apply_frames = 3;
    }

    pub(super) fn sync_window_layout_to_state(&self, shared: &SessionShared) {
        let wl = lanzadera_core::session::WindowLayoutState {
            clip_launch: self.windows.clip_launch_visible,
            groove_machine: self.windows.groove_machine_visible,
            inspector: self.windows.inspector_visible,
            browser: self.windows.browser_visible,
            mixer: self.windows.mixer_visible,
            clip_launch_pos: self.windows.clip_launch_pos.map(|p| [p.x, p.y]),
            groove_pos: self.windows.groove_pos.map(|p| [p.x, p.y]),
            inspector_pos: self.windows.inspector_pos.map(|p| [p.x, p.y]),
            browser_pos: self.windows.browser_pos.map(|p| [p.x, p.y]),
            mixer_pos: self.windows.mixer_pos.map(|p| [p.x, p.y]),
            clip_launch_size: self.windows.clip_launch_size.map(|s| [s.x, s.y]),
            groove_size: self.windows.groove_size.map(|s| [s.x, s.y]),
            inspector_size: self.windows.inspector_size.map(|s| [s.x, s.y]),
            browser_size: self.windows.browser_size.map(|s| [s.x, s.y]),
            mixer_size: self.windows.mixer_size.map(|s| [s.x, s.y]),
            browser_pinned_path: self.windows.browser_pinned_path.clone(),
        };
        shared.edit(|st| st.window_layout = wl);
    }

    pub(super) fn clear_autosave() {
        if let Some((a, o)) = Self::autosave_paths() {
            let _ = std::fs::remove_file(a);
            let _ = std::fs::remove_file(o);
        }
    }

    /// Tras abrir o crear un proyecto: la «huella limpia» se toma 2 s después, cuando
    /// ya terminaron las cargas asíncronas de audio y plugins.
    pub fn reset_dirty_baseline(&mut self) {
        self.force_dirty = false;
        self.dirty = false;
        self.saved_fp = None;
        self.baseline_at = Some(self.now + 2.0);
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.history_last.clear();
        self.history_pending_since = None;
        self.history_fp = 0;
    }

    pub(super) fn needs_save_as(&self) -> bool {
        !std::path::Path::new(&self.project_path).exists()
    }

    pub(super) fn project_save_or_ask(&mut self, shared: &SessionShared) {
        if self.needs_save_as() {
            self.spawn_file_dialog(DialogKind::Save);
        } else {
            self.project_save(shared);
        }
    }

    pub(super) fn history_snapshot(shared: &SessionShared) -> String {
        shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .to_json()
    }

    pub(super) fn history_sync_midi_all(shared: &SessionShared) {
        let (nt, ns) = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            (st.tracks.len(), st.scenes.len())
        };
        for t in 0..nt {
            for s in 0..ns {
                shared.sync_midi(t, s);
            }
        }
    }

    pub(super) fn history_restore(&mut self, shared: &SessionShared, json: &str) -> bool {
        let Ok(mut st) = lanzadera_core::SessionState::from_json(json) else {
            return false;
        };
        st.playing = false;
        st.recording = false;
        let groove_json = st.groove_json.clone();
        let groove_pad_tone = st.groove_pad_tone;
        let groove_pad_punch = st.groove_pad_punch;
        // Rutas de audio de los clips antes y después: el historial guarda el estado, no los
        // datos; si una edición cambió el archivo (recortar, ganancia, cortes…), al deshacer o
        // rehacer hay que recargar el audio de ese slot o seguiría sonando el archivo editado.
        let audio_map = |st: &lanzadera_core::SessionState| -> std::collections::HashMap<(usize, usize), String> {
            let mut m = std::collections::HashMap::new();
            for (t, tr) in st.tracks.iter().enumerate() {
                for (s, c) in tr.clips.iter().enumerate() {
                    if let Some(p) = c.as_ref().and_then(|c| c.audio_path.clone()) {
                        m.insert((t, s), p);
                    }
                }
            }
            m
        };
        // Firma de plugins por pista (instrumento, Note FX, FX) y de los buses: si cambia (o
        // cambia el número de pistas) el motor de audio debe recargarlos, porque se cargan por
        // índice de pista al arrancar. Sin esto, deshacer «eliminar pista» o «quitar plugin»
        // dejaba la sesión restaurada pero con el audio de antes.
        let audio_sig = |st: &lanzadera_core::SessionState| -> String {
            let mut v = format!("{}|", st.tracks.len());
            for tr in st.tracks.iter() {
                v.push_str(tr.plugin_path.as_deref().unwrap_or(""));
                v.push('#');
                for sl in tr.note_fx_chain.iter() {
                    v.push_str(&sl.path);
                    v.push(',');
                }
                v.push('#');
                for sl in tr.fx_chain.iter() {
                    v.push_str(&sl.path);
                    v.push(',');
                }
                v.push(';');
            }
            for sl in st.master_fx_chain.iter().chain(st.groove_fx_chain.iter()) {
                v.push_str(&sl.path);
                v.push(',');
            }
            v
        };
        let before_audio = audio_map(&shared.state.lock().unwrap_or_else(|e| e.into_inner()));
        let before_sig = audio_sig(&shared.state.lock().unwrap_or_else(|e| e.into_inner()));
        let after_audio = audio_map(&st);
        let restart_audio = audio_sig(&st) != before_sig;
        lanzadera_engine::pad_samples::apply(&shared.caja_store, &st.groove_pad_samples);
        shared.edit(|cur| *cur = st);
        if restart_audio {
            shared
                .audio_restart
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        for (&(t, s), path) in after_audio.iter() {
            if before_audio.get(&(t, s)) != Some(path) {
                shared.request_load(t, s, path.clone());
            }
        }
        for &(t, s) in before_audio.keys() {
            if !after_audio.contains_key(&(t, s)) {
                shared.samples.clear(t, s);
            }
        }
        if !groove_json.trim().is_empty() {
            let _ = shared.groove.load_json(&groove_json);
        }
        shared.kit.apply_tone_punch(&groove_pad_tone, &groove_pad_punch);
        Self::history_sync_midi_all(shared);
        self.history_last = json.to_string();
        self.history_pending_since = None;
        self.history_fp = shared.edit_rev();
        true
    }

    pub fn undo(&mut self, shared: &SessionShared) {
        // Cortes/piezas del editor de muestras aún sin aplicar: se deshacen primero.
        if self.sample_editor.pieces_undo() {
            self.msg = "Deshacer: cortes del editor de muestras".into();
            return;
        }
        let Some(prev) = self.undo_stack.pop() else {
            self.msg = "Nada que deshacer".into();
            return;
        };
        let cur = Self::history_snapshot(shared);
        if self.history_restore(shared, &prev) {
            self.redo_stack.push(cur);
            self.msg = "Deshacer".into();
        }
    }

    pub fn redo(&mut self, shared: &SessionShared) {
        if self.sample_editor.pieces_redo() {
            self.msg = "Rehacer: cortes del editor de muestras".into();
            return;
        }
        let Some(next) = self.redo_stack.pop() else {
            self.msg = "Nada que rehacer".into();
            return;
        };
        let cur = Self::history_snapshot(shared);
        if self.history_restore(shared, &next) {
            self.undo_stack.push(cur);
            self.msg = "Rehacer".into();
        }
    }

    pub(super) fn history_push_now(&mut self, shared: &SessionShared) {
        let snap = Self::history_snapshot(shared);
        if snap != self.history_last {
            self.undo_stack
                .push(std::mem::replace(&mut self.history_last, snap.clone()));
            if self.undo_stack.len() > 120 {
                self.undo_stack.remove(0);
            }
            self.redo_stack.clear();
        }
        self.history_fp = shared.edit_rev();
        self.history_pending_since = None;
    }

    pub(super) fn history_tick(&mut self, shared: &SessionShared) {
        if self.recover_prompt.is_some() || self.baseline_at.is_some() {
            return;
        }
        if shared
            .history_push_req
            .swap(false, std::sync::atomic::Ordering::Relaxed)
        {
            let snap = Self::history_snapshot(shared);
            if snap != self.history_last {
                self.undo_stack
                    .push(std::mem::replace(&mut self.history_last, snap.clone()));
                if self.undo_stack.len() > 120 {
                    self.undo_stack.remove(0);
                }
                self.redo_stack.clear();
            }
            self.history_fp = shared.edit_rev();
            self.history_pending_since = None;
        }
        // Comprobar cambios con la revisión atómica de `edit`, no serializando
        // el proyecto entero en cada fotograma. Solo se construye el snapshot
        // cuando toca apilarlo en el historial.
        let fp = shared.edit_rev();
        if self.history_last.is_empty() {
            self.history_last = Self::history_snapshot(shared);
            self.history_fp = fp;
            return;
        }
        if fp == self.history_fp {
            self.history_pending_since = None;
            return;
        }
        let now = self.now;
        match self.history_pending_since {
            None => self.history_pending_since = Some(now),
            Some(t) if now - t >= 0.35 => {
                let snap = Self::history_snapshot(shared);
                if snap != self.history_last {
                    self.undo_stack
                        .push(std::mem::replace(&mut self.history_last, snap));
                    if self.undo_stack.len() > 120 {
                        self.undo_stack.remove(0);
                    }
                    self.redo_stack.clear();
                }
                self.history_fp = fp;
                self.history_pending_since = None;
            }
            _ => {}
        }
    }

    pub(super) fn run_action(&mut self, shared: &SessionShared, a: PendingAction) {
        match a {
            PendingAction::New => {
                self.pending_tab_action = Some(crate::view::TabAction::New);
            }
            PendingAction::Open => {
                // Abrir en la pestaña actual (no crear otra).
                self.pending_open_in_place = true;
                self.spawn_file_dialog(DialogKind::Open);
            }
            PendingAction::OpenPath(p) => {
                // Abrir en la pestaña actual.
                self.project_open(shared, p);
            }
            PendingAction::Quit => {
                Self::clear_autosave();
                self.force_close = true;
            }
        }
    }

    /// Ejecuta la acción, o pregunta primero si hay cambios sin guardar.
    pub(super) fn request_action(&mut self, shared: &SessionShared, a: PendingAction) {
        if self.dirty {
            self.confirm = Some(a);
        } else {
            self.run_action(shared, a);
        }
    }

    /// Ruta de destino para el REC global: junto al proyecto si ya está
    /// guardado; si no, en la carpeta de configuración de Lanzadera.
    pub(super) fn master_rec_target(&self) -> String {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let project = std::path::Path::new(&self.project_path);
        let dir = match project.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.join("Recordings"),
            _ => lanzadera_core::config::config_dir()
                .unwrap_or_else(|| std::path::PathBuf::from("."))
                .join("Recordings"),
        };
        let stem = project
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("lanzadera");
        dir.join(format!("{stem}_rec_{stamp}.wav"))
            .to_string_lossy()
            .into_owned()
    }
}
