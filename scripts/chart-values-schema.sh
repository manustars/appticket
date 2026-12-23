#!/usr/bin/env bash
# Checks the chart's values schema (deploy/chart/values.schema.json): a key the chart does not know,
# misspelt at the top level, in a nested block or in an add-on's block, is refused by `helm lint`,
# `helm template` and `helm install`, each naming the key, from a values file and from --set alike;
# a value of another type than the templates expect is refused too, naming its key; and a key that
# is gone, core.oidc.sessionHours, is refused naming the values that replaced it, core.session's,
# which are rendered within the bounds the core keeps them in and refused out of them, as the limit
# per domain on links to the portal, core.signIn.linksPerDomain, and the largest message read whole,
# core.mail.maxMessageBytes, are; the sites that may show the help desk in a frame,
# core.frameAncestors, are rendered, and refused when one is not an origin; an upgrade with
# --reuse-values from values that lack that size or sign-in and session settings, those of 0.11
# among them, renders each at the chart's default, and from values that lack those sites renders no
# variable for them. What stays open is accepted: `global`, at the top level and with the chart as a
# dependency of another, whose misspelt keys under the chart's name are refused as well, and
# `enabled`, for a parent's condition hd.enabled; the free-form places, each with keys of its own:
# annotations, node selectors, tolerations, affinity, resources, extra environment variables, image
# pull Secrets, NetworkPolicy peers and the CloudNativePG cluster's resources; names the templates
# quote, given as bare numbers; and NetworkPolicy ports by name. The default values, the staging
# example and the guides' snippets are rendered against the schema by
# scripts/chart-database-modes.sh and scripts/chart-guides.sh.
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

# The words of the two refusals: a key the schema does not allow ("additional properties 'KEY' not
# allowed", or "Additional property KEY is not allowed" in older versions of Helm 3), and a value
# of another type ("got string, want boolean", or "Invalid type. Expected: boolean").
not_allowed='[Aa]dditional propert'
wrong_type='[Ww]ant|[Ee]xpected'

# schema_refuses NAME KEY WORDS HELM_ARGUMENTS…: helm lint, template and install all refuse the
# values, naming KEY, in WORDS.
schema_refuses() {
  local name=$1 key=$2 words=$3 command
  shift 3
  for command in lint template install; do
    refused_by "$command" "$key" "$words" "$@"
  done
  finish "$name"
}

# ---------------------------------------------------------------------------------------------
# A key the chart does not know
# ---------------------------------------------------------------------------------------------

printf '%s\n' 'ingres:' '  enabled: true' > "$work/top.yaml"
schema_refuses "a misspelt key at the top level (ingres): refused, naming it" \
  ingres "$not_allowed" -f "$work/top.yaml"

printf '%s\n' 'core:' '  mail:' '    pollSecond: 60' > "$work/nested.yaml"
schema_refuses "a misspelt key in a nested block (core.mail.pollSecond): refused, naming it" \
  pollSecond "$not_allowed" -f "$work/nested.yaml"

printf '%s\n' 'postgresql:' '  standalone:' '    storage:' '      sise: 20Gi' > "$work/deep.yaml"
schema_refuses "a misspelt key four levels down (postgresql.standalone.storage.sise): refused, naming it" \
  sise "$not_allowed" -f "$work/deep.yaml"

printf '%s\n' 'assistant:' '  model:' '    providr: ollama' > "$work/assistant.yaml"
schema_refuses "a misspelt key in the Assistant's block (assistant.model.providr): refused, naming it" \
  providr "$not_allowed" -f "$work/assistant.yaml"

printf '%s\n' 'zabbix:' '  webhook:' '    mediatype: Help desk' > "$work/zabbix.yaml"
schema_refuses "a misspelt key in the Zabbix add-on's block (zabbix.webhook.mediatype): refused, naming it" \
  mediatype "$not_allowed" -f "$work/zabbix.yaml"

printf '%s\n' 'meshcentral:' '  secret:' '    loginTokenUser: login-token-user' > "$work/meshcentral.yaml"
schema_refuses "a misspelt key in the MeshCentral add-on's block (meshcentral.secret.loginTokenUser): refused, naming it" \
  loginTokenUser "$not_allowed" -f "$work/meshcentral.yaml"

schema_refuses "a misspelt key given with --set (core.replica): refused, naming it" \
  replica "$not_allowed" --set core.replica=1

# ---------------------------------------------------------------------------------------------
# A value of another type than the templates expect
# ---------------------------------------------------------------------------------------------

