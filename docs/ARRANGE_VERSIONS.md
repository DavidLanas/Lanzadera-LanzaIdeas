# Versiones de arrange (Arrange 1, 2, 3…)

Lanzadera admite varias versiones completas de la línea de tiempo por proyecto,
al estilo de los *arrangements* del Playlist de FL Studio: «Arrange 1»,
«Arrange 2», etc. Útil para probar estructuras distintas (versión radio, versión
extendida, directo…) sin duplicar el proyecto.

## Qué guarda cada versión

Cada versión es un `Arrangement` completo e independiente:

- Clips del timeline y sus sources (MIDI, audio, enlaces al Launcher, Groove).
- Marcadores, grupos, región de loop.
- Mapas de tempo y compás, automatización.
- Vista propia: zoom, scroll, altura de pistas, herramienta y grid.

Lo compartido sigue siendo global: pistas del mixer, plugins, escenas del
Launcher y Groove Machine.

## Uso (vista Arranger)

- Tira **Arrange:** bajo la toolbar: pestañas `1·Arrange 1`, `2·Arrange 2`…
  Clic = cambiar de versión. Doble clic = renombrar inline (Enter confirma,
  Esc cancela). Clic derecho = Renombrar / Duplicar / Eliminar.
- **+** crea una versión vacía (hereda zoom/herramientas/grid de la vista).
- **⧉** duplica la versión activa y salta a la copia para editarla.
- **✕** elimina la versión activa (nunca se borra la última).
- **◀ ▶** versión anterior/siguiente.

## Atajos

| Tecla | Acción |
|---|---|
| `Ctrl/Cmd+Alt+←` / `Ctrl/Cmd+Alt+→` | Versión anterior / siguiente |
| `Alt+1` … `Alt+9` | Ir a la versión 1…9 |
| `Ctrl/Cmd+Alt+N` | Nueva versión vacía |
| `Ctrl/Cmd+Alt+D` | Duplicar la versión activa |

## Detalles de implementación

- `SessionState.arrangements: Vec<ArrangementSlot>` + `active_arrangement`.
  La versión activa vive en `SessionState.arrangement`, así motor, UI y export
  offline siguen usándola sin cambios. Su slot se sincroniza al cambiar de
  versión y al cargar/migrar (`ensure_arrangement_slots`).
- Proyectos antiguos (formato ≤ 5, sin `arrangements`) migran a una única
  versión «Arrange 1»; el `format_version` no cambia (campos aditivos con
  `serde(default)`).
- Undo/redo global cubre cambios de versión (snapshots de `SessionState`).
- Al cambiar de versión se corta una grabación de arranger en curso y se
  recargan las muestras de audio de la versión entrante (los `source_id` son
  por versión). La reproducción del transporte no se detiene.
- Al guardar, el audio de **todas** las versiones se copia a `<proyecto>_audio/`
  con rutas relativas (`arrN_id_archivo.wav`).
- Límite: `ARRANGE_VERSIONS_MAX = 32` versiones por proyecto.
