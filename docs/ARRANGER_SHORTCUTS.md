# Atajos de Lanzadera (teclado + controladores)

> Fuente única: generado desde `ui/src/view/keymap.rs::default_bindings()`.
> Para regenerar: `UPDATE_SHORTCUT_DOCS=1 cargo test -p lanzadera-ui keymap_doc -- --nocapture`

## Global (Launcher y Arranger)

| Tecla | Acción |
|---|---|
| `Ctrl/Cmd+Shift+Z` | Rehacer |
| `Ctrl/Cmd+Shift+S` | Guardar como |
| `Ctrl/Cmd+Z` | Deshacer |
| `Ctrl/Cmd+Y` | Rehacer |
| `Ctrl/Cmd+N` | Nuevo proyecto |
| `Ctrl/Cmd+O` | Abrir proyecto |
| `Ctrl/Cmd+S` | Guardar |
| `Space` | Play / Stop |

## Launcher (Session / clips)

| Tecla | Acción |
|---|---|
| `Ctrl/Cmd+Q` | Configurar quantize de lanzamiento (próx. TAREA 4.1) |
| `Ctrl/Cmd+C` | Copiar clip |
| `Ctrl/Cmd+X` | Cortar clip |
| `Ctrl/Cmd+V` | Pegar clip |
| `Ctrl/Cmd+D` | Duplicar clip |
| `Delete` | Borrar clip |
| `Backspace` | Borrar clip |
| `Enter` | Lanzar / parar clip seleccionado |
| `←` | Pista anterior |
| `→` | Pista siguiente |
| `↑` | Escena anterior |
| `↓` | Escena siguiente |

## Arranger (timeline)

| Tecla | Acción |
|---|---|
| `Ctrl/Cmd+Alt+←` | Versión de arrange anterior |
| `Ctrl/Cmd+Alt+→` | Versión de arrange siguiente |
| `Ctrl/Cmd+Alt+N` | Nueva versión de arrange |
| `Ctrl/Cmd+Alt+D` | Duplicar versión de arrange activa |
| `Alt+1` | Ir a versión de arrange 1-9 |
| `Alt+2` | Ir a versión de arrange 1-9 |
| `Alt+3` | Ir a versión de arrange 1-9 |
| `Alt+4` | Ir a versión de arrange 1-9 |
| `Alt+5` | Ir a versión de arrange 1-9 |
| `Alt+6` | Ir a versión de arrange 1-9 |
| `Alt+7` | Ir a versión de arrange 1-9 |
| `Alt+8` | Ir a versión de arrange 1-9 |
| `Alt+9` | Ir a versión de arrange 1-9 |
| `Ctrl/Cmd+C` | Copiar clip(s) del arranger |
| `Ctrl/Cmd+X` | Cortar clip(s) del arranger |
| `Ctrl/Cmd+V` | Pegar clip(s) del arranger |
| `Ctrl/Cmd+D` | Duplicar clip(s) del arranger |
| `Delete` | Borrar selección del arranger |
| `Backspace` | Borrar selección del arranger |
| `V` | Herramienta Seleccionar |
| `P` | Herramienta Lápiz |
| `B` | Herramienta Cuchilla |
| `E` | Herramienta Borrador |
| `M` | Herramienta Mute |
| `Alt+←` | Mover loop izquierda (1 compás) |
| `Alt+→` | Mover loop derecha (1 compás) |
| `Shift+←` | Nudge izquierda (grid / ×barra con Shift/Ctrl) |
| `Shift+→` | Nudge derecha (grid / ×barra con Shift/Ctrl) |
| `Shift+↑` | Nudge izquierda (grid / ×barra con Shift/Ctrl) |
| `Shift+↓` | Nudge derecha (grid / ×barra con Shift/Ctrl) |
| `Ctrl/Cmd+←` | Nudge izquierda (grid / ×barra con Shift/Ctrl) |
| `Ctrl/Cmd+→` | Nudge derecha (grid / ×barra con Shift/Ctrl) |
| `Ctrl/Cmd+↑` | Nudge izquierda (grid / ×barra con Shift/Ctrl) |
| `Ctrl/Cmd+↓` | Nudge derecha (grid / ×barra con Shift/Ctrl) |
| `←` | Escena anterior |
| `→` | Escena siguiente |
| `↑` | Pista anterior |
| `↓` | Pista siguiente |

