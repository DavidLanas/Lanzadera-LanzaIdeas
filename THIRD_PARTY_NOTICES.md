# Third-party notices & credits

Lanzadera es AGPL-3.0-or-later. Este documento registra **ideas, patrones y
inspiración** tomados de proyectos open source. Salvo que se indique lo
contrario, **no se copia código**: implementaciones son limpias.

## Referencia de diseño (sin código copiado)

- **SoundCraft** — https://github.com/storytold/soundcraft — Apache-2.0.
  Conceptos: comandos tipados, mixer, automation curves, offline render.
  Si se adapta código Apache-2.0, conservar copyright + NOTICE y indicar modificaciones.
- **magda-core** — https://github.com/Conceptual-Machines/magda-core — GPL-3.0-or-later.
  Conceptos: session→arrangement capture, clip placement. Solo referencia.
- **vibez** — https://github.com/alexanderwanyoike/vibez — GPL-3.0.
  Conceptos: geometría de clip, loop/offset, fades. Solo referencia.
- **Lemon Studio** — https://github.com/ItsAlphaNeon/Lemon-Studio — GPL-3.0.
  Conceptos de arranger/UI. No se copia código; **no** es MIT.
- **deadlina (LINA)** — https://github.com/hogib/deadlina (antes hogib/LINA) — GPL-3.0-or-later.
  Docs de diseño; tiempo musical entero; automation. Solo referencia.
- **Tracktion Engine** — https://github.com/Tracktion/tracktion_engine — GPL / comercial.
  Referencia conceptual; sin código.
- **hikaru-openlive** — URL listada no disponible (404). No se analiza.
- **Bitwig / Zrythm** — inspiración de ergonomía; sin clonar UI literal ni assets.

## Inspiración / adaptación de patrones (con atribución)

- **Lynx Share** — https://github.com/Ka1-S/LYNX-SHARE — autor: Ka1-S — AGPL-3.0.
  - `core/src/toolbar_layout.rs` (Fase 1, barra superior): modelo de layout de
    toolbar inspirado en el patrón de `src/core/ToolbarLayout.h` de Lynx Share
    (grupos con id estable/prioridad/alineación, visibilidad, orden serializable,
    `fit` por prioridad con transporte fijo, `extra_gap`, tamaños de icono y escala).
    Implementación limpia en Rust para Lanzadera; no se copia código C++ línea a
    línea. Se adaptan solo grupos/funciones reales de Lanzadera.
  - `core/src/mixer_layout.rs` y `core/src/meter_scale.rs` (Fase 2, mixer):
    layouts/escala dB inspirados en los patrones de `MixerLayout`/`MeterScale` de
    Lynx Share, adaptados a Lanzadera (mono pico real, sin estéreo/CPU/polyphony
    ficticios). Implementación limpia en Rust.

## Componentes de terceros ya incluidos

Ver `README.md` (sección Componentes de terceros) y `vendor/vst3-host`.
- `vendor/vst3-host` — propia licencia.
- `vendor/caja-core` (`caja-core`, motor de Groove Machine / patrones y piezas) — GPL-3.0-or-later, Copyright (C) 2026 David Lanas. Vendorizado dentro de este repo para compilación autónoma; ver `vendor/caja-core/Cargo.toml`.
- Symphonia (MPL-2.0), egui/eframe, cpal, midir, arc_swap, hound, ringbuf — permisivas.

## Estética estilo Bitwig

- **Hikaru OpenLive** (hikarucorporation/hikaru-openlive), AGPL-3.0-or-later,
  Copyright (C) 2026 Hikaru OpenStudio Developers: paleta, forma de las cápsulas
  y distribución de la interfaz, adaptadas en `ui/src/theme.rs` y `ui/src/bitwig.rs`.
- **Barlow Semi Condensed**, SIL Open Font License 1.1: `ui/assets/fonts/Barlow/`
  (texto de la licencia en `OFL.txt`).

- **Tabler Icons** (MIT): contorno del icono de metrónomo en `ui/src/lcd.rs`
  (licencia en `ui/assets/TABLER-LICENSE.txt`).

Lanzadera no está afiliada a Bitwig GmbH.
