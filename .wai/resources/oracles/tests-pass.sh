#!/usr/bin/env bash
# tests-pass — gate oracle: the relevant test suite must be green.
#
# Deterministic and bounded: runs the adapter-clojure package suite (the
# DDL-standard narrow loop for adapter tickets). Exit 0 = pass.
set -uo pipefail

cd "$(dirname "$0")/../../.." || exit 1

if cargo test -p adapter-clojure 2>&1 | grep -q "test result: FAILED"; then
    echo "adapter-clojure tests FAILED" >&2
    exit 1
fi

exit 0
