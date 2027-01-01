#!/bin/bash
# Build the installed wlroots ABI with narrowly scoped VKMS primary-node support.
set -euo pipefail
build_dir=/tmp/cma-omarchy-graphics
mkdir "$build_dir"
trap 'rm -rf "$build_dir"' EXIT
test "$(pacman -Q wlroots0.20)" = 'wlroots0.20 0.20.2-1'
test "$(pacman -Q aquamarine)" = 'aquamarine 0.16.0-1'
pacman -Qq | sort > "$build_dir/packages-before"
pacman -S --disable-sandbox --noconfirm --needed gcc make meson ninja glslang vulkan-headers pkgconf patch cmake hyprwayland-scanner hyprland-protocols glaze
curl -fsSL https://gitlab.freedesktop.org/wlroots/wlroots/-/archive/0.20.2/wlroots-0.20.2.tar.gz -o "$build_dir/source.tar.gz"
echo "972c7ac44b17828f4702bfae7cd8347346a3fb5b2c1076cfa2c3fcedac5ec343  $build_dir/source.tar.gz" | sha256sum -c -
mkdir "$build_dir/source"
tar xzf "$build_dir/source.tar.gz" -C "$build_dir/source" --strip-components=1
patch --batch --fuzz=0 -d "$build_dir/source" -p1 < /tmp/wlroots-vkms.patch
meson setup "$build_dir/build" "$build_dir/source" --prefix=/usr --libdir=lib \
  --buildtype=release -Dstrip=true -Dexamples=false \
  -Drenderers=gles2,vulkan -Dbackends=drm,libinput,x11 -Dxwayland=enabled -Dsession=enabled
meson compile -C "$build_dir/build" -j 2
meson install -C "$build_dir/build" --destdir "$build_dir/installed" --no-rebuild
cp -a "$build_dir/installed/usr/lib/"libwlroots-0.20.so* /usr/lib/
ldconfig
# The nested compositor runs without CAP_SYS_NICE. A packaged file capability
# can prevent exec when that capability is outside the bounding set.
labwc_capabilities=$(getcap /usr/bin/labwc)
case "$labwc_capabilities" in
  '') ;;
  '/usr/bin/labwc cap_sys_nice=ep') setcap -r /usr/bin/labwc ;;
  *) echo 'Unexpected labwc file capabilities' >&2; exit 1 ;;
esac
labwc_capabilities=$(getcap /usr/bin/labwc)
test -z "$labwc_capabilities"
/usr/bin/labwc --version
{
  printf 'wlroots 0.20.2, source SHA-256: '
  sha256sum "$build_dir/source.tar.gz"
  sha256sum /tmp/wlroots-vkms.patch /usr/lib/libwlroots-0.20.so
  meson introspect --buildoptions "$build_dir/build"
} > /usr/share/cma-omarchy/patched-graphics.txt
# Aquamarine v0.16.0 includes upstream #415, which defers rendering until
# xdg_surface.configure is acknowledged.
curl -fsSL https://github.com/hyprwm/aquamarine/archive/refs/tags/v0.16.0.tar.gz -o "$build_dir/aquamarine.tar.gz"
echo "42339c3096c9de6582c0d71bc86b7e63334a3faf6a2b917d385ad093caf66c3c  $build_dir/aquamarine.tar.gz" | sha256sum -c -
mkdir "$build_dir/aquamarine"
tar xzf "$build_dir/aquamarine.tar.gz" -C "$build_dir/aquamarine" --strip-components=1
patch --batch --fuzz=0 -d "$build_dir/aquamarine" -p1 < /tmp/aquamarine-fullscreen.patch
patch --batch --fuzz=0 -d "$build_dir/aquamarine" -p1 < /tmp/aquamarine-shm.patch
cp /tmp/shm-allocator.hpp "$build_dir/aquamarine/src/backend/cma-shm-allocator.hpp"
cmake -S "$build_dir/aquamarine" -B "$build_dir/aquamarine-build" -G Ninja \
  -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr -DCMAKE_INSTALL_LIBDIR=lib
cmake --build "$build_dir/aquamarine-build" --target aquamarine --parallel 2
DESTDIR="$build_dir/aquamarine-installed" cmake --install "$build_dir/aquamarine-build"
cp -a "$build_dir/aquamarine-installed/usr/lib/"libaquamarine.so* /usr/lib/
cp -a "$build_dir/aquamarine-installed/usr/include/aquamarine/." /usr/include/aquamarine/
ldconfig
{
  printf '\nAquamarine 0.16.0 with local nested Wayland patches\n'
  sha256sum "$build_dir/aquamarine.tar.gz" /tmp/aquamarine-fullscreen.patch /tmp/aquamarine-shm.patch /tmp/shm-allocator.hpp /usr/lib/libaquamarine.so
} >> /usr/share/cma-omarchy/patched-graphics.txt
bash /tmp/build-hyprland.sh "$build_dir"
# Keep the runtime's original packages; remove only newly added build tooling.
pacman -Qq | sort > "$build_dir/packages-after"
mapfile -t build_packages < <(comm -13 "$build_dir/packages-before" "$build_dir/packages-after")
if ((${#build_packages[@]})); then pacman -Rns --noconfirm "${build_packages[@]}"; fi
ldd /usr/bin/labwc /usr/bin/Hyprland | tee "$build_dir/labwc-libraries"
! grep -q 'not found' "$build_dir/labwc-libraries"
