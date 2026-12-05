# Lanzadera Arranger — atajos y controladores

Launcher y Arranger comparten transporte, mixer, undo/redo y clipboard. **Mouse y teclado siempre son suficientes**; controladores son complemento.

## Arranger

| Acción | Teclado | Controlador |
|---|---|---|
| Launcher ↔ Arranger | (botón UI) | MK3 `CC_MASCHINE`; MK3 Shift+`CC_PLAY`; KeyLab/`ControlCmd::ToggleArranger` |
| Play / stop | Espacio | transporte habitual |
| Grabar | `R` / UI | grabación habitual + pista `Arm` |
| Loop | `L` si no hay clip seleccionado | KeyLab `LOOP` en Arranger; MK3 Shift+`CC_FOLLOW` |
| Añadir marcador | controlador | MK3 Shift+`CC_TAP`; KeyLab Shift+`LOOP` / encoder; `ControlCmd::AddMarker` |
| Marcador ± | controlador | MK3 Shift+`CC_LEFT/RIGHT`; `ControlCmd::MarkerPrev/Next` |
| Saltar a marcador | `ControlCmd::JumpToMarker` | enlazable |
| Cursor ± | ←/→ / controles | KeyLab/MK3 `CursorLeft/Right` |
| Cursor ±barra | Ctrl+←/→ | `ControlCmd::CursorLeftBar/RightBar` |
| Cursor inicio | `Home` / Ctrl+`Home` | `ControlCmd::CursorHome` |
| Snap | `ControlCmd::SetSnap` | enlazable |
| Herramienta | `V` puntero, `P` lápiz, `B` cuchilla, `E` borrador, `M` silenciar | `ControlCmd::SetArrangerTool` |
| Zoom | `+` / `-`; `=`; `-`; `Ctrl+0` resetea zoom | `ControlCmd::ZoomIn/ZoomOut`; ratón scroll |
| Zoom a contenido | `Shift+Z` | — |
| Siguiente clip | `Tab` | — |
| Pasar escena | botón UI | MK3 Shift+`CC_SCENE`; `ControlCmd::PassScene` |
| Source mode | botón `L/A` | `ControlCmd::SetSourceMode` |

## Edición

- `Ctrl+Z` / `Ctrl+Y`, `Ctrl+Shift+Z`: deshacer/rehacer global.
- `Ctrl+C`, `Ctrl+X`, `Ctrl+V`.
- `Ctrl+D`: duplicar independiente.
- `Ctrl+J`: unir.
- `S` / cuchilla: split en cursor.
- `Delete` / `Backspace`.
- `Ctrl+Shift+I`: insertar tiempo; `Ctrl+Shift+D`: eliminar tiempo.
- ←/→: nudge clip; `Ctrl+CursorLeftBar/CursorRightBar`: cursor por barra vía controlador.
- `Ctrl+Q`: cuantizar.
- `Ctrl+↑/↓`: transponer.
- `Ctrl+L`: legato.
- Doble clic: abrir editor acoplado **sin relanzar**.
- `Enter`: abrir editor acoplado en el clip seleccionado.
- ←/→: nudge clip; `Shift+←/→`: barra; `Ctrl+←/→`: mover 1 barra; `Alt+←/→`: navegar loop.
- `AutomationTouchEnd`: soltar control; cierra `Touch`, no cancela `Latch`.

## M5 automatización

`Read`, `Off`, `Touch`, `Latch`, `Write`. Clip automation + timeline. `Write` graba; `Touch` graba mientras `touching`, cierra en `AutomationTouchEnd`; `Latch` queda `latch_active` tras soltar hasta `Off`. `AutomationTarget::Volume`, `Pan`, `Send`, `Plugin(CLAP/VST3)`, `Macro`, `MasterVolume`, `GrooveMaster`, `Tempo`. `Plugin` por `ParamTarget` estable + `DeviceRef`; RT usa `ParamQueue` sin locks. `Macro` aplica `ModMacroRt` mappings. `Curve::Linear`, `Hold`, `Exponential`, `SCurve`; puntos/rampas; UI draw no exhaustiva.

## Notas

- **Shift+Flecha derecha** en **KeyLab Device** abre GUI del plugin activo; no es navegación.
- `PassScene` no es lo mismo que `LaunchScene`.
- `source_mode` por pista; arranger `Arranger` silencia launcher propio.
