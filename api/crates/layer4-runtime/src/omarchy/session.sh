#!/bin/bash
# Omarchy renders in Wayland; a local X11 viewer serves native Agent tools.
set -euo pipefail
ulimit -c 0
export DISPLAY=:99 OMARCHY_PATH=/usr/share/omarchy
export XDG_RUNTIME_DIR=/tmp/cma-desktop-runtime
if [[ ${1:-} == --browser ]]; then
  shift
  exec python3 /usr/local/bin/cma-desktop-browser "$@"
fi
[[ ${CMA_DESKTOP_TOKEN:-} =~ ^[0-9a-f]{32}$ ]]
startup_started_us=${EPOCHREALTIME/./}
startup_stage=environment
startup_event() {
  startup_stage=$1
  printf 'omarchy desktop startup phase=%s elapsed_ms=%s\n' "$startup_stage" \
    "$(( (${EPOCHREALTIME/./} - startup_started_us) / 1000 ))" >&2
}
umask 077
mkdir -p "$XDG_RUNTIME_DIR" "$HOME/.cma/chrome" "$HOME/Desktop" "$HOME/Documents" "$HOME/Downloads" /tmp/.X11-unix
chmod 700 "$XDG_RUNTIME_DIR"
# Arch supplies this directory as root:root with mode 1777. A rootless
# runtime may use it but cannot chmod it, even to its existing mode.
if [[ -O /tmp/.X11-unix ]]; then
  chmod 1777 /tmp/.X11-unix
fi
[[ -d /tmp/.X11-unix && ! -L /tmp/.X11-unix && -w /tmp/.X11-unix && -x /tmp/.X11-unix ]]
[[ $(stat -c '%a' /tmp/.X11-unix) == 1777 ]]
exec 9>"$HOME/.cma/desktop.lock"
flock -n 9
desktop_token_file=/tmp/cma-desktop-token
token_ready=$desktop_token_file
desktop_token_plugin=TokenFile
desktop_listener=(127.0.0.1:6080)
desktop_ready_file=
legacy_ready_dir=
rfb_socket=
if [[ -n ${CMA_DESKTOP_GENERATION_DIR:-} ]]; then
  desktop_token_file=$CMA_DESKTOP_TOKEN_FILE
  token_ready="$CMA_DESKTOP_GENERATION_DIR/token-ready"
  desktop_token_plugin=ReadOnlyTokenFile
  desktop_listener=(--unix-listen="$CMA_DESKTOP_GENERATION_DIR/display.sock")
  desktop_ready_file="$CMA_DESKTOP_GENERATION_DIR/omarchy-ready"
  rfb_socket="$CMA_DESKTOP_GENERATION_DIR/rfb.sock"
else
  printf '%s: 127.0.0.1:5900\n' "$CMA_DESKTOP_TOKEN" >"$desktop_token_file"
fi
unset CMA_DESKTOP_TOKEN CMA_DESKTOP_GENERATION_DIR CMA_DESKTOP_TOKEN_FILE
# Reuse the baseline's guarded stale-browser-lock recovery.
python3 - <<'PY'
import os
from pathlib import Path
p = Path(os.environ['HOME']) / '.cma/chrome'
argument = ('--user-data-dir=' + str(p)).encode()
for entry in Path('/proc').iterdir():
    if entry.name.isdigit():
        try:
            args = (entry / 'cmdline').read_bytes().split(b'\0')
            if argument in args and b'chrom' in args[0]:
                raise SystemExit('desktop profile already has a live browser')
        except (FileNotFoundError, ProcessLookupError):
            pass
for name in ('SingletonLock', 'SingletonCookie', 'SingletonSocket'):
    if (p / name).is_symlink():
        (p / name).unlink()
PY
if [[ -z "$desktop_ready_file" ]]; then
  legacy_ready_dir=$(mktemp -d /tmp/cma-omarchy-ready.XXXXXXXX)
  desktop_ready_file="$legacy_ready_dir/ready"
fi
children=()
# shellcheck disable=SC2329 # Invoked by the desktop signal/exit traps.
stop() {
  local status=$?
  trap - EXIT INT TERM
  if ((status != 0)) && [[ "$startup_stage" != websockify ]]; then
    printf 'omarchy desktop startup failed failure_stage=%s failure_reason=launcher_exit elapsed_ms=%s\n' \
      "$startup_stage" "$(( (${EPOCHREALTIME/./} - startup_started_us) / 1000 ))" >&2
  fi
  kill "${children[@]}" 2>/dev/null || true
  wait "${children[@]}" 2>/dev/null || true
  if [[ -n "$legacy_ready_dir" ]]; then
    rm -f -- "$desktop_ready_file"
    rmdir -- "$legacy_ready_dir"
  fi
}
trap stop EXIT INT TERM
startup_event x11
Xvfb :99 -screen 0 1280x800x24 -nolisten tcp -ac -noreset -s 0 >/tmp/cma-xvfb.log 2>&1 &
children+=("$!")
for ((i=0;i<100;i++)); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
xdpyinfo >/dev/null
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe LP_NUM_THREADS=2
startup_event inner_desktop
CMA_DESKTOP_OWNER_PID=$$ dbus-run-session -- /usr/local/bin/cma-omarchy-inner-session "$desktop_ready_file" "$rfb_socket" 3>&2 >/tmp/cma-omarchy.log 2>&1 &
children+=("$!")
for ((i=0;i<600;i++)); do
  [[ -f "$desktop_ready_file" ]] && break
  kill -0 "${children[1]}"
  sleep 0.1
done
[[ -f "$desktop_ready_file" ]]
startup_event listener_authority
while [[ ! -f "$token_ready" ]]; do
  kill -0 "${children[1]}"
  sleep 0.1
done
startup_event websockify
websockify --host-token --token-plugin="$desktop_token_plugin" --token-source="$desktop_token_file" "${desktop_listener[@]}" >/tmp/cma-websockify.log 2>&1 &
children+=("$!")
wait -n "${children[@]}"
exit 1
