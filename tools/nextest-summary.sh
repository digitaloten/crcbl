#!/usr/bin/env bash
# Reading nextest's summary line and the backends' teardown-leak report, for
# every harness that has to prove its suite ran and left nothing alive.
#
# **Sourced, never run.** It defines functions and sets one variable in the
# caller's shell, which is what each of the eight e2e harnesses did when they
# carried this inline:
#
#   source "${REPO_ROOT}/tools/nextest-summary.sh"
#   crcbl_nextest_plain "$OUTPUT" "$PLAIN"
#   if ! crcbl_nextest_summary "$PLAIN" "crcbl e2e"; then
#       exit 1
#   fi
#   echo "crcbl e2e: $CRCBL_NEXTEST_TESTS_RUN tests ran"
#
# It lives at the top level rather than under a crate because it is nobody's
# crate knowledge. `crates/crcbl-vk/tests/vulkan-icd.sh` is the model for the
# convention and sits where it does because *which manifest names a driver* is
# `crcbl-vk`'s subject; how nextest spells its own totals is the subject of the
# test runner, and its callers span the apps and crates that have a harness.
#
# # Why this is a function and not the four lines it replaces
#
# Because it already was those four lines, eight times, and they drifted into
# three different behaviours — which is how the bug below survived in five of
# them:
#
#   Summary [ 0.1s] 15 tests run: 15 passed, 0 skipped     a complete run
#   Summary [ 0.1s] 2/15 tests run: 2 passed, 0 skipped    one nextest cancelled
#
# `grep -Eo '[0-9]+ tests? run' | grep -Eo '^[0-9]+'` reads the digits
# immediately before the words, which in the second shape is the **total**. So a
# run that stopped after two of fifteen reported a healthy fifteen and the gate
# passed a run in which thirteen tests never executed. `run-cli-e2e.sh`,
# `run-wgpu-e2e.sh`, `run-vk-e2e.sh`, `run-wayland-e2e.sh` and `run-x11-e2e.sh`
# all did that. `run-dx12-e2e.sh` had the fix; `run-mtl-e2e.sh` and
# `run-render-e2e.sh` rejected the cut-short shape only as a side effect of an
# anchored pattern the `/` happened to break, and so reported "zero tests run"
# about a run that had in fact run some.
#
# One copy is also the only way the shell test next to this file is worth
# anything: it feeds these functions the summary shapes nextest emits and
# asserts what each one does, which is a thing eight inline copies cannot have.

# Strip ANSI colour and NUL bytes from a nextest log into a plain-text copy.
#
# CI sets `CARGO_TERM_COLOR: always`, so nextest emits the count as
# `\e[1m15\e[0m tests run` and a plain-text match sees no digits next to "tests
# run" at all. Every harness learnt that from a guard firing on a run where
# everything had passed.
#
# The NUL bytes are dropped here because GNU grep takes a file holding one for
# binary: a match is silent or absent depending on its flags, so every grep on
# a copy that still held a NUL byte would need `-a`. Dropping them at the plain
# copy leaves the greps that read it ordinary; only a raw log still needs `-a`.
# `LC_ALL=C` keeps `tr` byte-wise on every BSD and GNU build, and `\000` is the
# three-digit octal form both accept.
#
# The destination is the caller's to name because several harnesses grep that
# same copy afterwards for their adapter, driver or validation lines.
crcbl_nextest_plain() {
    local raw="$1" plain="$2"
    (
        set -o pipefail
        LC_ALL=C tr -d '\000' <"$raw" |
            LC_ALL=C sed -E $'s/\033\\[[0-9;]*[a-zA-Z]//g' >"$plain"
    )
}

