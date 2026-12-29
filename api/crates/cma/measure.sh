#!/bin/sh
set -eu

case "$0" in
    /tmp/am-measure/cc)
        cut -d' ' -f1 /proc/uptime > /tmp/am-measure/link-start
        /usr/bin/time -f 'AM linker seconds=%e peak_KiB=%M' /usr/bin/cc "$@"
        cut -d' ' -f1 /proc/uptime > /tmp/am-measure/link-end
        exit 0
        ;;
esac

if [ "${1:-}" = --run-rustc ]; then
    shift
    echo "$$" > /tmp/am-measure/pid
    PATH="/tmp/am-measure:$PATH" exec "$@"
fi
if [ "${CARGO_BIN_NAME:-}" != cma ] || [ "${CARGO_CRATE_NAME:-}" != cma ]; then
    exec "$@"
fi

# Rust 1.96.1 starts the coordinator after analysis and mono-item partitioning.
# Sample that boundary through procfs without changing rustc flags.
start=$(cut -d' ' -f1 /proc/uptime)
echo "AM compiler start cgu=$AM_BUILD_UNITS"
/usr/bin/time -f 'AM rustc seconds=%e peak_KiB=%M cpu_user=%U cpu_system=%S' \
    "$0" --run-rustc "$@" &
timed=$!
while [ ! -s /tmp/am-measure/pid ] && kill -0 "$timed" 2>/dev/null; do
    sleep 0.1
done
read -r compiler < /tmp/am-measure/pid
next=0
backend=
while kill -0 "$timed" 2>/dev/null; do
    read -r now _ < /proc/uptime
    if [ -z "$backend" ] && grep -qsx coordinator /proc/"$compiler"/task/*/comm; then
        backend=$now
    fi
    if [ "${now%.*}" -ge "$next" ]; then
        # Cgroup CPU includes linker children and any other tasks in the build RUN.
        awk -v now="$now" '$1=="usage_usec" {print now, $2}' /sys/fs/cgroup/cpu.stat \
            >> /tmp/am-measure/cpu-samples
        next=$((${now%.*} + 30))
    fi
    sleep 0.2
done
wait "$timed"
end=$(cut -d' ' -f1 /proc/uptime)
awk -v start="$start" '
    NR>1 {printf "AM t=%.1fs cores=%.2f\n", $1-start, ($2-cpu)/(1000000*($1-prev))}
    {prev=$1; cpu=$2}' /tmp/am-measure/cpu-samples
awk -v s="$start" -v b="$backend" -v e="$end" \
    -v l="$(cat /tmp/am-measure/link-start)" -v r="$(cat /tmp/am-measure/link-end)" '
    BEGIN {
        if (!(s > 0 && s <= b && b <= l && l <= r && r <= e)) {
            print "AM timing boundary missing or out of order" > "/dev/stderr"
            exit 1
        }
        printf "AM seconds pre_coordinator=%.2f codegen_to_cc=%.2f cc=%.2f finish=%.2f total=%.2f\n", b-s, l-b, r-l, e-r, e-s
    }'
