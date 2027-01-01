#!/usr/bin/env bash
# Cleanup traps keep the status and signal they are exiting with.
#
#   tools/check-cleanup-traps.sh
#
# A handler registered for `EXIT INT TERM` and starting with `local status=$?`
# exits with whatever the last command returned, not the signal's status: a
# SIGTERM after a successful command leaves 0. The same bug returns in the split
# shape if INT or TERM omits its explicit numeric status, or if EXIT expands
# `$?` inside double quotes when registering the trap. The guarded shape is:
#
#   cleanup() {
#       local status="$1"
#       trap - EXIT INT TERM
#       ...
#       exit "$status"
#   }
#   trap 'cleanup $?' EXIT
#   trap 'cleanup 130' INT
#   trap 'cleanup 143' TERM
#
# `scan_script` checks every tracked `*.sh` file for combined registrations,
# missing/wrong signal statuses on INT/TERM (case-insensitive, quoted or
# numeric), and cleanup EXIT traps that omit deferred `$?`. Negative and
# positive self-tests prove the scanner fires on each bad shape and accepts the
# valid split and `trap -` disarm lines. The live cases prove the old shape
# reproduces the bug, the fixed shape keeps the exit status and runs cleanup
# once, and `crcbl_sample_golden` itself removes both logs and exits 130/143 on
# INT/TERM.

set -euo pipefail

cd "$(dirname "$0")/.."

WORK="$(mktemp -d -t crcbl-cleanup-traps.XXXXXX)"
cleanup() {
  local status="$1"
  trap - EXIT INT TERM
  rm -rf "$WORK"
  exit "$status"
}
trap 'cleanup $?' EXIT
trap 'cleanup 130' INT
trap 'cleanup 143' TERM

fail() {
  printf 'check-cleanup-traps: %s\n' "$*" >&2
  exit 1
}

assert_eq() {
  local what="$1" want="$2" got="$3"
  if [ "$want" != "$got" ]; then
    fail "$what: want $want, got $got"
  fi
  printf 'ok: %s\n' "$what"
}

assert_dir_empty() {
  local what="$1" dir="$2"
  local leftover
  leftover="$(find "$dir" -mindepth 1 -maxdepth 1)"
  if [ -n "$leftover" ]; then
    fail "$what: leftover file(s) in $dir: $leftover"
  fi
  printf 'ok: %s\n' "$what"
}

SIGNAL_RC=0
launch_and_signal() {
  local signal="$1" ready="$2"
  shift 2
  local pid rc=0 tries=0
  # Job control gives the child its own process group and a default SIGINT
  # disposition; without it non-interactive bash starts a background job with
  # SIGINT ignored, and the test would pass without delivering the signal.
  set -m
  "$@" >"$WORK/signal.out" 2>&1 &
  pid=$!
  set +m
  while [ ! -e "$ready" ]; do
    tries=$((tries + 1))
    if [ "$tries" -ge 500 ]; then
      kill -KILL -- -"$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
      if [ -s "$WORK/signal.out" ]; then
        cat "$WORK/signal.out" >&2
      fi
      fail "timed out waiting for $ready"
    fi
    sleep 0.01
  done
  kill -"$signal" -- -"$pid"
  wait "$pid" || rc=$?
  SIGNAL_RC=$rc
}

