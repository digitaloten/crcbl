#!/usr/bin/env bash
# Offscreen native object/mesh proofs. Requires a real Metal 3 GPU; the
# paravirtual CI device is intentionally covered by run-mtl-e2e.sh instead.
# Run from the repository root. No runtime skip or zero-test success is allowed,
# and a device destroyed with objects still alive fails the run.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
# shellcheck source=tools/nextest-summary.sh
source "${REPO}/tools/nextest-summary.sh"

LOG="$(mktemp -t crcbl-mtl-mesh-e2e.XXXXXX.log)"
cleanup() {
    local status="$1"
    trap - EXIT INT TERM
    rm -f "$LOG" "${LOG}.plain"
    exit "$status"
}
trap 'cleanup $?' EXIT
trap 'cleanup 130' INT
trap 'cleanup 143' TERM

export MTL_DEBUG_LAYER=1
export MTL_DEBUG_LAYER_ERROR_MODE=assert
export MTL_DEBUG_LAYER_WARNING_MODE=assert
export MTL_SHADER_VALIDATION=1
export MTL_SHADER_VALIDATION_ENABLE_ERROR_REPORTING=1
export MTL_SHADER_VALIDATION_REPORT_TO_STDERR=1
export MTL_SHADER_VALIDATION_ABORT_ON_FAULT=1
export CRCBL_MTL_VALIDATION=1

set +e
cargo nextest run --locked -p crcbl-mtl --features mtl-mesh-e2e \
    --run-ignored only --no-tests fail --test-threads 1 \
    --success-output immediate -E 'test(native_mesh_proof::)' "$@" 2>&1 | tee "$LOG"
STATUS=${PIPESTATUS[0]}
set -e
crcbl_nextest_plain "$LOG" "${LOG}.plain"
if [ "$STATUS" -ne 0 ]; then
    echo "crcbl mtl mesh e2e: the suite failed (exit $STATUS)" >&2
    exit "$STATUS"
fi
if ! crcbl_nextest_summary "${LOG}.plain" "crcbl mtl mesh e2e" \
    "The mtl-mesh-e2e feature or the ignore attribute stopped matching the tests."; then
    exit 1
fi
echo "crcbl mtl mesh e2e: $CRCBL_NEXTEST_TESTS_RUN tests ran"
if ! crcbl_nextest_teardown_leaks "${LOG}.plain" "crcbl mtl mesh e2e"; then
    exit 1
fi