# The templates read "false", a string, as true: without the schema, this turns the
# NetworkPolicies on.
schema_refuses "a flag given as a string (networkPolicy.enabled=\"false\"): refused, naming it" \
  networkPolicy "$wrong_type" --set-string networkPolicy.enabled=false

printf '%s\n' 'core:' '  signIn:' '    trustedProxies: 192.0.2.0/24' > "$work/proxies.yaml"
schema_refuses "a list given as one string (core.signIn.trustedProxies): refused, naming it" \
  trustedProxies "$wrong_type" -f "$work/proxies.yaml"

printf '%s\n' 'core:' '  podAnnotations:' '    - example.com/team=helpdesk' > "$work/annotations.yaml"
schema_refuses "a map given as a list (core.podAnnotations): refused, naming it" \
  podAnnotations "$wrong_type" -f "$work/annotations.yaml"

# The greenmail test mailbox's login goes into the core's IMAP URL as text: a number rendered
# there as %!s(int64=1001) before the schema.
schema_refuses "the test mailbox's login as a number (greenmail.user=1001): refused, naming it" \
  user "$wrong_type" --set greenmail.user=1001

# ---------------------------------------------------------------------------------------------
# A key that is gone
# ---------------------------------------------------------------------------------------------

# How long a session through the identity provider lasted: sessions now last the same however
# the agent signs in (ADR 0013), by core.session, which the refusal names.
printf '%s\n' 'core:' '  oidc:' '    sessionHours: 12' > "$work/session-hours.yaml"
schema_refuses "core.oidc.sessionHours, gone: refused, naming core.session.maxHours and idleMinutes" \
  sessionHours 'core\.session\.maxHours and core\.session\.idleMinutes' -f "$work/session-hours.yaml"

render --set core.session.idleMinutes=30 --set core.session.maxHours=8
expect_lines core.yaml Deployment hd-core '            - name: HD_SESSION_IDLE_MINUTES
              value: "30"
            - name: HD_SESSION_MAX_HOURS
              value: "8"'
finish "core.session.idleMinutes and maxHours: rendered as HD_SESSION_IDLE_MINUTES and HD_SESSION_MAX_HOURS"

# The bounds the core keeps them in (5 to 480 minutes, 1 to 24 hours), so that Helm refuses a
# value out of them rather than the core failing to start; the bounds themselves are accepted.
# The words: "minimum: got 4, want 5", or "Must be greater than or equal to 5" in older versions
# of Helm 3, and the same for the maximum.
below='minimum|greater than or equal'
above='maximum|less than or equal'
schema_refuses "core.session.idleMinutes below 5: refused, naming it" \
  idleMinutes "$below" --set core.session.idleMinutes=4
schema_refuses "core.session.idleMinutes above 480: refused, naming it" \
  idleMinutes "$above" --set core.session.idleMinutes=481
schema_refuses "core.session.maxHours below 1: refused, naming it" \
  maxHours "$below" --set core.session.maxHours=0
schema_refuses "core.session.maxHours above 24: refused, naming it" \
  maxHours "$above" --set core.session.maxHours=25
render --set core.session.idleMinutes=5 --set core.session.maxHours=1
finish "core.session at its lower bounds, 5 minutes and 1 hour: accepted"
render --set core.session.idleMinutes=480 --set core.session.maxHours=24
finish "core.session at its upper bounds, 480 minutes and 24 hours: accepted"

# The limit per domain on links to the portal, rendered by default and within the bounds the core
# keeps it in (1 to 10000), refused out of them.
render
expect_lines core.yaml Deployment hd-core '            - name: HD_SIGN_IN_LINKS_PER_DOMAIN
              value: "30"'
finish "core.signIn.linksPerDomain: rendered as HD_SIGN_IN_LINKS_PER_DOMAIN, 30 by default"
schema_refuses "core.signIn.linksPerDomain below 1: refused, naming it" \
  linksPerDomain "$below" --set core.signIn.linksPerDomain=0
schema_refuses "core.signIn.linksPerDomain above 10000: refused, naming it" \
  linksPerDomain "$above" --set core.signIn.linksPerDomain=10001
render --set core.signIn.linksPerDomain=1
finish "core.signIn.linksPerDomain at its lower bound, 1: accepted"
render --set core.signIn.linksPerDomain=10000
finish "core.signIn.linksPerDomain at its upper bound, 10000: accepted"

