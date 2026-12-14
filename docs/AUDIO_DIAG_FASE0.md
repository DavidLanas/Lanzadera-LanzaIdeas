# Diagnóstico de audio (Fase 0) — Lanzadera

Objetivo: medir dónde está el pico/glitch (callback vs grafo) con números, sin cambiar el comportamiento.

## 1) Confirmar que se ejecuta en release (obligatorio)

```bash
cd /home/tarro/Música/plugins-creados/Lanzadera-LanzaIdeas
# correcto (el que usa el proyecto):
cargo run --release -p lanzadera --features clap,vst3,jack
```

Un `cargo run` sin `--release` (DSP en opt-level 0) puede producir exactamente el síntoma.

## 2) Medición en vivo (callback real) + pw-top

Lanza con el diagnóstico (log cada 2 s, hilo auxiliar, nunca el callback):

```bash
LANZADERA_AUDIO_DIAG=1 cargo run --release -p lanzadera --features clap,vst3,jack
```

En otra terminal observa el grafo:

```bash
pw-top
```

Qué mirar:
- En Lanzadera (log `[diag]`): `frames=... (1º=quantum real)`, `avg/max` vs `budget~`, `jitter_max`, contadores `>50% >80% >100%` (overrun = callback más lento que su presupuesto) y `xrun_backend` (xrun/error reportado por JACK/cpal).
- En `pw-top`: columnas `QUANT`, `WAIT`, `BUSY`, `ERR` del cliente Lanzadera. `BUSY` cerca de `QUANT` o `ERR` creciendo indica problema; comparar con otros clientes.
- En Preferencias → Audio → “Diagnóstico de audio (solo lectura)” se ven los mismos contadores.

## 3) Aislar la entrada de audio (Fase 1)

Comparar con la entrada de captura desactivada (abre un segundo cliente/nodo y copia en el callback aunque no grabes):

- Por preferencia: Preferencias → Audio → desmarcar “Entrada de audio activa” → “Aplicar y reiniciar audio”.
- Por variable de entorno (manda sobre la preferencia):

```bash
LANZADERA_NO_AUDIO_IN=1 LANZADERA_AUDIO_DIAG=1 cargo run --release -p lanzadera --features clap,vst3,jack
```

Documentar: con entrada desactivada **no se puede grabar audio ni monitorear**. Anotar en la tabla si bajan `max/jitter/>100%` y el `BUSY/ERR` en `pw-top`.

## 4) Caso reproducible (el reportado)

Proyecto vacío + Groove Machine con carpeta de samples y patrón denso, 10 min a 256 / 512 / 1024 frames. Registrar por caso:
- quantum real (1er callback), xruns por tipo (`>100%` overrun vs `xrun_backend`), tiempo máx de callback, jitter máx, `BUSY` de `pw-top`, y “menor quantum estable”.

Nota host JACK/PipeWire: el buffer lo fija el servidor (quantum), no Lanzadera. Para cambiarlo:
```bash
pw-metadata -n settings 0 clock.force-quantum 512   # o 256/1024
# o lanzando con pw-jack:
PIPEWIRE_LATENCY="512/48000" pw-jack ./target/release/lanzadera
```

## 5) Benchmark offline (coste por bloque, sin cpal)

Separa coste fijo por callback de coste de DSP (no es RT real):

```bash
cargo test -p lanzadera-engine --release audio_diag_bench_phase0 -- --ignored --nocapture
```

Casos: (a) vacío, (b) Groove samples 25 celdas, (c) Groove synth interno (sin carpeta), (d) 4 pistas con Delay+Reverb nativos. Reporta us/bloque medio, p99, máx y % del presupuesto para 128/256/512/1024; y delta de coste fijo (vacío 128 vs 1024).

## 6) Tabla (rellenar antes/después de cada fase)

| caso | quantum | entrada | xruns overrun | xruns backend | cb max us | jitter us | pw-top BUSY | estable? |
|---|---:|:---:|---:|---:|---:|---:|---:|:---:|
| vacío+Groove samples | 512 | on | | | | | | |
| vacío+Groove samples | 512 | off | | | | | | |
| vacío+Groove samples | 1024 | on | | | | | | |

Criterio de aceptación (fase 6 del plan): el menor quantum estable en ese caso baja de 1024 a 512 como mínimo, sin cambios de sonido, sin regresiones en tests y sin nuevos usos de locks/alloc/E/S en el callback.

## 7) Latencia MIDI de interpretación (notas en vivo)

Antes, las notas del teclado MIDI pasaban por `ctrl_rx` y se drenaban en el frame de la UI: con el transporte parado la UI repinta cada 120–250 ms, así que una tecla podía esperar hasta eso antes de sonar (pitch bend y sustain incluidos).

Ahora los comandos de interpretación (`LiveNoteOn/Off`, `LivePitchBend`, `LiveModWheel`, `LiveSustain`, `LivePadOn/Off`) van **directos** de los callbacks de `midir` a `live_rx` del motor, con la pista armada ya resuelta desde un atómico (`SessionShared::live_track`, publicado en `edit()`). El resto de comandos (transporte, botones, knobs) sigue por la UI.

Latencia esperada tras el cambio ≈ 1 bloque de audio + el quantum del servidor:

- quantum 256 (~5,3 ms), 512 (~10,7 ms), 1024 (~21,3 ms) a 48 kHz.
- Forzar el quantum de PipeWire: `pw-metadata -n settings 0 clock.force-quantum 256`
  (o `PIPEWIRE_LATENCY=256/48000` al lanzar).
- En Preferencias → Audio, el buffer de la app es una petición; en PipeWire/JACK manda el servidor.

