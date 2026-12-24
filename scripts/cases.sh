# How the check scripts count their cases, sourced by them (scripts/chart-checks.sh for the
# chart's, scripts/guide-versions.sh, scripts/guide-links.sh, scripts/pipe-readers.sh,
# scripts/fixed-ports.sh): `problem` notes what went wrong in the current case, `finish` closes it with one line, ok or FAILED with
# its problems, and `summary` ends the script with how many cases failed, exiting with 1 when any
# did.

cases=0
failures=0
problems=""

problem() {
  problems+="    $1"$'\n'
}

# Closes a case: prints its line, and what went wrong in it.
finish() {
  cases=$((cases + 1))
  if [ -z "$problems" ]; then
    echo "ok      $1"
  else
    failures=$((failures + 1))
    echo "FAILED  $1"
    printf '%s' "$problems"
  fi
  problems=""
}

# Ends the script: how many cases failed, with 1, or that all passed.
summary() {
  echo
  if [ "$failures" -gt 0 ]; then
    echo "$failures of $cases cases failed"
    exit 1
  fi
  echo "all $cases cases passed"
}
