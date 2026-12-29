#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
export PATH="$HOME/.elan/bin:$HOME/.cargo/bin:$PWD/.tools/bin:$PATH"

case $#:${1-} in
    0:|1:--check) ;;
    *) echo "Usage: $0 [--check]" >&2; exit 2 ;;
esac

[ "$(.tools/bin/charon version)" = '0.1.343 (bea3fcc27f625ee05ffe2a1acd1d761e8d2f32b9)' ] &&
    [ "$(.tools/bin/aeneas -version)" = 'aeneas nightly-2026.12.24-e70d34e' ] || {
    echo 'Install the pinned Charon and Aeneas tools from VERIFICATION.md.' >&2
    exit 1
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
out=verification/veil/Ledger/LedgerCore.lean
.tools/bin/charon cargo --preset=aeneas --start-from crate::plan \
    --dest-file "$tmp/ledger_core.llbc" -- -p ledger-core --lib --locked
.tools/bin/aeneas -backend lean -abort-on-error -warnings-as-errors -no-progress-bar \
    -dest "$tmp" "$tmp/ledger_core.llbc"

if [ "${1-}" = --check ]; then
    diff -u "$out" "$tmp/LedgerCore.lean"
else
    cp "$tmp/LedgerCore.lean" "$out"
fi
