#!/bin/zsh
# Benchmark a DeepZoom tile server with a recorded viewer session. Prints one
# markdown table row: binary size, cold start, peak memory, then oha results for
# a cold cache (fresh server) and a warm cache (10 s sustained load).
#
#   scripts/bench.sh <label> <url-template> [-- <server command...>]
#
# url-template: tile URL with {tile} where `{level}/{col}_{row}` goes, e.g.
#   http://127.0.0.1:3000/slides/CMU-1_files/{tile}.jpeg
# With a server command, the script starts it, measures cold start and peak
# memory (summed over the server and its worker processes, sampled every 0.2 s),
# and stops it. Without one, it benchmarks an already running server and
# reports only the oha columns.
#
# Env: SESSION (default bench/cmu1-session.txt), CONCURRENCY (16), WARM (10s).
# Needs oha (cargo install oha --locked).
set -eu
zmodload zsh/datetime

label=$1 template=$2
shift 2
[[ ${1:-} == -- ]] && shift
cmd=("$@")
session=${SESSION:-bench/cmu1-session.txt}
conc=${CONCURRENCY:-16}
warm=${WARM:-10s}
[[ $template == *'{tile}'* ]] || { echo "url-template needs {tile}" >&2; exit 1; }
command -v oha >/dev/null || { echo "oha not found: cargo install oha --locked" >&2; exit 1; }

tmp=$(mktemp -d)
urls=$tmp/urls.txt
grep -v '^#' "$session" | while read -r tile; do print -r -- "${template//\{tile\}/$tile}"; done > "$urls"
n=$(wc -l < "$urls" | tr -d ' ')
first=$(head -1 "$urls")

size=- start_ms=- rss=-
# Prints a pid and all its descendants (e.g. gunicorn workers).
tree() { print $1; for c in $(pgrep -P $1); do tree $c; done }
if (( ${#cmd} )); then
    ! curl -s -o /dev/null "$first" || { echo "something already serves $first; stop it first" >&2; exit 1; }
    file -b "${cmd[1]}" 2>/dev/null | grep -q Mach-O && size=$(( $(stat -Lf%z "${cmd[1]}") / 1048576.0 )) && size=$(printf '%.1f MB' $size)
    t0=$EPOCHREALTIME
    "${cmd[@]}" > "$tmp/server.log" 2>&1 &
    server=$!
    trap 'kill $server 2>/dev/null; true' EXIT
    until curl -sf -o /dev/null "$first"; do
        kill -0 $server 2>/dev/null || { echo "server exited; see $tmp/server.log" >&2; exit 1; }
        (( EPOCHREALTIME - t0 < 30 )) || { echo "server not ready after 30 s" >&2; exit 1; }
        sleep 0.01
    done
    start_ms=$(printf '%.0f ms' $(( (EPOCHREALTIME - t0) * 1000 )))
    { max=0
      while kill -0 $server 2>/dev/null; do
          pids=($(tree $server))
          kb=$(ps -o rss= -p ${(j:,:)pids} | awk '{s += $1} END {print s + 0}')
          (( kb > max )) && max=$kb && print $max > "$tmp/rss"
          sleep 0.2
      done } &
fi

# Prints "req/s | p50 ms | p99 ms" from oha's JSON; fails on any non-2xx or error.
run() {
    oha --no-tui --output-format json --urls-from-file -c $conc "$@" "$urls" | python3 -c '
import sys, json
d = json.load(sys.stdin)
bad = {k: v for k, v in d["statusCodeDistribution"].items() if not k.startswith("2")}
errors = d["errorDistribution"]
if bad or errors:
    sys.exit("failed requests: %s %s" % (bad, errors))
rps, p = d["summary"]["requestsPerSec"], d["latencyPercentiles"]
print("%.0f | %.2f | %.2f" % (rps, p["p50"] * 1e3, p["p99"] * 1e3))'
}
cold=$(run -n $n)
hot=$(run -z $warm -w)

if (( ${#cmd} )); then
    kill $server
    wait 2>/dev/null || true
    trap - EXIT
    rss=$(awk '{printf "%.0f MB", $1 / 1024}' "$tmp/rss")
fi

echo "| $label | $size | $start_ms | $rss | $cold | $hot |"
rm -rf "$tmp"