# Validate one `trap …` command segment (starting at `trap `).
check_trap_segment() {
  local file="$1" lineno="$2" segment="$3"
  local action signals tok upper
  local has_exit=0 has_int=0 has_term=0
  local trap_re="^trap[[:space:]]+(--[[:space:]]+)?('[^']*'|\"[^\"]*\"|[^'\"[:space:]]+)[[:space:]]+([^#;&|]+)"

  # `trap - ...` clears handlers; only a handler registration can lose a
  # signal's exit status.
  case "$segment" in
    trap[[:space:]]-[[:space:]]* | trap[[:space:]]--[[:space:]]-[[:space:]]*)
      return 0
      ;;
  esac

  if [[ ! "$segment" =~ $trap_re ]]; then
    printf '%s:%s: unrecognised trap registration: %s\n' \
      "$file" "$lineno" "$segment" >&2
    return 1
  fi
  action="${BASH_REMATCH[2]}"
  signals="${BASH_REMATCH[3]}"

  for tok in $signals; do
    tok="${tok//\'/}"
    tok="${tok//\"/}"
    upper="${tok^^}"
    case "$upper" in
      EXIT | 0) has_exit=1 ;;
      INT | SIGINT | 2) has_int=1 ;;
      TERM | SIGTERM | 15) has_term=1 ;;
    esac
  done

  if [ "$has_exit" -eq 1 ] && { [ "$has_int" -eq 1 ] || [ "$has_term" -eq 1 ]; }; then
    printf '%s:%s: trap registers EXIT together with INT or TERM\n' \
      "$file" "$lineno" >&2
    return 1
  fi
  if [ "$has_int" -eq 1 ] && [ "$has_term" -eq 1 ]; then
    printf '%s:%s: trap registers INT and TERM together\n' \
      "$file" "$lineno" >&2
    return 1
  fi

  local unquoted_action="$action"
  case "$action" in
    \'*\') unquoted_action="${action:1:${#action}-2}" ;;
    \"*\") unquoted_action="${action:1:${#action}-2}" ;;
  esac

  if [ "$has_int" -eq 1 ]; then
    if [[ ! "$unquoted_action" =~ ^[A-Za-z_][A-Za-z0-9_]*[[:space:]]+130$ ]]; then
      printf '%s:%s: INT trap must call handler with explicit exit status 130: %s\n' \
        "$file" "$lineno" "$segment" >&2
      return 1
    fi
  fi
  if [ "$has_term" -eq 1 ]; then
    if [[ ! "$unquoted_action" =~ ^[A-Za-z_][A-Za-z0-9_]*[[:space:]]+143$ ]]; then
      printf '%s:%s: TERM trap must call handler with explicit exit status 143: %s\n' \
        "$file" "$lineno" "$segment" >&2
      return 1
    fi
  fi
  if [ "$has_exit" -eq 1 ] && [[ "$unquoted_action" =~ cleanup ]]; then
    local escaped_status_re='(^|[^\\])(\\\\)*\\\$\?'
    case "$action" in
      \'*'$?'*\')
        ;;
      \"*'$?'*\")
        if [[ ! "$action" =~ $escaped_status_re ]]; then
          printf '%s:%s: cleanup EXIT trap must pass deferred $?: %s\n' \
            "$file" "$lineno" "$segment" >&2
          return 1
        fi
        ;;
      *)
        printf '%s:%s: cleanup EXIT trap must pass deferred $?: %s\n' \
          "$file" "$lineno" "$segment" >&2
        return 1
        ;;
    esac
  fi

  return 0
}

