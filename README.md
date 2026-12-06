# Lanzadera

[![License: AGPL-3.0-or-later](https://img.shields.io/badge/License-AGPL--3.0--or--later-blue.svg)](https://opensource.org/licenses/AGPL-3.0)
[![Rust](https://img.shields.io/badge/Made%20with-Rust-orange.svg)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Linux-lightgrey.svg)](#)
[![Status](https://img.shields.io/badge/Status-Work%20in%20Progress-blue.svg)](https://github.com/DavidLanas/Lanzadera-LanzaIdeas)

Mini DAW/estación creativa en Rust con flujo **Clip Launch + Arranger**, orientada a improvisación en vivo y producción personal (uso personal, sin fines de lucro).

## Qué incluye hoy

- **Clip Launch (Session View)**: escenas, pistas, lanzamiento cuantizado, una voz por pista, `LaunchMode`/`FollowAction`, estados de clip (`Empty/Triggered/Playing/Stopping/Recording/Overdubbing/RecQueued`).
- **Arranger**: timeline con clips, herramientas (puntero/lápiz/cuchilla/borrador/silenciar/selección de tiempo), mover/redimensionar/slip/fades/loop, captura de improvisación launcher→arranger.
- **Automatización**: lanes de pista (timeline) y automatización de clip (source), modos Read/Touch/Latch/Write, edición por puntos/líneas.
- **Groove Machine**: secuenciador de patrones/slots, edición de steps/pads, integración con clips Groove y conversión/ruteo dentro del proyecto.
- **Note FX / FX / Modulación**: cadenas por pista, plugins CLAP/VST3 (según build/features), parámetros y ruteo de control.
- **Controladores**: integración NI Maschine Mikro MK3 y Arturia KeyLab mk3 (mapeos de transporte, escena, pads/encoders, modos).
- **Audio/MIDI**: engine en Rust (`cpal`), grabación de clips y grabación master WAV estéreo, importación/carga de audio/MIDI.
- **Formato de proyecto**: `.lanzadera` versionado (migración versionada; el proyecto evoluciona por versiones de estado).

## Arquitectura (workspace)

```text
app / ui        -> interfaz (egui) y aplicación
controller      -> MIDI/hardware -> ControlCmd
core            -> modelo puro (SessionState, clips, tracks, scenes, arranger, proyecto)
engine          -> audio RT, reproducción, grabación, plugins, export/offline
vendor/         -> dependencias parcheadas (p. ej. vst3-host)
```

Crates principales:
- `core`: modelo de datos + reducer/comandos (sin audio/UI).
- `engine`: motor de audio, timing, reproducción/grabación, hosting de plugins.
- `controller`: integración MK3/KeyLab y mapeos MIDI.
- `ui`: interfaz egui (launcher, arranger, mixer, piano roll, groove, browser).
- `app`: entrypoint.

## Requisitos (Linux)

- Rust estable (rustup)
- Dependencias de sistema (Debian/Ubuntu):

```bash
sudo apt update
sudo apt install -y build-essential pkg-config \
  libasound2-dev libjack-jackd2-dev \
  libx11-dev libxcursor-dev libxrandr-dev libxi-dev \
  libgl1-mesa-dev libegl1-mesa-dev libxkbcommon-dev
```

## Compilar y ejecutar

```bash
git clone https://github.com/DavidLanas/Lanzadera-LanzaIdeas.git
cd Lanzadera-LanzaIdeas
cargo check --workspace --features clap,vst3,jack
cargo test --workspace
cargo run --release -p app --features clap,vst3,jack
```

> Nota: proyecto en desarrollo activo. Algunas funciones avanzadas (PDC, sidechain, time-stretch, undo global completo, LV2, etc.) están en hoja de ruta.

## Controladores y atajos

- Documentación de atajos Arranger: `docs/ARRANGER_SHORTCUTS.md`
- Controladores: `controller/src/mk3.rs` y `controller/src/keylab_mk3.rs`

## Capturas / ejemplos

- Proyectos/presets de ejemplo: `examples/`

## Hoja de ruta (resumen)

Ver `PROMPT_LANZADERA_PRO.md` para el plan técnico por fases:
- Fase 0: higiene + robustez
- Fase 1: seguridad hilo RT de audio
- Fase 2: PDC/latencia/sidechain
- Fase 3: edición y flujo pro (undo global, warp, comping, etc.)
- Fase 4: plugins/rendimiento
- Fase 5: refactor UI + diseño
- Fase 6: Groove/proyecto
- Fase 7: calidad y pruebas

## Licencia

AGPL-3.0-or-later. Ver `LICENSE` y `THIRD_PARTY_NOTICES.md`.
