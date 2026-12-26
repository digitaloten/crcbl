#!/usr/bin/env bash
# Every demo the site builds must be named to the browser gate, in both jobs.
#
# WHY THIS EXISTS
#   `web/run-browser-e2e.sh` is the only check that a demo boots, opens a WebGPU
#   device and puts moving pixels on a canvas. It runs one demo per invocation,
#   so `.github/workflows/pages.yml` names each demo — in the `demos` job's
#   matrix on Linux, and in a step of its own in the macOS job — and a list
#   written by hand is a list that falls behind. It did: `viewer` shipped and
#   its browser gate was never added, so the demo was green in CI for a week
#   without that gate ever running on it once.
#
#   `web/tools/build-pages.mjs` already holds `web/build.sh` and its own DEMOS
#   list to each other. Neither of them knows about the workflow, which is the
#   seam this closes.
#
# WHAT IT CHECKS
#   For every demo in `web/build.sh`'s DEMOS array, `pages.yml` must run the
#   browser gate on it twice: once without `--headless` (the Linux job, inside
#   Xvfb) and once with it (the macOS job, which has no X server). The macOS job,
#   `probe-macos`, is switched off with `if: false`, so only the Linux `demos`
#   job runs these gates today. Its `--headless` steps are still required, so
#   that its list is complete when it comes back.
#
#   The two are read differently because the workflow spells them differently.
#   The Linux gates are a matrix whose `include` rows each run several demos on
#   one runner, and a row's `shares` list names them: a bare slug is a whole
#   demo, `slug:C,E` the groups it makes of one. The macOS job is a list of
#   steps and is grepped for one.
#
#   A demo counts as run by the Linux job only if exactly one row names it
#   whole, or if the groups of its shares add up to every group the driver has
#   after A and B. A split that dropped a letter is a demo whose share of the
#   gate nothing runs, and it would read here as covered. Also refused: a share
#   named twice, one of a demo `web/build.sh` does not build or of a group the
#   driver cannot be asked for, and a `demos` job whose loop no longer runs the
#   gate, that a condition can skip, that passes when it fails, or whose rows
#   are not the matrix's `include`.
#
# It fails when it parses nothing, rather than passing on an empty set — a
# guard whose scope silently matches nothing is the trap this whole family of
# scripts exists to avoid.

set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
build_sh="$repo/web/build.sh"
workflow="$repo/.github/workflows/pages.yml"

for required in "$build_sh" "$workflow"; do
  if [ ! -f "$required" ]; then
    echo "check-browser-gate-demos: $required is missing" >&2
    exit 1
  fi
done

# The DEMOS array's rows are `slug:crate:dir`; the slug is what the gate takes.
demos=()
while IFS= read -r slug; do
  demos+=("$slug")
done < <(sed -n '/^DEMOS=(/,/^)/p' "$build_sh" |
  sed -n 's/^[[:space:]]*"\([a-z0-9_-]*\):.*/\1/p')

if [ "${#demos[@]}" -eq 0 ]; then
  echo "check-browser-gate-demos: parsed no demos out of web/build.sh's DEMOS" >&2
  echo "  array, so this check would pass on anything. Has its shape changed?" >&2
  exit 1
fi

# Every share the `demos` job's rows name: the words of each folded `shares`
# block. Extracted once rather than grepped per demo, so an empty list is caught
# here — where it can say so — rather than reported once per demo.
shares=()
while IFS= read -r share; do
  shares+=("$share")