# Scan one shell script for unsafe EXIT/INT/TERM trap registrations.
scan_script() {
  local file="$1"
  local label="$1"
  local lineno=0 failures=0 line stripped pos rest
  local action_re="^trap[[:space:]]+(--[[:space:]]+)?('[^']*'|\"[^\"]*\"|[^'\"[:space:]]+)"
  local lead_re='^trap[[:space:]]+'
  local sep_trap_re='(^|;|&&|\|\||[[:space:]](then|do|else))[[:space:]]*trap[[:space:]]'
  local chained_trap_re='(;|&&|\|\||[[:space:]](then|do|else))[[:space:]]*trap[[:space:]]'
  local tail_trap_re='(^|.*;|.*&&|.*\|\||.*[[:space:]](then|do|else))[[:space:]]*(trap[[:space:]].*)$'

  while IFS= read -r line || [ -n "$line" ]; do
    lineno=$((lineno + 1))
    stripped="${line#"${line%%[![:space:]]*}"}"
    case "$stripped" in
      '' | '#'*) continue ;;
    esac
    if [[ ! "$stripped" =~ $sep_trap_re ]]; then
      continue
    fi
    rest="$stripped"
    local offset=0
    if [[ "$rest" =~ $lead_re ]]; then
      local lead_len="${#BASH_REMATCH[0]}"
      if ! check_trap_segment "$label" "$lineno" "$rest"; then
        failures=1
      fi
      # Also scan any chained command after the first trap segment.
      if [[ "$rest" =~ $chained_trap_re ]]; then
        rest="${rest:lead_len}"
        offset="$lead_len"
      else
        continue
      fi
    fi
    while [[ "$rest" =~ $tail_trap_re ]]; do
      local match="${BASH_REMATCH[3]}"
      pos=$(( ${#rest} - ${#match} ))
      # Ignore separators and `trap ` tokens inside the first trap's quoted action.
      if [[ "$stripped" =~ $action_re ]]; then
        local action_end="${#BASH_REMATCH[0]}"
        if [ $((pos + offset)) -lt "$action_end" ]; then
          break
        fi
      fi
      if ! check_trap_segment "$label" "$lineno" "$match"; then
        failures=1
      fi
      if [ "$pos" -le 0 ]; then
        break
      fi
      rest="${rest:0:pos}"
      rest="${rest%"${rest##*[![:space:]]}"}"
      rest="${rest%;}"
      rest="${rest%&&}"
      rest="${rest%||}"
    done
  done < "$file"

  return "$failures"
}

# --- scanner self-tests -----------------------------------------------------

assert_scan_fails() {
  local what="$1" content="$2"
  local fixture="$WORK/scan-bad.sh"
  printf '%s\n' "$content" > "$fixture"
  if scan_script "$fixture" 2>"$WORK/scan.err"; then
    fail "scanner accepted bad shape: $what"
  fi
  printf 'ok: scanner rejects %s\n' "$what"
}

assert_scan_passes() {
  local what="$1" content="$2"
  local fixture="$WORK/scan-ok.sh"
  printf '%s\n' "$content" > "$fixture"
  if ! scan_script "$fixture" 2>"$WORK/scan.err"; then
    fail "scanner rejected valid shape ($what): $(cat "$WORK/scan.err")"
  fi
  printf 'ok: scanner accepts %s\n' "$what"
}

assert_scan_fails "combined EXIT INT TERM" \
  "trap cleanup EXIT INT TERM"
assert_scan_fails "combined INT TERM" \
  "trap 'cleanup 130' INT TERM"
assert_scan_fails "lowercase combined exit int term" \
  "trap cleanup exit int term"
assert_scan_fails "quoted INT signal" \
  "trap cleanup 'INT'"
assert_scan_fails "numeric signal 2" \
  "trap cleanup 2"
assert_scan_fails "numeric combined 0 2 15" \
  "trap cleanup 0 2 15"
sep=';'
assert_scan_fails "compound line with bad trap" \
  "true${sep} trap cleanup EXIT INT TERM"
assert_scan_fails "chained valid EXIT then bad INT" \
  "trap 'cleanup \$?' EXIT${sep} trap cleanup INT"
assert_scan_fails "EXIT with || in action then bad INT" \
  "trap 'kill \"\$PID\" 2>/dev/null || true' EXIT${sep} trap cleanup INT"
assert_scan_fails "bare INT handler" \
  "trap cleanup INT"
assert_scan_fails "bare TERM handler" \
  "trap cleanup TERM"
assert_scan_fails "INT passing \$?" \
  "trap 'cleanup \$?' INT"
assert_scan_fails "TERM passing \$?" \
  "trap 'cleanup \$?' TERM"
assert_scan_fails "INT with swapped 143" \
  "trap 'cleanup 143' INT"
assert_scan_fails "TERM with swapped 130" \
  "trap 'cleanup 130' TERM"
assert_scan_fails "INT with extra code around 130" \
  "trap 'foo=130; cleanup \$?' INT"
assert_scan_fails "bare cleanup EXIT handler" \
  "trap cleanup EXIT"
assert_scan_fails "double-quoted cleanup EXIT \$?" \
  "trap \"cleanup \$?\" EXIT"
assert_scan_fails "double-quoted cleanup EXIT \\\\\$?" \
  "trap \"cleanup \\\\\$?\" EXIT"
assert_scan_fails "if-then with bad INT trap" \
  "if true${sep} then trap cleanup INT${sep} fi"
assert_scan_fails "unclosed quote in trap action" \
  "trap 'cleanup 130"
assert_scan_fails "option terminator before bad EXIT handler" \
  "trap -- cleanup EXIT"
assert_scan_passes "valid split traps and disarm" \
  "$(printf "%s\n%s\n%s\n%s\n" \
    "trap - EXIT INT TERM" \
    "trap 'cleanup \$?' EXIT" \
    "trap 'cleanup 130' INT" \
    "trap 'cleanup 143' TERM")"
assert_scan_passes "double-quoted escaped cleanup EXIT \\\$?" \
  "trap \"cleanup \\\$?\" EXIT"
assert_scan_passes "EXIT trap with || inside quoted action" \
  "trap 'kill \"\$PID\" 2>/dev/null || true' EXIT"
or_op='||'
assert_scan_passes "EXIT trap with || trap inside quoted action" \
  "trap 'kill \"\$PID\" ${or_op} trap bad INT' EXIT"

# --- static check over tracked shell scripts --------------------------------

static_failures=0
mapfile -t tracked_scripts < <(git ls-files '*.sh')
if [ "${#tracked_scripts[@]}" -eq 0 ]; then
  printf 'check-cleanup-traps: no tracked shell scripts\n' >&2
  exit 2
fi
for file in "${tracked_scripts[@]}"; do
  if ! scan_script "$file"; then
    static_failures=1
  fi
done
if [ "$static_failures" -ne 0 ]; then
  exit 1
fi
printf 'ok: all tracked shell scripts keep explicit EXIT/INT/TERM statuses\n'

# --- old shape reproduces the bug ------------------------------------------

old_fixture="$WORK/old-trap.sh"
cat >"$old_fixture" <<'OLD_FIXTURE'
#!/usr/bin/env bash
set -euo pipefail
cleanup() {
    local status=$?
    exit "$status"
}
OLD_FIXTURE
old_signals='EXIT INT TERM'
printf '%s\n' "trap cleanup $old_signals" >>"$old_fixture"
cat >>"$old_fixture" <<'OLD_FIXTURE'
: a succeeding command
echo ready > "$1"
while true; do :; done
OLD_FIXTURE
old_ready="$WORK/old-ready"
rm -f "$old_ready"
launch_and_signal TERM "$old_ready" bash "$old_fixture" "$old_ready"
assert_eq "old combined trap exits 0 on SIGTERM" 0 "$SIGNAL_RC"

# --- fixed shape ------------------------------------------------------------

fixed_fixture="$WORK/fixed-trap.sh"
cat >"$fixed_fixture" <<'FIXED_FIXTURE'
#!/usr/bin/env bash
set -euo pipefail
marker="$1"
mode="$2"
ready="$3"
cleanup() {
    local status="$1"
    trap - EXIT INT TERM
    printf "%s\n" "$status" >> "$marker"
    exit "$status"
}
trap 'cleanup $?' EXIT
trap 'cleanup 130' INT
trap 'cleanup 143' TERM
case "$mode" in
    normal) : ;;
    exit7) exit 7 ;;
    fail) sh -c "exit 2" ;;
    signal) echo ready > "$ready"; while true; do :; done ;;
    *) exit 99 ;;
