# PROMPT — Llevar Lanzadera a nivel DAW moderno y pro

Eres un ingeniero senior de audio en tiempo real y de UI en Rust. Trabajas sobre el repo
`DavidLanas/Lanzadera-LanzaIdeas` (workspace: `core`, `engine`, `controller`, `ui`, `app`;
egui + cpal + CLAP/VST3). Licencia AGPL-3.0-or-later, uso personal sin fines de lucro.

## Reglas inamovibles
1. **Vista del clip launcher intacta**: escenas izquierda→derecha, pistas arriba→abajo, estilo Bitwig. No tocar su distribución. La lógica de lanzamiento ya funciona: no romperla.
2. **Hilo RT de audio**: sin alloc, sin `Mutex::lock`, sin `println!/eprintln!`, sin I/O, sin `unwrap()`/`panic!`.
3. **No romper**: integración MK3/KeyLab, Groove Machine, Note FX/FX, formato de proyecto (migrar de forma versionada: v4 → v5).
4. **Entrega**: archivos completos modificados, listos para reemplazar y compilar. Un lote por fase. Cada lote termina con `cargo check --workspace --features clap,vst3,jack` y `cargo test --workspace` en verde, más una lista corta de pruebas manuales.
5. Si copias lógica de otro repo (Tracktion, hikaru-openlive, magda-core, Lemon-Studio, vibez, etc.), cita autor y licencia en `THIRD_PARTY_NOTICES.md`. Verifica compatibilidad con AGPL antes de copiar.
6. Antes de cada fase, resume en 5 líneas lo que entendiste y espera confirmación.

## FASE 0 — Higiene del repo y robustez (hacer primero)
- Mover los scripts sueltos de la raíz (`fix_*.py`, `clap_gui_hardening.py`, `parche_cadenas_audio_io.py`, `vst3_isolate.py`, `lanzadera_cadenas_motor_y_clip.patch`) y `herramientas/fix_*` a `tools/archive/`. Borrar `__pycache__/` y añadirlo a `.gitignore`. Dejar la raíz limpia.
- Sacar `proyecto.lanzadera` y los `.groovepreset` de la raíz a `examples/`.
- Crear `.github/workflows/ci.yml`: `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test --workspace`, `cargo check` con features.
- Actualizar el README: hoy describe solo el núcleo de Session View. Documentar Arranger, automatización, Groove Machine, Note FX/FX, modulación, formato de proyecto, controladores, capturas y hoja de ruta.
- Reducir `unwrap()`: hay ~100 en `core`, ~70 en `engine`, ~40 en `ui`. Reemplazar por `?`/manejo de errores; los `lock().unwrap()` de arranque en `audio_io.rs` (~2848, 2911, 2995) deben usar `unwrap_or_else(|e| e.into_inner())` o devolver error.

## FASE 1 — Seguridad del hilo de audio (crítico)
Auditar `engine/src/audio_io.rs` (3400+ líneas) y todo lo que corre dentro del callback de salida:
- Quitar `println!/eprintln!` del camino RT (hay ~28 en el archivo; revisar los de grabación `[record] inicio/fin` y `[master-rec]`). Sustituir por un canal SPSC de eventos de log (`core::spsc`) que la UI/hilo auxiliar drena.
- Reemplazar `REC_SLOT.lock()` (entrega del clip grabado) y `shared.master_rec_info.lock()` / `master_rec_path.lock()` dentro del callback por: cola SPSC lock-free o `try_lock` con reintento en el siguiente bloque. Nunca bloquear.
- Verificar que `slot.plugin.lock()` (plugins VST3 en `Arc<Mutex<…>>`) no se tome en el callback sin `try_lock`; si el lock falla, pasar el bloque en bypass sin clics (crossfade de 1–2 ms).
- Eliminar alloc en RT: revisar `Vec::new()`, `vec![]`, `.clone()`, `format!`, `String` dentro de `render()` (~19 líneas sospechosas entre `render` y el final del callback). Preasignar en `new()`.
- Añadir un modo de depuración con `assert_no_alloc` (crate) o un allocator contador en tests, y un test que ejecute 10 000 bloques de `render()` sin alloc.
- Añadir medidor de **carga DSP** (tiempo de proceso / tiempo de bloque) y contador de xruns visibles en la barra superior.

