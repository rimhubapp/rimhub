#!/usr/bin/env sh
# The merge gate (fmt, clippy with warnings as errors, tests) with quiet output: on success one
# line per step, on failure only the lines that explain it. Full logs stay in target/gate/ for
# when the summary isn't enough. Run from rimhub/: `sh tools/gate.sh`.
cd "$(dirname "$0")/.." || exit 1
logs=target/gate
mkdir -p "$logs"
failed=0

if cargo fmt >"$logs/fmt.log" 2>&1; then
    echo "fmt: ok"
else
    echo "fmt: FAILED"; tail -n 20 "$logs/fmt.log"; failed=1
fi

if cargo clippy --all-targets --quiet -- -D warnings >"$logs/clippy.log" 2>&1; then
    echo "clippy: ok"
else
    echo "clippy: FAILED"
    # Each problem's headline and where it is; the full text is in the log.
    grep -E '^(error|warning)|^ *--> ' "$logs/clippy.log" | head -n 40
    failed=1
fi

if cargo test --quiet >"$logs/test.log" 2>&1; then
    printf 'test: ok, '; grep -E '^test result' "$logs/test.log" | tail -n 1 | sed 's/^test result: ok. //'
else
    echo "test: FAILED"
    grep -E "^test .* FAILED|panicked at|^error|^ *--> |^failures:" "$logs/test.log" | head -n 40
    grep -E '^test result' "$logs/test.log" | tail -n 1
    failed=1
fi

[ "$failed" = 0 ] || echo "full logs: rimhub/$logs/"
exit "$failed"
