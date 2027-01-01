#!/usr/bin/env bash
# The test for `tools/nextest-summary.sh` and its PowerShell twin,
# `tools/nextest-summary.ps1`.
#
#   tools/nextest-summary-test.sh
#
# Every e2e harness in this repository decides whether its suite really ran by
# calling one of those helpers, and a guard nothing exercises is worse than no
# guard — `docs/process.md` makes that the rule and this file is the
# helpers' half of it. The five bugs the bash helper was extracted to fix were
# all in code that had never been fed anything but a healthy log.
#
# So the fixtures here are the shapes nextest actually emits, including the two
# that cost a gate: the cut-short `<ran>/<total>` summary, and a summary wrapped
# in the colour escapes CI's `CARGO_TERM_COLOR: always` produces. Prints one line
# per case and exits non-zero if any assertion failed.
#
# # Two legs, one set of fixtures
#
# The Windows harnesses cannot source a bash file, so the summary guard exists
# twice. Every summary case runs through both helpers against the same log and
# asserts the same outcome from each, which is what stops the two copies
# drifting: a fix to one that is not made to the other fails here. `pwsh` being
# absent is a failure, not a skip — a leg that quietly does not run is the
# silently-skipped gate this file exists to prevent. GitHub's `ubuntu-latest`
# image ships `pwsh`. The teardown-leak helper has no PowerShell caller and no
# twin there, so its cases run against the bash helper alone.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=tools/nextest-summary.sh
source "${REPO_ROOT}/tools/nextest-summary.sh"

WORK="$(mktemp -d -t crcbl-nextest-summary-test.XXXXXX)"
cleanup() {
    local status="$1"
    trap - EXIT INT TERM
    rm -rf "$WORK"
    exit "$status"
}
trap 'cleanup $?' EXIT
trap 'cleanup 130' INT
trap 'cleanup 143' TERM

ERRLOG="${WORK}/stderr"
FAILURES=0

# `pwsh` is a native program on Windows and does not read Git Bash's `/tmp/…`
# paths; everywhere else a path is already native.
native_path() {
    if command -v cygpath >/dev/null 2>&1; then
        cygpath -w "$1"
    else
        printf '%s' "$1"
    fi
}