done < <(awk '
  /^            shares: >-$/ { inside = 1; next }
  inside && /^              [^ ]/ {
    for (i = 1; i <= NF; i++) print $i
    next
  }
  { inside = 0 }
' "$workflow")

if [ "${#shares[@]}" -eq 0 ]; then
  echo "check-browser-gate-demos: parsed no shares out of the demos job's rows" >&2
  echo "  in pages.yml, so every demo below would report missing. Has the job's" >&2
  echo "  shape changed?" >&2
  exit 1
fi

# The rows are only a list until a step runs them. So: the `demos` job's render
# step loops over the row's shares, the loop's own body hands each share to the
# gate, and neither the job nor that step carries a condition that could skip
# it. Comments are dropped and continued lines joined first, so that a call
# commented out does not count.
job=$(sed -n '/^  demos:$/,/^  [a-z]/p' "$workflow" |
  sed -e '/^ *#/d' -e ':join' -e '/\\$/{N;s/\\\n */ /;b join' -e '}')
step=$(sed -n '/^      - name: Render each demo share of the row/,/^      - /p' \
  <<<"$job")
# shellcheck disable=SC2016 # the workflow's own text, not to be expanded here
loop=$(sed -n '/^ *for share in \$SHARES; do$/,/^          done$/p' <<<"$step")

# shellcheck disable=SC2016 # the workflow's own text, not to be expanded here
if ! grep -qF 'SHARES: ${{ matrix.shares }}' <<<"$step" || [ -z "$loop" ]; then
  echo "check-browser-gate-demos: pages.yml's demos job does not loop over its" >&2
  echo "  row's shares, so the rows would name demos that nothing runs." >&2
  exit 1
fi
# shellcheck disable=SC2016 # the workflow's own text, not to be expanded here
if ! grep -qE '^ *if ! CRCBL_WEB_E2E_DEMO=\$demo timeout [^;#]*\./web/run-browser-e2e\.sh \$\{groups:\+--groups "\$groups"\}; then$' \
  <<<"$loop"; then
  echo "check-browser-gate-demos: the demos job's loop in pages.yml does not run" >&2
  echo "  web/run-browser-e2e.sh on each share's demo and groups." >&2
  exit 1
fi
if grep -qE '^    continue-on-error:' <<<"$job" ||
  grep -qE '^        continue-on-error:' <<<"$step"; then
  echo "check-browser-gate-demos: the demos job in pages.yml, or its render step," >&2
  echo "  has \`continue-on-error\`, so a gate that fails would pass the run." >&2
  exit 1
fi
if ! grep -qx '        include:' <<<"$job" || grep -qE '^        exclude:' <<<"$job"; then
  echo "check-browser-gate-demos: the demos job's rows in pages.yml are not its" >&2
  echo "  matrix's \`include\`, so the rows read below may never run." >&2
  exit 1
fi
if grep -qE '^    if:' <<<"$job" || grep -qE '^        if:' <<<"$step"; then
  echo "check-browser-gate-demos: the demos job in pages.yml, or its render step," >&2
  echo "  has an \`if:\`, so the gate can be skipped while the rows still name" >&2
  echo "  every demo." >&2
  exit 1
fi

# The groups a split demo's shares must add up to: every one the driver defines
# after A and B, which each share makes whatever it names. Read from the
# driver's own `GROUPS`, so a group added there is one every split must cover.
driver="$repo/web/tools/browser-e2e.mjs"
all_groups=$(sed -n "s/^const GROUPS = \[\(.*\)\];$/\1/p" "$driver" |
  tr -d "' " | tr ',' '\n' | grep -vx -e A -e B | tr '\n' ' ')
if [ -z "$all_groups" ]; then
  echo "check-browser-gate-demos: could not read GROUPS from $driver" >&2
  exit 1
fi

bad=0
split_count=0
for share in "${shares[@]}"; do
  case " ${demos[*]} " in
    *" ${share%%:*} "*) ;;
    *)
      echo "check-browser-gate-demos: a row of the demos job names '$share'," >&2
      echo "  and web/build.sh builds no demo of that name." >&2
      bad=1
      ;;
  esac
  case "$share" in
    *:*)
      IFS=, read -ra letters <<<"${share#*:}"
      if [ "${#letters[@]}" -eq 0 ]; then
        echo "check-browser-gate-demos: the share '$share' names no group." >&2
        bad=1
      fi
      for letter in "${letters[@]}"; do
        case " $all_groups " in
          *" $letter "*) ;;
          *)
            echo "check-browser-gate-demos: the share '$share' names group" >&2
            echo "  '$letter', which web/tools/browser-e2e.mjs cannot be asked for." >&2
            bad=1
            ;;
        esac
      done
      ;;
  esac
done
repeated=$(printf '%s\n' "${shares[@]}" | sort | uniq -d | tr '\n' ' ')
if [ -n "$repeated" ]; then
  echo "check-browser-gate-demos: the demos job's rows name $repeated" >&2
  echo "  more than once, so it runs twice." >&2
  bad=1
fi

linux=()
for demo in "${demos[@]}"; do
  whole=0
  parts=0
  made=""
  for share in "${shares[@]}"; do
    if [ "$share" = "$demo" ]; then
      whole=$((whole + 1))
    elif [ "${share%%:*}" = "$demo" ]; then
      parts=$((parts + 1))
      made="$made,${share#*:}"
    fi
  done
  if [ "$whole" -gt 0 ] && [ "$parts" -gt 0 ]; then
    echo "check-browser-gate-demos: $demo is named both whole and split, so its" >&2
    echo "  groups run twice." >&2
    bad=1
  fi
  if [ "$parts" -gt 0 ]; then
    split_count=$((split_count + 1))
    overlap=$(tr ',' '\n' <<<"$made" | grep . | sort | uniq -d | tr '\n' ' ')
    if [ -n "$overlap" ]; then
      echo "check-browser-gate-demos: two shares of $demo both make group" >&2
      echo "  $overlap, so it runs twice." >&2
      bad=1
    fi
    for letter in $all_groups; do
      case ",$made," in
        *",$letter,"*) ;;
        *)
          echo "check-browser-gate-demos: $demo is split into $parts share(s) in the" >&2
          echo "  demos job and none of them makes group $letter, so that part of" >&2
          echo "  its browser gate runs nowhere." >&2
          bad=1
          ;;
      esac
    done
  fi
  if [ "$whole" -gt 0 ] || [ "$parts" -gt 0 ]; then
    linux+=("$demo")
  fi
done
if [ "$bad" -ne 0 ]; then
  exit 1
fi

missing=0
for demo in "${demos[@]}"; do
  # The windowed job and the headless one. Counted separately rather than
  # together, so a demo named twice in one job cannot stand in for the other.
  windowed=0
  for named in "${linux[@]}"; do
    if [ "$named" = "$demo" ]; then
      windowed=$((windowed + 1))
    fi
  done
  headless=$(grep -cE \
    "CRCBL_WEB_E2E_DEMO=$demo \./web/run-browser-e2e\.sh --headless" \
    "$workflow" || true)

  if [ "$windowed" -eq 0 ]; then
    echo "check-browser-gate-demos: $demo is built by web/build.sh but no row" >&2
    echo "  of the demos job in pages.yml names it." >&2
    missing=1
  fi
  if [ "$headless" -eq 0 ]; then
    echo "check-browser-gate-demos: $demo is built by web/build.sh but no" >&2
    echo "  --headless browser-gate step in pages.yml runs it." >&2
    missing=1
  fi
done

if [ "$missing" -ne 0 ]; then
  echo >&2
  echo "Add the demo to a row of the demos job and a step to the macOS job in" >&2
  echo ".github/workflows/pages.yml. A demo the" >&2
  echo "browser gate never runs is a demo nothing has checked draws anything." >&2
  exit 1
fi

echo "check-browser-gate-demos: ${#demos[@]} demos, each run by the Linux demos job" \
  "(${split_count} of them split into shares) and listed in the macOS job," \
  "which is switched off"
