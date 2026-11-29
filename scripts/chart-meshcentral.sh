#!/usr/bin/env bash
# Checks what the Helm chart renders for the MeshCentral add-on (meshcentral.*): off by default;
# enabled, its configuration file with the sections the chart writes and meshcentral.config after
# them, its secrets mounted as files from the existing Secret, MeshCentral's CA certificate from
# a Secret of its own when given, its Service, its NetworkPolicy and the notes; and the values the
# chart refuses, each with its message. It also lints the chart with the add-on enabled.
#
# Usage:
#   bash scripts/chart-meshcentral.sh
#
# Needs `helm` only: nothing is installed and no cluster is contacted. It prints one line per
# case and exits with 1 when any case fails.
#
# Environment: CHART (the chart's directory, deploy/chart).
set -euo pipefail

cd "$(dirname "$0")/.."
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

# The rendered documents of one template, such as `template zabbix.yaml`.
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
  # helm lint passes a chart whose template refuses the values, saying so in a line of its own.
  elif grep -qF 'funcMap fail' <<< "$output"; then
    problem "the chart refused the values: $(tr '\r\n' '  ' <<< "$output")"
  fi
  finish "$name"
}

# The add-on's own configuration, as an install writes it in meshcentral.config.
printf '%s\n' '[meshcentral]' 'url = "https://meshcentral.example.com/"' \
  'public_url = "https://meshcentral.example.com/"' '' '[assets]' 'default_kind = "Desktop"' \
  > "$work/config.toml"
# The same, trusting MeshCentral's own root certificate where the chart mounts it.
printf '%s\n' '[meshcentral]' 'url = "https://meshcentral.example.com/"' \
  'public_url = "https://meshcentral.example.com/"' \
  'ca_file = "/run/secrets/hd-meshcentral-ca/ca.crt"' '' '[assets]' \
  'default_kind = "Desktop"' > "$work/with-ca.toml"
# A CA file the add-on's pod does not have.
printf '%s\n' '[meshcentral]' 'url = "https://meshcentral.example.com/"' \
  'public_url = "https://meshcentral.example.com/"' 'ca_file = "/etc/ssl/meshcentral.pem"' '' \
  '[assets]' 'default_kind = "Desktop"' > "$work/elsewhere-ca.toml"
printf '%s\n' '[core]' 'url = "http://core.example.com"' '' '[meshcentral]' \
  'url = "https://meshcentral.example.com/"' > "$work/with-core.toml"
printf '%s\n' '[meshcentral]' 'url = "https://meshcentral.example.com/"' '' '[addon]' \
  'listen = "127.0.0.1:8092"' > "$work/with-addon.toml"
meshcentral=(--set meshcentral.enabled=true --set meshcentral.secret.existingSecret=hd-meshcentral
  --set-file "meshcentral.config=$work/config.toml")
with_ca=(--set meshcentral.enabled=true --set meshcentral.secret.existingSecret=hd-meshcentral
  --set meshcentral.ca.existingSecret=meshcentral-root
  --set-file "meshcentral.config=$work/with-ca.toml")

# ---------------------------------------------------------------------------------------------
# Off by default
# ---------------------------------------------------------------------------------------------

render --set networkPolicy.enabled=true
expect_none 'hd-meshcentral'
finish "off by default: no add-on, and no NetworkPolicy of its own"

notes
expect_note 'To add the MeshCentral add-on, register it first:'
expect_note '-- hd addon add meshcentral \'
expect_note '--url http://hd-meshcentral:8092 \'
expect_note '--scope directory:read --scope catalog:write --scope names:write --scope conflicts:write'
finish "off: the notes say how to register it, with its scopes"

# ---------------------------------------------------------------------------------------------
# Enabled
# ---------------------------------------------------------------------------------------------

render "${meshcentral[@]}"
expect_lines meshcentral.yaml ConfigMap hd-meshcentral '  meshcentral.toml: |
    # Written by the chart: meshcentral.coreUrl, and the port the Service reaches.
    [core]
    url = "http://hd-core:80"

    [addon]
    listen = "0.0.0.0:8092"

    # meshcentral.config
    [meshcentral]
    url = "https://meshcentral.example.com/"
    public_url = "https://meshcentral.example.com/"'
expect_lines meshcentral.yaml ConfigMap hd-meshcentral '    [assets]
    default_kind = "Desktop"'
expect_lines meshcentral.yaml Deployment hd-meshcentral '          image: ghcr.io/manustars/hd-meshcentral:'"$(sed -n 's/^appVersion: "\(.*\)"$/\1/p' "$chart/Chart.yaml")"
expect_lines meshcentral.yaml Deployment hd-meshcentral '            - name: HD_MESHCENTRAL_CONFIG
              value: /etc/hd/meshcentral.toml
            - name: HD_MESHCENTRAL_TOKEN_FILE
              value: "/run/secrets/hd-meshcentral/token"
            - name: HD_MESHCENTRAL_EVENT_SECRET_FILE
              value: "/run/secrets/hd-meshcentral/event-secret"
            - name: HD_MESHCENTRAL_LOGIN_TOKEN_USER_FILE
              value: "/run/secrets/hd-meshcentral/login-token-user"
            - name: HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD_FILE
              value: "/run/secrets/hd-meshcentral/login-token-password"
            - name: HD_MESHCENTRAL_LOG
              value: "info"'
