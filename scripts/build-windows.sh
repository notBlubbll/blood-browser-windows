#!/usr/bin/env bash
# Linux x64: install clang, lld, gcc-mingw-w64-x86-64 and the Blood version
# pinned by workspace.blood. Upstream budgets 20 GiB of RAM + swap.
# Usage: bash scripts/build-windows.sh [prepared-source-tree]
set -euo pipefail

die() { echo "build-windows: $*" >&2; exit 1; }
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
src=${1:-"$root/work/source"}
out="$root/out"
exe=blood-browser-windows-x64.exe
[[ $# -le 1 && -f "$src/packaging/windows/build-x64.sh" ]] ||
    die 'Run python3 scripts/prepare.py or supply one prepared source tree.'
export PATH="$HOME/.blood/bin:$PATH"
export CC="${CC:-clang}"
for tool in git blood "$CC" ld.lld x86_64-w64-mingw32-gcc x86_64-w64-mingw32-windres sha256sum; do
    command -v "$tool" >/dev/null || die "Missing dependency: $tool"
done
pin=$(sed -n 's/.*toolchain: "\([^"]*\)".*/\1/p' "$src/workspace.blood")
[[ -n "$pin" && "$(blood --version)" == *"blood $pin "* ]] ||
    die "Install Blood $pin as specified by workspace.blood."

# Export only the staged source, including the port patches. Build caches
# and compiler-generated files must not obstruct the next upstream refresh.
[[ -e "$src/.git" ]] || die 'Expected a Git checkout or worktree.'
git -C "$src" diff --quiet || die 'Stage or save unstaged source edits first.'
[[ -z "$(git -C "$src" ls-files --others --exclude-standard)" ]] ||
    die 'Stage or move untracked source files first.'
revision=$(git -C "$src" rev-parse HEAD)
tree=$(git -C "$src" write-tree)
mkdir -p "$out"
tmp=$(mktemp -d "$out/build.XXXXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
mkdir "$tmp/src" "$tmp/win-ir"
git -C "$src" archive "$tree" | tar -xf - -C "$tmp/src"
cd "$tmp/src"

echo 'Fetching Blood dependencies'
blood pkg fetch
export BLOOD_QUERY_V2_COLD=1
echo 'Emitting Windows x64 IR'
time blood build app.main --emit-ir --target x86_64-pc-windows-msvc -o "$tmp/win-ir"
echo 'Compiling Windows objects and linking the executable'
JOBS="${JOBS:-8}" bash packaging/windows/build-x64.sh "$tmp/win-ir" "$tmp/$exe"
cd "$tmp"
[[ -s "$exe" ]] || die 'Upstream packaging produced no executable.'
sha256sum "$exe" > SHA256SUMS-windows-x64
printf 'Upstream: %s\nPatched tree: %s\nBlood: %s\n' "$revision" "$tree" "$pin" > revision.txt
mv "$exe" SHA256SUMS-windows-x64 revision.txt "$out/"
cat "$out/revision.txt" "$out/SHA256SUMS-windows-x64"
