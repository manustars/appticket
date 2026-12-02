#!/usr/bin/env bash
# Checks how the guides register the add-ons on the core and run their `check` commands, against
# the chart and the Compose install, since a registration's name, events and scopes are for good
# (sdk/README.md, "Registering"):
# - every `addon add` of a block of code in the guides, the add-ons' READMEs, the SDK's README
#   and the chart's notes is followed or preceded, within a few lines, by the warning: the word
#   "once" (the token and event secret are printed once), "right away" (store them right
#   away), the core's refusal of a second registration, "there is already an add-on called",
#   and the way back: "addon set-url", which changes the URL, and "addon new-token", which
#   issues a new token and event secret; no sentence there says that the URL "cannot be
#   changed";
# - its URL is the one its install reaches the add-on at: in the form `kubectl -n helpdesk exec
#   deploy/hd-core -- hd addon add`, the add-on's Service as the chart renders it for the release
#   `hd`; in the form `docker compose exec -T core hd addon add`, the add-on's service of
#   deploy/compose/compose.yaml at the port it listens on there; in any other form, the
#   add-on's default address, on 127.0.0.1 at the port of its Service. The install guides use
#   only their install's form (docs/deploy.md and docs/kubernetes.md that of Kubernetes,
#   docs/compose.md and deploy/compose/secrets/README.md that of Compose), the SDK's README
#   alone an example address;
# - docs/deploy.md registers each add-on in the form of Kubernetes, docs/compose.md in that of
#   Compose, under the heading of scripts/addon-headings.sh, which each add-on's README links
#   for both;
# - every `check` of the Zabbix and MeshCentral add-ons in a block of code runs the add-on's own
#   command: `hd-zabbix check`, in a Deployment the chart renders (`kubectl -n helpdesk exec
#   deploy/hd-zabbix -- hd-zabbix check`), or in a service of compose.yaml whose image's
#   entrypoint is that command (`docker compose run --rm zabbix check`); each add-on's README
#   gives both forms.
#
# Usage:
#   bash scripts/guide-addons.sh
#
# Needs `helm`, bash, awk, grep and sed: nothing is installed and no cluster is contacted. It
# prints one line per case and exits with 1 when any case fails.
#
# Environment: CHART (the chart's directory, deploy/chart).
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=scripts/chart-checks.sh
source scripts/chart-checks.sh
# shellcheck source=scripts/addon-headings.sh
source scripts/addon-headings.sh

addons=(assistant zabbix meshcentral)
compose=deploy/compose/compose.yaml
guides=(docs/deploy.md docs/kubernetes.md docs/compose.md docs/development.md
  deploy/compose/secrets/README.md deploy/compose/reverse-proxy.md deploy/compose/dumps.md
  addons/assistant/README.md addons/zabbix/README.md addons/meshcentral/README.md sdk/README.md)
# The install guides, each of which registers the add-ons in its install's form alone.
declare -A install_form=([docs/deploy.md]=Kubernetes [docs/kubernetes.md]=Kubernetes
  [docs/compose.md]=Compose [deploy/compose/secrets/README.md]=Compose)

# How many lines around a command's block, before its opening fence or after its closing one,
# the warning may be in.
window=12

