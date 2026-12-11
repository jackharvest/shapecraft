#!/usr/bin/env bash
# Runs the installed shapecraft-cli through packaging/android/smoke.jsonl (extrude, fillet, subtract, STEP out and
# back in) and checks it measured both bodies: proof that a package's programs and bundled libraries work.
#   packaging/linux/smoke.sh [CLI]       (default: shapecraft-cli on PATH)
set -euo pipefail
cli=${1:-shapecraft-cli}
here=$(cd "$(dirname "$0")" && pwd)
dir=${SMOKE_DIR:-$(mktemp -d)}
mkdir -p "$dir"
sed "s#OUT#$dir#g" "$here/../android/smoke.jsonl" > "$dir/smoke.jsonl"
(cd "$dir" && $cli run smoke.jsonl > out.txt 2>&1) || { cat "$dir/out.txt"; exit 1; }
n=$(grep -c '^measure: ' "$dir/out.txt" || true)
[ "$n" -eq 2 ] || { cat "$dir/out.txt"; echo "expected 2 measurements, got $n" >&2; exit 1; }
grep '^measure: ' "$dir/out.txt" | sed 's/.*"volume_mm3":\([0-9.e+-]*\).*/volume \1 mm3/'
