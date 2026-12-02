#!/bin/bash
set -euo pipefail
desktop_ready_file=$1
rfb_socket=$2
if ! { : >&3; } 2>/dev/null; then
  exec 3>&2
fi
startup_started_us=${EPOCHREALTIME/./}
startup_stage=environment
startup_event() {
  startup_stage=$1
  printf 'omarchy desktop startup phase=%s elapsed_ms=%s\n' "$startup_stage" \
    "$(( (${EPOCHREALTIME/./} - startup_started_us) / 1000 ))" >&3
}
export OMARCHY_PATH=/usr/share/omarchy
export PATH=/home/cma/.local/bin:/usr/local/bin:/usr/share/omarchy/bin:/usr/bin
export XDG_CURRENT_DESKTOP=Hyprland XDG_SESSION_TYPE=wayland LANG=en_US.UTF-8
export QT_QPA_PLATFORM=wayland QT_QUICK_BACKEND=software QSG_RHI_BACKEND=software
export XCURSOR_SIZE=24
mkdir -p "$HOME/.config" "$HOME/.local/state/omarchy" "$HOME/.local/share/applications"
if [[ ! -e "$HOME/.config/omarchy/shell.json" ]]; then
  cp -an /usr/share/omarchy/config/. "$HOME/.config/"
  printf 'foot.desktop\n' > "$HOME/.config/xdg-terminals.list"
  printf '[Default Applications]\nx-scheme-handler/http=chromium.desktop\nx-scheme-handler/https=chromium.desktop\ntext/html=chromium.desktop\n' > "$HOME/.config/mimeapps.list"
  python3 - <<'PY'
import json, os
from pathlib import Path
p = Path(os.environ['HOME']) / '.config/omarchy/shell.json'
d = json.loads(p.read_text()); d['idle'] = {'screensaver': 0, 'lock': 0}
p.write_text(json.dumps(d))
PY
fi
if [[ ! -s "$HOME/.local/state/omarchy/current/theme.name" ]]; then
  OMARCHY_THEME_HEADLESS=1 omarchy-theme-set 'Tokyo Night'
  ln -snf /usr/share/cma-desktop/wallpaper.png "$HOME/.local/state/omarchy/current/background"
fi
children=()
# shellcheck disable=SC2329 # Invoked by the desktop signal/exit traps.
stop() {
  local status=$?
  trap - EXIT INT TERM
  if ((status != 0)); then
    if [[ "$startup_stage" != compositor_ready ]]; then
      printf 'omarchy desktop startup failed failure_stage=%s failure_reason=launcher_exit elapsed_ms=%s\n' \
        "$startup_stage" "$(( (${EPOCHREALTIME/./} - startup_started_us) / 1000 ))" >&3
    fi
    {
      printf 'Viewer display: %s\n' "$DISPLAY"
      xwininfo -root -tree || true
      for id in $(xdotool search --name '.' 2>/dev/null || true); do
        xprop -id "$id" WM_CLASS WM_NAME _NET_WM_NAME _NET_WM_PID || true
      done
    } >/tmp/cma-x11-windows.log 2>&1
  fi
  kill "${browser_manager:-}" "${children[@]}" 2>/dev/null || true
  wait "${browser_manager:-}" "${children[@]}" 2>/dev/null || true
}
trap stop EXIT INT TERM
# Inherit the desktop D-Bus/theme environment and monitor the outer owner.
python3 /usr/local/bin/cma-desktop-browser --serve "$CMA_DESKTOP_OWNER_PID" --wayland </dev/null >/tmp/cma-browser-manager.log 2>&1 9>&- &
browser_manager=$!
export WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_RENDERER=pixman
export WLR_RENDERER_ALLOW_SOFTWARE=1
for device in /dev/dri/renderD*; do
  if [[ -r "$device" && -w "$device" ]]; then
    export WLR_RENDERER=gles2 WLR_RENDER_DRM_DEVICE="$device"
    break
  fi
done
# VKMS has a primary node only. Its dumb buffers are supported by Mesa's
# software renderer; vgem's render node denies MODE_CREATE_DUMB.
device=$(python3 /usr/share/cma-omarchy/graphics-device.py)
if [[ -n "$device" ]]; then
  export WLR_RENDERER=gles2 WLR_RENDER_DRM_DEVICE="$device"
fi
if [[ "$WLR_RENDERER" == pixman ]]; then
  export AQ_WL_SHM=1
fi
# The host only transports the actual Hyprland desktop. No host keybindings
# intercept the owner's input; every inner window occupies the whole output.
mkdir -p /tmp/cma-labwc
cat > /tmp/cma-labwc/rc.xml <<'XML'
<labwc_config>
  <keyboard><keybind key="W-F35"><action name="None" /></keybind></keyboard>
  <mouse><context name="Root"><mousebind button="Left" action="Press"><action name="None" /></mousebind></context></mouse>
  <windowRules><windowRule identifier="aquamarine" serverDecoration="no" /></windowRules>
