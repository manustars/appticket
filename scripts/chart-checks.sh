# The checks that the chart's add-on test scripts (scripts/chart-zabbix.sh and
# scripts/chart-meshcentral.sh) and the guides' check (scripts/chart-guides.sh) share, sourced
# by them from the repository's root: the chart's directory and a work directory removed at exit,
# then the helpers that render the chart, look into what it rendered and count the cases, each
# closed by `finish`, and `summary`, which ends the script. Needs `helm` only.
#
# Environment: CHART (the chart's directory, deploy/chart).

chart=${CHART:-deploy/chart}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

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

# Renders the chart as release `hd` into $work/all.yaml, with the given helm arguments.
render() {
  if ! helm template hd "$chart" "$@" > "$work/raw.yaml" 2> "$work/error.txt"; then
    problem "helm template failed: $(tr '\n' ' ' < "$work/error.txt")"
    : > "$work/all.yaml"
    return
  fi
  tr -d '\r' < "$work/raw.yaml" > "$work/all.yaml"
}

# The rendered documents of one template, such as `template core.yaml`.
template() {
  awk -v source="# Source: hd/templates/$1" '
    /^# Source: / { wanted = ($0 == source) }
    wanted { print }
  ' "$work/all.yaml"
}

# The rendered document of TEMPLATE whose metadata names NAME and whose kind is KIND.
document() {
  template "$1" | awk -v kind="kind: $2" -v name="  name: $3" '
    /^---$/ { if (keep) printf "%s", doc; doc = ""; keep = 0; is_kind = 0; next }
    { doc = doc $0 "\n" }
    $0 == kind { is_kind = 1 }
    is_kind && $0 == name { keep = 1 }
    END { if (keep) printf "%s", doc }
  '
}

# expect_line TEMPLATE LINE: a whole line of what a template rendered, indentation included.
expect_line() {
  if ! template "$1" | grep -qFx -- "$2"; then
    problem "$1: no line '$2'"
  fi
}

expect_no_line() {
  if template "$1" | grep -qFx -- "$2"; then
    problem "$1: unexpected line '$2'"
  fi
}

# expect_lines TEMPLATE KIND NAME LINES: the document holds LINES (several, newline-separated) one
# after the other, indentation included.
expect_lines() {
  local rendered
  rendered=$(document "$1" "$2" "$3")
  if ! awk -v want="$4" '
      BEGIN { n = split(want, lines, "\n") }
      { seen[NR] = $0 }
      END {
        for (start = 1; start <= NR - n + 1; start++) {
          for (i = 1; i <= n && seen[start + i - 1] == lines[i]; i++) {}
          if (i > n) exit 0
        }
        exit 1
      }' <<< "$rendered"; then
    problem "$1: the $2 $3 does not have, in a row: $(tr '\n' '|' <<< "$4")"
  fi
}

# expect_kind KIND COUNT: how many resources of a kind the whole chart rendered.
expect_kind() {
  local count
  count=$(grep -c "^kind: $1\$" "$work/all.yaml" || true)
  if [ "$count" != "$2" ]; then
    problem "$count resources of kind $1, expected $2"
  fi
}

# expect_none TEXT: nothing the chart rendered holds this text.
expect_none() {
  if grep -qF -- "$1" "$work/all.yaml"; then
    problem "unexpected '$1' in what the chart rendered"
  fi
}

# refused NAME MESSAGE HELM_ARGUMENTS…: the chart does not render, and says why.
refused() {
  local name=$1 message=$2 output
  shift 2
  if output=$(helm template hd "$chart" "$@" 2>&1); then
    problem "helm template succeeded, expected it to fail"
  elif ! grep -qF -- "$message" <<< "$output"; then
    problem "the message is not '$message' but: $(tr '\r\n' '  ' <<< "$output")"
  fi
  finish "$name"
}

# notes HELM_ARGUMENTS…: what the chart tells whoever installs it, into $work/notes.txt.
notes() {
  if ! helm install hd "$chart" --dry-run=client "$@" > "$work/raw.txt" 2> "$work/error.txt"; then
    problem "helm install --dry-run=client failed: $(tr '\n' ' ' < "$work/error.txt")"
    : > "$work/notes.txt"
    return
  fi
  tr -d '\r' < "$work/raw.txt" | sed -n '/^NOTES:$/,$p' > "$work/notes.txt"
}

expect_note() {
  if ! grep -qF -- "$1" "$work/notes.txt"; then
    problem "the notes do not say '$1'"
  fi
}

expect_no_note() {
  if grep -qF -- "$1" "$work/notes.txt"; then
    problem "the notes say '$1'"
  fi
}

# lint NAME HELM_ARGUMENTS…
lint() {
  local name=$1 output
  shift
  if ! output=$(helm lint "$chart" "$@" 2>&1); then
    problem "helm lint failed: $(tr '\r\n' '  ' <<< "$output")"
  # helm lint passes a chart whose template refuses the values (`fail`) or misses a value it
  # requires (`required`), saying so in a line of its own.
  elif grep -qE 'funcMap fail|missing required values' <<< "$output"; then
    problem "the chart refused the values: $(tr '\r\n' '  ' <<< "$output")"
  fi
  finish "$name"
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
