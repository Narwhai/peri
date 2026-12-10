#!/usr/bin/env bash
# Build Peri's AppImage from an already built release binary.
#
#   packaging/linux/build-appimage.sh BINARY OUT.AppImage
#
# Needs appimagetool and the type 2 runtime. Set APPIMAGETOOL and APPIMAGE_RUNTIME to their paths;
# the release workflow downloads both pinned by sha256. The icon sizes come from
# packaging/icons/hicolor (rendered from peri-dark.png, see packaging/icons/README.md).
#
# The AppImage holds only peri, its desktop entry, AppStream metadata and icons. Like the tarball,
# it uses the system's libasound, libxkbcommon, Wayland and X11 libraries, and needs glibc as new
# as the build host's.
set -euo pipefail

bin=${1:?usage: build-appimage.sh BINARY OUT.AppImage}
out=${2:?usage: build-appimage.sh BINARY OUT.AppImage}
tool=${APPIMAGETOOL:?set APPIMAGETOOL to appimagetool}
runtime=${APPIMAGE_RUNTIME:?set APPIMAGE_RUNTIME to the type 2 runtime}

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
id=io.github.narwhai.Peri
app=$(mktemp -d)
trap 'rm -rf "$app"' EXIT

install -Dm755 "$bin" "$app/usr/bin/peri"
install -Dm644 "$here/$id.desktop" "$app/usr/share/applications/$id.desktop"
install -Dm644 "$here/$id.metainfo.xml" "$app/usr/share/metainfo/$id.metainfo.xml"
install -Dm644 "$root/LICENSE" "$app/usr/share/licenses/peri/LICENSE"
for size in 16 32 48 64 128 256 512; do
  install -Dm644 "$root/packaging/icons/hicolor/${size}x${size}/$id.png" \
    "$app/usr/share/icons/hicolor/${size}x${size}/apps/$id.png"
done

# The AppDir's top level: the desktop entry, the icon and AppRun, as the AppImage spec asks.
cp "$here/$id.desktop" "$app/$id.desktop"
cp "$app/usr/share/icons/hicolor/256x256/apps/$id.png" "$app/$id.png"
ln -s "$id.png" "$app/.DirIcon"
cat > "$app/AppRun" <<'EOF'
#!/bin/sh
here=$(dirname "$(readlink -f "$0")")
exec "$here/usr/bin/peri" "$@"
EOF
chmod 755 "$app/AppRun"

# --appimage-extract-and-run: CI runners and containers have no FUSE to mount appimagetool itself.
ARCH=x86_64 "$tool" --appimage-extract-and-run --no-appstream --runtime-file "$runtime" "$app" "$out"
