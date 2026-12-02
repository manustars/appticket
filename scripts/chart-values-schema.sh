#!/usr/bin/env bash
# Checks the chart's values schema (deploy/chart/values.schema.json): a key the chart does not
# know, misspelt at the top level, in a nested block or in an add-on's block, is refused by
# `helm lint`, `helm template` and `helm install`, each naming the key, from a values file and
# from --set alike; a value of another type than the templates expect is refused too, naming its
# key. What stays open is accepted: `global`, at the top level and with the chart as a dependency
# of another, whose misspelt keys under the chart's name are refused as well; and the free-form
# places, each with keys of its own: annotations, node selectors, tolerations, affinity,
# resources, extra environment variables, image pull Secrets, NetworkPolicy peers and the
# CloudNativePG cluster's resources. The default values, the staging example and the guides'
# snippets are rendered against the schema by scripts/chart-database-modes.sh and
# scripts/chart-guides.sh.
#
# Usage:
#   bash scripts/chart-values-schema.sh
#
# Needs `helm` only: nothing is installed and no cluster is contacted, but by Helm 3, which asks
# one for its version before the dry run of `helm install`. It prints one line per case and exits
# with 1 when any case fails.
#
# Environment: CHART (the chart's directory, deploy/chart).
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=scripts/chart-checks.sh
source scripts/chart-checks.sh

# refused_by COMMAND KEY WORDS HELM_ARGUMENTS…: the helm command (template, lint or install, as a
# dry run on this side only) fails, naming KEY, and its message matches WORDS, an extended regular
# expression. The wording is the validator's, which differs between Helm's versions: WORDS is as
# little of it as tells one refusal from another.
refused_by() {
  local command=$1 key=$2 words=$3 output
  shift 3
  case $command in
    template) set -- template hd "$chart" "$@" ;;
    lint) set -- lint "$chart" "$@" ;;
    install) set -- install hd "$chart" --dry-run=client "$@" ;;
  esac
  if output=$(helm "$@" 2>&1); then
    problem "helm $command succeeded, expected it to refuse '$key'"
  elif ! grep -qF -- "$key" <<< "$output"; then
    problem "helm $command failed without naming '$key': $(tr '\r\n' '  ' <<< "$output")"
  elif ! grep -qE -- "$words" <<< "$output"; then
    problem "helm $command refused '$key', but not with /$words/: $(tr '\r\n' '  ' <<< "$output")"
  fi
}

# unknown NAME KEY HELM_ARGUMENTS…: helm lint, template and install refuse the values, each saying
# that KEY is a property the schema does not allow ("additional properties 'KEY' not allowed", or
# "Additional property KEY is not allowed" in older versions of Helm 3).
unknown() {
  local name=$1 key=$2 command
  shift 2
  for command in lint template install; do
    refused_by "$command" "$key" '[Aa]dditional propert' "$@"
  done
  finish "$name"
}

# mistyped NAME KEY HELM_ARGUMENTS…: helm lint, template and install refuse the values, naming KEY
# and the type it takes ("got string, want boolean", or "Invalid type. Expected: boolean").
mistyped() {
  local name=$1 key=$2 command
  shift 2
  for command in lint template install; do
    refused_by "$command" "$key" '[Ww]ant|[Ee]xpected' "$@"
  done
  finish "$name"
}

# ---------------------------------------------------------------------------------------------
# A key the chart does not know
# ---------------------------------------------------------------------------------------------

printf '%s\n' 'ingres:' '  enabled: true' > "$work/top.yaml"
unknown "a misspelt key at the top level (ingres): refused, naming it" ingres -f "$work/top.yaml"

printf '%s\n' 'core:' '  mail:' '    pollSecond: 60' > "$work/nested.yaml"
unknown "a misspelt key in a nested block (core.mail.pollSecond): refused, naming it" \
  pollSecond -f "$work/nested.yaml"

printf '%s\n' 'postgresql:' '  standalone:' '    storage:' '      sise: 20Gi' > "$work/deep.yaml"
unknown "a misspelt key four levels down (postgresql.standalone.storage.sise): refused, naming it" \
  sise -f "$work/deep.yaml"

printf '%s\n' 'assistant:' '  model:' '    providr: ollama' > "$work/assistant.yaml"
unknown "a misspelt key in the Assistant's block (assistant.model.providr): refused, naming it" \
  providr -f "$work/assistant.yaml"

printf '%s\n' 'zabbix:' '  webhook:' '    mediatype: Help desk' > "$work/zabbix.yaml"
unknown "a misspelt key in the Zabbix add-on's block (zabbix.webhook.mediatype): refused, naming it" \
  mediatype -f "$work/zabbix.yaml"

printf '%s\n' 'meshcentral:' '  secret:' '    loginTokenUser: login-token-user' > "$work/meshcentral.yaml"
unknown "a misspelt key in the MeshCentral add-on's block (meshcentral.secret.loginTokenUser): refused, naming it" \
  loginTokenUser -f "$work/meshcentral.yaml"

unknown "a misspelt key given with --set (core.replica): refused, naming it" \
  replica --set core.replica=1

# ---------------------------------------------------------------------------------------------
# A value of another type than the templates expect
# ---------------------------------------------------------------------------------------------

# The templates read "false", a string, as true: without the schema, this turns the
# NetworkPolicies on.
mistyped "a flag given as a string (networkPolicy.enabled=\"false\"): refused, naming it" \
  networkPolicy --set-string networkPolicy.enabled=false