## FASE 2 — Compensación de latencia (PDC) y flujo de audio pro
Hoy no existe compensación de retardo de plugins.
- Leer la latencia de cada plugin (CLAP `latency` ext., VST3 `getLatencySamples`) y compensar con líneas de retardo preasignadas por pista/bus, para que pistas con plugins distintos queden alineadas.
- Compensar también la latencia de la entrada de audio al grabar (offset configurable y auto-calibración con loopback), de modo que el bajo/voz grabados caigan en el pulso exacto.
- Sidechain: ruteo de una pista/bus a la entrada auxiliar de un FX (compresor, etc.). Hoy no existe.
- Medidores: pico + RMS + LUFS integrado/momentáneo en master; medidor de correlación de fase opcional.
- Exportación: bounce/stems con selección de rango (loop o selección de tiempo), normalización, dither y formato WAV 16/24/32f. Usar la ruta offline existente (`engine/src/offline.rs`) y validar que el resultado es idéntico al tiempo real.

## FASE 3 — Edición y flujo de trabajo (lo que hace “pro” a un DAW)
- **Undo/Redo global**: existe `UndoStack` en `ui/src/patches/undo.rs` pero **no se usa en ningún sitio**. Implementarlo en `core` como comandos sobre el modelo (clips, notas, automatización, mixer, escenas, arrange), con agrupación de gestos (arrastre = 1 paso), `Ctrl+Z / Ctrl+Shift+Z` y menú Edición con el nombre de la acción. Debe sobrevivir a guardar y no fugar memoria.
- **Atajos de teclado configurables**: pantalla en Preferencias, importar/exportar mapa, detección de conflictos. Usar `docs/ARRANGER_SHORTCUTS.md` como base.
- **Time-stretch / warp de audio**: hoy no hay. Implementar warp de clips de audio al tempo del proyecto (empezar con rubberband/signalsmith-stretch o un algoritmo propio simple tipo WSOLA), marcadores de warp, modos “Beats / Tonal / Repitch”. Necesario para que un clip grabado a otro BPM encaje.
- **Fades y crossfades** de audio en el arrange: handles visibles, curvas lineal/equal-power/S, autocrossfade al solapar.
- **Edición de audio**: normalizar, invertir, ganancia de clip, detectar transitorios y cortar en ellos, consolidar.
- **Tempo map completo**: edición de cambios de tempo y compás en el arrange (existe `TempoMap`); lane de tempo visible y automatizable.
- **Mixer**: grupos de pistas/buses, solo/mute con lógica correcta (solo-en-lugar, solo-seguro), enrutado de salida por pista, send pre/post fader, orden de inserts arrastrable, bypass por insert, copiar/pegar cadenas de FX, “freeze/commit” de pista con plugins pesados.
- **Piano roll**: velocity lane editable, cuantizar con fuerza/swing, humanizar, escala/tonalidad con resaltado y “fold”, ghost notes de otras pistas, edición de CC/pitchbend/aftertouch, transponer, legato, cortar/pegar con preservar tiempo relativo, rejilla en tresillos, `Ctrl+D` duplicar, atajos de teclas.
- **Automatización estilo Bitwig**: lane desplegable bajo cada pista y bajo cada clip, curvas (lineal/exponencial/hold), copiar/pegar entre lanes, modos Read/Touch/Latch/Write ya existentes, y traspaso al arrange al grabar o pasar escenas.
- **Grabación en arrange desde el launcher**: botón REC global solo arma; al improvisar/lanzar escenas y clips se captura al arrange (ya hay base en `finish_captured_clip`). Añadir: modo overdub/replace, punch in/out, pre-roll, count-in con metrónomo configurable, loop-recording con takes (comping básico).
- **Marcadores/locators** con nombres, saltos con teclado y regiones para loop/exportar.

## FASE 4 — Plugins y rendimiento
- Escáner de plugins asíncrono con caché y lista negra de plugins que crashean; escaneo incremental.
- Aislamiento de procesos para VST3 inestables (ya hay base en `vendor/vst3-host`); ídem para CLAP si es viable. Restaurar la pista si el plugin muere, sin tirar la app.
- **LV2** (pendiente): evaluar `lilv`/`livi` o equivalente en Rust.
- Guardar/recuperar estado y presets de plugins; navegador de presets por plugin.
- Perfilado: medir `view.rs` y el repintado; evitar repintar toda la UI a 60 fps cuando solo cambian medidores (usar `request_repaint_after` y regiones).

