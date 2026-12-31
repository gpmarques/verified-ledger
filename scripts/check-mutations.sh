#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
export PATH="$HOME/.elan/bin:$HOME/.cargo/bin:$PWD/.tools/bin:$PATH"
root=$PWD
veil="$root/verification/veil"
monitor="$veil/.lake/build/bin/ledger-monitor"
setup="$veil/.lake/build/ir/Ledger/Protocol.setup.json"
if [ ! -f "$monitor" ] || [ ! -x "$monitor" ] || [ ! -r "$setup" ]; then
    echo 'Build the monitor first: cd verification/veil && lake build ledger-monitor' >&2
    exit 1
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
export TMPDIR="$tmp" CARGO_TARGET_DIR="$tmp/target"
export LEDGER_MONITOR_BIN="$tmp/bin/ledger-monitor"

cp -R Cargo.toml Cargo.lock crates "$tmp"
mkdir -p "$tmp/scripts" "$tmp/bin" "$tmp/verification/veil/Ledger"
cp scripts/extract-lean.sh "$tmp/scripts"
cp "$monitor" "$LEDGER_MONITOR_BIN"
cp "$veil/lean-toolchain" "$setup" "$tmp"
cp "$veil/Ledger/LedgerCore.lean" "$tmp/verification/veil/Ledger"
ln -s "$root/.tools" "$tmp/.tools"
cd "$tmp"

replace() {
    python3 - "$@" <<'PY'
from pathlib import Path
import sys

file, old, new = sys.argv[1:]
path = Path(file)
text = path.read_text(encoding="utf-8")
if text.count(old) != 1:
    sys.exit(f"{file}: expected exactly one match for {old!r}")
path.write_text(text.replace(old, new), encoding="utf-8")
PY
}

pass() {
    if ! "$@" > "$tmp/check.log" 2>&1; then
        printf 'Baseline failed: %s\n' "$*" >&2
        cat "$tmp/check.log" >&2
        exit 1
    fi
}

fails_with() {
    expected_status=$1
    diagnostic=$2
    shift 2
    status=0
    "$@" > "$tmp/check.log" 2>&1 || status=$?
    if [ "$status" -ne "$expected_status" ] || ! grep -Fq -- "$diagnostic" "$tmp/check.log"; then
        printf 'Expected exit %s and "%s", got exit %s: %s\n' \
            "$expected_status" "$diagnostic" "$status" "$*" >&2
        cat "$tmp/check.log" >&2
        exit 1
    fi
}

protocol="$veil/Ledger/Protocol.lean"
lean_check() {
    # The prebuilt setup loads imports and the native solver without invoking Lake.
    lean --root="$tmp" --setup Protocol.setup.json "$1"
}

pass cargo test --locked -p ledger-core -p ledger-client
pass cargo test --locked -p ledger-sim --lib dst::seeded_tcp_traces_pass_veil_monitor -- --exact
pass scripts/extract-lean.sh --check
cp "$protocol" Protocol.lean
pass lean_check "$tmp/Protocol.lean"

core=crates/ledger-core/src/lib.rs
replace "$core" 'record.applied_ops[index] == op_id' 'record.applied_ops[index] != op_id'
fails_with 101 'test deduplicate_existing_op_id ... FAILED' cargo test --locked -p ledger-core
fails_with 1 '--- verification/veil/Ledger/LedgerCore.lean' scripts/extract-lean.sh --check
cp "$root/$core" "$core"
echo 'KILLED core: inverted duplicate check (Rust tests and extraction diff)'

client=crates/ledger-client/src/lib.rs
replace "$client" 'current_balance: record.balance,' 'current_balance: record.version,'
fails_with 101 'test tests::deduplicates_after_timeout_with_committed_write ... FAILED' \
    cargo test --locked -p ledger-client
fails_with 101 'AlreadyApplied must return the read snapshot for slot' \
    cargo test --locked -p ledger-sim --lib dst::seeded_tcp_traces_pass_veil_monitor -- --exact
echo 'KILLED client: reported version as balance (unit tests and Turmoil)'

replace Protocol.lean ' ≤ limit ∧ readVersion c < limit' ' ≤ limit'
fails_with 1 'noWrap ... ❌' lean_check "$tmp/Protocol.lean"
echo 'KILLED Veil invariant: removed version bound (noWrap)'

cp "$protocol" Protocol.lean
replace Protocol.lean 'require canCAS c ∧ readVersion c = version ∧ ¬ detached c' 'require False'
line=$(grep -nF 'sat trace [depositCommits]' Protocol.lean | cut -d: -f1)
fails_with 1 ":$line:0: error: No satisfying trace exists" lean_check "$tmp/Protocol.lean"
echo 'KILLED Veil witness: disabled casCommit (depositCommits is unsatisfiable)'

printf '%s\n' 'init 12 3 0 0 0 0 0 0 0 0' 'read 0 0 12 0' 'commit 0 0 15 1 0' 'end 15 1 0' > trace
pass "$LEDGER_MONITOR_BIN" < trace
grep -Fxq 'LEGAL' "$tmp/check.log"
replace trace 'commit 0 0 15 1 0' 'commit 0 0 16 1 0'
fails_with 1 'REJECTED: line 3: record mismatch' "$LEDGER_MONITOR_BIN" < trace
echo 'KILLED monitor input: changed committed balance (record mismatch)'