printf '%s\n' 'core:' '  signIn:' '    trustedProxies: 10.0.0.0/8' > "$work/proxies.yaml"
mistyped "a list given as one string (core.signIn.trustedProxies): refused, naming it" \
  trustedProxies -f "$work/proxies.yaml"

printf '%s\n' 'core:' '  podAnnotations:' '    - example.com/team=helpdesk' > "$work/annotations.yaml"
mistyped "a map given as a list (core.podAnnotations): refused, naming it" \
  podAnnotations -f "$work/annotations.yaml"

# ---------------------------------------------------------------------------------------------
# What stays open
# ---------------------------------------------------------------------------------------------

render --set global.imageRegistry=registry.example.com --set global.labels.team=helpdesk
finish "global at the top level: accepted"

# Keys of their own in every free-form place, the add-ons' included: the schema checks them for
# what they are (a map, a list) and leaves what they hold to Kubernetes and CloudNativePG.
cat > "$work/open.yaml" << 'YAML'
imagePullSecrets:
  - name: registry-example
core:
  extraEnv:
    - name: RUST_BACKTRACE
      value: "1"
    - name: HD_EXAMPLE
      valueFrom:
        secretKeyRef:
          name: hd-example
          key: example
  resources:
    requests:
      cpu: 100m
      ephemeral-storage: 1Gi
  podAnnotations:
    example.com/team: helpdesk
  nodeSelector:
    example.com/pool: helpdesk
  tolerations:
    - key: dedicated
      operator: Exists
      effect: NoSchedule
  affinity:
    nodeAffinity:
      preferredDuringSchedulingIgnoredDuringExecution:
        - weight: 1
          preference:
            matchExpressions:
              - key: example.com/pool
                operator: In
                values: [helpdesk]
ingress:
  annotations:
    example.com/any: "value"
assistant:
  extraEnv: [{name: HD_EXAMPLE, value: "1"}]
  resources: {limits: {cpu: "1"}}
  podAnnotations: {example.com/team: helpdesk}
  nodeSelector: {example.com/pool: helpdesk}
  tolerations: [{key: dedicated, operator: Exists}]
  affinity: {podAffinity: {}}
zabbix:
  extraEnv: [{name: HD_EXAMPLE, value: "1"}]
  resources: {limits: {cpu: "1"}}
  podAnnotations: {example.com/team: helpdesk}
  nodeSelector: {example.com/pool: helpdesk}
  tolerations: [{key: dedicated, operator: Exists}]
  affinity: {podAffinity: {}}
  service:
    annotations: {example.com/lb: internal}
  ingress:
    annotations: {example.com/any: "value"}
meshcentral:
  extraEnv: [{name: HD_EXAMPLE, value: "1"}]
  resources: {limits: {cpu: "1"}}
  podAnnotations: {example.com/team: helpdesk}
  nodeSelector: {example.com/pool: helpdesk}
  tolerations: [{key: dedicated, operator: Exists}]
  affinity: {podAffinity: {}}
postgresql:
  standalone:
    resources: {limits: {memory: 1Gi}}
    podAnnotations: {example.com/team: helpdesk}
    nodeSelector: {example.com/pool: helpdesk}
    tolerations: [{key: dedicated, operator: Exists}]
    affinity: {podAntiAffinity: {}}
  resources:
    requests: {memory: 512Mi}
    claims: [{name: example}]
dumps:
  resources: {limits: {memory: 1Gi}}
greenmail:
  resources: {limits: {memory: 1Gi}}
networkPolicy:
  coreFrom:
    - namespaceSelector:
        matchLabels:
          kubernetes.io/metadata.name: ingress-nginx
  zabbix:
    webhookFrom: [{ipBlock: {cidr: 192.0.2.10/32}}]
    apiTo: [{ipBlock: {cidr: 192.0.2.20/32}}]
  meshcentral:
    serverTo: [{ipBlock: {cidr: 192.0.2.30/32}}]
YAML
render -f "$work/open.yaml"
expect_line core.yaml '        example.com/team: helpdesk'
expect_line core.yaml '              ephemeral-storage: 1Gi'
finish "the free-form places, each with keys of its own: accepted, and rendered"
lint "helm lint: the free-form places, each with keys of its own" -f "$work/open.yaml"

# The chart as a dependency of another: Helm hands it the parent's `global`, and checks the values
# under its name against its schema.
mkdir -p "$work/parent/charts"
cp -r "$chart" "$work/parent/charts/hd"
printf '%s\n' 'apiVersion: v2' 'name: parent' 'version: 0.1.0' > "$work/parent/Chart.yaml"
printf '%s\n' 'global:' '  imageRegistry: registry.example.com' 'hd:' '  ingress:' \
  '    host: helpdesk.example.com' > "$work/parent/values.yaml"
if ! output=$(helm template parent "$work/parent" 2>&1); then
  problem "the parent chart does not render: $(tr '\r\n' '  ' <<< "$output")"
elif ! grep -qF -- 'name: parent-hd-core' <<< "$output"; then
  problem "the parent chart rendered no core of the chart: $(tr '\r\n' '  ' <<< "$output")"
fi
finish "the chart as a dependency, with the parent's global: accepted"

if output=$(helm template parent "$work/parent" --set hd.core.replica=1 2>&1); then
  problem "the parent chart rendered with hd.core.replica"
elif ! grep -qF -- 'replica' <<< "$output"; then
  problem "the parent chart refused hd.core.replica without naming it: $(tr '\r\n' '  ' <<< "$output")"
fi
finish "the chart as a dependency, with a misspelt key under its name: refused, naming it"

summary