## FASE 5 — Estética y UX (acabado profesional)
Mantener la vista del clip launcher; el resto sube de nivel.
1. **Refactor de UI**: `ui/src/view.rs` tiene 12 000+ líneas y funciones de 400–1000 líneas (`inspector_clip_body` ~1040, `top_bar` ~630, `groove_machine_window` ~500). Dividir en módulos: `top_bar.rs`, `inspector/{clip,note,track}.rs`, `mixer/`, `groove/`, `browser/`, `dialogs/`. Sin cambiar comportamiento; un commit por módulo.
2. **Sistema de diseño**: unificar `theme.rs` en tokens semánticos (superficie 0–3, borde, texto primario/secundario/deshabilitado, acento, estados play/trigger/stop/rec) más escala de espaciado (4/8/12/16) y radios. Hoy hay 30+ colores sueltos y valores mágicos por toda la UI. Soportar tema claro opcional y alto contraste.
3. **Tipografía y densidad**: una fuente UI y una mono para números/tiempos; tamaños consistentes; opción “compacto/cómodo”; escala de UI (HiDPI) en Preferencias.
4. **Iconografía**: reemplazar glifos de texto (↖ ✎ ✂ ⌧ ⊘ ↔) por un set de iconos vectoriales coherente (SVG a través de `egui_extras` o fuente de iconos), con tooltips con atajo.
5. **Colores por pista/clip**: paleta de 16–24 colores con acceso por clic derecho; el color del clip debe verse en launcher, arrange, mixer y piano roll.
6. **Mixer pro**: faders con escala dB real y marcas, medidores con retención de pico y clip LED, knobs con arco y valor al arrastrar, doble clic = reset, `Shift` = ajuste fino, rueda con modificadores, tira del master destacada.
7. **Feedback visual**: ▶ del clip amarillo parpadeante (entrando), rojo (grabando), verde (sonando); cuenta atrás de grabación visible; barra de progreso de cuantización; cursores de herramienta (estirar, cuchillo, lápiz, borrar) coherentes en arrange y piano roll.
8. **Layout y paneles**: paneles acoplables/redimensionables con persistencia, presets de layout (Launch / Arrange / Mix / Edit) con un atajo, barra de estado con CPU, latencia, sample rate y estado MIDI.
9. **Onboarding y claridad**: pantalla de bienvenida con proyectos recientes, selección de interfaz de audio/MIDI en el primer arranque, mensajes de error legibles (no consola), toasts no intrusivos, tooltips en todo.
10. **Accesibilidad**: navegación por teclado, foco visible, tamaños mínimos de objetivo clicable, no depender solo del color para estados.
11. **Animaciones sutiles** (80–150 ms) en hover, apertura de paneles y cambios de estado; sin afectar rendimiento.

## FASE 6 — Groove Machine y estructura de proyecto
- Pulir la estética del piano roll en clips de Groove Machine (botones de edición y detalles).
- Cada slot de Groove guarda un clip contenedor con la secuencia de patrones y los efectos (filtro, pitch, echo); conversión a MIDI o audio hacia el arrange.
- Doble clic en el clip de Groove abre la vista rack/step existente (sin editor aparte).
- Importar `.mid` directo a un clip; arrastrar `.mid`/audio desde el browser a clip o ranura vacía.
- Formato de proyecto: v5 versionado, migración automática desde v4, copia de seguridad rotativa, recuperación tras cierre inesperado (autosave ya existe: probar el caso de fallo), validación del archivo al abrir con mensaje claro.

## FASE 7 — Calidad y pruebas
- Ampliar pruebas: hoy hay buenas pruebas de estado en `core`, pero pocas en `ui` y casi nada del motor RT. Añadir tests de: sincronía de lanzamiento cuantizado (MCM entre clip y Groove), grabación→clip→loop alineado a 1.1, PDC, round-trip del proyecto v4→v5, undo/redo.
- Tests de regresión “golden”: renderizar un proyecto de ejemplo offline y comparar hash/forma de onda.
- Criterio de aceptación por fase: compila, pasa CI, no regresa el launcher ni los controladores, y se documenta en `docs/`.

## Prioridad sugerida
Fase 0 → 1 → 3 (Undo, warp, grabación a arrange) → 2 (PDC, sidechain) → 5 (refactor UI + diseño) → 4 → 6 → 7.
Entrega primero Fase 0 y Fase 1 como un solo lote pequeño y verificable.
