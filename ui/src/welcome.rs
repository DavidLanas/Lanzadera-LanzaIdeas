//! Arranque de lanzadera: pantalla de logo (splash) y ventana de bienvenida para elegir un
//! proyecto reciente, abrir uno, empezar de cero o partir de una plantilla.
//!
//! Todo es egui puro: la app le pasa el logo ya cargado como textura y los proyectos recientes,
//! y recibe de vuelta qué quiere hacer el usuario (`WelcomeAction`). No toca la sesión.
use crate::theme::theme;
use egui::{pos2, vec2, Align2, Color32, FontId, Margin, Rect, RichText, Rounding, Sense, Stroke};
use std::path::{Path, PathBuf};

/// Duración del logo en pantalla (segundos). Un clic, Intro, Espacio o Esc lo saltan.
const SPLASH_SECS: f64 = 2.2;
const FADE_SECS: f64 = 0.45;

/// Qué eligió el usuario en la ventana de bienvenida.
#[derive(Clone, Debug, PartialEq)]
pub enum WelcomeAction {
    /// Proyecto nuevo con la disposición de fábrica.
    New,
    /// Diálogo de «Abrir…».
    Open,
    OpenPath(String),
    /// Abre un archivo como plantilla: queda «sin título» y se guarda con otro nombre.
    OpenTemplate(String),
}

pub enum StartupStep {
    /// Sigue mostrándose el splash o la bienvenida: la app no debe dibujar nada más.
    Pending,
    /// Terminó. `Some(acción)` si el usuario eligió algo; `None` = seguir con la sesión actual.
    Done(Option<WelcomeAction>),
}

#[derive(Clone, Debug)]
pub struct Template {
    pub name: String,
    pub path: String,
    /// Plantilla del usuario (carpeta `templates` de la configuración) frente a las de fábrica.
    pub user: bool,
}

pub struct Startup {
    logo: Option<egui::TextureHandle>,
    t0: Option<f64>,
    splash: bool,
    welcome: bool,
    templates: Vec<Template>,
    dont_show: bool,
}

fn config_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("lanzadera"))
}

/// ¿El usuario pidió no ver la ventana de bienvenida?
pub fn welcome_disabled() -> bool {
    config_dir()
        .map(|d| d.join("no_welcome").exists())
        .unwrap_or(false)
}

fn set_welcome_disabled(v: bool) {
    let Some(dir) = config_dir() else { return };
    let f = dir.join("no_welcome");
    if v {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(f, b"1");
    } else {
        let _ = std::fs::remove_file(f);
    }
}

fn pretty_name(path: &Path) -> String {
    let stem = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let stem = stem.trim_end_matches(".lanzadera").replace(['.', '_'], " ");
    let mut c = stem.trim().chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Plantillas: las del usuario (`~/.config/lanzadera/templates/*.lanzadera`) y las de fábrica
/// (`plantilla*.lanzadera` junto al ejecutable o en la carpeta de trabajo).
pub fn discover_templates() -> Vec<Template> {
    let mut out: Vec<Template> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut scan = |dir: &Path, only_factory: bool, user: bool, out: &mut Vec<Template>| {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().map(|e| e == "lanzadera").unwrap_or(false))
            .collect();
        files.sort();
        for p in files {
            let fname = p
                .file_name()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if only_factory && !fname.starts_with("plantilla") {
                continue;
            }
            let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
            if seen.contains(&canon) {
                continue;
            }
            seen.push(canon);
            out.push(Template {
                name: pretty_name(&p),
                path: p.to_string_lossy().to_string(),
                user,
            });
        }
    };
    if let Some(d) = config_dir() {
        scan(&d.join("templates"), false, true, &mut out);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            scan(dir, true, false, &mut out);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        scan(&cwd, true, false, &mut out);
    }
    out
}

