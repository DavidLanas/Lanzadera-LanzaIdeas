# Arranger QA checklist

## Build/test
- `cargo test --workspace`
- `cargo check --workspace --features clap,vst3,jack`
- `cargo test -p lanzadera-core`
- `cargo test -p lanzadera-engine`
- `cargo test -p lanzadera-controller --lib`
- `git diff --check`

## M5 automation
- Read/Off no graban; Write graba; Touch graba y cierra con `AutomationTouchEnd`; Latch queda `latch_active`.
- `AutomationTouchEnd` packed `ControlCmd` opcode 47 sub24; mouse libera; controller puede emitir.
- `AutomationTarget::Plugin` / `Macro`; `ParamQueue` no locks; `ParamMsg` stable `slot_uid`/native id + `ParamTarget.slot`.
- `apply_target` `MasterVolume`, `GrooveMaster`, `Tempo`, `Pan`, `Send`.
- Persistencia `AutomationLane.touching/latch_active`, `ClipSource.automation`, `Track.automation`, format v4 defaults.

## M8 controllers
- KeyLab shift-right Device GUI. MK3 shift variants. `ControlCmd::AutomationTouchEnd`.
- Todo `ControlCmd` aplicable por mouse/keyboard + MIDI.

## Audio real-time
- `apply_arranger_automation_with_params(... Some(&shared.param_rx))`.
- `ParamQueue::push`, sin `lock`, sin alloc, sin I/O. No confundir con `queue_plugin_param_by_id` (non-RT).
- `pending_params` drena antes; push en callback se aplica siguiente bloque.
- `SessionAudio` Copy; `ArrangementRt` Arc.

## QA manual
- Launcher no regresión; `Groove`/`Master`.
- Arranger MIDI/audio; L/A; no relanzar al doble clic; mouse + teclado + MK3/KeyLab.
- Stop-all soltar notas.
- Bounce/stems; format v3→v4.
