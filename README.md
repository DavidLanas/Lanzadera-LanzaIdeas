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

## Compilar y ejecutar (Linux)

```bash
git clone https://github.com/DavidLanas/Lanzadera-LanzaIdeas.git
cd Lanzadera-LanzaIdeas
cargo check --workspace --features clap,vst3,jack
cargo test --workspace
cargo run --release -p lanzadera --features clap,vst3,jack
```

Binario release:

```bash
cargo build --release -p lanzadera --features clap,vst3,jack
# binario: target/release/lanzadera
```

### Plugins LV2 (Linux)

```bash
sudo apt install liblilv-dev lv2-dev
cargo build --release -p lanzadera --features clap,vst3,lv2,jack
```

Se buscan en las rutas estándar (`~/.lv2`, `/usr/lib/lv2`, …) o en `LV2_PATH`.
Soporta instrumentos, Note FX, efectos, parámetros y Worker. Aún no: interfaces
gráficas propias, extensión State (muestras/presets internos) ni envío de tempo.

## Compilar en Windows (nativo)

Requisitos:
- [Rust (rustup)](https://rustup.rs/) con toolchain MSVC (`x86_64-pc-windows-msvc`)
- Visual Studio Build Tools (C++ build tools / MSVC) y Windows SDK
- Git

Compilar (PowerShell o CMD):

```powershell
git clone https://github.com/DavidLanas/Lanzadera-LanzaIdeas.git
cd Lanzadera-LanzaIdeas
cargo check --workspace --features clap,vst3
cargo build --release -p lanzadera --features clap,vst3
# binario: target\release\lanzadera.exe
```

> Nota: en Windows normalmente no se usa la feature `jack` (es típica de Linux). Si usas JACK en Windows y tienes el SDK/servicio configurado, puedes probar a añadir `,jack`.

## Compilar en macOS (nativo)

Requisitos:
- Xcode Command Line Tools: `xcode-select --install`
- [Rust (rustup)](https://rustup.rs/)

Compilar:

```bash
git clone https://github.com/DavidLanas/Lanzadera-LanzaIdeas.git
cd Lanzadera-LanzaIdeas
cargo check --workspace --features clap,vst3
cargo build --release -p lanzadera --features clap,vst3
# binario: target/release/lanzadera
```

> Nota: la feature `jack` es opcional y depende de tener JACK instalado/configurado en macOS.

## ¿Se puede compilar para Windows o macOS desde Ubuntu?

**En teoría sí, en la práctica no es lo recomendado para este proyecto.**

- **Windows desde Ubuntu:** es parcialmente posible con toolchain `mingw-w64` (`rustup target add x86_64-pc-windows-gnu`) y dependencias cruzadas, pero proyectos con audio/UI/plugins (cpal/eframe/winit/CLAP/VST3 y crates nativas) suelen fallar por toolchains C/C++ y librerías del sistema. Lo más fiable es compilar **nativamente en Windows** o usar CI (GitHub Actions) con runner Windows.
- **macOS desde Ubuntu:** muy difícil (requiere osxcross + SDK de Apple, frameworks y configuración delicada; además hay restricciones de licencia/entorno). Lo recomendable es compilar **nativamente en macOS** o usar CI con runner macOS.

Recomendación: compilar nativo en cada sistema, o generar artefactos con CI por plataforma.

> Nota: proyecto en desarrollo activo. Algunas funciones avanzadas (PDC, sidechain, time-stretch, undo global completo, LV2, etc.) están en hoja de ruta.

## Controladores y atajos

- Documentación de atajos Arranger: `docs/ARRANGER_SHORTCUTS.md`
- Controladores: `controller/src/mk3.rs` y `controller/src/keylab_mk3.rs`

## Capturas

![Lanzadera 1](Screenshot_20261211_174304.png)

![Lanzadera 2](Screenshot_20261211_174423.png)

![Lanzadera 3](Screenshot_20261211_174522.png)

![Lanzadera 4](Screenshot_20261211_174617.png)

## Ejemplos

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
