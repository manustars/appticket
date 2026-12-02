#!/usr/bin/env bash
# Checks the Kubernetes install as the guides tell it, against the chart: every chart values
# snippet of the guides (each ```yaml block whose keys are the chart's values) renders and lints
# on its own, in the guides' namespace; docs/kubernetes.md shows its my-values.yaml (the snippet
# whose first line is `# my-values.yaml`) with the Ingress, its class and TLS, and with the
# class nginx the size of an import, the mail and the trusted proxies taking effect, after the
# commands that create the Secrets it names and before the install that uses it, and follows the
# install with The first sign-in: the wait for the core's Deployment, the UI's address and the
# port-forward as the chart's notes give them, the notes' `hd agent add` and a link to First
# steps; and the guides use one namespace, in their commands, snippets and addresses, which
# docs/kubernetes.md creates before anything goes into it. What the staging example renders is
# checked by scripts/chart-database-modes.sh.
# Kubernetes manifests among the snippets (`apiVersion:`), and parts of them (indented), are
# listed and left out, and so are the Compose files of docs/compose.md (`services:`), which
# scripts/test-compose.sh runs; a block that is none of these fails, so that no snippet goes
# unchecked by mistake.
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
  docs/importing.md addons/assistant/README.md addons/zabbix/README.md addons/meshcentral/README.md)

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
  first=$(grep -m 1 -vE '^[[:space:]]*(#|$)' "$snippet")
  key=${first%%:*}
  if [ "$key" = apiVersion ]; then
    echo "skip    $where: a Kubernetes manifest, not values"
    continue
  fi
  # The Compose install's files, such as a compose.override.yaml, which scripts/test-compose.sh
  # runs.
  if [ "$key" = services ] && [ "${where%:*}" = docs/compose.md ]; then
    echo "skip    $where: a Compose file, not values"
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

# first_line FILE PATTERN: the number of the first line of FILE matching PATTERN, empty for none.
first_line() {
  tr -d '\r' < "$1" | grep -nE -- "$2" | sed -n 1p | cut -d: -f1 || true
}

# ---------------------------------------------------------------------------------------------
# From my-values.yaml to the first sign-in, in the order of docs/kubernetes.md
# ---------------------------------------------------------------------------------------------