# The largest message read whole, in plain digits however it is given: Helm holds a number of a
# values file as a float, and would write 26214400 as 2.62144e+07.
message_limit() {
  expect_lines core.yaml Deployment hd-core "            - name: HD_MAIL_MAX_MESSAGE_BYTES
              value: \"$1\""
}
render
message_limit 26214400
finish "core.mail.maxMessageBytes: rendered as HD_MAIL_MAX_MESSAGE_BYTES, 26214400 by default"
printf '%s\n' 'core:' '  mail:' '    maxMessageBytes: 52428800' > "$work/message-limit.yaml"
render -f "$work/message-limit.yaml"
message_limit 52428800
finish "core.mail.maxMessageBytes from a values file: rendered in plain digits"
render --set core.mail.maxMessageBytes=268435456
message_limit 268435456
finish "core.mail.maxMessageBytes with --set, at its upper bound: rendered in plain digits"
schema_refuses "core.mail.maxMessageBytes below 1: refused, naming it" \
  maxMessageBytes "$below" --set core.mail.maxMessageBytes=0
schema_refuses "core.mail.maxMessageBytes above 268435456: refused, naming it" \
  maxMessageBytes "$above" --set core.mail.maxMessageBytes=268435457
schema_refuses "core.mail.maxMessageBytes as text (25MB): refused, naming it" \
  maxMessageBytes "$wrong_type" --set core.mail.maxMessageBytes=25MB

# The sites that may show the help desk in a frame: none by default, where the core gets no
# variable, and each an origin: Helm refuses what is none, but for a port from 65536 to 99999, which
# stops the core. The words: "does not match pattern", in older versions of Helm 3 with a capital.
no_frame_ancestors() {
  if template core.yaml | grep -F -- HD_FRAME_ANCESTORS > /dev/null; then
    problem "the core gets HD_FRAME_ANCESTORS, expected none"
  fi
}
render
no_frame_ancestors
finish "core.frameAncestors, empty by default: no HD_FRAME_ANCESTORS"
render --set 'core.frameAncestors={https://intranet.example.com,http://192.0.2.10:8080}'
expect_lines core.yaml Deployment hd-core '            - name: HD_FRAME_ANCESTORS
              value: "https://intranet.example.com,http://192.0.2.10:8080"'
finish "core.frameAncestors: rendered as HD_FRAME_ANCESTORS, separated by commas"
for site in 'https://*.example.com' https://intranet.example.com/wiki intranet.example.com \
  https://intranet.example.com:0; do
  schema_refuses "core.frameAncestors with $site: refused, naming it" \
    frameAncestors 'match pattern' --set "core.frameAncestors={$site}"
done
schema_refuses "core.frameAncestors as one string: refused, naming it" \
  frameAncestors "$wrong_type" --set core.frameAncestors=https://intranet.example.com

# An upgrade with --reuse-values: Helm renders this chart's templates with the values of the
# release it upgrades, the defaults of that release's chart included, in place of this chart's
# values.yaml, so a setting added since is missing from them. Each sign-in and session setting
# then renders the default of values.yaml, which the core starts with, as with this chart's own
# values; the same when the whole block is missing, as in a release from before it.

# settings: the sign-in and session settings the core's container gets, each name followed by its
# value, as rendered last.
settings() {
  template core.yaml | grep -A1 -E -- '- name: HD_(SIGN_IN|SESSION)_' | grep -v -- '^--$' || true
}

# reused FILE: renders a copy of the chart whose values.yaml is FILE, as an upgrade reusing the
# values FILE holds, and checks that the settings are rendered as with the chart's defaults.
reused() {
  local saved=$chart
  rm -rf "$work/reused"
  cp -r "$chart" "$work/reused"
  cp "$1" "$work/reused/values.yaml"
  chart=$work/reused
  render
  chart=$saved
  if ! settings | diff "$work/defaults.txt" - > "$work/diff.txt"; then
    problem "not rendered at the chart's defaults: $(tr '\n' '|' < "$work/diff.txt")"
  fi
}

render
settings > "$work/defaults.txt"
if [ "$(wc -l < "$work/defaults.txt")" != 10 ]; then
  problem "the chart's defaults render $(wc -l < "$work/defaults.txt") lines of settings, not 10"
fi
finish "the sign-in and session settings, rendered from the chart's defaults"

# The values of 0.11 are this chart's but for linksPerDomain, added since.
grep -v '^    linksPerDomain:' "$chart/values.yaml" > "$work/values-0.11.yaml"
reused "$work/values-0.11.yaml"
expect_lines core.yaml Deployment hd-core '            - name: HD_SIGN_IN_LINKS_PER_DOMAIN
              value: "30"'
finish "an upgrade from 0.11 with --reuse-values, without core.signIn.linksPerDomain: rendered at the chart's defaults, HD_SIGN_IN_LINKS_PER_DOMAIN \"30\""

