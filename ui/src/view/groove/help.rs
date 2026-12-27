// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Guía de la Groove Machine: flujo de trabajo, controles, mouse y atajos.
//! Al cambiar un control de la interfaz, actualizar aquí su fila.
use super::super::keymap::{self, ShortcutCtx};
use super::super::{GrooveScreenTab, SessionView};
use crate::theme::theme;

/// (control o gesto, qué hace). Con el primer campo vacío es un párrafo.
type Row = (&'static str, &'static str);
struct Topic {
    title: &'static str,
    sections: &'static [(&'static str, &'static [Row])],
}

const TOPIC_STEP: usize = 6;
const TOPIC_KEYS: usize = 11;

const TOPICS: &[Topic] = &[
    Topic { title: "1 · Primeros pasos", sections: &[
        ("Flujo de trabajo", &[
            ("1. Género", "Elige el estilo en SOURCE (lista o flechas)."),
            ("2. Generar", "Escribe una frase si quieres orientar el resultado y pulsa Generar."),
            ("3. Motor ON", "Enciende el motor para que el patrón suene."),
            ("4. Carácter", "Ajusta SWING, ACCENT, HUMAN y DENSITY, y elige los compases en BARS."),
            ("5. Sonidos", "Selecciona un pad y cambia o fija su muestra en el inspector SAMPLES."),
            ("6. Editar", "Corrige golpe a golpe en la pestaña Step."),
            ("7. Guardar", "Guarda un preset o ponlo en un slot rápido. A Clip Launch lo lleva a la sesión."),
        ]),
        ("Conceptos", &[
            ("Pad / celda", "Un sonido del kit (kick, snare, hat…)."),
            ("Patrón", "Los golpes de todos los pads. El rack guarda varios patrones."),
            ("Preset", "Un groove completo guardado con nombre."),
            ("Slot rápido", "Uno de 8 accesos directos a presets."),
        ]),
    ]},
    Topic { title: "2 · Cabecera y presets", sections: &[
        ("Barra superior", &[
            ("Groove / Step", "Pantalla principal o editor de pasos."),
            ("Motor ON / OFF", "Arranca o detiene la secuencia. Step muestra el paso actual."),
            ("GM Master", "Volumen solo de la Groove Machine. OUT indica su nivel en dB."),
        ]),
        ("Qué estás editando", &[
            ("Clip seleccionado (casilla)", "Marcada y con un clip Groove elegido, Rack y Step editan ese clip. Si no, el Groove global."),
            ("Hacer único", "Copia los patrones del clip para que editarlo no cambie otros clips ni el global."),
        ]),
        ("Presets", &[
            ("💾 Guardar", "Guarda el groove con el nombre escrito. El mismo nombre reemplaza."),
            ("📂 Cargar / 🗑", "Carga o borra el preset elegido en la lista."),
            ("📤 A Clip Launch", "Exporta el patrón como MIDI a la escena seleccionada."),
            ("⬇ Exportar / ⬆ Importar", "Un preset como archivo .groovepreset en la carpeta actual."),
            ("⬇ Exportar banco", "Guarda el banco de presets en un archivo .groovebank."),
            ("Explorar bancos", "Busca bancos, márcalos como favoritos e impórtalos. Importar pide confirmar el reemplazo."),
        ]),
    ]},
    Topic { title: "3 · Slots rápidos", sections: &[
        ("Para qué sirven", &[
            ("", "Son 8 accesos directos para alternar entre grooves sin buscarlos en la lista, por ejemplo intro, verso, coro y quiebre."),
        ]),
        ("Cómo se usan", &[
            ("1. Elegir", "Haz clic en un slot (1 a 8). Solo lo selecciona: no cambia lo que suena."),
            ("2. Guardar en slot", "Guarda el groove actual en el slot elegido, con el nombre del campo Preset. Sin nombre se llama «Groove N»."),
            ("3. Cargar slot", "Reemplaza el groove actual por el del slot. Solo está activo si el slot tiene algo."),
            ("vacío / nombre", "Cada botón muestra qué preset contiene."),
        ]),
        ("Cuidado", &[
            ("", "Cargar reemplaza el groove actual. Guarda antes lo que quieras conservar. Guardar en un slot ocupado lo sobrescribe."),
        ]),
    ]},
    Topic { title: "4 · Generación y FX", sections: &[
        ("SOURCE", &[
            ("◀ género ▶", "Cambia el estilo. También se puede elegir en la lista."),
            ("frase / idea", "Texto opcional que orienta la generación."),
            ("Generar", "Crea un patrón con el género, la frase y los parámetros actuales."),
            ("↻ Regenerar", "Otra variación con la misma idea."),
        ]),
        ("Carácter del patrón", &[
            ("SWING", "Retrasa los contratiempos."),
            ("ACCENT", "Diferencia entre golpes fuertes y suaves."),
            ("HUMAN", "Pequeñas variaciones de tiempo y velocidad."),
            ("DENSITY", "Cuántos golpes tiene el patrón."),
            ("BARS", "Largo del patrón en compases: 1, 2, 4 u 8."),
            ("SEED / 🎲", "Semilla de la generación. El dado elige otra y regenera."),
        ]),
        ("Muestras y efectos", &[
            ("CAMBIO MUESTRA", "Cada cuánto el pad elegido cambia de muestra: al toque o cada 1 a 4 compases."),
            ("PITCH / MOD / PERFORM", "Efectos globales de tono, modulación-filtro y variación en vivo."),
        ]),
        ("Perillas", &[
            ("Arrastrar arriba / abajo", "Sube o baja el valor."),
            ("Shift + arrastrar", "Ajuste fino."),
            ("Doble clic", "Vuelve al valor por defecto."),
        ]),
    ]},
    Topic { title: "5 · Pads", sections: &[
        ("Mouse sobre los pads", &[
            ("Clic izquierdo", "Selecciona el pad. El rack y el inspector muestran ese sonido."),
            ("Doble clic", "Dispara el pad para escucharlo."),
        ]),
        ("Botones sobre la grilla", &[
            ("A / B", "Cambia de banco de pads."),
            ("PATRÓN", "Los pads dejan de ser sonidos y eligen patrones del rack. Púlsalo otra vez para volver."),
        ]),
        ("Cargar una muestra", &[
            ("Doble clic en el Browser", "En la pestaña Groove del Browser, asigna la muestra al pad seleccionado y la deja fijada."),
            ("▶ / ☆ en el Browser", "Preescucha la muestra o la marca como favorita."),
            ("📂 Cambiar samples", "Abre el Browser lateral en la pestaña Groove."),
        ]),
    ]},
    Topic { title: "6 · Rack / Patrón", sections: &[
        ("Qué muestra", &[
            ("", "La tira de pasos del pad seleccionado. La altura de cada barra es la velocidad; una barra solo con contorno es un golpe ghost (suave). Las líneas marcan compases."),
            ("Clic izquierdo", "Pone o quita un paso del pad seleccionado."),
            ("Arrastrar vertical", "Cambia la velocidad de un paso que ya existe."),
            ("Clic derecho", "Marca o quita ghost."),
            ("Clic rueda central", "Con clip vinculado, edita solo esa repetición."),
        ]),
        ("Botones", &[
            ("Seguir", "La vista avanza sola con la reproducción."),
            ("Editar", "La vista se queda quieta en el compás que elijas."),
            ("◀ Bar n/N ▶", "Compás anterior o siguiente. Solo en modo Editar."),
            ("↻", "Salta al compás que está sonando."),
            ("Abrir Step", "Abre el editor de pasos."),
        ]),
    ]},
    Topic { title: "7 · Editor Step", sections: &[
        ("Vistas", &[
            ("Piano Roll", "Muestra los pads con golpes y el seleccionado. Todas muestra todas las filas."),
            ("Rack", "Solo la fila del pad seleccionado."),
            ("EVENT", "Indicador que aparece cuando el controlador activa la edición por evento."),
        ]),
        ("Mouse en la grilla", &[
            ("Clic izquierdo", "Pone o quita un golpe. Si el patrón se repite, cambia en todas las repeticiones."),
            ("Arrastrar vertical (izquierdo)", "Sube o baja la velocidad de un golpe que ya existe."),
            ("Clic derecho", "Marca o desmarca el golpe como ghost. En un paso vacío crea un ghost."),
            ("Clic rueda central", "Con clip vinculado, cambia solo esa repetición: vacío → fuerte → medio → ghost → vacío. Sin clip, pone o quita el golpe."),
            ("Arrastrar con rueda central", "Ajusta la velocidad solo en esa repetición (con clip vinculado)."),
            ("Clic en el nombre del pad", "Selecciona ese pad."),
        ]),
        ("Botones", &[
            ("Seguir / Editar", "Seguir acompaña la reproducción; Editar deja la página quieta."),
            ("◀ ▶", "Compás anterior o siguiente (Rack) o página de compases (Piano Roll)."),
            ("↻", "Ir al compás actual."),
            ("🔄", "Regenera el patrón. Reemplaza lo editado."),
        ]),
    ]},
    Topic { title: "8 · Inspector SAMPLES", sections: &[
        ("Síntesis por celda", &[
            ("", "Muestra, Pitch, Decay y Filtro del pad elegido. Cada uno puede quedar fijo o cambiar al azar."),
            ("🔒 / 🎲", "🔒: el parámetro no varía. 🎲: cambia con aleatoriedad. Clic para alternar."),
            ("base", "Valor de partida."),
            ("rango", "Cuánto puede alejarse de la base."),
            ("prob‰", "Probabilidad de que cambie, en tanto por mil (1000 = siempre)."),
        ]),
        ("Todas las celdas", &[
            ("🎲 All roll", "Todas las celdas vuelven a tirar el dado."),
            ("🔒 All lock", "Congela el kit: bloquea todo y fija las muestras que suenan."),
            ("💥 Todos golpe", "Dispara todos los pads."),
        ]),
        ("Muestra del pad", &[
            ("Cambio de muestra de la celda", "Al toque o cada 1 a 4 compases (por defecto 4)."),
            ("🎲 Dado", "Elige otra muestra del banco de la celda."),
            ("📌 Fijar / ✕ Quitar pin", "Deja sonando siempre la misma muestra, o la libera."),
            ("☆ Favorito", "Guarda la muestra en favoritos."),
            ("Banco de la celda (n)", "Lista de muestras disponibles para este pad."),
        ]),
    ]},
    Topic { title: "9 · Inspector PARAMS", sections: &[
        ("Mezcla del pad", &[
            ("Gain / Pan", "Volumen y posición estéreo."),
            ("Mute / Solo", "Silencia este pad o deja solo este."),
            ("Tono / Punch", "Color del sonido y fuerza del ataque."),
            ("SYNTH", "El pad no tiene muestras y usa el sintetizador interno."),
        ]),
        ("Muestra actual", &[
            ("🎲 Dado", "Cambia de muestra."),
            ("1 … 8", "Elige una de las 8 ranuras de muestra."),
            ("Fijar la muestra actual", "La deja bloqueada (pin). Desbloquear la libera."),
            ("Cambio de muestra", "Al toque o cada 1 a 4 compases."),
        ]),
        ("En la pestaña Step", &[
            ("Arriba", "En Step el inspector muestra además Patrones (A1 a B16), Síntesis por celda y Muestras."),
            ("Patrón / Step", "En Piano Roll el inspector muestra los ajustes del patrón: groove, compases, semilla, género, Generar, Regenerar y Exportar .mid."),
            ("Rack / EVENT", "Muestra los parámetros del pad (esta misma vista)."),
        ]),
    ]},
    Topic { title: "10 · Editor de muestras", sections: &[
        ("Abrir", &[("✎ Abrir editor de muestras", "Edita la muestra del pad seleccionado.")]),
        ("Mouse sobre la onda", &[
            ("Arrastrar", "Selecciona una región."),
            ("Rueda", "Zoom centrado en el puntero."),
            ("Doble clic", "Quita la selección."),
        ]),
        ("Botones", &[
            ("Ver todo", "Vuelve a mostrar la onda completa."),
            ("Aplicar / Norm / Rev", "Aplica los cambios, normaliza o invierte."),
            ("Silenciar / Fade in / Fade out", "Actúan sobre la región."),
            ("Loop start", "Marca el inicio del bucle."),
        ]),
    ]},
    Topic { title: "11 · Clips y variaciones", sections: &[
        ("De la Groove Machine a la sesión", &[
            ("📤 A Clip Launch", "Lleva el patrón a la escena seleccionada como MIDI."),
            ("Clip vinculado", "Con la casilla Clip seleccionado se ven su nombre, compases y número de variaciones."),
            ("Hacer único", "Independiza el clip antes de editarlo."),
            ("Rueda central en Step", "Crea una variación solo en esa repetición."),
        ]),
    ]},
    Topic { title: "12 · Atajos de teclado", sections: &[
        ("Nota", &[
            ("", "Los atajos de pads funcionan con el puntero sobre la ventana Groove Machine. Si los cambias en Atajos de teclado, esta lista se actualiza."),
            ("Pegar", "Reemplaza el banco de muestras del pad de destino por la muestra copiada."),
            ("Cortar", "Copia la muestra del pad y vacía su banco de muestras."),
            ("Duplicar", "Copia la muestra al pad siguiente."),
        ]),
    ]},
];