expect_lines meshcentral.yaml Deployment hd-meshcentral '        - name: secrets
          secret:
            secretName: hd-meshcentral
            items:
              - key: token
                path: token
              - key: event-secret
                path: event-secret
              - key: login-token-user
                path: login-token-user
              - key: login-token-password
                path: login-token-password'
expect_lines meshcentral.yaml Deployment hd-meshcentral '  strategy:
    type: Recreate'
expect_lines meshcentral.yaml Deployment hd-meshcentral '            - name: http
              containerPort: 8092'
expect_lines meshcentral.yaml Deployment hd-meshcentral '            readOnlyRootFilesystem: true'
expect_lines meshcentral.yaml Service hd-meshcentral '  type: ClusterIP'
expect_lines meshcentral.yaml Service hd-meshcentral '    - name: http
      port: 8092
      targetPort: http'
# No secret's value is ever in a value of the chart, so none can be in what it renders.
expect_none 'HD_MESHCENTRAL_TOKEN:'
expect_none 'HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD:'
# Its configuration file has no setting for MeshCentral's server login key, nor does the chart.
expect_none 'loginkey'
expect_none 'hd-meshcentral-ca'
expect_kind Ingress 0
expect_none 'kind: NetworkPolicy'
finish "enabled: its configuration file, its secrets as files, its Service; no CA, no Ingress"

render "${meshcentral[@]}" --set meshcentral.coreUrl=http://core.helpdesk.test:8080 \
  --set meshcentral.log=debug
expect_line meshcentral.yaml '    url = "http://core.helpdesk.test:8080"'
expect_lines meshcentral.yaml Deployment hd-meshcentral '            - name: HD_MESHCENTRAL_LOG
              value: "debug"'
finish "meshcentral.coreUrl and meshcentral.log, when set, are the add-on's"

render "${with_ca[@]}"
expect_lines meshcentral.yaml ConfigMap hd-meshcentral '    [meshcentral]
    url = "https://meshcentral.example.com/"
    public_url = "https://meshcentral.example.com/"
    ca_file = "/run/secrets/hd-meshcentral-ca/ca.crt"'
expect_lines meshcentral.yaml Deployment hd-meshcentral '            - name: ca
              mountPath: /run/secrets/hd-meshcentral-ca
              readOnly: true'
expect_lines meshcentral.yaml Deployment hd-meshcentral '        - name: ca
          secret:
            secretName: meshcentral-root
            items:
              - key: ca.crt
                path: ca.crt'
finish "meshcentral.ca: MeshCentral's CA certificate mounted where ca_file names it"

render "${with_ca[@]}" --set meshcentral.ca.secretKey=root-cert-public.crt
expect_lines meshcentral.yaml Deployment hd-meshcentral '            items:
              - key: root-cert-public.crt
                path: ca.crt'
finish "meshcentral.ca.secretKey: the Secret's key, mounted as ca.crt all the same"

# ---------------------------------------------------------------------------------------------
# NetworkPolicies
# ---------------------------------------------------------------------------------------------

render "${meshcentral[@]}" --set networkPolicy.enabled=true
expect_lines networkpolicy.yaml NetworkPolicy hd-core '        - podSelector:
            matchLabels:
              app.kubernetes.io/name: hd
              app.kubernetes.io/instance: hd
              app.kubernetes.io/component: meshcentral'
expect_lines networkpolicy.yaml NetworkPolicy hd-meshcentral '  policyTypes: ["Ingress", "Egress"]
  ingress:
    - ports:
        - port: http
      from:
        - podSelector:
            matchLabels:
              app.kubernetes.io/name: hd
              app.kubernetes.io/instance: hd
              app.kubernetes.io/component: core
  egress:'
expect_lines networkpolicy.yaml NetworkPolicy hd-meshcentral '    - ports:
        - port: 53
          protocol: UDP
        - port: 53
          protocol: TCP
    - ports:
        - port: http
      to:
        - podSelector:
            matchLabels:
              app.kubernetes.io/name: hd
              app.kubernetes.io/instance: hd
              app.kubernetes.io/component: core'
expect_lines networkpolicy.yaml NetworkPolicy hd-meshcentral '    # MeshCentral, its control channel.
    - ports:
        - port: 443
          protocol: TCP'
if document networkpolicy.yaml NetworkPolicy hd-meshcentral | grep -qF 'ipBlock'; then
  problem "networkpolicy.yaml: the NetworkPolicy hd-meshcentral lets in more than the core"
fi
finish "NetworkPolicy: the core alone reaches the add-on, which reaches the name service, the core and MeshCentral"

