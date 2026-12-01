#!/usr/bin/env bash
# Checks the Kubernetes install as the guides tell it, against the chart: every chart values
# snippet of the guides (each ```yaml block whose keys are the chart's values) renders and lints
# on its own, in the guides' namespace; and the guides use one namespace, in their commands,
# snippets and addresses, which docs/kubernetes.md creates before anything goes into it. What
# the staging example renders is checked by scripts/chart-database-modes.sh.
# Kubernetes manifests among the snippets (`apiVersion:`), and parts of them (indented), are
# listed and left out; a block that is none of these fails, so that no snippet goes unchecked by
# mistake.
#
# Usage:
#   bash scripts/chart-guides.sh
#
# Needs `helm` only: nothing is installed and no cluster is contacted. It prints one line per
# case, named after the file and line of the snippet, and exits with 1 when any case fails.
#
# Environment: CHART (the chart's directory, deploy/chart).
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=scripts/chart-checks.sh
source scripts/chart-checks.sh

# The namespace of every command of the guides.
namespace=helpdesk

# The guides, and the add-ons' READMEs, whose snippets show the chart's values.
guides=(docs/kubernetes.md docs/deploy.md docs/compose.md docs/external-database.md
  addons/assistant/README.md addons/zabbix/README.md addons/meshcentral/README.md)

# The chart's top-level values: a snippet whose first key is one of them is values.
values_keys=$(tr -d '\r' < "$chart/values.yaml" | sed -n 's/^\([A-Za-z][A-Za-z0-9]*\):.*/\1/p')

# extract GUIDE START: writes each ```yaml block of GUIDE into $work/snippets, without the
# fence's indentation, as <n>.yaml, and its file and line into <n>.where, numbering the blocks
# from START + 1 (START is how many blocks the guides before it held); prints how many it wrote.
extract() {
  tr -d '\r' < "$1" | awk -v file="$1" -v dir="$work/snippets" -v start="$2" '
    function strip(line,   i) {
      for (i = 1; i <= indent && substr(line, 1, 1) == " "; i++) line = substr(line, 2)
      return line
    }
    !inside && /^ *```yaml *$/ {
      inside = 1; n++; indent = index($0, "`") - 1
      out = sprintf("%s/%d.yaml", dir, start + n)
      printf "%s:%d\n", file, NR > sprintf("%s/%d.where", dir, start + n)
      printf "" > out
      next
    }
    inside && /^ *``` *$/ { inside = 0; close(out); next }
    inside { print strip($0) > out }
    END { print n + 0 }
  '
}

mkdir -p "$work/snippets"
total=0
for guide in "${guides[@]}"; do
  count=$(extract "$guide" "$total")
  total=$((total + count))
done

values_snippets=0
for number in $(seq "$total"); do
  snippet="$work/snippets/$number.yaml"
  where=$(cat "$work/snippets/$number.where")
  first=$(grep -vE '^[[:space:]]*(#|$)' "$snippet" | head -n 1)
  key=${first%%:*}
  if [ "$key" = apiVersion ]; then
    echo "skip    $where: a Kubernetes manifest, not values"
    continue
  fi
  # Indented: a part of a manifest shown above it, such as a container's variables.
  if [[ $first == [[:space:]]* ]]; then
    echo "skip    $where: a part of a Kubernetes manifest, not values"
    continue
  fi
  if ! grep -qFx -- "$key" <<< "$values_keys"; then
    problem "$where: neither chart values nor a manifest (first line '$first')"
    finish "$where: a snippet the checks know"
    continue
  fi
  values_snippets=$((values_snippets + 1))
  render --namespace "$namespace" -f "$snippet"
  finish "$where: helm template with the snippet alone"
  lint "$where: helm lint with the snippet alone" --namespace "$namespace" -f "$snippet"
done

[ "$values_snippets" -gt 0 ] || problem "no snippet of chart values found in the guides"
finish "the guides hold $values_snippets snippets of chart values"

# ---------------------------------------------------------------------------------------------
# One namespace, created before anything goes into it
# ---------------------------------------------------------------------------------------------

# Every namespace a file names: in commands (`-n`, `--namespace`, `create namespace`), in
# manifests (`namespace:`) and in a Service's address inside the cluster (`<service>.<ns>.svc`),
# each as `<line>: <namespace>`.
namespaces_in() {
  tr -d '\r' < "$1" | awk '
    {
      line = $0
      while (match(line, /(^|[ `(#])(-n|--namespace)[ =][^ `)]+/) \
          || match(line, /create namespace [^ `)]+/) \
          || match(line, /^ *namespace: *[^ `)#]+/) \
          || match(line, /[A-Za-z0-9-]+\.[a-z0-9-]+\.svc/)) {
        found = substr(line, RSTART, RLENGTH)
        line = substr(line, RSTART + RLENGTH)
        if (found ~ /\.svc$/) {
          sub(/\.svc$/, "", found)
          sub(/^[^.]*\./, "", found)
        } else {
          sub(/.*(-n|--namespace)[ =]|.*create namespace |.*namespace: */, "", found)
        }
        print NR ": " found
      }
    }
  '
}

for file in "${guides[@]}" "$chart/values-staging.example.yaml"; do
  others=$(namespaces_in "$file" | grep -vE ": $namespace\$" || true)
  if [ -n "$others" ]; then
    problem "$file: a namespace other than $namespace: $(tr '\n' ' ' <<< "$others")"
  fi
done
finish "the guides all use the namespace $namespace"

# first_line FILE PATTERN: the number of the first line of FILE matching PATTERN, empty for none.
first_line() {
  tr -d '\r' < "$1" | grep -nE -- "$2" | head -n 1 | cut -d: -f1 || true
}
created=$(first_line docs/kubernetes.md "^kubectl create namespace $namespace\$")
first_use=$(first_line docs/kubernetes.md "kubectl -n $namespace |helm install ")
if [ -z "$created" ]; then
  problem "docs/kubernetes.md has no command 'kubectl create namespace $namespace'"
elif [ -z "$first_use" ]; then
  problem "docs/kubernetes.md has no command into the namespace $namespace"
elif [ "$created" -gt "$first_use" ]; then
  problem "docs/kubernetes.md creates the namespace at line $created, after line $first_use"
fi
finish "docs/kubernetes.md creates the namespace before any command into it"

tr -d '\r' < "$chart/values-staging.example.yaml" \
  | grep -qE "^#   helm install .* -n $namespace --create-namespace " \
  || problem "the staging example's command does not create the namespace $namespace"
finish "the staging example's command creates the namespace"

summary