# Without the blocks core.signIn and core.session: each ends at the next key or comment of core.
awk '/^  (signIn|session):/ { skip = 1; next } skip && /^  [^ ]/ { skip = 0 } !skip' \
  "$chart/values.yaml" > "$work/values-before.yaml"
reused "$work/values-before.yaml"
finish "an upgrade with --reuse-values from values without core.signIn and core.session: rendered at the chart's defaults"

grep -v '^    maxMessageBytes:' "$chart/values.yaml" > "$work/values-0.12.yaml"
reused "$work/values-0.12.yaml"
message_limit 26214400
finish "an upgrade with --reuse-values from values without core.mail.maxMessageBytes: rendered at the chart's default"

grep -v '^  frameAncestors:' "$chart/values.yaml" > "$work/values-no-frames.yaml"
reused "$work/values-no-frames.yaml"
no_frame_ancestors
finish "an upgrade with --reuse-values from values without core.frameAncestors: no HD_FRAME_ANCESTORS"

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

# Names the templates quote, which the chart took as bare numbers before the schema: an OpenID
# Connect client and group, an external database and its user.
cat > "$work/numbers.yaml" << 'YAML'
core:
  publicUrl: https://helpdesk.example.com
  oidc:
    issuer: https://login.example.com/realms/staff
    clientId: 123456
    existingSecret: hd-oidc
    authorizedGroup: 42
  portalOidc:
    issuer: https://login.example.com/realms/customers
    clientId: 654321
    existingSecret: hd-portal-oidc
    authorizedGroup: 24
postgresql:
  mode: external
  external:
    host: db.example.com
    name: 1234
    user: 5678
    password:
      existingSecret: hd-database-password
YAML
render -f "$work/numbers.yaml"
for pair in HD_OIDC_CLIENT_ID:123456 HD_OIDC_AUTHORIZED_GROUP:42 HD_PORTAL_OIDC_CLIENT_ID:654321 \
  HD_PORTAL_OIDC_AUTHORIZED_GROUP:24 HD_DATABASE_NAME:1234 HD_DATABASE_USER:5678; do
  expect_lines core.yaml Deployment hd-core "            - name: ${pair%%:*}
              value: \"${pair##*:}\""
done
finish "names given as bare numbers (core.oidc.clientId, authorizedGroup, core.portalOidc.clientId, authorizedGroup, postgresql.external.name, user): accepted, as text"

# A NetworkPolicy's port may be a name as well as a number.
printf '%s\n' '[zabbix]' 'url = "https://zabbix.example.com"' > "$work/zabbix.toml"
printf '%s\n' '[meshcentral]' 'url = "https://meshcentral.example.com/"' > "$work/meshcentral.toml"
render --set networkPolicy.enabled=true \
  --set zabbix.enabled=true --set zabbix.secret.existingSecret=hd-zabbix \
  --set-file "zabbix.config=$work/zabbix.toml" \
  --set meshcentral.enabled=true --set meshcentral.secret.existingSecret=hd-meshcentral \
  --set-file "meshcentral.config=$work/meshcentral.toml" \
  --set 'networkPolicy.zabbix.apiPorts={443,https}' --set 'networkPolicy.meshcentral.serverPorts={https}'
expect_line networkpolicy.yaml '        - port: 443'
expect_line networkpolicy.yaml '        - port: https'
finish "named ports in networkPolicy.zabbix.apiPorts and meshcentral.serverPorts: accepted, and rendered"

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

# A parent that enables the chart by a condition on hd.enabled, as dependencies often are: Helm
# leaves `enabled` in the values it checks against the schema.
version=$(sed -n 's/^version: *//p' "$chart/Chart.yaml" | tr -d "\"'\r")
printf '%s\n' 'apiVersion: v2' 'name: parent' 'version: 0.1.0' 'dependencies:' '  - name: hd' \
  "    version: \"$version\"" '    condition: hd.enabled' > "$work/parent/Chart.yaml"
printf '%s\n' 'hd:' '  enabled: true' > "$work/parent/values.yaml"
if ! output=$(helm template parent "$work/parent" 2>&1); then
  problem "the parent chart with condition hd.enabled does not render: $(tr '\r\n' '  ' <<< "$output")"
elif ! grep -qF -- 'name: parent-hd-core' <<< "$output"; then
  problem "the parent chart with condition hd.enabled rendered no core of the chart"
fi
finish "the chart as a dependency enabled by condition hd.enabled: accepted"

summary