# commands FILE: each command of FILE's blocks of code that holds PATTERN, its continuation lines
# (ending with a backslash) joined, as `<line>\t<command>`, and after each the text around its
# block, within the window, as `<line>\t>> <text>` lines. With FILE `-`, the chart's notes,
# whose commands are the indented lines.
commands() {
  local file=$1 pattern=$2 notes=${3:-}
  tr -d '\r' < "$file" | awk -v pattern="$pattern" -v window="$window" -v notes="$notes" '
    { line[NR] = $0 }
    END {
      for (i = 1; i <= NR; i++) {
        if (notes) code[i] = (line[i] ~ /^  /)
        else if (line[i] ~ /^ *```/) {
          inside = !inside
          if (inside) open = i; else close_of[open] = i
        }
        else code[i] = inside
        start_of[i] = open
      }
      for (i = 1; i <= NR; i++) {
        if (!code[i]) continue
        command = line[i]; first = i
        while (command ~ /\\$/ && i < NR && code[i + 1]) {
          sub(/\\$/, "", command)
          command = command " " line[++i]
        }
        if (command !~ pattern) continue
        gsub(/[ \t]+/, " ", command); sub(/^ /, "", command)
        print first "\t" command
        # The block: from its opening fence to its closing one, or for the notes the run of
        # indented lines.
        if (notes) {
          from = first; while (from > 1 && code[from - 1]) from--
          to = i; while (to < NR && code[to + 1]) to++
        }
        else { from = start_of[first]; to = close_of[from] }
        for (j = from - window; j <= to + window; j++) {
          if (j < 1 || j > NR || (j >= from && j <= to)) continue
          print j "\t>> " line[j]
        }
      }
    }
  '
}

# What the chart renders with every add-on enabled: their Services and Deployments.
printf '%s\n' '[zabbix]' 'url = "https://zabbix.example.com"' '' '[assets]' \
  'default_kind = "Server"' > "$work/zabbix.toml"
printf '%s\n' '[meshcentral]' 'url = "https://meshcentral.example.com/"' \
  'public_url = "https://meshcentral.example.com/"' '' '[assets]' \
  'default_kind = "Desktop"' > "$work/meshcentral.toml"
render --namespace helpdesk \
  --set assistant.enabled=true --set assistant.secret.existingSecret=hd-assistant \
  --set assistant.model.provider=ollama --set assistant.model.name=llama3.2 \
  --set zabbix.enabled=true --set zabbix.secret.existingSecret=hd-zabbix \
  --set-file "zabbix.config=$work/zabbix.toml" \
  --set meshcentral.enabled=true --set meshcentral.secret.existingSecret=hd-meshcentral \
  --set-file "meshcentral.config=$work/meshcentral.toml"
finish "the chart renders every add-on"

# The URL each install reaches each add-on at, and the add-on's default address.
declare -A chart_url compose_url default_url
for addon in "${addons[@]}"; do
  port=$(document "$addon.yaml" Service "hd-$addon" | sed -n 's/^ *port: \([0-9]*\)$/\1/p')
  [ -n "$port" ] || problem "the chart renders no Service hd-$addon with a port"
  chart_url[$addon]="http://hd-$addon:$port"
  default_url[$addon]="http://127.0.0.1:$port"
  grep -Fx -- "  $addon:" < <(tr -d '\r' < "$compose") > /dev/null \
    || problem "compose.yaml has no service $addon"
  if [ "$addon" = assistant ]; then
    listen=$(tr -d '\r' < "$compose" \
      | sed -n 's/^ *- HD_ASSISTANT_LISTEN=0\.0\.0\.0:\([0-9]*\)$/\1/p')
  else
    listen=$(tr -d '\r' < "deploy/compose/$addon.example.toml" \
      | sed -n 's/^listen = "0\.0\.0\.0:\([0-9]*\)"$/\1/p')
  fi
  [ -n "$listen" ] || problem "the Compose install gives $addon no address to listen on"
  compose_url[$addon]="http://$addon:$listen"
done
urls="${chart_url[*]} ${compose_url[*]}"
finish "the add-ons' Services in the chart and services in compose.yaml: $urls"

# Every registration: its URL for its form, and the warning around it. The chart's notes, in the
# guides' namespace, register the add-ons that are not enabled.
notes --namespace helpdesk
registrations=0
kubernetes_registered=""
compose_registered=""

# check_one WHERE LINE COMMAND TEXT: the registration COMMAND at LINE of WHERE (a file, or the
# chart's notes), with TEXT the text around its block, on one line.
check_one() {
  local where=$1 number=$2 command=$3 text=$4 name url expected form
  registrations=$((registrations + 1))
  name=$(sed -n 's/.*addon add \([a-z][a-z0-9-]*\).*/\1/p' <<< "$command")
  url=$(sed -n 's/.*--url \([^ ]*\).*/\1/p' <<< "$command")
  if [[ $command == *'kubectl '* ]]; then
    form=Kubernetes
    [[ $command == 'kubectl -n helpdesk exec deploy/hd-core -- hd addon add '* ]] \
      || problem "not run as kubectl -n helpdesk exec deploy/hd-core -- hd addon add"
    expected=${chart_url[$name]:-}
  elif [[ $command == *'compose '* ]]; then
    form=Compose
    [[ $command == 'docker compose exec -T core hd addon add '* ]] \
      || problem "not run as docker compose exec -T core hd addon add"
    expected=${compose_url[$name]:-}
  else
    form="its own"
    expected=${default_url[$name]:-}
  fi
  if [ -n "${install_form[$where]:-}" ] && [ "$form" != "${install_form[$where]}" ]; then
    problem "a guide of the install of ${install_form[$where]} registers it in the form of $form"
  fi
  if [ "$where" = sdk/README.md ]; then
    # The contract's example, an add-on of any name at an address of its own.
    [[ $url == https://*.example.com ]] || problem "the SDK's example URL is $url"
  elif [ -z "$expected" ]; then
    problem "no add-on called '$name'"
  elif [ "$url" != "$expected" ]; then
    problem "the URL is '$url', not $expected"
  fi
  grep -qw once <<< "$text" || problem "no warning around it that the secrets are printed once"
  grep -qF 'right away' <<< "$text" \
    || problem "no warning around it to store the token and event secret right away"
  grep -qF 'there is already an add-on called' <<< "$text" \
    || problem "no warning around it that a second registration is refused"
  grep -qF 'addon set-url' <<< "$text" \
    || problem "nothing around it says that addon set-url changes the URL"
  grep -qF 'addon new-token' <<< "$text" \
    || problem "nothing around it says that addon new-token issues a new token and event secret"
  ! grep -qE 'URL[^.]* cannot be changed' <<< "$text" \
    || problem "a warning around it says that the URL cannot be changed"
  finish "$where:$number: $name registered in the form of $form, with its URL and the warning"
  case "$where:$form" in
    docs/deploy.md:Kubernetes) kubernetes_registered+=" $name" ;;
    docs/compose.md:Compose) compose_registered+=" $name" ;;
  esac
}

# parse_registrations FILE WHERE [notes]: checks each registration of FILE, named WHERE.
parse_registrations() {
  local file=$1 where=$2 notes=${3:-} number line first="" command="" text=""
  while IFS=$'\t' read -r number line; do
    if [[ $line == '>> '* ]]; then
      # The text on one line, since a sentence may be broken anywhere.
      text+="${line#>> } "
      continue
    fi
    [ -z "$command" ] || check_one "$where" "$first" "$command" "$(tr -s ' ' <<< "$text")"
    first=$number
    command=$line
    text=""
  done < <(commands "$file" '(^|[ -])addon add [a-z]' "$notes")
  [ -z "$command" ] || check_one "$where" "$first" "$command" "$(tr -s ' ' <<< "$text")"
}

for guide in "${guides[@]}"; do
  parse_registrations "$guide" "$guide"
done
parse_registrations "$work/notes.txt" "the chart's notes" notes
[ "$registrations" -gt 0 ] || problem "no registration found"
finish "the guides hold $registrations registrations"

# Each install guide registers each add-on, under the heading the add-on's README links.
for addon in "${addons[@]}"; do
  [[ " $kubernetes_registered " == *" $addon "* ]] \
    || problem "docs/deploy.md does not register it with kubectl"
  [[ " $compose_registered " == *" $addon "* ]] \
    || problem "docs/compose.md does not register it with docker compose"
  heading=$(addon_heading "$addon")
  anchor=$(addon_anchor "$addon")
  for guide in docs/deploy.md docs/compose.md; do
    tr -d '\r' < "$guide" | grep -xE "#+ $heading" > /dev/null \
      || problem "$guide has no heading '$heading'"
    tr -d '\r' < "addons/$addon/README.md" | grep -F "../../$guide#$anchor)" > /dev/null \
      || problem "addons/$addon/README.md does not link $guide#$anchor"
  done
  finish "$addon: registered in docs/deploy.md and docs/compose.md, which its README links"
done

# The `check` commands, in both forms.
for addon in zabbix meshcentral; do
  entrypoint=$(tr -d '\r' < deploy/Dockerfile | awk -v target="$addon" \
    '/^FROM / { mine = ($NF == target) } mine && !found && /^ENTRYPOINT / { print; found = 1 }')
  [ "$entrypoint" = "ENTRYPOINT [\"hd-$addon\"]" ] \
    || problem "the image of $addon runs '$entrypoint', not hd-$addon"
  document "$addon.yaml" Deployment "hd-$addon" | grep -Fx -- "        - name: $addon" > /dev/null \
    || problem "the chart renders no Deployment hd-$addon with a container $addon"
  tr -d '\r' < "$compose" | sed -n "/^  $addon:\$/,/^  [a-z-]*:\$/p" \
    | grep -F "image: ghcr.io/manustars/hd-$addon:" > /dev/null \
    || problem "the service $addon of compose.yaml does not run the image hd-$addon"
  finish "$addon: its Deployment and its service run the image whose entrypoint is hd-$addon"
  forms=""
  for guide in "${guides[@]}"; do
    while IFS=$'\t' read -r number command; do
      [[ $command == '>> '* ]] && continue
      case $command in
        "kubectl -n helpdesk exec deploy/hd-$addon -- hd-$addon check"*) forms+=" Kubernetes" ;;
        "docker compose run --rm $addon check"*) forms+=" Compose" ;;
        "hd-$addon check"* | "cargo run -p hd-$addon -- check"*) ;;
        *) problem "$guide:$number: '$command' is no check command the checks know" ;;
      esac
    done < <(commands "$guide" "hd-$addon check|compose (run|exec)[^|]* $addon check")
  done
  [[ $forms == *Kubernetes* ]] || problem "no guide checks it with kubectl"
  [[ $forms == *Compose* ]] || problem "no guide checks it with docker compose run"
  finish "$addon: its check command in the forms of Kubernetes and Compose"
done

summary