/// Atajos vigentes, incluidos los que el usuario haya reasignado.
fn shortcut_rows() -> Vec<(String, String)> {
    let cfg = lanzadera_core::config::get();
    keymap::effective_bindings(&cfg.key_overrides)
        .into_iter()
        .filter(|(ctx, action, _)| {
            *ctx == ShortcutCtx::GrooveEditor
                || (*ctx == ShortcutCtx::Global
                    && matches!(action.id(), "undo" | "redo" | "play_stop" | "save"))
        })
        .filter_map(|(_, action, chord)| {
            chord.map(|c| (c.display(), action.label().to_string()))
        })
        .collect()
}

fn row(ui: &mut egui::Ui, key: &str, text: &str) {
    if key.is_empty() {
        ui.label(egui::RichText::new(text).size(12.5).color(theme().text_secondary));
        return;
    }
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(190.0, 16.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(190.0);
                ui.label(egui::RichText::new(key).size(12.5).strong().color(theme().accent_gold));
            },
        );
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(text).size(12.5).color(theme().text_primary));
        });
    });
}

impl SessionView {
    /// Abre la guía en el tema de la pestaña que se está usando.
    pub(in crate::view) fn open_groove_help(&mut self) {
        self.groove_help_open = true;
        self.groove_help_topic = match self.groove_tab {
            GrooveScreenTab::Step => TOPIC_STEP,
            GrooveScreenTab::Main => 0,
        };
        self.groove_help_query.clear();
    }