impl Startup {
    pub fn new(logo: Option<egui::TextureHandle>, splash: bool, welcome: bool) -> Self {
        Startup {
            logo,
            t0: None,
            splash,
            welcome,
            templates: if welcome { discover_templates() } else { Vec::new() },
            dont_show: welcome_disabled(),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, recents: &[String]) -> StartupStep {
        let now = ctx.input(|i| i.time);
        let t0 = *self.t0.get_or_insert(now);
        if self.splash {
            let el = now - t0;
            let skip = el > 0.35
                && ctx.input(|i| {
                    i.pointer.any_click()
                        || i.key_pressed(egui::Key::Escape)
                        || i.key_pressed(egui::Key::Enter)
                        || i.key_pressed(egui::Key::Space)
                });
            if el >= SPLASH_SECS || skip {
                self.splash = false;
                self.t0 = Some(now);
            } else {
                self.paint_splash(ctx, el);
                ctx.request_repaint();
                return StartupStep::Pending;
            }
        }
        if !self.welcome {
            return StartupStep::Done(None);
        }
        self.paint_welcome(ctx, recents)
    }

    fn paint_splash(&self, ctx: &egui::Context, el: f64) {
        let t = theme();
        let alpha = {
            let fin = (el / FADE_SECS).clamp(0.0, 1.0);
            let fout = ((SPLASH_SECS - el) / FADE_SECS).clamp(0.0, 1.0);
            fin.min(fout) as f32
        };
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(t.bg))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let p = ui.painter();
                let a = (alpha * 255.0) as u8;
                let center = rect.center() - vec2(0.0, 14.0);
                if let Some(tex) = &self.logo {
                    let size = tex.size_vec2();
                    // El logo ocupa como mucho el 46 % del ancho y nunca se amplía.
                    let k = (rect.width() * 0.46 / size.x).min(1.0).max(0.35);
                    let r = Rect::from_center_size(center, size * k);
                    p.image(
                        tex.id(),
                        r,
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::from_white_alpha(a),
                    );
                } else {
                    p.text(
                        center,
                        Align2::CENTER_CENTER,
                        "lanzadera",
                        FontId::proportional(54.0),
                        Color32::from_rgba_unmultiplied(236, 237, 240, a),
                    );
                }
                // Barra de progreso fina bajo el logo.
                let w = (rect.width() * 0.22).clamp(160.0, 320.0);
                let y = center.y + 130.0;
                let track = Rect::from_center_size(pos2(center.x, y), vec2(w, 3.0));
                p.rect_filled(track, 2.0, Color32::from_rgba_unmultiplied(255, 255, 255, a / 10));
                let prog = (el / SPLASH_SECS).clamp(0.0, 1.0) as f32;
                let fill = Rect::from_min_size(track.min, vec2(track.width() * prog, track.height()));
                p.rect_filled(
                    fill,
                    2.0,
                    Color32::from_rgba_unmultiplied(t.accent_gold.r(), t.accent_gold.g(), t.accent_gold.b(), a),
                );
                p.text(
                    pos2(center.x, rect.bottom() - 28.0),
                    Align2::CENTER_CENTER,
                    format!("v{}", env!("CARGO_PKG_VERSION")),
                    FontId::proportional(11.0),
                    Color32::from_rgba_unmultiplied(t.text_dim.r(), t.text_dim.g(), t.text_dim.b(), a),
                );
            });
    }

    fn paint_welcome(&mut self, ctx: &egui::Context, recents: &[String]) -> StartupStep {
        let t = theme();
        let mut action: Option<WelcomeAction> = None;
        let mut finish = false;
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(t.bg))
            .show(ctx, |_| {});

        let frame = egui::Frame::window(&ctx.style())
            .inner_margin(Margin::same(22.0))
            .rounding(Rounding::same(14.0))
            .stroke(Stroke::new(1.0, t.border_strong));
        egui::Window::new("welcome")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .fixed_size(vec2(780.0, 470.0))
            .frame(frame)
            .show(ctx, |ui| {
                // ── Cabecera ──
                ui.horizontal(|ui| {
                    if let Some(tex) = &self.logo {
                        let size = tex.size_vec2();
                        let h = 62.0;
                        let w = size.x * h / size.y;
                        let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                        ui.painter().image(
                            tex.id(),
                            r,
                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Bienvenido").size(22.0).strong().color(t.text_bright));
                        ui.label(
                            RichText::new("Retoma un proyecto, empieza uno nuevo o parte de una plantilla.")
                                .size(12.0)
                                .color(t.text_dim),
                        );
                    });
                });
                ui.add_space(12.0);
                ui.separator();
                ui.add_space(10.0);

                // ── Cuerpo: acciones y plantillas | recientes ──
                let body_h = 270.0;
                ui.columns(2, |cols| {
                    // Izquierda
                    let ui = &mut cols[0];
                    ui.set_min_height(body_h);
                    section_title(ui, "EMPEZAR");
                    if big_button(ui, "＋", "Proyecto nuevo", "Sesión vacía con la disposición de fábrica") {
                        action = Some(WelcomeAction::New);
                    }
                    if big_button(ui, "▸", "Abrir proyecto…", "Elegir un archivo .lanzadera") {
                        action = Some(WelcomeAction::Open);
                    }
                    ui.add_space(10.0);
                    section_title(ui, "PLANTILLAS");
                    if self.templates.is_empty() {
                        ui.label(
                            RichText::new(
                                "Sin plantillas. Copia archivos .lanzadera a ~/.config/lanzadera/templates",
                            )
                            .size(11.0)
                            .color(t.text_dim),
                        );
                    }
                    egui::ScrollArea::vertical()
                        .id_source("welcome_templates")
                        .max_height(120.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for tpl in &self.templates {
                                let sub = if tpl.user { "Tuya" } else { "De fábrica" };
                                if big_button(ui, "▤", &tpl.name, sub) {
                                    action = Some(WelcomeAction::OpenTemplate(tpl.path.clone()));
                                }
                            }
                        });

                    // Derecha
                    let ui = &mut cols[1];
                    ui.set_min_height(body_h);
                    section_title(ui, "PROYECTOS RECIENTES");
                    if recents.is_empty() {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("Aún no has abierto proyectos.")
                                .size(12.0)
                                .color(t.text_dim),
                        );
                    }
                    egui::ScrollArea::vertical()
                        .id_source("welcome_recents")
                        .max_height(body_h - 26.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for p in recents {
                                let path = Path::new(p);
                                let name = path
                                    .file_name()
                                    .map(|s| s.to_string_lossy().to_string())
                                    .unwrap_or_else(|| p.clone());
                                let dir = path
                                    .parent()
                                    .map(|d| d.to_string_lossy().to_string())
                                    .unwrap_or_default();
                                let exists = path.exists();
                                let sub = if exists {
                                    ellipsize(&dir, 46)
                                } else {
                                    "no se encuentra el archivo".to_string()
                                };
                                if recent_row(ui, &name, &sub, exists).clicked() && exists {
                                    action = Some(WelcomeAction::OpenPath(p.clone()));
                                }
                            }
                        });
                });

                // ── Pie ──
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let before = self.dont_show;
                    let mut show_at_start = !self.dont_show;
                    if ui
                        .checkbox(&mut show_at_start, "Mostrar esta ventana al iniciar")
                        .changed()
                    {
                        self.dont_show = !show_at_start;
                    }
                    if self.dont_show != before {
                        set_welcome_disabled(self.dont_show);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Continuar sin elegir").size(13.0))
                                    .min_size(vec2(150.0, 30.0)),
                            )
                            .clicked()
                        {
                            finish = true;
                        }
                    });
                });
            });

        if action.is_some() || finish || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return StartupStep::Done(action);
        }
        StartupStep::Pending
    }
}