</labwc_config>
XML
startup_event host_compositor
labwc --config-dir /tmp/cma-labwc --debug >/tmp/cma-labwc.log 2>&1 &
children+=("$!")
export WAYLAND_DISPLAY=wayland-0
# A killed compositor can leave its socket path behind. Wait until the
# replacement compositor accepts the connection and applies the output mode.
output_deadline=$((SECONDS + 10))
until [[ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]] &&
    timeout 2s wlr-randr --output HEADLESS-1 --custom-mode 1280x800@30Hz >/tmp/cma-wlr-randr.log 2>&1; do
  if ! kill -0 "${children[0]}" || ((SECONDS >= output_deadline)); then
    printf 'Wayland compositor did not configure the headless output\n' >&2
    exit 1
  fi
  sleep 0.1
done
# Capture the Wayland output directly. CMA's authenticated relay is its only
# remote entry point; the X11 viewer is an in-Sandbox adapter for native tools.
rfb_listener=(127.0.0.1 5900)
rfb_viewer=127.0.0.1:5900
if [[ -n "$rfb_socket" ]]; then
  rfb_listener=(--unix-socket "$rfb_socket")
  rfb_viewer="$rfb_socket"
fi
startup_event rfb_listener
wayvnc --config /dev/null --output HEADLESS-1 --max-fps 30 "${rfb_listener[@]}" >/tmp/cma-wayvnc.log 2>&1 &
children+=("$!")
python3 -c 'import os,socket,sys,time
rfb,pid=sys.argv[1],int(sys.argv[2])
deadline=time.monotonic()+10
while True:
    os.kill(pid,0)
    try:
        if open(f"/proc/{pid}/stat").read().rsplit(")",1)[1].split()[0] in ("Z","X"):
            sys.exit(1)
    except OSError:
        pass
    try:
        if rfb:
            with socket.socket(socket.AF_UNIX) as stream:
                stream.settimeout(.1)
                stream.connect(rfb)
        else:
            socket.create_connection(("127.0.0.1",5900),.1).close()
        break
    except OSError:
        if time.monotonic()>=deadline:
            sys.exit(1)
        time.sleep(.05)' "$rfb_socket" "${children[1]}"
# FLTK must use X11 even though the compositor's client environment is Wayland.
startup_event capture_helper
env -u WAYLAND_DISPLAY FLTK_BACKEND=x11 vncviewer -display :99 -Shared -SecurityTypes None -FullScreen=0 \
  -RemoteResize=0 -ShortcutModifiers= -AcceptClipboard=0 -SendClipboard=0 \
  -geometry 1280x800+0+0 "$rfb_viewer" >/tmp/cma-vncviewer.log 2>&1 &
children+=("$!")
for ((i=0;i<100;i++)); do
  # FLTK fullscreen windows can omit WM_CLASS/title without a window manager.
  # It always sets _NET_WM_PID, including on override-redirect windows.
  window=$(xdotool search --onlyvisible --pid "${children[2]}" | head -1 || true)
  [[ -z "$window" ]] || break
  kill -0 "${children[2]}"
  sleep 0.1
done
[[ -n "$window" ]]
xdotool set_window --name CMA-Omarchy-Transport "$window"
xdotool windowsize "$window" 1280 800 windowmove "$window" 0 0
export WAYLAND_DISPLAY=wayland-0
startup_event compositor_output
AQ_WL_FULLSCREEN=1 Hyprland --config /usr/share/cma-omarchy/hyprland.lua >/tmp/cma-hyprland.log 2>&1 &
children+=("$!")
hypr_pid=$!
for ((i=0;i<300;i++)); do
  instance=$(hyprctl instances -j 2>/dev/null | jq -r '.[0].instance // empty' || true)
  [[ -z "$instance" ]] || break
  kill -0 "$hypr_pid"
  sleep 0.1
done
[[ -n "$instance" ]]
export HYPRLAND_INSTANCE_SIGNATURE="$instance"
printf '%s\n' "$instance" > "$XDG_RUNTIME_DIR/cma-hyprland-instance"
for ((i=0;i<100;i++)); do
  hyprctl -j monitors 2>/dev/null | jq -e 'any(.[]; (.name | startswith("WAYLAND-")) and .width == 1280 and .height == 800)' >/dev/null && break
  kill -0 "$hypr_pid"
  sleep 0.1
done
# A running compositor on its fallback headless output does not prove that the
# Omarchy desktop is connected to the output being streamed to its owner.
hyprctl -j monitors | tee /tmp/cma-hyprland-monitors.log | jq -e 'any(.[]; (.name | startswith("WAYLAND-")) and .width == 1280 and .height == 800)' >/dev/null
startup_event browser_window
for ((i=0;i<300;i++)); do
  hyprctl -j clients 2>/dev/null | jq -e 'any(.[]; .class | ascii_downcase | contains("chromium"))' >/dev/null && break
  kill -0 "$hypr_pid"
  sleep 0.1
done
hyprctl -j clients | jq -e 'any(.[]; .class | ascii_downcase | contains("chromium"))' >/dev/null
xdotool windowfocus --sync "$window"
touch -- "$desktop_ready_file"
startup_event compositor_ready
wait -n "${children[@]}" "$browser_manager"
exit 1