    pub(in crate::view) fn groove_help_window(&mut self, ctx: &egui::Context) {
        if !self.groove_help_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Ayuda · Groove Machine")
            .open(&mut open)
            .collapsible(false)
            // Tamaño fijo (ajustado a pantallas chicas) para que el texto haga salto de línea.
            .fixed_size([
                (ctx.screen_rect().width() - 80.0).min(780.0),
                (ctx.screen_rect().height() - 120.0).min(520.0),
            ])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Buscar:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.groove_help_query)
                            .hint_text("slot, clic derecho, velocidad…")
                            .desired_width(260.0),
                    );
                    if ui.small_button("Limpiar").clicked() {
                        self.groove_help_query.clear();
                    }
                });
                ui.separator();
                let query = self.groove_help_query.trim().to_lowercase();
                let height = ui.available_height();
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(170.0);
                        for (i, t) in TOPICS.iter().enumerate() {
                            let on = query.is_empty() && self.groove_help_topic == i;
                            if ui.selectable_label(on, t.title).clicked() {
                                self.groove_help_topic = i;
                                self.groove_help_query.clear();
                            }
                        }
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                    egui::ScrollArea::vertical()
                        .id_source(("groove_help", self.groove_help_topic, query.is_empty()))
                        .max_height(height)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let mut found = false;
                            for (i, topic) in TOPICS.iter().enumerate() {
                                if query.is_empty() && i != self.groove_help_topic {
                                    continue;
                                }
                                for (heading, rows) in topic.sections {
                                    let hits: Vec<&Row> = rows
                                        .iter()
                                        .filter(|(k, v)| {
                                            query.is_empty()
                                                || format!("{heading} {k} {v}")
                                                    .to_lowercase()
                                                    .contains(&query)
                                        })
                                        .collect();
                                    if hits.is_empty() {
                                        continue;
                                    }
                                    found = true;
                                    ui.add_space(6.0);
                                    let title = if query.is_empty() {
                                        heading.to_string()
                                    } else {
                                        format!("{} · {heading}", topic.title)
                                    };
                                    ui.label(
                                        egui::RichText::new(title)
                                            .font(crate::theme::semibold_font(14.0))
                                            .color(theme().accent),
                                    );
                                    for (k, v) in hits {
                                        row(ui, k, v);
                                    }
                                }
                                if i == TOPIC_KEYS {
                                    for (key, action) in shortcut_rows() {
                                        if query.is_empty()
                                            || format!("{key} {action}").to_lowercase().contains(&query)
                                        {
                                            found = true;
                                            row(ui, &key, &action);
                                        }
                                    }
                                }
                            }
                            if !found {
                                ui.label("Sin resultados.");
                            }
                        });
                    });
                });
            });
        self.groove_help_open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indices_de_temas_y_atajos_de_pads() {
        assert!(TOPICS[TOPIC_STEP].title.contains("Step"));
        assert!(TOPICS[TOPIC_KEYS].title.contains("Atajos"));
        let ids: Vec<_> = keymap::effective_bindings(&[])
            .into_iter()
            .filter(|(c, _, chord)| *c == ShortcutCtx::GrooveEditor && chord.is_some())
            .map(|(_, a, _)| a.id())
            .collect();
        assert!(ids.contains(&"pad_copy"));
    }
}
