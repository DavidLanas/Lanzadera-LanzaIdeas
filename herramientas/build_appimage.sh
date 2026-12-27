#!/usr/bin/env bash
# Genera Lanzadera-x86_64.AppImage en dist/.
# Uso (desde la raíz del repo o desde herramientas/):
#   ./herramientas/build_appimage.sh                # compila y empaqueta
#   SKIP_BUILD=1 ./herramientas/build_appimage.sh   # reutiliza lo ya compilado
#   FEATURES=clap,vst3,lv2 ./herramientas/build_appimage.sh   # sin JACK
# Icono: si existe packaging/lanzadera.png (256x256) se usa; si no, se genera uno provisional.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

FEATURES="${FEATURES:-clap,vst3,lv2,jack}"
VERSION="${VERSION:-$(git describe --tags --always 2>/dev/null || echo 0.1.0)}"
BUILD_DIR="$ROOT/build/appimage"
APPDIR="$BUILD_DIR/AppDir"
TOOLS_DIR="$BUILD_DIR/tools"
DIST="$ROOT/dist"
LD_URL="https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-x86_64.AppImage"
LD_PLUGIN_URL="https://github.com/linuxdeploy/linuxdeploy-plugin-appimage/releases/download/continuous/linuxdeploy-plugin-appimage-x86_64.AppImage"

log() { printf '\n\033[1;36m→ %s\033[0m\n' "$*"; }
die() { printf '\n\033[1;31m✗ %s\033[0m\n' "$*" >&2; exit 1; }

# 1) Compilar ---------------------------------------------------------------
if [[ "${SKIP_BUILD:-0}" != "1" ]]; then
  log "Compilando lanzadera (release, features: $FEATURES)"
  cargo build --release -p lanzadera --features "$FEATURES"

  log "Compilando vst3-host-helper y vst3-host-probe"
  cargo build --release --manifest-path vendor/vst3-host/Cargo.toml --bins \
    --no-default-features --features process-isolation
fi

APP_BIN="$ROOT/target/release/lanzadera"
HELPER_BIN="$ROOT/vendor/vst3-host/target/release/vst3-host-helper"
PROBE_BIN="$ROOT/vendor/vst3-host/target/release/vst3-host-probe"
[[ -x "$APP_BIN" ]]    || die "No existe $APP_BIN (¿falló la compilación?)"
[[ -x "$HELPER_BIN" ]] || die "No existe $HELPER_BIN (el host VST3 lo busca junto al ejecutable)"

# 2) Icono ------------------------------------------------------------------
mkdir -p "$BUILD_DIR"
ICON="$ROOT/packaging/lanzadera.png"
if [[ ! -f "$ICON" ]]; then
  ICON="$BUILD_DIR/lanzadera.png"
  log "No hay packaging/lanzadera.png; generando icono provisional"
  python3 - "$ICON" <<'PY'
import struct, sys, zlib
W = H = 256
BG, ACC, DIM = (21, 22, 26), (110, 168, 254), (45, 48, 56)
rows = []
for y in range(H):
    row = bytearray([0])
    for x in range(W):
        c = BG
        # cuadrícula 4x4 de "clips" de un launcher; la diagonal en color de acento
        m, cell = 28, 48
        gx, gy = (x - m) // cell, (y - m) // cell
        inside = 0 <= gx < 4 and 0 <= gy < 4 and (x - m) % cell < 40 and (y - m) % cell < 40
        if inside:
            c = ACC if gx == gy else DIM
        row += bytes(c)
    rows.append(bytes(row))
raw = b"".join(rows)
def chunk(t, d):
    return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, 2, 0, 0, 0)) \
      + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")
open(sys.argv[1], "wb").write(png)
PY
fi

# 3) AppDir -----------------------------------------------------------------
log "Armando AppDir"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" \
         "$APPDIR/usr/share/applications" \
         "$APPDIR/usr/share/icons/hicolor/256x256/apps"

install -m 0755 "$APP_BIN"    "$APPDIR/usr/bin/lanzadera"
install -m 0755 "$HELPER_BIN" "$APPDIR/usr/bin/vst3-host-helper"
[[ -x "$PROBE_BIN" ]] && install -m 0755 "$PROBE_BIN" "$APPDIR/usr/bin/vst3-host-probe"
install -m 0644 "$ICON" "$APPDIR/usr/share/icons/hicolor/256x256/apps/lanzadera.png"

cat > "$APPDIR/usr/share/applications/lanzadera.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Lanzadera
Comment=Mini-DAW de improvisación en vivo
Exec=lanzadera
Icon=lanzadera
Categories=AudioVideo;Audio;Midi;Sequencer;
Terminal=false
EOF

# 4) linuxdeploy + plugin appimage -----------------------------------------
mkdir -p "$TOOLS_DIR"
fetch() { # url destino
  [[ -x "$2" ]] && return 0
  log "Descargando $(basename "$2")"
  if command -v wget >/dev/null; then wget -q --show-progress -O "$2" "$1"
  else curl -fL -o "$2" "$1"; fi
  chmod +x "$2"
}
fetch "$LD_URL"        "$TOOLS_DIR/linuxdeploy-x86_64.AppImage"
fetch "$LD_PLUGIN_URL" "$TOOLS_DIR/linuxdeploy-plugin-appimage-x86_64.AppImage"

log "Empaquetando AppImage"
mkdir -p "$DIST"
# Extract-and-run evita depender de FUSE (útil en contenedores/CI).
export APPIMAGE_EXTRACT_AND_RUN=1
export PATH="$TOOLS_DIR:$PATH"
export VERSION
export OUTPUT="$DIST/Lanzadera-${VERSION}-x86_64.AppImage"

"$TOOLS_DIR/linuxdeploy-x86_64.AppImage" \
  --appdir "$APPDIR" \
  --desktop-file "$APPDIR/usr/share/applications/lanzadera.desktop" \
  --icon-file "$APPDIR/usr/share/icons/hicolor/256x256/apps/lanzadera.png" \
  --output appimage

[[ -f "$OUTPUT" ]] || OUTPUT="$(ls -t "$ROOT"/Lanzadera*.AppImage 2>/dev/null | head -1 || true)"
[[ -n "${OUTPUT:-}" && -f "$OUTPUT" ]] || die "linuxdeploy no produjo ningún .AppImage"
if [[ "$(dirname "$OUTPUT")" != "$DIST" ]]; then mv -f "$OUTPUT" "$DIST/"; OUTPUT="$DIST/$(basename "$OUTPUT")"; fi
chmod +x "$OUTPUT"

log "Listo: $OUTPUT"
ls -lh "$OUTPUT"