# The pwsh leg's entry point: dot-source the helper and call it the way the
# harnesses do, printing the count on stdout and exiting 1 on a rejection.
PWSH_DRIVER="${WORK}/driver.ps1"
cat >"$PWSH_DRIVER" <<'PS1'
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$helper, $mode, $path, $rest = $args
. $helper
switch ($mode) {
    'plain' {
        $plain = ConvertTo-CrcblNextestPlain -Text (Get-Content -Raw -Path $path)
        Set-Content -NoNewline -Path $rest -Value $plain
    }
    'summary' {
        $label, $reasons = $rest
        $ran = Get-CrcblNextestTestsRun -Plain (Get-Content -Raw -Path $path) `
            -Label $label -ZeroReason @($reasons | Where-Object { $null -ne $_ })
        if ($null -eq $ran) {
            exit 1
        }
        $ran
    }
    default {
        throw "unknown mode '$mode'"
    }
}
PS1
PWSH_HELPER="$(native_path "${REPO_ROOT}/tools/nextest-summary.ps1")"
PWSH_DRIVER="$(native_path "$PWSH_DRIVER")"

pwsh_driver() {
    local mode="$1" path="$2"
    shift 2
    pwsh -NoProfile -NonInteractive -File "$PWSH_DRIVER" \
        "$PWSH_HELPER" "$mode" "$(native_path "$path")" "$@"
}

# Run the current `$LEG`'s helper, setting `RC`, `COUNT` and `ERR`, with stderr
# captured rather than printed, since a rejected fixture is a pass here. The
# bash helper runs in *this* shell — it sets `CRCBL_NEXTEST_TESTS_RUN` and the
# point is to read it.
run_summary() {
    RC=0
    case "$LEG" in
        bash)
            crcbl_nextest_summary "$@" 2>"$ERRLOG" || RC=$?
            COUNT="$CRCBL_NEXTEST_TESTS_RUN"
            ;;
        pwsh)
            local log="$1"
            shift
            COUNT="$(pwsh_driver summary "$log" "$@" 2>"$ERRLOG")" || RC=$?
            # pwsh ends its lines in CRLF on Windows.
            COUNT="${COUNT%$'\r'}"
            ;;
    esac
    ERR="$(cat "$ERRLOG")"
}

# Run the bash-only teardown-leak helper, capturing its stdout and stderr.
run_leaks() {
    RC=0
    OUTLOG="${WORK}/leaks-stdout"
    crcbl_nextest_teardown_leaks "$1" "crcbl test" >"$OUTLOG" 2>"$ERRLOG" || RC=$?
    OUT="$(cat "$OUTLOG")"
    ERR="$(cat "$ERRLOG")"
}

strip_colour() {
    case "$LEG" in
        bash) crcbl_nextest_plain "$1" "$2" ;;
        pwsh) pwsh_driver plain "$1" "$(native_path "$2")" ;;
    esac
}

check() {
    local what="$1" want="$2" got="$3"
    if [ "$want" = "$got" ]; then
        echo "ok: [${LEG}] ${what}"
    else
        echo "FAILED: [${LEG}] ${what}" >&2
        echo "  want: ${want}" >&2
        echo "  got:  ${got}" >&2
        FAILURES=$((FAILURES + 1))
    fi
}

check_contains() {
    local what="$1" needle="$2" haystack="$3"
    case "$haystack" in
        *"$needle"*) echo "ok: [${LEG}] ${what}" ;;
        *)
            echo "FAILED: [${LEG}] ${what}" >&2
            echo "  expected to contain: ${needle}" >&2
            echo "  in: ${haystack}" >&2
            FAILURES=$((FAILURES + 1))
            ;;
    esac
}

# --- the fixtures -----------------------------------------------------------

# 1. A healthy complete run.
cat >"${WORK}/complete.log" <<'LOG'
    Starting 15 tests across 3 binaries
        PASS [   0.011s] crcbl-vk vk_e2e::mesh
------------
     Summary [   0.014s] 15 tests run: 15 passed, 0 skipped
LOG

# 2. A run nextest cancelled part-way. The bug the helpers exist for: `15` sits
# immediately before "tests run" here too, so a pattern that reads only those
# digits calls this a healthy fifteen.
cat >"${WORK}/cancelled.log" <<'LOG'
    Starting 15 tests across 3 binaries
        FAIL [   0.011s] crcbl-vk vk_e2e::mesh
   Canceling due to test failure
------------
     Summary [   0.014s] 2/15 tests run: 1 passed, 1 failed, 13 skipped
LOG

# 3. A run that selected nothing.
cat >"${WORK}/zero.log" <<'LOG'
    Starting 0 tests across 3 binaries
------------
     Summary [   0.001s] 0 tests run: 0 passed, 41 skipped
LOG

# 4. No summary at all.
cat >"${WORK}/nosummary.log" <<'LOG'
    Starting 15 tests across 3 binaries
error: creating test list failed
LOG

# 5. A summary wrapped in ANSI colour. Real escape bytes, via `printf '\033'` —
# CI sets `CARGO_TERM_COLOR: always` and this is the shape that made every
# harness grow a colour-stripped copy. A literal backslash-e would test nothing
# but this file's own quoting.
printf '\033[32m     Summary\033[0m [   0.014s] \033[1m15\033[0m tests run: \033[32m15 passed\033[0m, 0 skipped\n' \
    >"${WORK}/coloured.log"
if grep -q 'Summary \[' "${WORK}/coloured.log"; then
    echo "FAILED: the coloured fixture is not actually coloured" >&2
    FAILURES=$((FAILURES + 1))
else
    echo "ok: the coloured fixture defeats a match on the raw log"
fi

# 6. Several summaries, the last one counts. nextest prints one per run, and a
# harness that runs it twice into one log has two. The last is the one the
# harness is gating on, which is what every copy of this guard did with its
# `tail -1`.
cat >"${WORK}/multi.log" <<'LOG'
     Summary [   0.014s] 15 tests run: 15 passed, 0 skipped
     Summary [   0.002s] 7 tests run: 7 passed, 0 skipped
LOG

# 7. nextest's singular.
cat >"${WORK}/one.log" <<'LOG'
     Summary [   0.014s] 1 test run: 1 passed, 0 skipped
LOG

# 8. A teardown leak report, in the shape `crcbl-vk` writes when a device
# destructor finds objects still alive: the kinds, then the formats of any
# images and views, then the deletion queue. Two lines prove every match is
# printed rather than only whether one exists.
cat >"${WORK}/leaks.log" <<'LOG'
    Starting 15 tests across 3 binaries
     Summary [   0.014s] 15 tests run: 15 passed, 0 skipped
    [   0.0549s WARN  crcbl_vk::device::teardown] crcbl-vk: 2 object(s) still alive at device teardown (2 buffer), and 0 still parked in the deletion queue
    [   0.1234s WARN  crcbl_vk::device::teardown] crcbl-vk: 1 object(s) still alive at device teardown (1 image, 1 image view; 1 image D32Float, 1 image view D32Float), and 3 still parked in the deletion queue
LOG

# 9. The same report behind a NUL byte, which a test can print. GNU grep then
# takes the log for binary: without `-a` it matches, exits 0 and prints no
# line, so a check that looks for text reads a leak as a clean run.
{
    printf 'a test printed \000 this\n'
    cat "${WORK}/leaks.log"
} >"${WORK}/leaks-nul.log"

# 10. A complete summary behind a NUL byte. GNU grep without `-a` reports no
# test count for the whole log, hiding the summary; the gate must still read it.
{
    printf 'a test printed \000 this\n'
    cat "${WORK}/complete.log"
} >"${WORK}/complete-nul.log"

# 11. A coloured summary behind a NUL byte, for the plain-copy helper: both
# bytes it removes are present, and a copy that leaves the NUL in puts every
# grep that reads it back on `-a`.
{
    printf 'a test printed \000 this\n'
    cat "${WORK}/coloured.log"
} >"${WORK}/coloured-nul.log"

# --- the cases, once per leg ------------------------------------------------

run_cases() {
    run_summary "${WORK}/complete.log" "crcbl test"
    check "a complete run is accepted" 0 "$RC"
    check "a complete run reports its count" 15 "$COUNT"

    run_summary "${WORK}/complete-nul.log" "crcbl test"
    check "a complete run behind a NUL byte is accepted" 0 "$RC"
    check "a complete run behind a NUL byte reports its count" 15 "$COUNT"

    run_summary "${WORK}/cancelled.log" "crcbl test"
    check "a cancelled run is rejected" 1 "$RC"
    check "a cancelled run reports no count" "" "$COUNT"
    check_contains "the cancelled message names how many of how many ran" \
        "cancelled after 2 of 15 tests" "$ERR"

    run_summary "${WORK}/zero.log" "crcbl test" "the feature gate stopped matching."
    check "a zero-test run is rejected" 1 "$RC"
    check_contains "the zero message names the trap" "reported no tests run" "$ERR"
    check_contains "the zero message carries the caller's own reason" \
        "the feature gate stopped matching." "$ERR"

    run_summary "${WORK}/nosummary.log" "crcbl test"
    check "a log with no summary is rejected" 1 "$RC"
    check_contains "the absent-summary message says so, rather than claiming zero" \
        "printed no test count at all" "$ERR"

    strip_colour "${WORK}/coloured.log" "${WORK}/coloured.${LEG}.log"
    run_summary "${WORK}/coloured.${LEG}.log" "crcbl test"
    check "a colour-stripped summary is accepted" 0 "$RC"
    check "a colour-stripped summary reports its count" 15 "$COUNT"

    strip_colour "${WORK}/coloured-nul.log" "${WORK}/coloured-nul.${LEG}.log"
    check "the plain copy drops NUL bytes as well as colour" 0 \
        "$(LC_ALL=C tr -cd '\000' <"${WORK}/coloured-nul.${LEG}.log" | wc -c | tr -d ' ')"
    run_summary "${WORK}/coloured-nul.${LEG}.log" "crcbl test"
    check "a colour- and NUL-stripped summary is accepted" 0 "$RC"
    check "a colour- and NUL-stripped summary reports its count" 15 "$COUNT"

    run_summary "${WORK}/multi.log" "crcbl test"
    check "several summaries take the last" 7 "$COUNT"

    run_summary "${WORK}/one.log" "crcbl test"
    check "a one-test run is accepted" 0 "$RC"
    check "a one-test run reports its count" 1 "$COUNT"
}

LEG=bash
run_cases

LEG=pwsh
if command -v pwsh >/dev/null 2>&1; then
    run_cases
else
    echo "FAILED: [pwsh] pwsh is not on PATH, so the PowerShell guard went untested" >&2
    FAILURES=$((FAILURES + 1))
fi

# The leak helper is bash-only, so these cases do not run through `LEG`'s
# pwsh driver; label their output with the leg that actually ran.
LEG=bash
run_leaks "${WORK}/complete.log"
check "a log with no teardown leak is accepted" 0 "$RC"
check_contains "the clean leak report names the label and the result" \
    "crcbl test: every device was destroyed with nothing left alive" "$OUT"
check "the clean leak report writes nothing to stderr" "" "$ERR"

run_leaks "${WORK}/leaks.log"
check "a teardown leak is rejected" 1 "$RC"
check_contains "the leak message names the teardown report" \
    "a device was destroyed with objects still alive" "$ERR"
check_contains "every leak line is printed (first)" \
    "2 object(s) still alive at device teardown (2 buffer)" "$ERR"
check_contains "every leak line is printed (second)" \
    "1 object(s) still alive at device teardown (1 image, 1 image view; 1 image D32Float" "$ERR"

run_leaks "${WORK}/leaks-nul.log"
check "a teardown leak behind a NUL byte is rejected" 1 "$RC"
check "a teardown leak behind a NUL byte writes no clean report" "" "$OUT"
check_contains "a leak line behind a NUL byte is still printed" \
    "2 object(s) still alive at device teardown (2 buffer)" "$ERR"

line="the caller's own"
run_leaks "${WORK}/leaks.log"
check "the leak helper leaves the caller's variables alone" "the caller's own" "$line"

run_leaks "${WORK}/missing.log"
check "an unreadable leak log is rejected" 1 "$RC"
check "an unreadable leak log writes no clean report" "" "$OUT"
check_contains "a read failure says the log could not be read" "could not read" "$ERR"
check_contains "a read failure records grep's exit status" "grep exit 2" "$ERR"

if [ "$FAILURES" -ne 0 ]; then
    echo "crcbl nextest-summary test: ${FAILURES} assertion(s) failed" >&2
    exit 1
fi
echo "crcbl nextest-summary test: every case passed"