fn ellipsize(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let tail: String = s.chars().skip(n - (max - 1)).collect();
    format!("…{}", tail)
}

fn section_title(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(10.5)
            .strong()
            .color(theme().accent_gold),
    );
    ui.add_space(4.0);
}

/// Botón grande con icono, título y subtítulo, con margen interior generoso.
fn big_button(ui: &mut egui::Ui, icon: &str, title: &str, sub: &str) -> bool {
    let t = theme();
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
    let bg = if resp.is_pointer_button_down_on() {
        t.accent_dim.gamma_multiply(0.5)
    } else if resp.hovered() {
        t.surface_3
    } else {
        t.surface_2
    };
    let p = ui.painter();
    p.rect_filled(rect, Rounding::same(8.0), bg);
    p.rect_stroke(
        rect,
        Rounding::same(8.0),
        Stroke::new(1.0, if resp.hovered() { t.accent } else { t.border }),
    );
    p.text(
        pos2(rect.left() + 26.0, rect.center().y),
        Align2::CENTER_CENTER,
        icon,
        FontId::proportional(20.0),
        t.accent,
    );
    p.text(
        pos2(rect.left() + 52.0, rect.top() + 12.0),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(14.0),
        t.text_bright,
    );
    p.text(
        pos2(rect.left() + 52.0, rect.top() + 32.0),
        Align2::LEFT_CENTER,
        sub,
        FontId::proportional(11.0),
        t.text_dim,
    );
    ui.add_space(4.0);
    resp.clicked()
}

fn recent_row(ui: &mut egui::Ui, name: &str, sub: &str, enabled: bool) -> egui::Response {
    let t = theme();
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() && enabled {
        p.rect_filled(rect, Rounding::same(8.0), t.surface_3);
    }
    let (c1, c2) = if enabled {
        (t.text_bright, t.text_dim)
    } else {
        (t.text_dim, t.text_dim.gamma_multiply(0.7))
    };
    p.text(
        pos2(rect.left() + 12.0, rect.top() + 14.0),
        Align2::LEFT_CENTER,
        ellipsize(name, 42),
        FontId::proportional(13.5),
        c1,
    );
    p.text(
        pos2(rect.left() + 12.0, rect.top() + 32.0),
        Align2::LEFT_CENTER,
        sub,
        FontId::proportional(10.5),
        c2,
    );
    resp.on_hover_cursor(if enabled {
        egui::CursorIcon::PointingHand
    } else {
        egui::CursorIcon::NotAllowed
    })
}
