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
# shellcheck source=scripts/chart-checks.sh
source scripts/chart-checks.sh

# The add-on's own configuration, as an install writes it in meshcentral.config.
printf '%s\n' '[meshcentral]' 'url = "https://meshcentral.example.com/"' \
  'public_url = "https://meshcentral.example.com/"' '' '[assets]' 'default_kind = "Desktop"' \
  > "$work/config.toml"
# The same, naming a CA file itself, after a comment and a blank line in its table.
printf '%s\n' '[meshcentral]' '# MeshCentral of the offices' \
  'url = "https://meshcentral.example.com/"' '' 'public_url = "https://meshcentral.example.com/"' \
  "  ca_file='/etc/ssl/meshcentral.pem'" '' '[assets]' 'default_kind = "Desktop"' \
  > "$work/with-ca-file.toml"
# The same with the CA file commented out.
printf '%s\n' '[meshcentral]' 'url = "https://meshcentral.example.com/"' \
  'public_url = "https://meshcentral.example.com/"' '# ca_file = "/etc/ssl/meshcentral.pem"' '' \
  '[assets]' 'default_kind = "Desktop"' > "$work/commented-ca-file.toml"
printf '%s\n' '[core]' 'url = "http://core.example.com"' '' '[meshcentral]' \
  'url = "https://meshcentral.example.com/"' > "$work/with-core.toml"
printf '%s\n' '[meshcentral]' 'url = "https://meshcentral.example.com/"' '' '[addon]' \
  'listen = "127.0.0.1:8092"' > "$work/with-addon.toml"
meshcentral=(--set meshcentral.enabled=true --set meshcentral.secret.existingSecret=hd-meshcentral
  --set-file "meshcentral.config=$work/config.toml")
with_ca=(--set meshcentral.enabled=true --set meshcentral.secret.existingSecret=hd-meshcentral
  --set meshcentral.ca.existingSecret=meshcentral-root
  --set-file "meshcentral.config=$work/config.toml")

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
expect_none 'path: meshcentral-ca/ca.crt'
expect_none 'HD_MESHCENTRAL_CA_FILE'
expect_kind Ingress 0
expect_none 'kind: NetworkPolicy'
finish "enabled: its configuration file, its secrets as files, its Service; no CA, no Ingress"

render "${meshcentral[@]}" --set meshcentral.coreUrl=http://core.helpdesk.test:8080 \
  --set meshcentral.log=debug
expect_line meshcentral.yaml '    url = "http://core.helpdesk.test:8080"'
expect_lines meshcentral.yaml Deployment hd-meshcentral '            - name: HD_MESHCENTRAL_LOG
              value: "debug"'
finish "meshcentral.coreUrl and meshcentral.log, when set, are the add-on's"

# Remote access is a section of the add-on's own configuration, which the chart writes as given:
# the core reaches the add-on at its Service for links as for live details, and agents' browsers
# reach MeshCentral itself, so nothing else of what it renders changes.
cp "$work/config.toml" "$work/remote-access.toml"
printf '%s\n' '' '[remote_access]' 'enabled = true' 'lifetime_minutes = 30' \
  >> "$work/remote-access.toml"
render "${meshcentral[@]}" --set-file "meshcentral.config=$work/remote-access.toml" \
  --set networkPolicy.enabled=true
expect_lines meshcentral.yaml ConfigMap hd-meshcentral '    [assets]
    default_kind = "Desktop"'
expect_lines meshcentral.yaml ConfigMap hd-meshcentral '    [remote_access]
    enabled = true
    lifetime_minutes = 30'
expect_lines meshcentral.yaml Service hd-meshcentral '    - name: http
      port: 8092
      targetPort: http'
expect_kind Ingress 0
finish "remote access: its section of meshcentral.config is the add-on's, with no Ingress"

render "${with_ca[@]}"
expect_lines meshcentral.yaml Deployment hd-meshcentral '            - name: HD_MESHCENTRAL_CA_FILE
              value: /etc/hd/meshcentral-ca/ca.crt'
expect_lines meshcentral.yaml Deployment hd-meshcentral '        - name: config
          projected:
            sources:
              - configMap:
                  name: hd-meshcentral
              - secret:
                  name: meshcentral-root
                  items:
                    - key: ca.crt
                      path: meshcentral-ca/ca.crt'
expect_no_line meshcentral.yaml '    ca_file = "/etc/hd/meshcentral-ca/ca.crt"'
finish "meshcentral.ca: MeshCentral's CA certificate beside the configuration, named by HD_MESHCENTRAL_CA_FILE"

render "${with_ca[@]}" --set meshcentral.ca.secretKey=root-cert-public.crt
expect_lines meshcentral.yaml Deployment hd-meshcentral '                  items:
                    - key: root-cert-public.crt
                      path: meshcentral-ca/ca.crt'
finish "meshcentral.ca.secretKey: the Secret's key, mounted as ca.crt all the same"

render "${meshcentral[@]}" --set-file "meshcentral.config=$work/with-ca-file.toml"
expect_line meshcentral.yaml "      ca_file='/etc/ssl/meshcentral.pem'"
expect_none 'HD_MESHCENTRAL_CA_FILE'
finish "without meshcentral.ca, the configuration's own ca_file is the add-on's"

render "${with_ca[@]}" --set-file "meshcentral.config=$work/commented-ca-file.toml"
expect_lines meshcentral.yaml Deployment hd-meshcentral '            - name: HD_MESHCENTRAL_CA_FILE
              value: /etc/hd/meshcentral-ca/ca.crt'
finish "meshcentral.ca beside a ca_file commented out"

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
if document networkpolicy.yaml NetworkPolicy hd-meshcentral | grep -F 'ipBlock' > /dev/null; then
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
refused "refused: the CA's Secret beside a ca_file of the configuration" \
  "meshcentral.config names a ca_file in [meshcentral], and meshcentral.ca.existingSecret gives the CA file too" \
  "${with_ca[@]}" --set-file "meshcentral.config=$work/with-ca-file.toml"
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

summary