guide=docs/kubernetes.md
# The guide's my-values.yaml: its snippet whose first line is the comment `# my-values.yaml`.
my_values="" my_values_line=""
for number in $(seq "$total"); do
  where=$(cat "$work/snippets/$number.where")
  if [ "${where%:*}" = "$guide" ] && [ "$(head -n 1 "$work/snippets/$number.yaml")" = "# my-values.yaml" ]; then
    my_values="$work/snippets/$number.yaml" my_values_line=${where##*:}
    break
  fi
done

if [ -z "$my_values" ]; then
  problem "$guide shows no my-values.yaml (a \`\`\`yaml block whose first line is '# my-values.yaml')"
  finish "$guide shows my-values.yaml"
else
  # What a production install needs, each taking effect, which the values schema does not show:
  # it refuses a key the chart does not know, not a value missing or left empty.
  render --namespace "$namespace" -f "$my_values"
  ingress=$(document core.yaml Ingress hd-core)
  [ -n "$ingress" ] || problem "no Ingress"
  for line in "  ingressClassName: " "    - hosts:" "      secretName: " "    - host: "; do
    grep -qF -- "$line" <<< "$ingress" || problem "the Ingress has no line '$line…'"
  done
  # ingress-nginx refuses requests above 1 MiB unless told otherwise, and an import is up to
  # 10 MiB (docs/deploy.md, "Behind a reverse proxy").
  if grep -qFx -- "  ingressClassName: nginx" <<< "$ingress"; then
    grep -qFx -- "    nginx.ingress.kubernetes.io/proxy-body-size: 10m" <<< "$ingress" \
      || problem "the Ingress of class nginx lets no import of 10 MiB through (proxy-body-size)"
  fi
  for variable in HD_MAIL_FROM HD_IMAP_URL HD_SMTP_URL HD_TRUSTED_PROXIES; do
    template core.yaml | grep -Fx -- "            - name: $variable" > /dev/null \
      || problem "the core gets no $variable"
  done
  template core.yaml | grep -F -- 'secretKeyRef:' > /dev/null \
    || problem "the mail comes from no Secret"
  finish "$guide:$my_values_line: my-values.yaml has the Ingress with class, TLS and the size of an import, the mail and the trusted proxies"

  # Every Secret it names is created earlier on the page, as the reader goes.
  secrets=$(sed -n 's/^ *\(existingSecret\|secretName\): *\([^ #]\+\).*/\2/p' "$my_values" | sort -u)
  [ -n "$secrets" ] || problem "my-values.yaml names no Secret"
  for secret in $secrets; do
    created=$(first_line "$guide" "create secret (generic|tls) $secret( |\$)")
    if [ -z "$created" ]; then
      problem "no command creates the Secret $secret"
    elif [ "$created" -gt "$my_values_line" ]; then
      problem "the Secret $secret is created at line $created, after my-values.yaml"
    fi
  done
  finish "$guide: the Secrets of my-values.yaml are created before it ($(tr '\n' ' ' <<< "$secrets"))"

  installed=$(first_line "$guide" "-f my-values\.yaml")
  if [ -z "$installed" ]; then
    problem "no command uses my-values.yaml"
  elif [ "$installed" -lt "$my_values_line" ]; then
    problem "my-values.yaml is used at line $installed, before it is shown"
  fi
  finish "$guide: my-values.yaml is shown before the install uses it"

  # After the install, up to the heading after "The first sign-in", the first heading to follow
  # it: the wait for the core, how to reach the UI, as the chart's notes say it with and without
  # the Ingress, the first agent, and the way on to First steps.
  tr -d '\r' < "$guide" | awk -v from="${installed:-0}" '
    done || NR <= from { next }
    /^##/ { if (headings++ || $0 != "### The first sign-in") { done = 1; next } }
    { print }
  ' > "$work/after-install.md"
  grep -qFx -- "### The first sign-in" "$work/after-install.md" \
    || problem "the install is not followed by the section The first sign-in"

  # The core's Deployment that the guide waits for is the one the chart renders. The command is
  # a line of its own, indented when its block is a step of a list.
  waited=$(sed -n "s|^ *kubectl -n $namespace rollout status deploy/\([^ ]*\)\$|\1|p" \
    "$work/after-install.md")
  if [ -z "$waited" ]; then
    problem "the guide does not wait for the core with kubectl rollout status after the install"
  elif [ -z "$(document core.yaml Deployment "$waited")" ]; then
    problem "the guide waits for deploy/$waited, which the chart does not render"
  fi

  # guide_gives WHAT SED FORMAT: the line of the notes that the sed script SED picks out is in
  # the section after the install, written as FORMAT, in which %s stands for it.
  guide_gives() {
    local found
    found=$(sed -n "$2" "$work/notes.txt")
    if [ -z "$found" ]; then
      problem "the notes give no $1"
    elif ! grep -qF -- "${3/'%s'/$found}" "$work/after-install.md"; then
      problem "the guide does not give the notes' $1 '$found' after the install"
    fi
  }
  notes --namespace "$namespace" -f "$my_values"
  guide_gives "address to sign in at" 's/^Agents sign in at \(https:[^ ]*\)$/\1/p' '<%s>'
  notes --namespace "$namespace"
  guide_gives "port-forward without the Ingress" 's/^  \(kubectl .* port-forward .*\)$/\1/p' '%s'
  guide_gives "hd agent add" 's/^  \(kubectl .* -- hd agent add\) .*$/\1/p' '%s '
  grep -qF -- '(deploy.md#first-steps)' "$work/after-install.md" \
    || problem "the guide does not lead on to First steps after the install"
  finish "$guide: after the install, the wait for the core, the UI's address or the port-forward, hd agent add and First steps"
fi

# ---------------------------------------------------------------------------------------------
# One namespace, created before anything goes into it
# ---------------------------------------------------------------------------------------------

# Every namespace a file names: in commands (`-n`, `--namespace`, `create namespace`), in
# manifests (`namespace:`) and in a Service's address inside the cluster (`<service>.<ns>.svc`),
# each as `<line>: <namespace>`. After `-n` or `--namespace`, a namespace is a name of letters,
# digits and dashes, bare or quoted whole (`-n "helpdesk"`), so that another command's `-n`
# before a quoted argument, such as `sed -n 's/…/p'`, is none; a variable (`-n "$ns"`) is not
# checked.
namespaces_in() {
  tr -d '\r' < "$1" | awk '
    BEGIN {
      name = "[a-z0-9][-a-z0-9]*"
      option = "(^|[ `(#])(-n|--namespace)[ =]([a-z0-9][^ `)]*|\"" name "\"|\047" name "\047)"
    }
    {
      line = $0
      while (match(line, option) \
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
          gsub(/["\047]/, "", found)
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
  | grep -E "^#   helm install .* -n $namespace --create-namespace " > /dev/null \
  || problem "the staging example's command does not create the namespace $namespace"
finish "the staging example's command creates the namespace"

summary