# Read the test count out of a colour-stripped nextest log, and refuse anything
# that is not a complete run of at least one test.
#
#   crcbl_nextest_summary <plain-log> <label> [extra line for the zero case…]
#
# Sets `CRCBL_NEXTEST_TESTS_RUN` and returns 0 when the log ends in a complete
# run; otherwise prints why to stderr and returns 1.
#
# **It returns rather than exiting**, which is where it parts company with
# `vulkan-icd.sh`'s convention: the compositor harnesses have a log tail to
# print before they go, and `crcbl-vk`'s has a golden-diff directory to name. A
# helper that exited the caller's shell would take those with it. Every caller
# therefore spells the failure `if ! crcbl_nextest_summary …; then … exit 1; fi`
# — a bare call under `set -e` would abort before the tail was printed.
#
# The trailing arguments are the caller's own account of *why* its suite might
# have run nothing, indented under the zero message: a feature gate and an
# `#[ignore]` are two different ways to select no tests and only the harness
# knows which ones it turned on.
crcbl_nextest_summary() {
    local plain="$1" label="$2"
    shift 2

    CRCBL_NEXTEST_TESTS_RUN=""

    # Anchored on nextest's own summary line rather than on the words alone.
    # These suites run with `--no-capture` and `--success-output immediate`, so
    # the log carries whatever the tests themselves printed, and "12 tests run"
    # in a test's output is not a summary. `run-mtl-e2e.sh` and
    # `run-render-e2e.sh` have anchored this way through every green CI run they
    # have had, so the anchor is known to match what nextest actually emits.
    local summary counts line
    # `-a` is for a raw log handed straight to this helper: the NUL fixture in
    # `tools/nextest-summary-test.sh` is one. A `crcbl_nextest_plain` copy has
    # its NUL bytes dropped, so every harness reads it without `-a`.
    summary="$(grep -aEo 'Summary \[[^]]*\] +([0-9]+/)?[0-9]+ tests? run' "$plain" \
        | tail -1 || true)"
    if [ -z "$summary" ]; then
        echo "${label}: nextest printed no test count at all — the gate is not gating" >&2
        return 1
    fi

    # `Summary [   0.014s] 2/15 tests run` -> `2/15`. The singular is nextest's
    # for a one-test run.
    counts="${summary% tests run}"
    counts="${counts% test run}"
    counts="${counts##* }"

    # A `<ran>/<total>` pair is the cancelled shape. It is read here rather than
    # left to the exit status because the two answer different questions: the
    # status says whether what ran passed, and this says whether what ran was
    # all of it.
    if [ "$counts" != "${counts#*/}" ]; then
        echo "${label}: the run was cancelled after ${counts%%/*} of ${counts#*/} tests —" >&2
        echo "  the rest never executed, so a green count here would be a lie" >&2
        return 1
    fi

    if [ "$counts" -eq 0 ]; then
        echo "${label}: the suite reported no tests run — the gate is not gating" >&2
        for line in "$@"; do
            echo "  $line" >&2
        done
        return 1
    fi

    # The out-parameter, and the only place it is set. Nothing in this file
    # reads it — every reader is in the harness that sourced this one, which is
    # what shellcheck cannot see from here and what `shellcheck -x` on any
    # caller does.
    # shellcheck disable=SC2034
    CRCBL_NEXTEST_TESTS_RUN="$counts"
}

# Refuse a nextest log that reports objects alive at device teardown.
#
#   crcbl_nextest_teardown_leaks <plain-log> <label>
#
# Returns 0 and prints `<label>: every device was destroyed with nothing left
# alive` when the log holds no such line. Otherwise prints why to stderr and
# returns 1.
#
# **The expectation is zero lines, not a judgement call.** The backends warn
# when a device is destroyed with objects still alive, naming their kinds and
# formats, and a warning fails nothing. Every test in a gated suite destroys
# what it creates, so a line here names a test that stopped doing so. A test
# that must leave an object alive has to be given its own expectation
# deliberately rather than hiding inside a warning nobody reads.
#
# **Run it only after nextest passed and its summary was accepted.** Leftovers
# from a panicking test are a consequence of its failure, and the run is
# already red without this; checking the summary first also keeps a zero-test
# or cancelled run from reaching a clean leak report.
#
# **It can only see a line that was logged.** The line is a `warn!`, so a
# `CRCBL_LOG` that drops warnings (`off` or `error`, whether for everything or
# for the backend's own module) makes a leaking run look clean. The default,
# `info`, lets it through.
#
# The verdict is grep's exit status: 0 is matching lines, 1 is no matches, and
# anything above 1 is a read failure (a missing or unreadable log) that must
# end red rather than look like a clean run. Whether text came out does not
# decide it, because GNU grep takes a log with a NUL byte in it for binary and
# can match without printing the line. `-a` is for a raw log handed straight to
# this helper, as `tools/nextest-summary-test.sh` does with its NUL fixture; a
# `crcbl_nextest_plain` copy has its NUL bytes dropped already.
crcbl_nextest_teardown_leaks() {
    local plain="$1" label="$2"
    local leaks line status=0
    leaks="$(grep -aF 'object(s) still alive at device teardown' "$plain")" || status=$?
    if [ "$status" -gt 1 ]; then
        echo "${label}: could not read ${plain} for teardown leaks (grep exit ${status})" >&2
        return 1
    fi
    if [ "$status" -eq 0 ]; then
        echo "${label}: a device was destroyed with objects still alive:" >&2
        while IFS= read -r line; do
            echo "                $line" >&2
        done <<<"$leaks"
        echo "              The run's own teardown reporter wrote that. Destroy the" >&2
        echo "              objects where they were made — the kinds above are what" >&2
        echo "              it saw — rather than leaving the line in the log for" >&2
        echo "              somebody to notice." >&2
        return 1
    fi
    echo "${label}: every device was destroyed with nothing left alive"
}