esac
FIXED_FIXTURE

fixed_case() {
  local mode="$1" want="$2"
  local marker="$WORK/marker-$mode"
  local ready="$WORK/ready-$mode"
  : > "$marker"
  rm -f "$ready"
  local rc=0
  bash "$fixed_fixture" "$marker" "$mode" "$ready" || rc=$?
  assert_eq "$mode exit status" "$want" "$rc"
  assert_eq "$mode cleanup ran once" 1 "$(wc -l < "$marker" | tr -d ' ')"
  assert_eq "$mode cleanup saw status" "$want" "$(cat "$marker")"
}

fixed_case normal 0
fixed_case exit7 7
fixed_case fail 2

for signal_code in 'INT 130' 'TERM 143'; do
  read -r signal want <<<"$signal_code"
  marker="$WORK/marker-$signal"
  ready="$WORK/ready-$signal"
  : > "$marker"
  rm -f "$ready"
  launch_and_signal "$signal" "$ready" \
    bash "$fixed_fixture" "$marker" signal "$ready"
  assert_eq "$signal exit status" "$want" "$SIGNAL_RC"
  assert_eq "$signal cleanup ran once" 1 "$(wc -l < "$marker" | tr -d ' ')"
  assert_eq "$signal cleanup saw status" "$want" "$(cat "$marker")"