render "${meshcentral[@]}" --set networkPolicy.enabled=true \
  --set 'networkPolicy.meshcentral.serverTo[0].ipBlock.cidr=192.0.2.30/32' \
  --set 'networkPolicy.meshcentral.serverPorts={8443}'
expect_lines networkpolicy.yaml NetworkPolicy hd-meshcentral '    - ports:
        - port: 8443
          protocol: TCP
      to:
        - ipBlock:
            cidr: 192.0.2.30/32'
finish "NetworkPolicy: the add-on reaches MeshCentral as given"

render "${meshcentral[@]}" --set networkPolicy.enabled=true --namespace helpdesk \
  --set meshcentral.coreUrl=http://hd-core.helpdesk.svc.cluster.local:80
expect_line meshcentral.yaml '    url = "http://hd-core.helpdesk.svc.cluster.local:80"'
finish "NetworkPolicy: meshcentral.coreUrl may name the core's Service by its full name"

# Beside the Zabbix add-on, the core lets both in.
render "${meshcentral[@]}" --set networkPolicy.enabled=true --set zabbix.enabled=true \
  --set zabbix.secret.existingSecret=hd-zabbix \
  --set-string 'zabbix.config=[zabbix]
url = "https://zabbix.example.com"'
expect_lines networkpolicy.yaml NetworkPolicy hd-core '              app.kubernetes.io/component: zabbix
        - podSelector:
            matchLabels:
              app.kubernetes.io/name: hd
              app.kubernetes.io/instance: hd
              app.kubernetes.io/component: meshcentral'
expect_kind NetworkPolicy 4
finish "NetworkPolicy beside the Zabbix add-on: each add-on has its own, and the core lets both in"

# ---------------------------------------------------------------------------------------------
# Notes, refusals, lint
# ---------------------------------------------------------------------------------------------

notes "${meshcentral[@]}" --namespace helpdesk
expect_no_note 'To add the MeshCentral add-on'
expect_note 'The MeshCentral add-on answers the core at http://hd-meshcentral:8092'
finish "enabled: the notes give the address the add-on is registered with"

refused "refused: no Secret" "meshcentral.secret.existingSecret is required" \
  --set meshcentral.enabled=true --set-file "meshcentral.config=$work/config.toml"
refused "refused: no configuration" "meshcentral.config is required" \
  --set meshcentral.enabled=true --set meshcentral.secret.existingSecret=hd-meshcentral
refused "refused: the section [core], which the chart writes" \
  "meshcentral.config has a [core] or [addon] section, which the chart writes itself" \
  --set meshcentral.enabled=true --set meshcentral.secret.existingSecret=hd-meshcentral \
  --set-file "meshcentral.config=$work/with-core.toml"
refused "refused: the section [addon], which the chart writes" \
  "meshcentral.config has a [core] or [addon] section, which the chart writes itself" \
  --set meshcentral.enabled=true --set meshcentral.secret.existingSecret=hd-meshcentral \
  --set-file "meshcentral.config=$work/with-addon.toml"
refused "refused: the CA's Secret without ca_file" \
  'meshcentral.ca.existingSecret needs ca_file = "/run/secrets/hd-meshcentral-ca/ca.crt"' \
  "${meshcentral[@]}" --set meshcentral.ca.existingSecret=meshcentral-root
refused "refused: ca_file without the CA's Secret" \
  "meshcentral.config's ca_file names a file the add-on's pod does not have" \
  --set meshcentral.enabled=true --set meshcentral.secret.existingSecret=hd-meshcentral \
  --set-file "meshcentral.config=$work/with-ca.toml"
refused "refused: ca_file elsewhere than the CA's Secret is mounted" \
  "meshcentral.config's ca_file names a file the add-on's pod does not have" \
  --set meshcentral.enabled=true --set meshcentral.secret.existingSecret=hd-meshcentral \
  --set-file "meshcentral.config=$work/elsewhere-ca.toml"
refused "refused: with the NetworkPolicies, a core's URL other than its Service" \
  "with networkPolicy.enabled, meshcentral.coreUrl must be the core's Service" \
  "${meshcentral[@]}" --set networkPolicy.enabled=true \
  --set meshcentral.coreUrl=https://helpdesk.example.com
refused "refused: with the NetworkPolicies, the Service of another namespace" \
  "with networkPolicy.enabled, meshcentral.coreUrl must be the core's Service" \
  "${meshcentral[@]}" --set networkPolicy.enabled=true --namespace helpdesk \
  --set meshcentral.coreUrl=http://hd-core.elsewhere.svc:80

lint "helm lint: the add-on enabled" "${with_ca[@]}" --set networkPolicy.enabled=true
lint "helm lint: the staging example with the add-on enabled" \
  -f "$chart/values-staging.example.yaml" --set meshcentral.enabled=true

echo
if [ "$failures" -gt 0 ]; then
  echo "$failures of $cases cases failed"
  exit 1
fi
echo "all $cases cases passed"