## Piano Roll / Editor de notas

| Tecla | Acción |
|---|---|
| `Ctrl/Cmd+A` | Seleccionar todas las notas |
| `Ctrl/Cmd+C` | Copiar notas |
| `Ctrl/Cmd+X` | Cortar notas |
| `Ctrl/Cmd+V` | Pegar notas |
| `Ctrl/Cmd+D` | Duplicar notas |
| `Delete` | Borrar notas |
| `Backspace` | Borrar notas |
| `D` | Modo Dibujo |
| `S` | Modo Selección |
| `C` | Modo Cortar |
| `K` | Modo Cuchillo |

## Sample Editor

| Tecla | Acción |
|---|---|
| `Ctrl/Cmd+Shift+Z` | Rehacer |
| `Ctrl/Cmd+Z` | Deshacer |
| `Ctrl/Cmd+Y` | Rehacer |
| `V` | Herramienta Puntero (muestra) |
| `S` | Herramienta Selección (muestra) |
| `K` | Herramienta Cuchillo (muestra) |
| `Ctrl/Cmd+E` | Dividir en la selección (muestra) |
| `Delete` | Borrar clip / pieza (muestra) |
| `F` | Ajustar vista (muestra) |

## Groove / Step Sequencer

| Tecla | Acción |
|---|---|
| `Ctrl/Cmd+C` | Copiar pad (Groove) |
| `Ctrl/Cmd+X` | Cortar pad (Groove) |
| `Ctrl/Cmd+V` | Pegar muestra en pad (Groove) |
| `Ctrl/Cmd+D` | Duplicar pad (Groove) |

## Maschine Mikro MK3 (NI)

### Navegación

| Control | Acción |
|---|---|
| Encoder giro | Mover selección (pista en modo Launcher, escena en modo Groove) |
| Encoder push | Abrir Groove (patrón del slot) / confirmar |
| NAV | Conmuta foco Launcher ↔ Groove |

### Modos (botones superiores)

| Botón | Función |
|---|---|
| SCENE | Modo escena: pads lanzan escenas, encoder selecciona escena |
| PATTERN | Entra/sale a Groove Machine |
| EVENTS | Activa modo evento (encoder navega escenas) |
| VARIATION | Reservado |
| DUPLICATE | Duplicar clip (Launcher) / patrón (Groove) |
| SELECT | Reservado |

### Pads

| Contexto | Acción |
|---|---|
| Launcher | Pad = clip (columna = pista, fila = escena) |
| Groove | Pad = pieza de batería (kick, snare, etc.) |

### Controles de transporte / edición

| Botón | Acción |
|---|---|
| PLAY | Play / pausa |
| REC | Grabar |
| STOP | Stop |
| ERASE | Borrar clip (Launcher) / nota (Groove) |
| TAP | Tap tempo |

### Controladores genéricos MIDI

- Los mensajes CC/nota de cualquier dispositivo se mapean según el preset activo.
- Los pickers "Learn" permiten asignar cualquier control físico a un parámetro.

## M5 (Mackie Control / MCU)

La capa M5 usa el protocolo Mackie Control Universal. Ver `docs/M5_MACKIE_SPEC.md` para la referencia completa.

| Control | Acción |
|---|---|
| V-Pots | Pan / envío / parámetro según anillo |
| Faders | Volumen de pista |
| Botones pista | Mute / Solo / Rec Arm / Select |
| Transporte | Play, Stop, Rec, Rew, Ffwd |

## Notas

- Los atajos de teclado se ignoran cuando un campo de texto tiene el foco (edición real).
- `Space` reproduce/para aunque haya un botón enfocado (el dispatch consume el evento antes de los widgets).
- `Ctrl/Cmd` = Command en macOS, Control en Windows/Linux.