done

# --- real tools/run-sample-golden.sh traps and cleanup ----------------------

golden_tmp="$WORK/golden-tmp"
golden_bin="$WORK/golden-bin"
mkdir -p "$golden_tmp" "$golden_bin"

cat >"$golden_bin/cargo" <<'STUB_CARGO'
#!/usr/bin/env bash
case "${STUB_MODE:-normal}" in
    normal)
        printf 'probe golden: device on stub\n'
        printf '     Summary [   0.01s] 1 test run: 1 passed, 0 skipped\n'
        exit 0
        ;;
    fail)
        exit 7
        ;;
    signal)
        echo ready > "$GOLDEN_READY"
        while true; do :; done
        ;;
    *)
        exit 99
        ;;
esac
STUB_CARGO
chmod +x "$golden_bin/cargo"

golden_driver="$WORK/golden-driver.sh"
cat >"$golden_driver" <<'GOLDEN_DRIVER'
#!/usr/bin/env bash
set -euo pipefail
root="$1"
source "$root/tools/run-sample-golden.sh"
crcbl_sample_golden probe
GOLDEN_DRIVER

golden_root="$PWD"

run_golden_case() {
  local mode="$1" want="$2"
  local rc=0
  find "$golden_tmp" -mindepth 1 -maxdepth 1 -exec rm -rf {} +
  env -u CRCBL_VK_ICD \
    TMPDIR="$golden_tmp" \
    PATH="$golden_bin:$PATH" \
    CRCBL_GPU=mtl \
    STUB_MODE="$mode" \
    bash "$golden_driver" "$golden_root" >/dev/null 2>&1 || rc=$?
  assert_eq "crcbl_sample_golden $mode exit" "$want" "$rc"
  assert_dir_empty "crcbl_sample_golden $mode logs removed" "$golden_tmp"
}

run_golden_case normal 0
run_golden_case fail 7

for signal_code in 'INT 130' 'TERM 143'; do
  read -r signal want <<<"$signal_code"
  ready="$WORK/golden-ready-$signal"
  rm -f "$ready"
  find "$golden_tmp" -mindepth 1 -maxdepth 1 -exec rm -rf {} +
  launch_and_signal "$signal" "$ready" \
    env -u CRCBL_VK_ICD \
    TMPDIR="$golden_tmp" \
    PATH="$golden_bin:$PATH" \
    CRCBL_GPU=mtl \
    STUB_MODE=signal \
    GOLDEN_READY="$ready" \
    bash "$golden_driver" "$golden_root"
  assert_eq "crcbl_sample_golden $signal exit" "$want" "$SIGNAL_RC"
  assert_dir_empty "crcbl_sample_golden $signal logs removed" "$golden_tmp"
done

printf 'check-cleanup-traps: all checks passed\n'
