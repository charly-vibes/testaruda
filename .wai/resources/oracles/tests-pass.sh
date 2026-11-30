#!/usr/bin/env bash
# tests-pass — gate oracle: the relevant test suite must be green.
#
# Deterministic and bounded: runs the adapter-clojure package suite (the
# DDL-standard narrow loop for adapter tickets). Exit 0 = pass.
#
# Captures the exit code explicitly: with pipefail, `cargo | grep` in an
# `if` returns cargo's non-zero status even when grep matches — making a
# grep-only check a vacuous oracle that could never fail (RO5U MED-1,
# yly9 review r2). A compile failure (cargo exit != 0, no result lines)
# must also fail the gate.
set -uo pipefail

cd "$(dirname "$0")/../../.." || exit 1

output=$(cargo test -p adapter-clojure 2>&1)
status=$?

if [ $status -ne 0 ]; then
    echo "adapter-clojure tests FAILED (cargo exit $status)" >&2
    echo "$output" | tail -20 >&2
    exit 1
fi

if ! grep -q "test result: ok" <<<"$output"; then
    echo "adapter-clojure tests produced no passing result — nothing ran?" >&2
    exit 1
fi

exit 0
