#!/usr/bin/env bash
# Starts the Compose install (deploy/compose, or a release's archive of it unpacked) on this
# machine and checks it in both of its database modes (ADR 0009):
#
#   1. the configuration, every profile on: the install runs the images of VERSION; secrets/
#      ships with no secret; the bundled PostgreSQL publishes no port on the host, and the core
#      waits for it to be healthy; every secret reaches the services as a file named by its
#      _FILE variable (POSTGRES_PASSWORD_FILE for PostgreSQL), none as a variable, even one set
#      in .env, and an optional secret that .env does not name reaches no service; the
#      certificates of private authorities that .env names reach the core as files named by
#      HD_DATABASE_CA_FILE and HD_MAIL_CA_FILE, the database's the dumps too, and MeshCentral's
#      the MeshCentral add-on as a file named by HD_MESHCENTRAL_CA_FILE, and when .env names
#      none, no service is given any of these variables;
#   2. with the profile db alone, as .env.example ships it, and no password in .env: `docker
#      compose run --rm db-password` writes a password to secrets/db_password, a file the core
#      and PostgreSQL can read, and the core starts on the bundled PostgreSQL, reached by its
#      service name, with that file the only secret and no add-on's file written, as
#      docs/compose.md has the first start; /api/health answers that the database is up, also
#      to the guide's health check, which finds the core on the port of HD_HTTP_PORT, and the
#      database takes the file's password and refuses another. After `down` and `up -d` the
#      core reaches it again, with the same file, which running the command again keeps;
#   3. the profiles greenmail, assistant, zabbix and meshcentral added, their secrets in files: a
#      message sent to the test mail server's port on the host is read by the core, and the
#      Assistant and the Zabbix and MeshCentral add-ons, each added as docs/compose.md says
#      (registered on the running core by its commands there, run as they are, which write the
#      files of its token and event secret, the Assistant's run a second time refused and
#      leaving those files as they were; its other files written, then its profile added and
#      `up -d`), reach the core with their tokens;
#      each add-on's profile added before its files makes `up -d` fail on a missing file,
#      creating no container for the add-on and leaving the core running as it was; with the
#      compose.override.yaml that "A model on the host" in docs/compose.md gives, the Assistant
#      reaches a stand-in model service on the host's network at host.docker.internal once it
#      listens beyond the host's loopback address, and not before (unless the engine passes that
#      name on to the host's loopback address, as rootless Podman with pasta does); the Zabbix
#      add-on, with its zabbix.toml made from zabbix.example.toml and a Zabbix that does not
#      exist, keeps running and answers on its published port, refusing the webhook without its
#      secret and taking the secret of its file; the MeshCentral add-on, with its
#      meshcentral.toml made from meshcentral.example.toml, the CA certificate that .env names
#      and a MeshCentral that does not exist, keeps running, publishes no port on the host, and
#      answers the core at the URL it is registered with, refusing a read that the core did not
#      sign; neither `compose config` nor `inspect` of any container shows any secret's value;
#   4. without the profile db: the core starts on a PostgreSQL of the test's own, its database
#      and user created by a DBA that is not a superuser with the SQL of
#      docs/external-database.md, given to it through the HD_DATABASE_* parameters and
#      secrets/db_password, with another database, user and password than the bundled one's; /api/health answers that the database is up,
#      the core's migrations are in that database, and no one is shown that password;
#   5. the dumps, with the profile db: `up` starts the schedule, at 02:30 UTC by default, and
#      not the one-shot dumps, and the schedule takes a dump at the time HD_DUMPS_TIME gives;
#      after a customer is added through the core's API, `docker compose run --rm dumps` leaves
#      complete dumps on the volume, the latest HD_DUMPS_KEEP of them and no temporary file,
#      which hold the customers and come out of the volume unchanged; no one is shown the
#      database's password;
#   6. a fresh install, its volumes removed and a new password written, restored from the last
#      of those dumps with the commands that deploy/compose/dumps.md gives, which start db
#      alone: the agent signs in with the password of before and reads the customer back
#      through the API; and so again after starting over as that file says, the database's
#      volume removed and the dumps kept;
#   7. the dumps without the profile db: the schedule starts only once the profile dumps is
#      added; it and `docker compose run --rm dumps` dump the test's own PostgreSQL of step 4,
#      and a stop ends the schedule at once; no one is shown that database's password. The dump
#      of step 5 restored into that database as deploy/compose/dumps.md says, the database
#      dropped and created again by its SQL, run by that DBA, leaves nothing of what was added
#      after the dump, and the agent signs in and reads the customer back. Without
#      HD_DATABASE_SSLMODE the dumps require TLS, which that PostgreSQL does not serve, and warn
#      that they would not verify the server's certificate;
#   8. without the profile db, the test's own PostgreSQL of step 4 serving TLS with a certificate
#      from an authority of the test's own, for the name the core dials, and HD_DATABASE_SSLMODE
#      not set (verify-full): the core refuses the certificate (UnknownIssuer) until .env names
#      the authority's certificate, a file of secrets/; then /api/health answers that the
#      database is up, every connection of the core is over TLS, and `docker compose run --rm
#      dumps` dumps the database without warning that it does not verify it, and fails with
#      another authority's certificate in that file;
#   9. without the profile https, behind nginx started by the test on the host's network, as a
#      proxy on the host is, with the configuration of examples/nginx.conf (its ports changed)
#      and a certificate of the test's own for the host name and at the paths it names. The
#      install's network is HD_SUBNET, or its default without it, and the core trusts it as its
#      proxies. An install made before HD_SUBNET is moved to it by `down` and `up -d` (whether
#      `up -d` alone does is noted): the core then sees the connections to its published port
#      come from the gateway. An agent signs in over HTTPS through nginx and is answered with
#      the session cookie, which a request needing it then takes. A failed sign-in counts under
#      the address nginx saw it from, not the one the client made up, also with
#      HD_TRUSTED_PROXIES set to the gateway in .env, and under nginx's address with it set
#      empty. The page's policy comes through nginx: no site may show it in a frame, or the one
#      that HD_FRAME_ANCESTORS in .env names. Caddy is not started. With the profile zabbix, nginx
#      passes /webhook on to the Zabbix add-on, as the example says;
#  10. with the profile https and the certificate internal: Caddy's root certificate is read as
#      reverse-proxy.md gives it, /api/health answers over HTTPS through Caddy verified against
#      it, plain HTTP is sent to HTTPS, and an agent signs in through Caddy, a failed sign-in
#      counting under the address Caddy saw it from, the gateway; with the profile zabbix, Caddy
#      passes /webhook on to the Zabbix add-on;
#  11. with the certificate files: a certificate the test makes, in secrets/, is the one Caddy
#      serves;
#  12. with the certificate acme: Caddy turns the install's Caddyfile into a configuration that
#      asks Let's Encrypt for the host of HD_PUBLIC_URL, without starting (`caddy adapt`), so
#      that Let's Encrypt is never asked;
#  13. an upgrade from the previous release, as Upgrades in docs/compose.md gives it: that
#      release's archive, from GitHub, installed with the profile db and each add-on its
#      compose.yaml has, registered and given its files as in step 3, their logs saying that
#      they run; then the commands of the guide's steps 1 to 4, read from docs/compose.md and run
#      as they are from the directory that holds the old version, but for the versions and the
#      dump's name of its example and for three stand-ins: curl copies the new version's archive
#      from RELEASE_DIR, `docker compose pull` pulls only what the engine misses (the images of
#      VERSION are in no registry), and `docker compose run --rm dumps` keeps the dump's name it
#      prints for the commands after it; diff may exit with 1. The new version's directory has
#      the old one's .env, secrets and add-ons' configuration files, the old one keeps the dump,
#      and the core and every add-on run the images of VERSION, each add-on's log saying that
#      the core took the token it was registered with before the upgrade. Every configuration
#      file that compose.yaml reads is in the copy of the guide's step 1;
#  14. a trial, as "Trying it on one machine" in docs/compose.md gives it, on a fresh copy of the
#      Compose directory with its .env copied from .env.example: the guide's settings, put on
#      their lines of .env.example or added, open http://localhost:8080, where compose.yaml and
#      .env.example publish the core, with the profiles db and greenmail; the guide's commands,
#      run as they are but for the test's port, network and test mail server's ports, and with
#      the umask 077, start the core and add the first agent, who signs in at http://localhost
#      over plain HTTP, the Secure session cookie kept and sent back by curl's cookie jar; the
#      guide's message, sent to the test mail server's port, is in the inbox; and the guide's
#      removal leaves no container and no volume.
#
# The install the test runs is a copy of the Compose directory in a directory of the test's own,
# where it writes the secrets as secrets/README.md says, with the permissions it gives. Its
# settings are the shipped .env.example with the test's values put in, written there too and
# given with --env-file: nothing is written into the Compose directory, so a .env or a secret
# there is neither read nor touched. Step 13's installs are the releases' archives unpacked in a
# directory of the test's own, with their .env beside compose.yaml, as the guide has it, and a
# project name of the test's own in it (COMPOSE_PROJECT_NAME).
#
# Usage:
#   bash scripts/test-compose.sh VERSION
#
# VERSION is the tag of ghcr.io/manustars/hd-core, ghcr.io/manustars/hd-assistant,
# ghcr.io/manustars/hd-zabbix and ghcr.io/manustars/hd-meshcentral that the local engine holds,
# such as images built with
#   docker build -f deploy/Dockerfile --target core      -t ghcr.io/manustars/hd-core:VERSION .
#   docker build -f deploy/Dockerfile --target assistant -t ghcr.io/manustars/hd-assistant:VERSION .
#   docker build -f deploy/Dockerfile --target zabbix    -t ghcr.io/manustars/hd-zabbix:VERSION .
#   docker build -f deploy/Dockerfile --target meshcentral \
#     -t ghcr.io/manustars/hd-meshcentral:VERSION .
# The repository's compose.yaml reads it from .env (HD_VERSION), where the test sets it. A
# release's archive names its own version in its compose.yaml and reads none: the test sets none,
# and VERSION must be the archive's, as CI tests it with
#   bash scripts/package-compose.sh VERSION DIR
#   tar -xzf DIR/hd-compose-VERSION.tar.gz -C UNPACKED
#   COMPOSE_DIR=UNPACKED/hd-compose-VERSION bash scripts/test-compose.sh VERSION
# The test never pulls them; it pulls PostgreSQL, GreenMail, BusyBox, nginx, Caddy and the
# images of the release step 13 upgrades from. Needs docker (or podman) with Compose, curl,
# openssl, sha256sum, tar, and GNU find and stat (as on Linux and in Git Bash); its sed takes
# only what POSIX sed does; step 13 needs GitHub. It prints a line per step and exits with 1 at
# the first check that fails, after printing the containers' logs; it removes what it started
# either way. Of the repository it reads the Compose directory, and docs/compose.md for steps 2,
# 3, 13 and 14; step 13 builds the new version's archive with scripts/package-compose.sh unless
# RELEASE_DIR holds it.
#
# Environment: COMPOSE_DIR (the Compose directory, deploy/compose; such as an unpacked release
# archive), RELEASE_DIR (a directory holding hd-compose-VERSION.tar.gz and its .sha256, as
# package-compose.sh writes them), OLD_VERSION (the release step 13 upgrades from, the latest one
# by default), OLD_RELEASE_DIR (a directory holding that release's archive and its .sha256, read
# in place of its GitHub release), CONTAINER_ENGINE (docker by default; podman), COMPOSE (the
# Compose command, "$CONTAINER_ENGINE compose"), PROJECT (the Compose project, hd-test-compose),
# PORT (a free local port for the core, 55479; the two after it are the test mail server's),
# PROXY_PORT (the first of four free local ports, the three after PORT's by default: nginx's HTTP
# and HTTPS, then Caddy's), ZABBIX_PORT (a free local port for the Zabbix add-on, the one after
# those four), MODEL_PORT (a free port of the host's network for the stand-in model service of
# step 3, the one after ZABBIX_PORT), SUBNET (the install's network, a /24: 172.16.N.0/24 by
# default, N being the core's port modulo 256).
#
# nginx runs on the host's network, which Docker and Podman on Linux have. With Podman (or Docker)
# on Windows or macOS that network is the one of the engine's machine, and the test reaches
# nginx's ports only where the machine forwards its loopback ports to the host's, as WSL does.
set -euo pipefail

version=${1:?usage: test-compose.sh VERSION}
root=$(cd "$(dirname "$0")/.." && pwd)
compose_dir=${COMPOSE_DIR:-$root/deploy/compose}
guide="$root/docs/compose.md"
# shellcheck source=scripts/addon-headings.sh
source "$root/scripts/addon-headings.sh"
release_dir=${RELEASE_DIR:-}
old_version=${OLD_VERSION:-}
old_release_dir=${OLD_RELEASE_DIR:-}
repository=https://github.com/manustars/appticket
engine=${CONTAINER_ENGINE:-docker}
read -r -a compose_command <<< "${COMPOSE:-$engine compose}"
project=${PROJECT:-hd-test-compose}
port=${PORT:-55479}
# The test mail server's ports on the host, for sending it messages: the two after the core's.
smtp_port=$((port + 1))
imap_port=$((port + 2))
# The proxies' ports on the host: nginx's for HTTP and HTTPS, then Caddy's.
proxy_port=${PROXY_PORT:-$((port + 3))}
nginx_http_port=$proxy_port
nginx_https_port=$((proxy_port + 1))
caddy_http_port=$((proxy_port + 2))
caddy_https_port=$((proxy_port + 3))
# The Zabbix add-on's port on the host, where a proxy on the host passes /webhook on.
zabbix_port=${ZABBIX_PORT:-$((proxy_port + 4))}
# The port of the stand-in for a model service on the host, such as Ollama, on the host's network.
model_port=${MODEL_PORT:-$((zabbix_port + 1))}
model_container="$project-model"
# The install's network, one of this run's own so that runs on one engine do not collide: a /24,
# whose gateway is the first address.
subnet=${SUBNET:-172.16.$((port % 256)).0/24}
if ! [[ $subnet =~ ^([0-9]{1,3}\.){3}0/24$ ]]; then
  echo "SUBNET must be a /24, such as the default, not $subnet" >&2
  exit 2
fi
gateway=${subnet%.0/24}.1

# The environment would win over the test's settings: Compose takes a variable from it before
# the file given with --env-file.
while read -r variable; do
  unset "$variable"
done < <(compgen -e | grep -E '^(HD_|COMPOSE_)' || true)
# Git Bash would otherwise rewrite the paths given to commands inside the containers as Windows
# ones; the paths of the test's own files are given in a form that both understand instead.
export MSYS_NO_PATHCONV=1
native_path() {
  if command -v cygpath > /dev/null; then cygpath -m "$1"; else echo "$1"; fi
}
compose_dir=$(native_path "$compose_dir")
work=$(native_path "$(mktemp -d)")
# The install, a copy of the Compose directory, its secrets and its settings, which step 13 moves
# to the directories of its upgrade.
install="$work/install"
secrets="$install/secrets"
env_file="$work/.env"

step() {
  echo
  echo "==> $*"
}

ok() {
  echo "    ok: $*"
}

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# Compose on the install's own file, with the test's settings.
hd_compose() {
  local files=(-f "$install/compose.yaml")
  # What Compose would read beside compose.yaml without -f, as an install has it.
  if [ -f "$install/compose.override.yaml" ]; then
    files+=(-f "$install/compose.override.yaml")
  fi
  if [ -f "$work/external.yaml" ]; then
    files+=(-f "$work/external.yaml")
  fi
  # The Compose command itself, not a stand-in of the guide's commands that calls hd_compose: with
  # Docker the Compose command is docker compose, which would call the stand-in docker again.
  command "${compose_command[@]}" -p "$project" "${files[@]}" --env-file "$env_file" "$@"
}

# The test's own PostgreSQL, outside the install, on a network of its own that the core joins
# through the test's addition to the install's file: as a database on another host is reached.
external_network="$project-external"
external_db="$project-external-db"
external_started=""

# Runs SQL in the test's own PostgreSQL, as USER in DATABASE: the statement SQL, or without it the
# statements on standard input, each in a transaction of its own (as CREATE DATABASE needs).
external_sql() {
  local user=$1 database=$2
  local psql=(psql -h 127.0.0.1 -U "$user" -d "$database" -v ON_ERROR_STOP=1 -tA)
  if [ $# -gt 2 ]; then
    "$engine" exec "$external_db" "${psql[@]}" -c "$3"
  else
    "$engine" exec -i "$external_db" "${psql[@]}"
  fi
}

# What the containers say, for whoever reads the log of a failure.
diagnose() {
  echo
  echo "---- the containers ----"
  hd_compose ps -a || true
  echo "---- their logs ----"
  hd_compose logs --no-color --tail=100 || true
}

finish() {
  local status=$?
  if [ -f "$env_file" ]; then
    if [ "$status" -ne 0 ]; then
      diagnose
    fi
    hd_compose --profile db --profile assistant --profile zabbix --profile meshcentral \
      --profile greenmail --profile https down -v \
      --remove-orphans > /dev/null 2>&1 || true
  fi
  if [ -n "${model_started:-}" ]; then
    "$engine" rm -f "$model_container" > /dev/null 2>&1 || true
  fi
  if [ -n "${proxy_started:-}" ]; then
    if [ "$status" -ne 0 ]; then
      echo "---- the test's own nginx ----"
      "$engine" logs --tail=50 "$proxy" || true
    fi
    "$engine" rm -f "$proxy" > /dev/null 2>&1 || true
  fi
  if [ -n "$external_started" ]; then
    if [ "$status" -ne 0 ]; then
      echo "---- the test's own PostgreSQL ----"
      "$engine" logs --tail=50 "$external_db" || true
    fi
    "$engine" rm -f -v "$external_db" > /dev/null 2>&1 || true
    "$engine" network rm "$external_network" > /dev/null 2>&1 || true
  fi
  rm -rf "$work"
  exit "$status"
}
trap finish EXIT

# A password made for this run, letters and digits only.
password() {
  od -An -N16 -tx1 /dev/urandom | tr -d ' \n'
}

# Sets KEY to VALUE in the test's settings: on the line of .env.example that sets it, or that
# shows it commented out; the test fails when the example has neither, since an install would
# not find the setting there.
setting() {
  local key=$1 value=$2
  grep -qE "^#? ?$key=" "$env_file" || fail ".env.example has no line for $key"
  awk -v key="$key" -v value="$value" '
    !done && $0 ~ "^#? ?" key "=" { print key "=" value; done = 1; next }
    { print }
  ' "$env_file" > "$env_file.new"
  mv "$env_file.new" "$env_file"
}

# Removes the line that sets KEY from the test's settings, as an install that does not set it.
unsetting() {
  grep -v "^$1=" "$env_file" > "$env_file.new" || true
  mv "$env_file.new" "$env_file"
}

# Adds KEY=VALUE to the test's settings, for what an install does not usually set.
extra() {
  echo "$1=$2" >> "$env_file"
}

# Writes VALUE to the install's secret file NAME, as secrets/README.md says, with the mode it
# gives.
secret() {
  printf '%s\n' "$2" > "$secrets/$1"
  chmod 644 "$secrets/$1"
}

# The files of the directory DIRECTORY, separated by spaces, in order.
files_of() {
  find "$1" -mindepth 1 -maxdepth 1 -printf '%f\n' | LC_ALL=C sort | tr '\n' ' ' | sed 's/ $//'
}

# Expects the directory DIRECTORY, which WHAT names, to hold the files EXPECTED and no other.
holds() {
  local directory=$1 what=$2 expected=$3 found
  found=$(files_of "$directory")
  [ "$found" = "$expected" ] || fail "$what holds '$found', not '$expected'"
}

# The secrets an install may go without, as the core and the Assistant name them. Each is a file
# of secrets/ named after it (secrets/imap_url) only when .env names that file, in
# HD_SECRET_IMAP_URL and so on.
optional_secrets="HD_IMAP_URL HD_SMTP_URL HD_OIDC_CLIENT_SECRET HD_PORTAL_OIDC_CLIENT_SECRET"
optional_secrets="$optional_secrets HD_ASSISTANT_API_KEY"

# Names in the test's settings the file of the optional secret VARIABLE, as .env.example shows.
name_secret() {
  local name=${1#HD_}
  setting "HD_SECRET_$name" "./secrets/${name,,}"
}

# Expects the service whose configuration is in FILE to be given VARIABLE=VALUE.
given() {
  local file=$1 variable=$2 value=$3
  grep -qE "^      $variable: $value$" "$work/$file" \
    || fail "${file%.yaml} is not given $variable=$value: $(cat "$work/$file")"
}

# Runs the command that secrets/README.md gives before the first start, and expects it to say
# TEXT.
db_password_command() {
  local text=$1
  hd_compose run --rm -T db-password < /dev/null > "$work/db-password.txt" 2>&1 \
    || fail "db-password failed: $(cat "$work/db-password.txt")"
  grep -qF "$text" "$work/db-password.txt" \
    || fail "db-password did not say '$text': $(cat "$work/db-password.txt")"
}

# Whether the bundled PostgreSQL takes PASSWORD, or without it the password of secrets/db_password
# as its container reads it, over the network, where it asks for one (it trusts its own loopback
# address).
db_takes() {
  # shellcheck disable=SC2016 # expanded inside the container
  hd_compose exec -T db sh -c 'PGPASSWORD=${1:-$(cat /run/secrets/db_password)} psql -h db \
    -U "$POSTGRES_USER" -d "$POSTGRES_DB" -tAc "SELECT 1"' sh "${1:-}" > /dev/null 2>&1
}

# Waits up to a minute for the log of SERVICE to hold TEXT.
expect_log() {
  local service=$1 text=$2
  for _ in $(seq 60); do
    if hd_compose logs --no-color "$service" 2> /dev/null | grep -F "$text" > /dev/null; then
      return 0
    fi
    sleep 1
  done
  fail "the log of $service does not say '$text'"
}

# Runs the health check of the first start in docs/compose.md, the line of its block under "With
# the install's own PostgreSQL" that reads /api/health, as it is there, with `docker compose`
# standing for the test's Compose, and expects it to answer that the database is up: it must
# find the core where .env publishes it (HD_HTTP_PORT), which is not the default port here.
guide_health() {
  local command answer published
  command=$(guide_block "$guide" "### With the install's own PostgreSQL" sh \
    | grep /api/health | sed -n 1p || true)
  [ -n "$command" ] || fail "docs/compose.md has no health check in its first start"
  # The address is the one Compose publishes the core at, not one written out, which another
  # service on the host could answer at.
  grep -qF '://$(docker compose port core 8080)/api/health' <<< "$command" \
    || fail "the health check of docs/compose.md, $command, does not ask Compose for the address"
  rm -f "$work/published.txt"
  # shellcheck disable=SC2329 # the guide's command calls it
  answer=$(
    docker() {
      [ "$1" = compose ] || fail "the test has no stand-in for docker $*"
      shift
      if [ "$*" = "port core 8080" ]; then
        hd_compose "$@" | tr -d '\r' | tee "$work/published.txt"
      else
        hd_compose "$@" | tr -d '\r'
      fi
    }
    eval "$command" 2> "$work/guide-health.txt"
  ) || fail "the health check of docs/compose.md, $command, failed: $(cat "$work/guide-health.txt")"
  published=$(cat "$work/published.txt" 2> /dev/null || true)
  [ "$published" = "127.0.0.1:$port" ] \
    || fail "the health check of docs/compose.md was given '$published', not 127.0.0.1:$port"
  grep -qF '"status":"ok"' <<< "$answer" \
    || fail "the health check of docs/compose.md, $command, answered: $answer"
  ok "the health check of docs/compose.md, $command, reached the core at $published" \
    "(HD_HTTP_PORT) and answered $answer"
}

# The Nth block of code (the first by default) of the kind KIND (sh, yaml, sql) in the section of
# the Markdown file FILE under the heading HEADING, which ends at the next heading of its level or
# above, as it is there but for the indentation of its fence (that of a list). Lines of other
# blocks that look like headings, such as comments, are not taken for headings. awk reads to the
# end, past the block, rather than exit: under pipefail, tr would die of SIGPIPE.
guide_block() {
  local file=$1 heading=$2 kind=$3 n=${4:-1}
  tr -d '\r' < "$file" | awk -v heading="$heading" -v kind="$kind" -v n="$n" '
    BEGIN { level = index(heading, " ") - 1 }
    done { next }
    /^ *```/ {
      if (fenced) { fenced = 0; if (mine) done = 1; next }
      fenced = 1
      if (inside && $0 ~ "^ *```" kind "$") {
        block++
        mine = (block == n)
        indent = index($0, "`") - 1
      }
      next
    }
    fenced {
      if (mine) print (substr($0, 1, indent) ~ /^ *$/ ? substr($0, indent + 1) : $0)
      next
    }
    /^#+ / {
      if ($0 == heading) inside = 1
      else if (inside && index($0, " ") - 1 <= level) done = 1
    }
  '
}

# The image of the install's Caddy, which the stand-in model service runs too.
caddy_image=$(sed -n 's|^ *image: \(docker\.io/library/caddy:.*\)$|\1|p' \
  "$compose_dir/compose.yaml")

# Starts the stand-in for a model service on the host, such as Ollama, listening on ADDRESS of
# the host's network at the port model_port, in place of the one before, and waits for it to
# listen. It answers every request with a line of its own.
model_service() {
  "$engine" rm -f "$model_container" > /dev/null 2>&1 || true
  model_started=yes
  [ -n "$caddy_image" ] || fail "the install's compose.yaml names no image of Caddy"
  "$engine" run -d --name "$model_container" --network host "$caddy_image" \
    caddy respond --listen "$1:$model_port" "the test's model service" > /dev/null
  for _ in $(seq 30); do
    if "$engine" exec "$model_container" wget -qO- "http://127.0.0.1:$model_port/" 2> /dev/null \
      | grep -F "the test's model service" > /dev/null; then
      return 0
    fi
    sleep 1
  done
  fail "the stand-in model service does not listen on $1:$model_port"
}

# What the Assistant's container gets from the model service at the host's name of the guide,
# host.docker.internal, at the port model_port: the answer, or the error.
model_from_assistant() {
  hd_compose exec -T assistant timeout 20 bash -c \
    "exec 3<>/dev/tcp/host.docker.internal/$model_port && printf 'GET / HTTP/1.0\r\n\r\n' >&3 \
      && cat <&3" 2>&1 | tr -d '\r' || true
}

# The settings both modes share, from the shipped example.
settings() {
  cp "$install/.env.example" "$env_file"
  if [ -n "$version_from_env" ]; then
    setting HD_VERSION "$version"
  fi
  setting HD_PUBLIC_URL "http://127.0.0.1:$port"
  setting HD_HTTP_PORT "$port"
  setting HD_SUBNET "$subnet"
}

# The service NAME of the configuration that `compose config` prints on standard input, with its
# lines as printed, or nothing when there is no such service.
service() {
  awk -v name="$1" '
    /^[^ ]/ { services = ($0 == "services:"); inside = 0; next }
    services && /^  [^ ]/ { inside = ($0 == "  " name ":") }
    inside { print }
  '
}

# Reads /api/health from the core's published port, and expects it to answer that the database
# is up: the core runs a query for it, with the password.
health() {
  local status=""
  for _ in $(seq 120); do
    if status=$(curl -sS -o "$work/health.json" -w '%{http_code}' \
      "http://127.0.0.1:$port/api/health" 2> "$work/curl.txt") && [ "$status" = 200 ]; then
      break
    fi
    sleep 1
  done
  [ "$status" = 200 ] || fail "/api/health answered '$status': $(cat "$work/curl.txt")"
  grep -qF '"status":"ok"' "$work/health.json" \
    || fail "/api/health did not say ok: $(cat "$work/health.json")"
  ok "/api/health answered 200 $(cat "$work/health.json")"
}

# Expects none of the secret VALUES given as arguments in what Compose and the engine show of the
# install: its configuration (`compose config`) and everything `inspect` says of each of its
# containers, their environment included. A value found is named by its position, not printed.
no_secret_shown() {
  hd_compose config > "$work/shown.txt"
  local containers
  containers=$(hd_compose ps -aq)
  [ -n "$containers" ] || fail "the install has no container to inspect"
  local id
  for id in $containers; do
    "$engine" inspect "$id" >> "$work/shown.txt"
  done
  local count index=0 value
  count=$(echo "$containers" | wc -w)
  for value in "$@"; do
    index=$((index + 1))
    [ -n "$value" ] || fail "secret $index is empty: the check would find nothing"
    if grep -qF -- "$value" "$work/shown.txt"; then
      fail "secret $index of $# is shown by compose config or by inspect"
    fi
  done
  ok "no secret's value is shown by compose config or by inspect (secrets: $#, containers: $count)"
}

# The certificates the test makes for itself: an authority of its own, and a certificate it signs
# for each host name, in $work/tls.
tls="$work/tls"

# Makes the authority NAME, with the CN SUBJECT, once: $tls/NAME.pem. Without them, the test's
# authority, which signs the certificates below.
authority() {
  local name=${1:-authority} subject=${2:-The test authority of the help desk}
  [ -f "$tls/$name.pem" ] && return 0
  mkdir -p "$tls"
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 1 \
    -subj "/CN=$subject" \
    -addext basicConstraints=critical,CA:TRUE -addext keyUsage=critical,keyCertSign \
    -keyout "$tls/$name.key" -out "$tls/$name.pem" 2> "$tls/openssl.txt" \
    || fail "openssl made no $name: $(cat "$tls/openssl.txt")"
}

# Makes a certificate for the host NAME, signed by the authority: $tls/NAME.pem and NAME.key.
certificate() {
  local name=$1
  authority
  printf '%s\n' "subjectAltName=DNS:$name" "basicConstraints=CA:FALSE" \
    "keyUsage=critical,digitalSignature" "extendedKeyUsage=serverAuth" > "$tls/$name.ext"
  openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -subj "/CN=$name" \
    -keyout "$tls/$name.key" -out "$tls/$name.csr" 2> "$tls/openssl.txt" \
    || fail "openssl made no key for $name: $(cat "$tls/openssl.txt")"
  openssl x509 -req -in "$tls/$name.csr" -CA "$tls/authority.pem" -CAkey "$tls/authority.key" \
    -CAcreateserial -days 1 -extfile "$tls/$name.ext" -out "$tls/$name.pem" \
    2> "$tls/openssl.txt" || fail "openssl made no certificate for $name: $(cat "$tls/openssl.txt")"
}

# Writes the Zabbix add-on's zabbix.toml beside compose.yaml from zabbix.example.toml, as
# secrets/README.md says, with a Zabbix that does not exist, so that no Zabbix is needed.
zabbix_settings() {
  grep -qx 'url = "https://zabbix.example.com"' "$install/zabbix.example.toml" \
    || fail "zabbix.example.toml names no Zabbix at https://zabbix.example.com"
  sed 's|^url = "https://zabbix.example.com"$|url = "http://zabbix.invalid"|' \
    "$install/zabbix.example.toml" > "$install/zabbix.toml"
  chmod 644 "$install/zabbix.toml"
  setting HD_ZABBIX_PORT "$zabbix_port"
}

# Writes the MeshCentral add-on's meshcentral.toml beside compose.yaml from
# meshcentral.example.toml, as secrets/README.md says, with a MeshCentral that does not exist, so
# that no MeshCentral is needed. It names no CA file, which compose.yaml gives the add-on in
# HD_MESHCENTRAL_CA_FILE when .env names one.
meshcentral_settings() {
  grep -qx 'url = "https://meshcentral.example.com/"' "$install/meshcentral.example.toml" \
    || fail "meshcentral.example.toml names no MeshCentral at https://meshcentral.example.com/"
  ! grep -qE '^[[:space:]]*ca_file' "$install/meshcentral.example.toml" \
    || fail "meshcentral.example.toml names a CA file, which HD_MESHCENTRAL_CA_FILE would also name"
  sed -e 's|^url = "https://meshcentral.example.com/"$|url = "https://meshcentral.invalid/"|' \
    "$install/meshcentral.example.toml" > "$install/meshcentral.toml"
  chmod 644 "$install/meshcentral.toml"
}

# Posts an empty event to the Zabbix add-on's webhook at URL with the curl command given after
# it, and leaves in $answer the status and the body it answered, such as `401 the webhook's
# secret is wrong`. The add-on takes a few seconds to listen once started.
webhook() {
  local url=$1 status=""
  shift
  for _ in $(seq 30); do
    if status=$("$@" -o "$work/webhook.txt" -w '%{http_code}' -X POST \
      -H 'Content-Type: application/json' -d '{}' "$url" 2> "$work/curl.txt") \
      && [ "$status" != 000 ] && [ "$status" != 502 ]; then
      break
    fi
    sleep 1
  done
  answer="$status $(cat "$work/webhook.txt" 2> /dev/null)"
}

# Adds the profile of the add-on SERVICE to the test's profiles before its files are written,
# which docs/compose.md says not to do, and expects `up -d` to fail on one of them, a path that
# the extended regular expression FILE matches, without creating a container for the add-on and
# with the core still the container CORE. The profiles are then as they were.
refused_before_its_files() {
  local service=$1 file=$2 core=$3 profiles refusal
  profiles=$(sed -n 's/^COMPOSE_PROFILES=//p' "$env_file")
  setting COMPOSE_PROFILES "$profiles,$service"
  if hd_compose up -d > "$work/refused.txt" 2>&1; then
    fail "up -d started $service before its files were written: $(cat "$work/refused.txt")"
  fi
  refusal=$(grep -E "$file" "$work/refused.txt" | tail -n 1 | tr -d '\r')
  [ -n "$refusal" ] \
    || fail "up -d failed for $service, not on a file of its own: $(cat "$work/refused.txt")"
  [ -z "$(hd_compose ps -aq "$service")" ] \
    || fail "up -d created a container for $service before its files were written"
  [ "$(hd_compose ps -q core)" = "$core" ] \
    || fail "up -d with the profile $service before its files recreated the core"
  setting COMPOSE_PROFILES "$profiles"
  health
  ok "the profile $service added before its files: up -d fails on a missing file, with no" \
    "container for $service, the core running as it was: $refusal"
}

# The image that the container of the service SERVICE runs.
image_of() {
  hd_compose ps --format '{{.Image}}' "$1" | tr -d '\r'
}

# Expects the service SERVICE to be running.
expect_running() {
  [ -n "$(hd_compose ps -q "$1")" ] || fail "$1 is not running: $(hd_compose ps -a)"
}

# The commands of docs/compose.md that register the add-on NAME (assistant, zabbix or
# meshcentral) and write the files of its token and event secret: the block under its heading
# (scripts/addon-headings.sh).
registration_block() {
  local heading
  heading=$(addon_heading "$1") || fail "the test does not know the add-on $1"
  guide_block "$guide" "#### $heading" sh
}

# Runs the commands BLOCK of docs/compose.md from the install's directory, as they are there, with
# `docker compose` standing for the test's Compose, and writes what they print to the file OUTPUT.
# They run without -e, as in a reader's terminal, where a command that fails does not stop the
# ones after it.
run_guide_commands() {
  local block=$1 output=$2
  # shellcheck disable=SC2329 # the guide's commands call it
  (
    cd "$install"
    docker() {
      if [ "$1" != compose ]; then
        echo "the test has no stand-in for docker $*" >&2
        return 1
      fi
      shift
      hd_compose "$@"
    }
    set +e
    eval "$block"
  ) > "$output" 2>&1
}

# Registers the add-on NAME (assistant, zabbix or meshcentral) on the running core with the
# commands of docs/compose.md, which write the files of the token and event secret that
# registering it printed, and writes its other files as secrets/README.md says: its other
# secrets, its settings in .env and its configuration beside compose.yaml, made from the install's
# own example, with a Zabbix or a MeshCentral that does not exist. Its profile is left to the
# caller.
register_addon() {
  local name=$1 block token event_secret
  block=$(registration_block "$name")
  grep -qF "hd addon add $name " <<< "$block" \
    || fail "docs/compose.md has no commands that register $name under its heading"
  # What the commands did decides, not the status of the last of them.
  run_guide_commands "$block" "$work/addon.txt" || true
  [ ! -e "$secrets/addon.txt" ] \
    || fail "the registration of $name in docs/compose.md left secrets/addon.txt behind"
  token=$(cat "$secrets/${name}_token" 2> /dev/null || true)
  event_secret=$(cat "$secrets/${name}_event_secret" 2> /dev/null || true)
  [ -n "$token" ] && [ -n "$event_secret" ] \
    || fail "the registration of $name in docs/compose.md wrote no token and event secret:" \
      "$(cat "$work/addon.txt")"
  # The mode that Permissions in secrets/README.md gives every file, whatever the test's umask.
  chmod 644 "$secrets/${name}_token" "$secrets/${name}_event_secret"
  case $name in
    assistant)
      # A model service on the Assistant's own machine, which takes a key when one is given: the
      # test sends it nothing.
      secret assistant_api_key "$(password)"
      name_secret HD_ASSISTANT_API_KEY
      setting HD_ASSISTANT_MODEL_PROVIDER ollama
      setting HD_ASSISTANT_MODEL test-model
      ;;
    zabbix)
      secret zabbix_api_token "$(password)"
      secret zabbix_webhook_secret "$(password)"
      zabbix_settings
      ;;
    meshcentral)
      # A login token as MeshCentral prints one, made up.
      secret meshcentral_login_token_user "~t:$(password)"
      secret meshcentral_login_token_password "$(password)"
      # The add-on stops at startup on a CA file that holds no certificate: it starts only with
      # this one in the file .env names, which compose.yaml gives it in HD_MESHCENTRAL_CA_FILE.
      authority meshcentral-root "The test MeshCentral's root"
      secret meshcentral_ca "$(cat "$tls/meshcentral-root.pem")"
      meshcentral_settings
      setting HD_MESHCENTRAL_CA ./secrets/meshcentral_ca
      ;;
  esac
}

# Expects the add-on NAME, started after register_addon, to run the image of the version
# IMAGE_VERSION, and its log to say that the core took its token and that it runs.
expect_addon_running() {
  local name=$1 image_version=$2
  case $name in
    assistant)
      expect_log assistant "connected to the core"
      ;;
    zabbix)
      # Its round asks the core who it is before it asks Zabbix: Zabbix's address in the round's
      # error says the core took its token.
      expect_log zabbix "calling hostgroup.get on http://zabbix.invalid/api_jsonrpc.php"
      expect_log zabbix "answering the core's reads of live details"
      expect_log zabbix "receiving Zabbix's alerts through its webhook"
      ;;
    meshcentral)
      # Its round asks the core who it is, and reads the customers, before it asks MeshCentral:
      # MeshCentral's address in the round's error says the core took its token. The session
      # that keeps the devices' live state connects without the core, and its error says
      # otherwise.
      expect_log meshcentral "reading MeshCentral's device groups: connecting to MeshCentral at wss://meshcentral.invalid/control.ashx"
      expect_log meshcentral "answering the core's reads of their live details"
      ;;
  esac
  expect_running "$name"
  [ "$(image_of "$name")" = "ghcr.io/manustars/hd-$name:$image_version" ] \
    || fail "$name runs $(image_of "$name"), not hd-$name:$image_version"
}

# ---------------------------------------------------------------------------------------------
step "Tools"
"${compose_command[@]}" version
curl --version | sed -n 1p
for image in hd-core hd-assistant hd-zabbix hd-meshcentral; do
  "$engine" image inspect "ghcr.io/manustars/$image:$version" > /dev/null \
    || fail "the engine holds no ghcr.io/manustars/$image:$version: build it first (see the usage)"
  ok "the engine holds ghcr.io/manustars/$image:$version"
done
# The release step 13 upgrades from: the latest, which GitHub's page of the latest release leads
# to, unless OLD_VERSION names another. Pre-releases are never the latest.
if [ -z "$old_version" ]; then
  old_version=$(curl -fsSI --retry 3 --retry-all-errors "$repository/releases/latest" \
    | tr -d '\r' | sed -n 's|^[Ll]ocation: .*/releases/tag/v||p')
  [ -n "$old_version" ] || fail "$repository/releases/latest leads to no release's tag"
fi
[ "$old_version" != "$version" ] || fail "the release to upgrade from is $version itself"
ok "step 13 upgrades from the release $old_version"

# ---------------------------------------------------------------------------------------------
step "1. The configuration, every profile on"
holds "$compose_dir/secrets" "the shipped secrets/" ".gitignore README.md"
ok "secrets/ ships with its README and .gitignore alone"
cp -R "$compose_dir/." "$install"
chmod 700 "$secrets"
# The repository's compose.yaml reads the images' version from .env (HD_VERSION), which the
# test then sets; a release's archive names its own and reads none, so the test sets none.
version_from_env=
if grep -q HD_VERSION "$install/compose.yaml"; then
  version_from_env=yes
fi
settings
setting COMPOSE_PROFILES db,greenmail,assistant,zabbix,meshcentral,https
for variable in $optional_secrets; do
  name_secret "$variable"
done
setting HD_DATABASE_CA ./secrets/database_ca
setting HD_MAIL_CA ./secrets/mail_ca
setting HD_MESHCENTRAL_CA ./secrets/meshcentral_ca
# The secrets as variables, as .env set them before they were files: none may be passed on.
secret_variables="HD_DATABASE_URL HD_DATABASE_PASSWORD $optional_secrets HD_ASSISTANT_TOKEN"
secret_variables="$secret_variables HD_ASSISTANT_EVENT_SECRET HD_ZABBIX_TOKEN"
secret_variables="$secret_variables HD_ZABBIX_EVENT_SECRET HD_ZABBIX_API_TOKEN POSTGRES_PASSWORD"
secret_variables="$secret_variables HD_MESHCENTRAL_TOKEN HD_MESHCENTRAL_EVENT_SECRET"
secret_variables="$secret_variables HD_MESHCENTRAL_LOGIN_TOKEN_USER"
secret_variables="$secret_variables HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD"
for variable in $secret_variables; do
  extra "$variable" "$(password)"
done
hd_compose config > "$work/config.yaml"
service db < "$work/config.yaml" > "$work/db.yaml"
service core < "$work/config.yaml" > "$work/core.yaml"
service assistant < "$work/config.yaml" > "$work/assistant.yaml"
service zabbix < "$work/config.yaml" > "$work/zabbix.yaml"
service meshcentral < "$work/config.yaml" > "$work/meshcentral.yaml"
service dumps-schedule < "$work/config.yaml" > "$work/dumps-schedule.yaml"
[ -s "$work/db.yaml" ] || fail "the configuration has no service db: $(cat "$work/config.yaml")"
[ -s "$work/core.yaml" ] || fail "the configuration has no service core: $(cat "$work/config.yaml")"
[ -s "$work/assistant.yaml" ] \
  || fail "the configuration has no service assistant: $(cat "$work/config.yaml")"
[ -s "$work/zabbix.yaml" ] \
  || fail "the configuration has no service zabbix: $(cat "$work/config.yaml")"
[ -s "$work/meshcentral.yaml" ] \
  || fail "the configuration has no service meshcentral: $(cat "$work/config.yaml")"
[ -s "$work/dumps-schedule.yaml" ] \
  || fail "the configuration has no service dumps-schedule: $(cat "$work/config.yaml")"
for image in core assistant zabbix meshcentral; do
  grep -qxF "    image: ghcr.io/manustars/hd-$image:$version" "$work/$image.yaml" \
    || fail "the install runs $(sed -n 's/^    image: //p' "$work/$image.yaml")," \
      "not hd-$image:$version"
done
if [ -n "$version_from_env" ]; then
  ok "the install runs the images of $version, which HD_VERSION names"
else
  ok "the install runs the images of $version, which its compose.yaml names without HD_VERSION"
fi
# The same reading finds the core's port, so that finding none for the database means something.
grep -qE "^ +published: \"?$port\"?$" "$work/core.yaml" \
  || fail "the core is not published on the port $port: $(cat "$work/core.yaml")"
if grep -qE '^    (ports|network_mode):' "$work/db.yaml"; then
  fail "the bundled PostgreSQL is reachable from the host: $(cat "$work/db.yaml")"
fi
ok "the bundled PostgreSQL publishes no port on the host, and the core publishes $port"
# Only the core reads it, inside the install: it has no webhook to publish.
if grep -qE '^    (ports|network_mode):' "$work/meshcentral.yaml"; then
  fail "the MeshCentral add-on is reachable from the host: $(cat "$work/meshcentral.yaml")"
fi
ok "the MeshCentral add-on publishes no port on the host"
grep -A 2 -E '^      db:$' "$work/core.yaml" \
  | grep -E '^        condition: service_healthy$' > /dev/null \
  || fail "the core does not wait for the bundled PostgreSQL to be healthy: $(cat "$work/core.yaml")"
ok "the core waits for the bundled PostgreSQL to be healthy"

given core.yaml HD_DATABASE_PASSWORD_FILE /run/secrets/db_password
given core.yaml HD_IMAP_URL_FILE /run/secrets/imap_url
given core.yaml HD_SMTP_URL_FILE /run/secrets/smtp_url
given core.yaml HD_OIDC_CLIENT_SECRET_FILE /run/secrets/oidc_client_secret
given core.yaml HD_PORTAL_OIDC_CLIENT_SECRET_FILE /run/secrets/portal_oidc_client_secret
given db.yaml POSTGRES_PASSWORD_FILE /run/secrets/db_password
given assistant.yaml HD_ASSISTANT_TOKEN_FILE /run/secrets/assistant_token
given assistant.yaml HD_ASSISTANT_EVENT_SECRET_FILE /run/secrets/assistant_event_secret
given assistant.yaml HD_ASSISTANT_API_KEY_FILE /run/secrets/assistant_api_key
given zabbix.yaml HD_ZABBIX_TOKEN_FILE /run/secrets/zabbix_token
given zabbix.yaml HD_ZABBIX_EVENT_SECRET_FILE /run/secrets/zabbix_event_secret
given zabbix.yaml HD_ZABBIX_API_TOKEN_FILE /run/secrets/zabbix_api_token
given zabbix.yaml HD_ZABBIX_CONFIG /etc/hd/zabbix.toml
given meshcentral.yaml HD_MESHCENTRAL_TOKEN_FILE /run/secrets/meshcentral_token
given meshcentral.yaml HD_MESHCENTRAL_EVENT_SECRET_FILE /run/secrets/meshcentral_event_secret
given meshcentral.yaml HD_MESHCENTRAL_LOGIN_TOKEN_USER_FILE \
  /run/secrets/meshcentral_login_token_user
given meshcentral.yaml HD_MESHCENTRAL_LOGIN_TOKEN_PASSWORD_FILE \
  /run/secrets/meshcentral_login_token_password
given meshcentral.yaml HD_MESHCENTRAL_CONFIG /etc/hd/meshcentral.toml
ok "every secret is given to its services as a file, through its _FILE variable"
given core.yaml HD_DATABASE_CA_FILE /run/secrets/database_ca
given core.yaml HD_MAIL_CA_FILE /run/secrets/mail_ca
given dumps-schedule.yaml HD_DATABASE_CA_FILE /run/secrets/database_ca
given meshcentral.yaml HD_MESHCENTRAL_CA_FILE /run/secrets/meshcentral_ca
ok "the authorities' certificates that .env names are given to the core, the dumps and the" \
  "MeshCentral add-on as files"
for variable in $secret_variables; do
  if grep -qE "^      $variable:" "$work/config.yaml"; then
    fail "a service is given $variable as a variable"
  fi
done
ok "no secret is given as a variable, even one that .env sets"

# Without the optional secrets named in .env, no service is told of them.
settings
setting COMPOSE_PROFILES db,greenmail,assistant,zabbix,meshcentral,https
hd_compose config > "$work/config.yaml"
if grep -E "^      (${optional_secrets// /|})_FILE:" "$work/config.yaml"; then
  fail "an optional secret that .env does not name is given"
fi
ok "an optional secret that .env does not name is given to no service"
if grep -E "^      HD_(DATABASE|MAIL|MESHCENTRAL)_CA_FILE:" "$work/config.yaml"; then
  fail "an authority's certificate that .env does not name is given"
fi
ok "without an authority's certificate named in .env, no service is given one"

# ---------------------------------------------------------------------------------------------
step "2. Start with the profile db and no password in .env: one is written to secrets/"
settings
if grep -iE '^[^#]*password' "$env_file"; then
  fail ".env sets a password"
fi
# The first start, as docs/compose.md gives it: the profiles of .env.example, which hold no
# add-on's, and no add-on's file, which only registering it on the running core can give.
grep -qx 'COMPOSE_PROFILES=db' "$env_file" \
  || fail ".env.example does not ship COMPOSE_PROFILES=db: $(grep COMPOSE_PROFILES "$env_file")"
holds "$secrets" "secrets/" ".gitignore README.md"
for config in zabbix.toml meshcentral.toml; do
  [ ! -e "$install/$config" ] || fail "the shipped Compose directory holds $config"
done
db_password_command "secrets/db_password written"
[ -f "$secrets/db_password" ] && [ ! -L "$secrets/db_password" ] \
  || fail "secrets/db_password is not a regular file: $(ls -la "$secrets")"
db_password=$(cat "$secrets/db_password")
[ "${#db_password}" -ge 32 ] || fail "the password written is ${#db_password} characters long"
# Readable inside the containers, whose users are not the host's, and belonging to the user that
# runs Compose, as the directory does.
[ "$(stat -c %a "$secrets/db_password")" = 644 ] \
  || fail "secrets/db_password has the mode $(stat -c %a "$secrets/db_password"), not 644"
ids=$(stat -c %u:%g "$secrets/db_password")
[ "$ids" = "$(stat -c %u:%g "$secrets")" ] \
  || fail "secrets/db_password belongs to $ids, not to the user and group of the directory"
ok "secrets/db_password written: ${#db_password} characters, mode 644, the directory's user's"
hd_compose up -d
health
guide_health
holds "$secrets" "the started install's secrets/" ".gitignore README.md db_password"
ok "first start with COMPOSE_PROFILES=db as shipped: secrets/db_password the only secret, and" \
  "no zabbix.toml or meshcentral.toml"
db_takes || fail "the bundled PostgreSQL refuses the password of secrets/db_password"
if db_takes not-the-password; then
  fail "the bundled PostgreSQL takes a password other than that of secrets/db_password"
fi
ok "the bundled PostgreSQL takes the password of secrets/db_password, and refuses another"
hd_compose down
hd_compose up -d
health
[ "$(cat "$secrets/db_password")" = "$db_password" ] \
  || fail "secrets/db_password changed across down and up -d"
ok "after down and up -d the core reaches the database, secrets/db_password unchanged"
db_password_command "secrets/db_password is there: kept"
[ "$(cat "$secrets/db_password")" = "$db_password" ] \
  || fail "running db-password again changed secrets/db_password"
ok "running db-password again keeps secrets/db_password"

# ---------------------------------------------------------------------------------------------
step "3. Add the profiles greenmail, assistant, zabbix and meshcentral beside db, their secrets in files"
imap_url="imap://helpdesk:helpdesk@127.0.0.1:3143/INBOX"
smtp_url="smtp://127.0.0.1:3025"
secret imap_url "$imap_url"
secret smtp_url "$smtp_url"
setting COMPOSE_PROFILES db,greenmail
name_secret HD_IMAP_URL
name_secret HD_SMTP_URL
setting HD_MAIL_FROM helpdesk@helpdesk.test
setting HD_GREENMAIL_SMTP_PORT "$smtp_port"
setting HD_GREENMAIL_IMAP_PORT "$imap_port"
# Not settings of an install: the messages already in the mailbox are read too, every two
# seconds, so that the test's message is read whenever it arrives.
extra HD_IMAP_IMPORT_EXISTING true
extra HD_IMAP_POLL_SECONDS 2
hd_compose up -d
health
cat > "$work/message.eml" <<'MAIL'
From: Ada Lindqvist <ada@customer.example.com>
To: helpdesk@helpdesk.test
Subject: The printer on the second floor jams

It has jammed since this morning.
MAIL
# GreenMail takes a few seconds to listen once started.
sent=""
for _ in $(seq 60); do
  if curl -sS "smtp://127.0.0.1:$smtp_port" --mail-from ada@customer.example.com \
    --mail-rcpt helpdesk@helpdesk.test -T "$work/message.eml" 2> "$work/curl.txt"; then
    sent=yes
    break
  fi
  sleep 1
done
[ -n "$sent" ] || fail "the test mail server took no message: $(cat "$work/curl.txt")"
expect_log core "read new mail"
ok "a message sent to the test mail server's port reached the core"

core_before=$(hd_compose ps -q core)
refused_before_its_files assistant '/secrets/assistant_(token|event_secret)' "$core_before"

# Once the core answers, so that the Assistant's first question to it is answered: the
# Assistant asks again only minutes later.
register_addon assistant
ok "the Assistant is registered on the core"
# Run again, as a reader may, the registration is refused and leaves the files it wrote, the only
# copy of the token and event secret.
cp "$secrets/assistant_token" "$work/assistant_token"
cp "$secrets/assistant_event_secret" "$work/assistant_event_secret"
run_guide_commands "$(registration_block assistant)" "$work/again.txt" || true
grep -qF "there is already an add-on called assistant" "$work/again.txt" \
  || fail "the registration of docs/compose.md run again was not refused: $(cat "$work/again.txt")"
if ! cmp -s "$secrets/assistant_token" "$work/assistant_token" \
  || ! cmp -s "$secrets/assistant_event_secret" "$work/assistant_event_secret"; then
  fail "the registration of docs/compose.md run again changed the files of the token and" \
    "event secret"
fi
[ ! -e "$secrets/addon.txt" ] || fail "the registration run again left secrets/addon.txt behind"
ok "the registration of docs/compose.md run again is refused (there is already an add-on called" \
  "assistant), and leaves the files of the token and event secret as they were"
# Its model service on the host, as "A model on the host" in docs/compose.md has it: the guide's
# compose.override.yaml beside compose.yaml, and the host's name in the model's URL. The
# stand-in listens on the host's loopback address first, as Ollama does unless told otherwise.
guide_block "$guide" "### A model on the host" yaml > "$install/compose.override.yaml"
grep -qF "host.docker.internal:host-gateway" "$install/compose.override.yaml" \
  || fail "A model on the host in docs/compose.md gives no compose.override.yaml naming the host"
setting HD_ASSISTANT_MODEL_URL "http://host.docker.internal:$model_port"
model_service 127.0.0.1
setting COMPOSE_PROFILES db,greenmail,assistant
hd_compose up -d
[ "$(hd_compose ps -q core)" = "$core_before" ] \
  || fail "adding the Assistant's settings recreated the core"
expect_addon_running assistant "$version"
ok "the Assistant reached the core with its token, and the core kept running"
# Where host.docker.internal is an address of the host's own, such as the gateway of a bridge
# (Docker, rootful Podman), a service on the host's loopback address alone is not reached, which
# is why the guide has Ollama listen beyond it. An engine may instead pass connections to that
# name on to the host's loopback address (rootless Podman with pasta): it is then reached, and the
# guide asks for more than that engine needs.
on_loopback=$(model_from_assistant)
if grep -qF "the test's model service" <<< "$on_loopback"; then
  ok "skipped: this engine passes host.docker.internal on to the host's loopback address, so a" \
    "model service listening there alone is reached too"
else
  ok "the Assistant does not reach a model service on the host's loopback address alone:" \
    "$(grep -m 1 -oE 'Connection refused|timed out|No route to host' <<< "$on_loopback" \
      || echo "no answer")"
fi
model_service 0.0.0.0
beyond_loopback=$(model_from_assistant)
grep -qF "the test's model service" <<< "$beyond_loopback" \
  || fail "the Assistant does not reach the model service on the host: $beyond_loopback"
ok "the Assistant reaches a model service on the host at host.docker.internal, with the guide's" \
  "compose.override.yaml, once it listens beyond the host's loopback address"

refused_before_its_files zabbix '/(secrets/zabbix_[a-z_]+|zabbix\.toml)' "$core_before"

# The Zabbix add-on, with a Zabbix that does not exist: it starts all the same, and tries again
# at each round.
register_addon zabbix
ok "the Zabbix add-on is registered on the core"
setting COMPOSE_PROFILES db,greenmail,assistant,zabbix
hd_compose up -d
[ "$(hd_compose ps -q core)" = "$core_before" ] \
  || fail "adding the Zabbix add-on recreated the core"
expect_addon_running zabbix "$version"
ok "the Zabbix add-on reached the core with its token, and runs without Zabbix"
webhook_secret=$(cat "$secrets/zabbix_webhook_secret")
webhook "http://127.0.0.1:$zabbix_port/webhook" curl -sS
[ "$answer" = "401 the webhook's secret is wrong" ] \
  || fail "the webhook without its secret answered '$answer'"
webhook "http://127.0.0.1:$zabbix_port/webhook" curl -sS -H "Authorization: Bearer $webhook_secret"
[ "${answer%% *}" = 400 ] \
  || fail "the webhook with the secret of secrets/zabbix_webhook_secret answered '$answer'"
ok "the Zabbix add-on's webhook answers on the port published on the host: without its secret" \
  "refused, with that of secrets/zabbix_webhook_secret taken (an empty event: $answer)"

refused_before_its_files meshcentral '/(secrets/meshcentral_[a-z_]+|meshcentral\.toml)' \
  "$core_before"

# The MeshCentral add-on, with MeshCentral's root certificate in the file .env names, and a
# MeshCentral that does not exist: it starts all the same, and tries again.
register_addon meshcentral
ok "the MeshCentral add-on is registered on the core"
setting COMPOSE_PROFILES db,greenmail,assistant,zabbix,meshcentral
hd_compose up -d
[ "$(hd_compose ps -q core)" = "$core_before" ] \
  || fail "adding the MeshCentral add-on recreated the core"
expect_addon_running meshcentral "$version"
ok "the MeshCentral add-on reached the core with its token, trusts the CA file .env names," \
  "and runs without MeshCentral"
# From the core's own network, at the URL the add-on is registered with: a read the core did not
# sign is refused, by the add-on itself.
"$engine" run --rm --network "container:$(hd_compose ps -q core)" \
  docker.io/library/busybox:1.37.0 wget -q -O /dev/null http://meshcentral:8092/assets/unsigned \
  > "$work/wget.txt" 2>&1 || true
grep -qF '401 Unauthorized' "$work/wget.txt" \
  || fail "an unsigned read of http://meshcentral:8092 from the core's network got: $(cat "$work/wget.txt")"
expect_log meshcentral "refused a read of live details"
ok "the core's network reaches the MeshCentral add-on at http://meshcentral:8092, which refuses" \
  "a read the core did not sign"
addon_secrets=()
for name in assistant_token assistant_event_secret assistant_api_key zabbix_token \
  zabbix_event_secret zabbix_api_token zabbix_webhook_secret meshcentral_token \
  meshcentral_event_secret meshcentral_login_token_user meshcentral_login_token_password; do
  addon_secrets+=("$(cat "$secrets/$name")")
done
no_secret_shown "$db_password" "$imap_url" "$smtp_url" "${addon_secrets[@]}"
hd_compose down -v
ok "stopped, with its volume removed"

# ---------------------------------------------------------------------------------------------
step "4. Start without the profile db: the core on a PostgreSQL of the test's own"
admin_password=$(password)
owner_password=$(password)
external_started=yes
"$engine" network create "$external_network" > /dev/null
"$engine" run -d --name "$external_db" --network "$external_network" \
  -e POSTGRES_PASSWORD="$admin_password" docker.io/library/postgres:18.7-trixie > /dev/null
for _ in $(seq 60); do
  if "$engine" exec "$external_db" pg_isready -h 127.0.0.1 -U postgres > /dev/null 2>&1; then
    break
  fi
  sleep 1
done
# What the DBA creates, the SQL of docs/external-database.md with the test's password, run by a
# DBA that is not a superuser, a role with CREATEROLE and CREATEDB: a user that is not a
# superuser, owning a database of its own.
external_sql postgres postgres "CREATE ROLE dba LOGIN CREATEROLE CREATEDB" > /dev/null
dba_password="'Lantern@river/72:quiet'"
guide_block "$root/docs/external-database.md" "## What the DBA creates" sql \
  > "$work/create.sql"
grep -qF "PASSWORD $dba_password;" "$work/create.sql" \
  || fail "What the DBA creates in docs/external-database.md has no password $dba_password"
sed "s|$dba_password|'$owner_password'|" "$work/create.sql" | external_sql dba postgres \
  > "$work/create.txt" 2>&1 \
  || fail "the SQL of What the DBA creates failed: $(cat "$work/create.txt")"
ok "the database helpdesk, owned by the user helpdesk, at $external_db, created by a DBA that" \
  "is not a superuser as docs/external-database.md says"

cat > "$work/external.yaml" <<YAML
services:
  core:
    networks: [default, external]
networks:
  external:
    name: $external_network
    external: true
YAML
# A fresh install's secrets/, with the existing database's password alone.
find "$secrets" -mindepth 1 ! -name README.md ! -name .gitignore -delete
secret db_password "$owner_password"
settings
setting COMPOSE_PROFILES ""
setting HD_DATABASE_HOST "$external_db"
setting HD_DATABASE_PORT 5432
setting HD_DATABASE_NAME helpdesk
setting HD_DATABASE_USER helpdesk
# The test's PostgreSQL serves no TLS; a real one is verified (verify-full, the default).
setting HD_DATABASE_SSLMODE disable
hd_compose up -d
started=$("$engine" ps -a --filter "label=com.docker.compose.project=$project" \
  --filter "label=com.docker.compose.service=db" --format '{{.Names}}')
[ -z "$started" ] || fail "the bundled PostgreSQL was started: $started"
ok "the bundled PostgreSQL was not started"
health
migrations=$(external_sql helpdesk helpdesk "SELECT count(*) FROM _sqlx_migrations")
[ "$migrations" -gt 0 ] || fail "the core applied no migration to the test's own PostgreSQL"
ok "the core applied its $migrations migrations to the test's own PostgreSQL, as the user" \
  "whose password is secrets/db_password"
no_secret_shown "$owner_password"
hd_compose down -v
ok "stopped"

# ---------------------------------------------------------------------------------------------
# What steps 5 to 7 share: the dumps, and the core's API.

# The name of a dump, as the dumps give it.
dump_name='hd-[0-9]{8}T[0-9]{6}Z\.dump'

# Takes a dump now, with the command that deploy/compose/dumps.md gives, and prints the name of
# the dump it says it took.
dump_now() {
  hd_compose run --rm -T dumps < /dev/null > "$work/dump.txt" 2>&1 \
    || fail "docker compose run --rm dumps failed: $(cat "$work/dump.txt")"
  local name
  name=$(tr -d '\r' < "$work/dump.txt" | sed -nE "s/^dumped ($dump_name); kept:$/\1/p")
  [ -n "$name" ] || fail "docker compose run --rm dumps named no dump: $(cat "$work/dump.txt")"
  echo "$name"
}

# Runs COMMAND in a container of the dumps, its output on standard output, as
# deploy/compose/dumps.md lists the dumps and copies them off the host.
in_dumps() {
  hd_compose run --rm -T dumps "$@"
}

# The files on the dumps' volume, hidden ones included, separated by spaces, in order.
dumps_on_volume() {
  in_dumps ls -1A /dumps | tr -d '\r' | LC_ALL=C sort | tr '\n' ' ' | sed 's/ $//'
}

# Expects the dump NAME on the volume to be complete, pg_restore reading it to its end, and to
# hold TEXT in its list of contents.
dump_holds() {
  local name=$1 text=$2
  in_dumps pg_restore --file=/dev/null "/dumps/$name" > "$work/read.txt" 2>&1 \
    || fail "pg_restore cannot read $name to its end: $(cat "$work/read.txt")"
  in_dumps pg_restore --list "/dumps/$name" > "$work/list.txt" 2>&1 \
    || fail "pg_restore cannot list $name: $(cat "$work/list.txt")"
  grep -qF -- "$text" "$work/list.txt" \
    || fail "$name does not hold '$text': $(cat "$work/list.txt")"
}

# Expects the service SERVICE to have no container at all, even one that has ended, as the
# engine lists the containers of the project.
expect_no_container() {
  local found
  found=$("$engine" ps -a --filter "label=com.docker.compose.project=$project" \
    --filter "label=com.docker.compose.service=$1" --format '{{.Names}}')
  [ -z "$found" ] || fail "$1 was started: $found"
}

# The schedule's log.
schedule_log() {
  hd_compose logs --no-color dumps-schedule 2> /dev/null | tr -d '\r'
}

# Moves the schedule's dump to the next minute but one by the engine's clock, which may not be
# the test's (a virtual machine's), so that it comes within a minute and a quarter: sets
# HD_DUMPS_TIME, and `up -d` recreates the schedule alone. Expects the schedule to say so, and
# tries again with a later minute when it started too late for today's. Leaves the time in
# dump_time.
schedule_soon() {
  local day
  for _ in 1 2 3; do
    read -r day dump_time < <(hd_compose exec -T dumps-schedule date -u -d '+75 sec' '+%F %H:%M' \
      | tr -d '\r')
    [[ $dump_time =~ ^[0-9]{2}:[0-9]{2}$ ]] || fail "the engine's clock said '$day $dump_time'"
    setting HD_DUMPS_TIME "$dump_time"
    hd_compose up -d > /dev/null 2>&1 || fail "up -d failed: $(hd_compose ps -a)"
    expect_log dumps-schedule "next dump at "
    if schedule_log | grep -F "next dump at ${day}T$dump_time:00Z" > /dev/null; then
      return 0
    fi
  done
  fail "the schedule is not at $dump_time today: $(schedule_log)"
}

# Waits for the schedule to take its dump at dump_time, and prints the dump's name.
scheduled_dump() {
  local name
  for _ in $(seq 150); do
    name=$(schedule_log | sed -nE "s/.*dumped ($dump_name); kept:$/\1/p" | tail -n 1)
    if [ -n "$name" ]; then
      echo "$name"
      return 0
    fi
    sleep 1
  done
  fail "the schedule took no dump at $dump_time: $(schedule_log)"
}

# Signs in to the core's API as EMAIL with PASSWORD and prints the session's token. The cookie
# that carries it is Secure, which curl does not send back over http, so it is read from the
# headers and sent as one.
sign_in() {
  local email=$1 password=$2 status
  status=$(curl -sS -o "$work/answer.json" -D "$work/headers.txt" -w '%{http_code}' \
    -H 'Content-Type: application/json' \
    --data "{\"email\":\"$email\",\"password\":\"$password\"}" \
    "http://127.0.0.1:$port/api/session") || fail "signing in as $email failed"
  [ "$status" = 204 ] || fail "signing in as $email answered $status: $(cat "$work/answer.json")"
  tr -d '\r' < "$work/headers.txt" | sed -n 's/^[Ss]et-[Cc]ookie: hd_session=\([^;]*\).*/\1/p'
}

# Calls the core's API with METHOD on PATH, with the JSON BODY when given, signed in with the
# token TOKEN; the answer is in $work/answer.json. Expects the status EXPECTED.
api() {
  local token=$1 method=$2 path=$3 expected=$4 body=${5:-} status
  local arguments=(-sS -o "$work/answer.json" -w '%{http_code}' -X "$method"
    -H "Cookie: hd_session=$token")
  if [ -n "$body" ]; then
    arguments+=(-H 'Content-Type: application/json' --data "$body")
  fi
  status=$(curl "${arguments[@]}" "http://127.0.0.1:$port$path") || fail "$method $path failed"
  [ "$status" = "$expected" ] \
    || fail "$method $path answered $status, not $expected: $(cat "$work/answer.json")"
}

# Expects the agent of step 5 to sign in with the password of then, and to read the customer
# added then back through the API.
customer_reads_back() {
  local session
  session=$(sign_in ada.agent@example.com "$agent_password")
  [ -n "$session" ] || fail "signing in set no session cookie: $(cat "$work/headers.txt")"
  api "$session" GET "/api/customers/$customer" 200
  grep -qF '"name":"Brightfield Lighting"' "$work/answer.json" \
    || fail "the customer reads back as $(cat "$work/answer.json")"
}

# The services that have containers, separated by spaces, in order.
services_started() {
  hd_compose ps -a --format '{{.Service}}' | tr -d '\r' | LC_ALL=C sort | tr '\n' ' ' \
    | sed 's/ $//'
}

# A fresh install's secrets/, with nothing but what it ships.
fresh_secrets() {
  find "$secrets" -mindepth 1 ! -name README.md ! -name .gitignore -delete
}

# The Zabbix add-on's secrets, for an add-on the core does not know: it starts, and answers on
# its webhook, all the same. Steps 9 and 10 test only the proxies' route to the webhook, so they
# skip the registration that docs/compose.md has; the files still come before the profile.
zabbix_secrets_unregistered() {
  local name
  for name in zabbix_token zabbix_event_secret zabbix_api_token zabbix_webhook_secret; do
    secret "$name" "$(password)"
  done
}

# ---------------------------------------------------------------------------------------------
step "5. The dumps with the profile db: on a schedule, and one now with run --rm dumps"
rm -f "$work/external.yaml"
fresh_secrets
settings
setting HD_DUMPS_KEEP 2
db_password_command "secrets/db_password written"
db_password=$(cat "$secrets/db_password")
hd_compose up -d
health
expect_running dumps-schedule
expect_no_container dumps
expect_log dumps-schedule "next dump at "
schedule_log | grep -E "next dump at [0-9-]{10}T02:30:00Z" > /dev/null \
  || fail "the schedule is not at 02:30 by default: $(schedule_log)"
ok "up started the schedule, its next dump at 02:30 UTC by default, and not the one-shot dumps"
schedule_soon
ok "with HD_DUMPS_TIME=$dump_time, the schedule's next dump is at $dump_time UTC today"

# What a help desk writes: an agent added with the core's command, a customer through the API.
hd_compose exec -T core hd agent add ada.agent@example.com --name "Ada Agent" > "$work/agent.txt"
agent_password=$(sed -n 's/^password: //p' "$work/agent.txt" | tr -d '\r')
[ -n "$agent_password" ] || fail "hd agent add printed no password: $(cat "$work/agent.txt")"
session=$(sign_in ada.agent@example.com "$agent_password")
[ -n "$session" ] || fail "signing in set no session cookie: $(cat "$work/headers.txt")"
api "$session" POST /api/customers/all 201 \
  '{"name":"Brightfield Lighting","domains":["brightfield.example.com"]}'
customer=$(sed -n 's/.*"id":"\([0-9a-f-]*\)".*/\1/p' "$work/answer.json")
[ -n "$customer" ] || fail "the new customer has no id: $(cat "$work/answer.json")"
customer_reads_back
ok "the customer Brightfield Lighting added through the API, by the agent added with hd agent add"

scheduled=$(scheduled_dump)
ok "the schedule took $scheduled at $dump_time UTC"

first=$(dump_now)
second=$(dump_now)
third=$(dump_now)
[ "$first" != "$second" ] && [ "$second" != "$third" ] \
  || fail "two dumps have the same name: $first $second $third"
holds_now=$(dumps_on_volume)
[ "$holds_now" = "$second $third" ] \
  || fail "the volume holds '$holds_now', not the latest two dumps '$second $third'"
ok "three dumps now, $first, $second and $third: the volume holds the latest two and nothing else"
dump_holds "$third" "TABLE DATA public customers"
ok "$third is complete, and holds the customers"
in_dumps cat "/dumps/$third" > "$work/$third"
inside=$(in_dumps sha256sum "/dumps/$third" | tr -d '\r' | cut -d ' ' -f 1)
outside=$(sha256sum "$work/$third" | cut -d ' ' -f 1)
[ "$inside" = "$outside" ] \
  || fail "$third copied out of the volume is not the same: $outside, $inside"
ok "$third copied out of the volume as it is ($(wc -c < "$work/$third") bytes)"
no_secret_shown "$db_password"
# The one-shot dumps' container, which `run --rm` removes when it ends, kept once to be inspected:
# it is the schedule's, but for its command.
kept="$project-dumps-kept"
# Detached, then waited for: attaching to a container that ends at once can hang for good (seen
# with Podman's compose), as any run here without -T can.
hd_compose run -d --name "$kept" dumps true < /dev/null > "$work/kept.txt" 2>&1 \
  || fail "docker compose run dumps true failed: $(cat "$work/kept.txt")"
[ "$("$engine" wait "$kept" | tr -d '\r')" = 0 ] \
  || fail "the container of docker compose run dumps true ended with an error"
"$engine" inspect "$kept" > "$work/kept.txt"
"$engine" rm -f "$kept" > /dev/null
if grep -qF -- "$db_password" "$work/kept.txt"; then
  fail "inspect of the container of docker compose run dumps shows the database's password"
fi
grep -qF /run/secrets/db_password "$work/kept.txt" \
  || fail "the container of docker compose run dumps does not mount secrets/db_password"
ok "inspect of the container of docker compose run dumps does not show the database's password"

# ---------------------------------------------------------------------------------------------
step "6. A fresh install restored from that dump: the same help desk"
hd_compose down -v
left=$("$engine" volume ls -q --filter "label=com.docker.compose.project=$project")
[ -z "$left" ] || fail "down -v left the volumes $left"
fresh_secrets
db_password_command "secrets/db_password written"
[ "$(cat "$secrets/db_password")" != "$db_password" ] \
  || fail "the fresh install has the same password"
ok "a fresh install: no volume, and a new secrets/db_password"
# The commands of deploy/compose/dumps.md, run in the install's directory with the dump there.
hd_compose run --rm -T dumps restore < "$work/$third" > "$work/restore.txt" 2>&1 \
  || fail "the restore failed: $(cat "$work/restore.txt")"
grep -qF "restored" "$work/restore.txt" || fail "the restore said: $(cat "$work/restore.txt")"
[ "$(services_started)" = db ] || fail "the restore started $(services_started), not db alone"
ok "restored from $third, with db alone started: before the core's first start"
hd_compose up -d
health
customer_reads_back
ok "the agent signs in with the password of before and reads Brightfield Lighting back"

# Starting over once the core has started, as deploy/compose/dumps.md says: the database's
# volume removed alone, and the dumps kept.
before_over=$(dump_now)
hd_compose down
"$engine" volume rm "${project}_db-data" > /dev/null
hd_compose run --rm -T dumps restore < "$work/$third" > "$work/restore.txt" 2>&1 \
  || fail "the restore after starting over failed: $(cat "$work/restore.txt")"
[[ " $(dumps_on_volume) " == *" $before_over "* ]] \
  || fail "starting over removed the dump $before_over: $(dumps_on_volume)"
hd_compose up -d
health
customer_reads_back
ok "started over with the database's volume removed: restored again, $before_over kept"
hd_compose down -v
ok "stopped, with its volumes removed"

# ---------------------------------------------------------------------------------------------
step "7. The dumps without the profile db: of the test's own PostgreSQL, once turned on"
cat > "$work/external.yaml" <<YAML
services:
  core:
    networks: [default, external]
  dumps:
    networks: [default, external]
  dumps-schedule:
    networks: [default, external]
networks:
  external:
    name: $external_network
    external: true
YAML
fresh_secrets
secret db_password "$owner_password"
settings
setting COMPOSE_PROFILES ""
setting HD_DATABASE_HOST "$external_db"
setting HD_DATABASE_PORT 5432
setting HD_DATABASE_NAME helpdesk
setting HD_DATABASE_USER helpdesk
setting HD_DATABASE_SSLMODE disable
hd_compose up -d
health
expect_no_container dumps-schedule
ok "without the profiles db and dumps, up starts no schedule"
setting COMPOSE_PROFILES dumps
core_before=$(hd_compose ps -q core)
hd_compose up -d
[ "$(hd_compose ps -q core)" = "$core_before" ] || fail "turning the dumps on recreated the core"
expect_running dumps-schedule
expect_no_container dumps
expect_no_container db
expect_log dumps-schedule "next dump at "
ok "with the profile dumps, up starts the schedule, and neither the one-shot dumps nor the" \
  "bundled PostgreSQL"
schedule_soon
existing=$(dump_now)
dump_holds "$existing" "TABLE public _sqlx_migrations"
ok "run --rm dumps took $existing of the test's own PostgreSQL, with the core's migrations"
no_secret_shown "$owner_password"
scheduled=$(scheduled_dump)
dump_holds "$scheduled" "TABLE public _sqlx_migrations"
ok "the schedule took $scheduled of the test's own PostgreSQL at $dump_time UTC"
# Back to the dump of step 5 as deploy/compose/dumps.md goes back on an existing database: the
# install stopped, the database dropped and created again by the DBA's SQL of that page, run as
# it is there by the DBA of step 4, which is not a superuser, then restored and started. A table
# of the test's own stands for what a newer version's migrations would have added, which a
# restore without the DBA's SQL would leave.
external_sql helpdesk helpdesk "CREATE TABLE added_later (id integer)" > /dev/null
hd_compose down
guide_block "$install/dumps.md" "## Restoring into an existing database" sql > "$work/drop.sql"
grep -q '^DROP DATABASE helpdesk;$' "$work/drop.sql" \
  || fail "Restoring into an existing database in dumps.md drops no database:" \
    "$(cat "$work/drop.sql")"
external_sql dba postgres < "$work/drop.sql" > "$work/drop.txt" 2>&1 \
  || fail "the DBA's SQL of dumps.md failed: $(cat "$work/drop.txt")"
hd_compose run --rm -T dumps restore < "$work/$third" > "$work/restore.txt" 2>&1 \
  || fail "the restore into the existing database failed: $(cat "$work/restore.txt")"
grep -qF "restored" "$work/restore.txt" || fail "the restore said: $(cat "$work/restore.txt")"
[ -z "$(services_started)" ] || fail "the restore started $(services_started)"
hd_compose up -d
health
customer_reads_back
[ "$(external_sql helpdesk helpdesk "SELECT to_regclass('public.added_later') IS NULL")" = t ] \
  || fail "the database restored as dumps.md says still holds the table added after the dump"
ok "restored $third into the existing database as dumps.md says, the database dropped and" \
  "created again: the agent signs in and reads Brightfield Lighting back, and the table added" \
  "after the dump is gone"
# A stop finds the schedule waiting: it ends at once, not after its stop_grace_period.
stop_start=$SECONDS
hd_compose stop dumps-schedule > /dev/null 2>&1
[ $((SECONDS - stop_start)) -lt 15 ] \
  || fail "the schedule took $((SECONDS - stop_start)) seconds to stop"
ok "the schedule stopped at once, in $((SECONDS - stop_start)) s, not after its grace period"
# Without HD_DATABASE_SSLMODE, TLS is required: the test's PostgreSQL, which serves none, is
# refused, where verify-full would have stopped first for want of an authority.
unsetting HD_DATABASE_SSLMODE
if hd_compose run --rm -T dumps < /dev/null > "$work/dump.txt" 2>&1; then
  fail "a dump without HD_DATABASE_SSLMODE reached a server without TLS: $(cat "$work/dump.txt")"
fi
grep -qF "SSL was required" "$work/dump.txt" \
  || fail "a dump without HD_DATABASE_SSLMODE did not fail for TLS: $(cat "$work/dump.txt")"
grep -qF "the server's certificate is not verified" "$work/dump.txt" \
  || fail "the dumps did not warn that the certificate is not verified: $(cat "$work/dump.txt")"
ok "without HD_DATABASE_SSLMODE the dumps require TLS, and warn that they do not verify it"
hd_compose down -v
ok "stopped"

# ---------------------------------------------------------------------------------------------
step "8. Without the profile db, over TLS: the test's own PostgreSQL, from an authority of its own"
# The test's own PostgreSQL serves TLS from now on, with a certificate from the test's authority
# for the name the core dials, given to the server as scripts/tls-test-database.sh gives it: the
# key through standard input, so that no bind mount hands it to the server's user.
certificate "$external_db"
"$engine" exec "$external_db" mkdir -p /etc/hd-tls
for file in pem key; do
  "$engine" exec -i "$external_db" sh -c "cat > /etc/hd-tls/server.$file" \
    < "$tls/$external_db.$file"
done
"$engine" exec "$external_db" sh -c \
  'chown postgres:postgres /etc/hd-tls/server.* && chmod 0600 /etc/hd-tls/server.key'
external_sql postgres postgres "ALTER SYSTEM SET ssl_cert_file = '/etc/hd-tls/server.pem'" \
  > /dev/null
external_sql postgres postgres "ALTER SYSTEM SET ssl_key_file = '/etc/hd-tls/server.key'" \
  > /dev/null
external_sql postgres postgres "ALTER SYSTEM SET ssl = on" > /dev/null
external_sql postgres postgres "SELECT pg_reload_conf()" > /dev/null
# A reload that cannot read the key leaves TLS off: a connection must get it.
tls_on=""
for _ in $(seq 10); do
  if [ "$("$engine" exec "$external_db" psql -tA \
    "host=127.0.0.1 user=postgres dbname=postgres sslmode=require" \
    -c "SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()" 2> /dev/null | tr -d '\r')" \
    = t ]; then
    tls_on=yes
    break
  fi
  sleep 1
done
[ -n "$tls_on" ] || fail "the test's own PostgreSQL does not serve TLS"
ok "the test's own PostgreSQL serves TLS, with a certificate from the test's authority for" \
  "$external_db"

# The settings of step 7, without HD_DATABASE_SSLMODE: verify-full, the default for a database
# on another host.
fresh_secrets
secret db_password "$owner_password"
settings
setting COMPOSE_PROFILES ""
setting HD_DATABASE_HOST "$external_db"
setting HD_DATABASE_PORT 5432
setting HD_DATABASE_NAME helpdesk
setting HD_DATABASE_USER helpdesk
unsetting HD_DATABASE_SSLMODE
hd_compose up -d
expect_log core "UnknownIssuer"
ok "without the authority's certificate, the core refuses the database's (UnknownIssuer)"

# The authority's certificate in a file of secrets/, named in .env, as .env.example shows.
cp "$tls/authority.pem" "$secrets/database_ca"
chmod 644 "$secrets/database_ca"
setting HD_DATABASE_CA ./secrets/database_ca
hd_compose up -d
health
connections=$(external_sql postgres postgres "SELECT count(*) FILTER (WHERE s.ssl) || ' ' ||
  count(*) FROM pg_stat_activity a JOIN pg_stat_ssl s USING (pid) WHERE a.usename = 'helpdesk'" \
  | tr -d '\r')
read -r encrypted all <<< "$connections"
[ "$all" -gt 0 ] && [ "$encrypted" = "$all" ] \
  || fail "of the core's $all connections to the database, $encrypted are over TLS"
ok "with the authority's certificate named in .env, the core verifies the database's" \
  "(verify-full): its $all connections are over TLS"

existing=$(dump_now)
if grep -qF "not verified" "$work/dump.txt"; then
  fail "the dumps did not verify the database's certificate: $(cat "$work/dump.txt")"
fi
dump_holds "$existing" "TABLE public _sqlx_migrations"
ok "run --rm dumps verified the database's certificate against that authority and took $existing"
# Another authority's certificate in its place: the dumps refuse the database's.
authority stranger "An authority the help desk's test does not sign with"
cp "$tls/stranger.pem" "$secrets/database_ca"
if hd_compose run --rm -T dumps < /dev/null > "$work/dump.txt" 2>&1; then
  fail "a dump trusting another authority reached the database: $(cat "$work/dump.txt")"
fi
grep -qF "certificate verify failed" "$work/dump.txt" \
  || fail "a dump trusting another authority did not fail for it: $(cat "$work/dump.txt")"
ok "with another authority's certificate in that file, the dumps refuse the database's"
no_secret_shown "$owner_password"
hd_compose down -v
ok "stopped"

# ---------------------------------------------------------------------------------------------
# Behind a reverse proxy (deploy/compose/reverse-proxy.md): steps 9 to 12.

# The SHA-256 fingerprint of the certificate on standard input.
fingerprint() {
  openssl x509 -noout -fingerprint -sha256 | sed 's/.*=//'
}

# curl to the host NAME at PORT on this machine, over HTTPS, trusting only the authority whose
# certificate is in the file AUTHORITY; the other arguments are curl's. Built on Schannel (curl
# for Windows), curl would also ask for the revocation status that the test's certificates and
# Caddy's own do not give, and refuse them.
curl_tls=()
if curl --version | grep Schannel > /dev/null; then
  curl_tls=(--ssl-no-revoke)
fi
https() {
  local name=$1 port=$2 authority=$3
  shift 3
  curl -sS "${curl_tls[@]}" --cacert "$authority" --resolve "$name:$port:127.0.0.1" "$@"
}

# Replaces TEXT with REPLACEMENT in FILE, and fails when FILE does not hold TEXT: the example
# would no longer be the one that the test runs.
replace() {
  local file=$1 text=$2 replacement=$3 content
  content=$(cat "$file")
  [[ $content == *"$text"* ]] || fail "$(basename "$file") holds no '$text'"
  printf '%s\n' "${content//"$text"/"$replacement"}" > "$file"
}

# Runs SQL in the bundled PostgreSQL, as the core's user.
db_sql() {
  # shellcheck disable=SC2016 # expanded inside the container
  hd_compose exec -T db sh -c 'psql -h 127.0.0.1 -U "$POSTGRES_USER" -d "$POSTGRES_DB" \
    -v ON_ERROR_STOP=1 -tA -c "$1"' sh "$1"
}

# The address that the failed sign-in as ACCOUNT counted under, as the core keeps it.
failure_address() {
  db_sql "SELECT address FROM sign_in_failures WHERE account = '$1'"
}

# A sign-in as ACCOUNT with a wrong password, at BASE (the address of the help desk) with the
# curl arguments that follow.
fail_sign_in() {
  local account=$1 base=$2 status
  shift 2
  status=$("$@" -o "$work/answer.txt" -w '%{http_code}' -H 'Content-Type: application/json' \
    --data "{\"email\":\"$account\",\"password\":\"not the password at all\"}" \
    "$base/api/session") || fail "the sign-in as $account did not reach the core"
  [ "$status" = 401 ] || fail "the wrong password for $account was answered $status, not 401"
}

# The agent the test signs in as, made with `hd agent add` inside the core's container.
agent_email=ines.varga@example.com
add_agent() {
  agent_password=$(password)
  hd_compose exec -T core env HD_AGENT_PASSWORD="$agent_password" \
    hd agent add "$agent_email" --name "Ines Varga" > /dev/null \
    || fail "hd agent add failed"
}

# Signs the agent in at BASE with the curl arguments that follow, and expects the session cookie,
# marked Secure and HttpOnly, and a request that needs it to be answered with the agent.
sign_in_through() {
  local base=$1 status
  shift
  rm -f "$work/cookies.txt"
  status=$("$@" -o "$work/answer.txt" -D "$work/headers.txt" -c "$work/cookies.txt" \
    -w '%{http_code}' -H 'Content-Type: application/json' \
    --data "{\"email\":\"$agent_email\",\"password\":\"$agent_password\"}" \
    "$base/api/session") || fail "the sign-in did not reach the core"
  [ "$status" = 204 ] || fail "the sign-in was answered $status: $(cat "$work/headers.txt")"
  grep -iE '^set-cookie: hd_session=' "$work/headers.txt" | grep -i 'secure' \
    | grep -i 'httponly' > /dev/null \
    || fail "the sign-in set no Secure, HttpOnly session cookie: $(cat "$work/headers.txt")"
  status=$("$@" -o "$work/answer.txt" -w '%{http_code}' "$base/api/session")
  [ "$status" = 401 ] || fail "GET /api/session without the cookie was answered $status, not 401"
  status=$("$@" -o "$work/session.json" -w '%{http_code}' -b "$work/cookies.txt" \
    "$base/api/session")
  [ "$status" = 200 ] \
    || fail "GET /api/session with the cookie was answered $status: $(cat "$work/session.json")"
  grep -qF "$agent_email" "$work/session.json" \
    || fail "GET /api/session answered with another agent: $(cat "$work/session.json")"
  ok "signed in at $base: the session cookie is set, and GET /api/session answers with the agent"
}

# The test's own nginx, on the host's network as a proxy installed on the host is.
proxy="$project-proxy"

# ---------------------------------------------------------------------------------------------
step "9. Without the profile https: an agent signs in through nginx, a proxy on the host"
# The addition to the install's file for the test's own PostgreSQL (steps 4, 7 and 8) is not
# wanted any more.
rm -f "$work/external.yaml"
fresh_secrets
db_password_command "secrets/db_password written"
settings
setting COMPOSE_PROFILES db
hd_compose config > "$work/config.yaml"
service core < "$work/config.yaml" > "$work/core.yaml"
given core.yaml HD_TRUSTED_PROXIES "$subnet"
grep -qE "^ +- subnet: $subnet$" "$work/config.yaml" \
  || fail "the install's network is not $subnet: $(cat "$work/config.yaml")"
ok "the install's network is HD_SUBNET ($subnet), and the core trusts it as its proxies"
# The same without HD_SUBNET, as the shipped settings leave it: the network's default subnet and
# the core's default trusted proxies are one.
unsetting HD_SUBNET
hd_compose config > "$work/config.yaml"
default_subnet=$(sed -n 's/^ *- subnet: //p' "$work/config.yaml")
service core < "$work/config.yaml" > "$work/core.yaml"
[ -n "$default_subnet" ] || fail "the install's network has no subnet: $(cat "$work/config.yaml")"
given core.yaml HD_TRUSTED_PROXIES "$default_subnet"
ok "without HD_SUBNET the network is $default_subnet, which the core trusts as its proxies"

# An install made before HD_SUBNET, whose compose.yaml had no networks: its network is the one
# the engine chose. The new file must move the install to HD_SUBNET, with `down` and `up -d` as
# reverse-proxy.md gives it, or the core would trust a network its proxy does not connect from.
settings
setting COMPOSE_PROFILES db
cp "$install/compose.yaml" "$work/compose.yaml"
awk '/^networks:/ { skip = 1; next } skip && /^[^ ]/ { skip = 0 } !skip { print }' \
  "$work/compose.yaml" > "$install/compose.yaml"
if grep -q "^networks:" "$install/compose.yaml"; then
  fail "the install's file still names its network"
fi
hd_compose up -d
health
cp "$work/compose.yaml" "$install/compose.yaml"
# Not what reverse-proxy.md says, only noted: whether `up -d` alone, which makes the network
# anew, gives the containers back their service names on it (Docker and Podman give them none).
hd_compose up -d
named=$(hd_compose exec -T db getent hosts db 2> /dev/null | awk '{ print $1 }') || true
if [ "${named%.*}" = "${gateway%.*}" ]; then
  echo "    note: up -d alone moved the install to HD_SUBNET, the name db included"
else
  echo "    note: after up -d alone the name db is '${named:-not found}', not in HD_SUBNET"
fi
hd_compose down
hd_compose up -d
health
ok "the core answers on the port that .env sets (HD_HTTP_PORT=$port)"
started=$(hd_compose ps -a --format '{{.Service}}')
if grep -qx caddy <<< "$started"; then
  fail "Caddy was started without the profile https"
fi
ok "Caddy was not started"
add_agent

# What the core sees of a connection to its published port, as a proxy on the host makes one.
fail_sign_in direct@example.com "http://127.0.0.1:$port" curl -sS
peer=$(failure_address direct@example.com)
[ "$peer" = "$gateway" ] \
  || fail "a connection to the core's published port comes from '$peer', not from $gateway"
ok "the core sees connections to its published port come from $gateway, the gateway of" \
  "HD_SUBNET, to which down and up -d moved the install made before HD_SUBNET"

# The documented example, with the test's ports in place of 80, 443 and the core's 8080, and a
# certificate of the test's for its host name at the paths it names: all read from the example,
# so that the test runs whatever it holds.
cp "$install/examples/nginx.conf" "$work/nginx.conf"
replace "$work/nginx.conf" "listen 80;" "listen $nginx_http_port;"
replace "$work/nginx.conf" "listen 443 ssl;" "listen $nginx_https_port ssl;"
replace "$work/nginx.conf" "proxy_pass http://127.0.0.1:8080;" \
  "proxy_pass http://127.0.0.1:$port;"
replace "$work/nginx.conf" "proxy_pass http://127.0.0.1:8091;" \
  "proxy_pass http://127.0.0.1:$zabbix_port;"
# The first value of the nginx DIRECTIVE in the example.
directive() {
  awk -v name="$1" '$1 == name { sub(/;$/, "", $2); print $2; exit }' "$work/nginx.conf"
}
host=$(directive server_name)
certificate_path=$(directive ssl_certificate)
key_path=$(directive ssl_certificate_key)
[ -n "$host" ] && [ -n "$certificate_path" ] && [ -n "$key_path" ] \
  || fail "examples/nginx.conf names no server_name, ssl_certificate and ssl_certificate_key"
certificate "$host"
proxy_started=yes
"$engine" run -d --name "$proxy" --network host \
  -v "$work/nginx.conf:/etc/nginx/conf.d/default.conf:ro" \
  -v "$tls/$host.pem:$certificate_path:ro" -v "$tls/$host.key:$key_path:ro" \
  docker.io/library/nginx:1.30.8-alpine > /dev/null
base="https://$host:$nginx_https_port"
through_nginx=(https "$host" "$nginx_https_port" "$tls/authority.pem")
status=""
for _ in $(seq 30); do
  status=$("${through_nginx[@]}" -o "$work/health.json" -w '%{http_code}' \
    "$base/api/health" 2> "$work/curl.txt") && [ "$status" = 200 ] && break
  sleep 1
done
[ "$status" = 200 ] || fail "/api/health through nginx answered '$status': $(cat "$work/curl.txt")"
ok "/api/health answers over HTTPS through nginx, with the example's configuration for $host"
sign_in_through "$base" "${through_nginx[@]}"

# A failed sign-in through nginx, as ACCOUNT, with an address the client makes up, which only a
# trusted proxy could vouch for: the address it counts under.
through_nginx_address() {
  fail_sign_in "$1" "$base" "${through_nginx[@]}" -H 'X-Forwarded-For: 203.0.113.7'
  failure_address "$1"
}
address=$(through_nginx_address through-nginx@example.com)
[ "$address" = 127.0.0.1 ] \
  || fail "a sign-in through nginx counted under '$address', not under 127.0.0.1, nginx's client"
ok "a failed sign-in through nginx counts under the address nginx saw it from (127.0.0.1)," \
  "not under nginx's ($gateway) nor the one the client made up"

# Who may show the help desk in a frame, as the page behind nginx says it: with HD_FRAME_ANCESTORS
# unset, as shipped, no site, and once .env names one (below), that one.
frame_ancestors() {
  "${through_nginx[@]}" -D "$work/headers.txt" -o /dev/null "$base/"
  tr -d '\r' < "$work/headers.txt" \
    | sed -n "s/^content-security-policy: .*frame-ancestors \([^;]*\).*/\1/Ip"
}
sites=$(frame_ancestors)
[ "$sites" = "'none'" ] || fail "the page may be framed by '$sites', not by 'none'"
ok "nginx passes the page's policy on: no site shows the help desk in a frame"

# HD_FRAME_ANCESTORS set in .env, and HD_TRUSTED_PROXIES: the gateway alone, then empty, which
# trusts no proxy. Only the core is recreated.
setting HD_TRUSTED_PROXIES "$gateway"
setting HD_FRAME_ANCESTORS https://intranet.example.com
hd_compose up -d
health
sites=$(frame_ancestors)
[ "$sites" = https://intranet.example.com ] \
  || fail "with HD_FRAME_ANCESTORS in .env the page may be framed by '$sites'"
ok "with HD_FRAME_ANCESTORS in .env, the site it names may show the help desk in a frame"
address=$(through_nginx_address trusting-the-gateway@example.com)
[ "$address" = 127.0.0.1 ] \
  || fail "with HD_TRUSTED_PROXIES=$gateway a sign-in through nginx counted under '$address'"
ok "with HD_TRUSTED_PROXIES=$gateway in .env, it counts under 127.0.0.1 too"
setting HD_TRUSTED_PROXIES ""
hd_compose up -d
health
address=$(through_nginx_address trusting-none@example.com)
[ "$address" = "$gateway" ] \
  || fail "with HD_TRUSTED_PROXIES empty a sign-in through nginx counted under '$address'"
ok "with HD_TRUSTED_PROXIES empty in .env, no proxy is trusted: it counts under nginx's" \
  "address ($gateway)"

# The Zabbix add-on beside it, not registered: its webhook answers all the same.
zabbix_secrets_unregistered
zabbix_settings
setting COMPOSE_PROFILES db,zabbix
hd_compose up -d
webhook "$base/webhook" "${through_nginx[@]}"
[ "$answer" = "401 the webhook's secret is wrong" ] \
  || fail "/webhook through nginx answered '$answer', not the Zabbix add-on's refusal"
ok "nginx passes /webhook on to the Zabbix add-on, with the example's configuration ($answer)"
"$engine" rm -f "$proxy" > /dev/null
proxy_started=""
hd_compose down -v
ok "stopped"

# The settings of the profile https, with the certificate MODE, for the host NAME on the test's
# ports.
https_settings() {
  local mode=$1 name=$2
  settings
  setting COMPOSE_PROFILES db,https
  setting HD_PUBLIC_URL "https://$name:$caddy_https_port"
  setting HD_HTTPS_CERTIFICATE "$mode"
  setting HD_CADDY_HTTP_PORT "$caddy_http_port"
  setting HD_CADDY_HTTPS_PORT "$caddy_https_port"
}

# Waits up to a minute for /api/health to answer 200 over HTTPS through Caddy, at the host NAME,
# trusting the authority in the file AUTHORITY.
health_through_caddy() {
  local name=$1 authority=$2 status=""
  for _ in $(seq 60); do
    status=$(https "$name" "$caddy_https_port" "$authority" -o "$work/health.json" \
      -w '%{http_code}' "https://$name:$caddy_https_port/api/health" 2> "$work/curl.txt") \
      && [ "$status" = 200 ] && break
    sleep 1
  done
  [ "$status" = 200 ] \
    || fail "/api/health through Caddy answered '$status': $(cat "$work/curl.txt")"
}

# ---------------------------------------------------------------------------------------------
step "10. The profile https with the certificate internal: Caddy's own authority"
fresh_secrets
db_password_command "secrets/db_password written"
https_settings internal helpdesk.test
hd_compose up -d
health
# As reverse-proxy.md gives it, once Caddy has made its authority.
caddy_root=""
for _ in $(seq 30); do
  if hd_compose exec -T caddy cat /data/caddy/pki/authorities/local/root.crt \
    > "$work/caddy-root.crt" 2> /dev/null \
    && grep -q 'BEGIN CERTIFICATE' "$work/caddy-root.crt"; then
    caddy_root=yes
    break
  fi
  sleep 1
done
[ -n "$caddy_root" ] || fail "Caddy's root certificate could not be read"
ok "Caddy's root certificate read from its container"
base="https://helpdesk.test:$caddy_https_port"
health_through_caddy helpdesk.test "$work/caddy-root.crt"
ok "/api/health answers over HTTPS through Caddy, verified against Caddy's root certificate"
status=$(curl -sS -o "$work/answer.txt" -w '%{http_code} %{redirect_url}' \
  --resolve "helpdesk.test:$caddy_http_port:127.0.0.1" "http://helpdesk.test:$caddy_http_port/")
# To the HTTPS port only when it is 443: Caddy leaves the port it listens on out of the address.
[ "$status" = "308 https://helpdesk.test/" ] || fail "plain HTTP to Caddy was answered '$status'"
ok "plain HTTP to Caddy is sent to https://helpdesk.test/"
add_agent
through_caddy=(https helpdesk.test "$caddy_https_port" "$work/caddy-root.crt")
sign_in_through "$base" "${through_caddy[@]}"
fail_sign_in through-caddy@example.com "$base" "${through_caddy[@]}" \
  -H 'X-Forwarded-For: 203.0.113.7'
address=$(failure_address through-caddy@example.com)
caddy_address=$("$engine" inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' \
  "$(hd_compose ps -q caddy)")
# The test's curl reaches Caddy's published port from the gateway, as it reaches the core's.
[ "$address" = "$gateway" ] \
  || fail "a sign-in through Caddy counted under '$address', not under $gateway, Caddy's client"
ok "a failed sign-in through Caddy counts under the address Caddy saw it from ($gateway)," \
  "not under Caddy's ($caddy_address) nor the one the client made up"

# The Zabbix add-on beside it, not registered: Caddy passes /webhook on to it.
zabbix_secrets_unregistered
zabbix_settings
setting COMPOSE_PROFILES db,https,zabbix
hd_compose up -d
webhook "$base/webhook" "${through_caddy[@]}"
[ "$answer" = "401 the webhook's secret is wrong" ] \
  || fail "/webhook through Caddy answered '$answer', not the Zabbix add-on's refusal"
ok "Caddy passes /webhook on to the Zabbix add-on ($answer)"
# Step 11 runs this install on without the profile zabbix, which its .env no longer names: the
# add-on's container goes now, rather than be left to the up and down of a profile they are not
# given, which may keep it running beside the install.
hd_compose rm -sf zabbix > /dev/null 2>&1

# ---------------------------------------------------------------------------------------------
step "11. The same install with the certificate files: one of the test's own, in secrets/"
certificate helpdesk.test
secret tls_certificate "$(cat "$tls/helpdesk.test.pem")"
secret tls_key "$(cat "$tls/helpdesk.test.key")"
https_settings files helpdesk.test
setting HD_SECRET_TLS_CERTIFICATE ./secrets/tls_certificate
setting HD_SECRET_TLS_KEY ./secrets/tls_key
hd_compose up -d
health_through_caddy helpdesk.test "$tls/authority.pem"
ok "/api/health answers over HTTPS through Caddy, verified against the test's authority"
served=$(openssl s_client -connect "127.0.0.1:$caddy_https_port" -servername helpdesk.test \
  < /dev/null 2> /dev/null | fingerprint)
made=$(fingerprint < "$tls/helpdesk.test.pem")
[ -n "$made" ] && [ "$served" = "$made" ] \
  || fail "Caddy serves the certificate '$served', not the test's '$made'"
ok "Caddy serves the test's certificate (SHA-256 $made)"
hd_compose down -v
ok "stopped, with its volumes removed"

# ---------------------------------------------------------------------------------------------
step "12. The certificate acme, read by Caddy without starting it: Let's Encrypt is not asked"
settings
setting COMPOSE_PROFILES https
setting HD_PUBLIC_URL https://helpdesk.example.com
setting HD_HTTPS_CERTIFICATE acme
# Caddy only turns the install's Caddyfile, with the install's settings, into its configuration.
hd_compose run --rm --no-deps -T caddy caddy adapt --config /etc/caddy/Caddyfile \
  > "$work/caddy.json" 2> "$work/adapt.txt" \
  || fail "caddy adapt refused the Caddyfile: $(cat "$work/adapt.txt")"
# Each key and value as Caddy writes it, whatever the order of the keys around it.
for expected in '"listen":[":443"]' '"host":["helpdesk.example.com"]' '"http_port":80' \
  '"subjects":["helpdesk.example.com"]' '"dial":"core:8080"' '"protocols":["h1","h2"]'; do
  grep -qF "$expected" "$work/caddy.json" \
    || fail "Caddy's configuration holds no $expected: $(cat "$work/caddy.json")"
done
# The modules that issue certificates, and nothing else, have a "module" key here: ACME alone,
# with no authority of its own ("ca"), so Let's Encrypt; no certificate is loaded from files.
modules=$(grep -oE '"module":"[^"]*"' "$work/caddy.json" | LC_ALL=C sort -u | tr '\n' ' ')
[ "$modules" = '"module":"acme" ' ] \
  || fail "Caddy's certificates come from $modules, not from ACME alone: $(cat "$work/caddy.json")"
for unexpected in '"ca":' '"load_files":'; do
  if grep -qF "$unexpected" "$work/caddy.json"; then
    fail "Caddy's configuration holds $unexpected: $(cat "$work/caddy.json")"
  fi
done
ok "Caddy would serve helpdesk.example.com on 443 with a certificate from Let's Encrypt" \
  "(ACME, its default authority), and pass requests on to the core"
hd_compose down -v

# ---------------------------------------------------------------------------------------------
# What step 13 needs: the releases' archives, the directory the test's install is in, and the
# upgrade's commands as docs/compose.md gives them.

# Copies the archive of the release RELEASE and its checksum into the directory DIRECTORY, from
# the directory SOURCE when it is not empty, else from GitHub's release, and checks them. A
# download is tried again on any error: GitHub's storage of release files answers some with a
# status of its own, such as 618, which curl does not otherwise try again.
fetch_archive() {
  local release=$1 directory=$2 source=$3 file
  mkdir -p "$directory"
  for file in "hd-compose-$release.tar.gz" "hd-compose-$release.tar.gz.sha256"; do
    if [ -n "$source" ]; then
      cp "$source/$file" "$directory/" || fail "$source holds no $file"
    else
      curl -fsSL --retry 3 --retry-all-errors -o "$directory/$file" \
        "$repository/releases/download/v$release/$file" \
        || fail "the release $release has no $file"
    fi
  done
  (cd "$directory" && sha256sum -c "hd-compose-$release.tar.gz.sha256" > /dev/null) \
    || fail "the archive of $release does not match its checksum"
}

# Makes the install in DIRECTORY, with its .env and secrets/, the one that hd_compose, setting
# and secret act on.
use_install() {
  install=$1
  secrets="$install/secrets"
  env_file="$install/.env"
}

# The commands of the steps 1 to 4 of Upgrades in docs/compose.md, its first four blocks of
# commands, as they are there but for the indentation of the list they are in, each after a line
# naming its step.
upgrade_blocks() {
  local step block
  for step in 1 2 3 4; do
    block=$(guide_block "$guide" "## Upgrades" sh "$step")
    [ -n "$block" ] || fail "Upgrades in docs/compose.md has no block of commands for step $step"
    echo "# Upgrades, step $step"
    printf '%s\n' "$block"
  done
}

# The test's stand-ins for three of the commands that the guide's upgrade runs, which make the
# only differences from it: the new version's archive is the one the test has, which no release
# has yet; its images are the engine's, which no registry has, so that Compose pulls only those
# the engine misses; and the name of the dump that `run --rm dumps` says it took replaces the
# guide's example. diff, run to show the settings that changed, exits with 1 when some did.
upgrade_stand_ins() {
  cat <<'STAND_INS'
curl() {
  if [ $# -ne 2 ] || [ "$1" != -fLO ] || [ "${2#"$base/"}" = "$2" ]; then
    echo "the test has no stand-in for curl $*" >&2
    return 1
  fi
  cp "$release/${2#"$base/"}" .
}
# `command` runs the Compose command itself, which is `docker compose` with Docker, rather than
# this stand-in again.
docker() {
  if [ "$1" != compose ]; then
    echo "the test has no stand-in for docker $*" >&2
    return 1
  fi
  shift
  case "$*" in
    pull) command "${compose_command[@]}" pull --policy missing ;;
    "run --rm dumps")
      command "${compose_command[@]}" run --rm dumps 2>&1 | tee "$dumped"
      dump=$(tr -d '\r' < "$dumped" \
        | sed -nE 's/^dumped (hd-[0-9]{8}T[0-9]{6}Z\.dump); kept:$/\1/p')
      if [ -z "$dump" ]; then
        echo "run --rm dumps named no dump" >&2
        return 1
      fi
      ;;
    *) command "${compose_command[@]}" "$@" ;;
  esac
}
diff() {
  local status=0
  command diff "$@" || status=$?
  [ "$status" -le 1 ]
}
STAND_INS
}

# ---------------------------------------------------------------------------------------------
step "13. An upgrade from the release $old_version with its add-ons on, as docs/compose.md gives it"
upgrade_blocks > "$work/upgrade-blocks.sh"
[ "$(grep -c '^# Upgrades, step [1-4]$' "$work/upgrade-blocks.sh")" = 4 ] \
  || fail "Upgrades in docs/compose.md has not the four blocks of commands of its steps 1 to 4"
for example in old=1.2.3 version=1.2.4; do
  grep -qx "$example" "$work/upgrade-blocks.sh" \
    || fail "Upgrades in docs/compose.md has no line $example, which the test replaces"
done
grep -qF hd-20261125T023000Z.dump "$work/upgrade-blocks.sh" \
  || fail "Upgrades in docs/compose.md names no dump hd-20261125T023000Z.dump"
# Every configuration file that compose.yaml reads beside it is in the copy of step 1.
sed -n '/^# Upgrades, step 1$/,/^# Upgrades, step 2$/p' "$work/upgrade-blocks.sh" \
  > "$work/upgrade-copy.sh"
configs=$(awk '
  /^[^ #]/ { inside = ($0 == "configs:") }
  inside && /^    file: \.\// { sub(/^    file: \.\//, ""); print }
' "$compose_dir/compose.yaml")
[ -n "$configs" ] || fail "compose.yaml reads no configuration file: the check would find nothing"
for config in $configs; do
  grep -qF "$config" "$work/upgrade-copy.sh" \
    || fail "step 1 of Upgrades in docs/compose.md does not copy $config, which compose.yaml" \
      "reads beside it"
done
ok "Upgrades in docs/compose.md gives the commands of its four steps, and step 1 copies the" \
  "configuration files compose.yaml reads:" $configs

# The new version's archive, as its release would have it: the one CI built, or one built now.
# The archives' paths are relative, which GNU tar does not take for a remote host's as it does
# C:/... in Git Bash.
if [ -z "$release_dir" ]; then
  release_dir="$work/release"
  (cd "$work" && REPO=$(native_path "$root") bash "$root/scripts/package-compose.sh" \
    "$version" release > "$work/package.txt" 2>&1) \
    || fail "the archive of $version was not built: $(cat "$work/package.txt")"
fi
release_dir=$(native_path "$release_dir")
for file in "hd-compose-$version.tar.gz" "hd-compose-$version.tar.gz.sha256"; do
  [ -f "$release_dir/$file" ] || fail "$release_dir holds no $file"
done

# The previous release, installed as its archive ships it, in the directory that the guide's
# upgrade runs in, with a project name of the test's own in .env, which the copy carries.
upgrade="$work/upgrade"
fetch_archive "$old_version" "$work/previous" "$old_release_dir"
mkdir "$upgrade"
(cd "$upgrade" && tar -xzf "../previous/hd-compose-$old_version.tar.gz")
# From here on, the test's settings and secrets are those of the old version's directory.
use_install "$upgrade/hd-compose-$old_version"
[ -f "$install/compose.yaml" ] \
  || fail "the archive of $old_version does not unpack into hd-compose-$old_version/"
cp "$install/.env.example" "$env_file"
setting COMPOSE_PROJECT_NAME "$project"
setting HD_PUBLIC_URL "http://127.0.0.1:$port"
setting HD_HTTP_PORT "$port"
setting HD_SUBNET "$subnet"
chmod 700 "$secrets"
project_in_directory=$(cd "$install" && "${compose_command[@]}" config 2> /dev/null \
  | sed -n 's/^name: //p' | tr -d '\r')
[ "$project_in_directory" = "$project" ] || fail "Compose names the project of $old_version's" \
  "directory '$project_in_directory', not $project"
db_password_command "secrets/db_password written"
hd_compose up -d
health
[ "$(image_of core)" = "ghcr.io/manustars/hd-core:$old_version" ] \
  || fail "the core runs $(image_of core), not hd-core:$old_version"
# Its add-ons: those its compose.yaml has a profile for, each registered and given its files.
old_addons=$(sed -nE 's/^    profiles: \[(assistant|zabbix|meshcentral)\]$/\1/p' \
  "$install/compose.yaml" | tr '\n' ' ' | sed 's/ $//')
[ -n "$old_addons" ] || fail "the compose.yaml of $old_version has no add-on's profile"
profiles=db
for addon in $old_addons; do
  register_addon "$addon"
  profiles="$profiles,$addon"
done
setting COMPOSE_PROFILES "$profiles"
hd_compose up -d
for addon in $old_addons; do
  expect_addon_running "$addon" "$old_version"
done
ok "$old_version runs in hd-compose-$old_version/ with its add-ons ($old_addons), each" \
  "registered on its core and given its files"

# The upgrade: the guide's commands, run from the directory that holds the old version, with the
# test's stand-ins and the versions and dump of the test in place of the guide's examples.
{
  echo "set -euo pipefail"
  declare -p compose_command
  printf 'release=%q\ndumped=%q\n' "$release_dir" "$work/dumped.txt"
  upgrade_stand_ins
  sed -e "s/^old=1\\.2\\.3\$/old=$old_version/" -e "s/^version=1\\.2\\.4\$/version=$version/" \
    -e 's/hd-20261125T023000Z\.dump/"$dump"/g' "$work/upgrade-blocks.sh"
} > "$work/upgrade.sh"
if ! (cd "$upgrade" && bash "$work/upgrade.sh" < /dev/null 2>&1) | tee "$work/upgrade.txt" \
  | sed 's/^/    | /'; then
  fail "the upgrade of docs/compose.md from $old_version to $version failed"
fi
old_install=$install
# From here on, they are those of the new version's directory, which the upgrade made.
use_install "$upgrade/hd-compose-$version"
cmp -s "$old_install/.env" "$env_file" || fail "the upgrade did not carry .env over unchanged"
# The secrets, beside the README and .gitignore of the new version's archive.
diff -r -x README.md -x .gitignore "$old_install/secrets" "$secrets" > "$work/secrets-diff.txt" \
  || fail "the upgrade did not carry secrets/ over unchanged: $(cat "$work/secrets-diff.txt")"
configs_carried=""
for config in $configs; do
  if [ -f "$old_install/$config" ]; then
    cmp -s "$old_install/$config" "$install/$config" \
      || fail "the upgrade did not carry $config over unchanged"
    configs_carried="${configs_carried:+$configs_carried }$config"
  fi
done
dump_copy=$(cd "$old_install" && find . -maxdepth 1 -name 'hd-*.dump' -size +0 | sed 's|^\./||')
[ -n "$dump_copy" ] || fail "the upgrade copied no dump into hd-compose-$old_version/"
ok "hd-compose-$version/ has the .env, the secrets and the configurations ($configs_carried) of" \
  "$old_version, which keeps $dump_copy"
health
[ "$(image_of core)" = "ghcr.io/manustars/hd-core:$version" ] \
  || fail "the core runs $(image_of core), not hd-core:$version"
for addon in $old_addons; do
  expect_addon_running "$addon" "$version"
done
ok "$version runs in hd-compose-$version/ with the add-ons of $old_version ($old_addons), each" \
  "reaching the core with the token it was registered with"
hd_compose down -v
ok "stopped, with its volumes removed"

# ---------------------------------------------------------------------------------------------
# What step 14 needs: the blocks of "Trying it on one machine" in docs/compose.md.
try_heading="## Trying it on one machine"

# The Nth block of commands of the guide's trial, which the test fails without.
try_block() {
  local block
  block=$(guide_block "$guide" "$try_heading" sh "$1")
  [ -n "$block" ] || fail "Trying it on one machine in docs/compose.md has no block of commands $1"
  printf '%s\n' "$block"
}

# Runs the commands COMMANDS of the guide's trial in the install's directory, as they are there,
# with `docker compose` standing for the test's Compose, and prints what they print. They run as
# a script of their own, which stops at the first command that fails: run in a function called
# before ||, they would not. They run with the umask 077, which some hosts give their users, so
# that a file they write without making it readable by everyone, as secrets/README.md asks for
# the secrets, is one the containers cannot read.
run_try() {
  {
    echo "set -euo pipefail"
    declare -p compose_command project install env_file
    cat <<'STAND_IN'
docker() {
  if [ "$1" != compose ]; then
    echo "the test has no stand-in for docker $*" >&2
    return 1
  fi
  shift
  command "${compose_command[@]}" -p "$project" -f "$install/compose.yaml" \
    --env-file "$env_file" "$@" < /dev/null
}
STAND_IN
    printf '%s\n' "$1"
  } > "$work/try.sh"
  (cd "$install" && umask 077 && bash "$work/try.sh") 2>&1 | tr -d '\r'
}

# ---------------------------------------------------------------------------------------------
step "14. Trying it on one machine, as docs/compose.md gives it: db and greenmail, at http://localhost"
try_settings=$(try_block 1)
try_start=$(try_block 2)
try_message=$(try_block 3)
try_remove=$(try_block 4)
# The address of the guide is the core's own port on this machine: the one compose.yaml and
# .env.example publish it at unless told otherwise, which the test moves to its own.
grep -qx 'HD_PUBLIC_URL=http://localhost:8080' <<< "$try_settings" \
  || fail "the trial's settings do not set HD_PUBLIC_URL=http://localhost:8080: $try_settings"
grep -qx 'COMPOSE_PROFILES=db,greenmail' <<< "$try_settings" \
  || fail "the trial's settings do not set COMPOSE_PROFILES=db,greenmail: $try_settings"
# shellcheck disable=SC2016 # the text of compose.yaml, which Compose expands
grep -qF '"${HD_HTTP_ADDRESS:-127.0.0.1}:${HD_HTTP_PORT:-8080}:8080"' "$compose_dir/compose.yaml" \
  || fail "compose.yaml does not publish the core at 127.0.0.1:8080 unless told otherwise"
grep -qx 'HD_HTTP_PORT=8080' "$compose_dir/.env.example" \
  || fail ".env.example does not set HD_HTTP_PORT=8080"
if grep -qE '^HD_HTTP_(PORT|ADDRESS)=' <<< "$try_settings"; then
  fail "the trial's settings move the core from 127.0.0.1:8080: $try_settings"
fi
ok "the trial opens http://localhost:8080, where compose.yaml and .env.example publish the core"

# A fresh install, as the commands of Install leave it: the Compose directory with its .env
# copied from .env.example, in a directory of the test's own.
use_install "$work/try"
cp -R "$compose_dir/." "$install"
cp "$install/.env.example" "$env_file"
# The guide's settings, each on the line of .env.example that sets it or shows it commented out,
# or added after the others when it has none.
while IFS= read -r line; do
  key=${line%%=*}
  [[ $key =~ ^[A-Z_]+$ ]] || fail "the trial's settings hold a line that sets nothing: $line"
  if grep -qE "^#? ?$key=" "$env_file"; then
    setting "$key" "${line#*=}"
  else
    extra "$key" "${line#*=}"
  fi
done <<< "$try_settings"
# The test's own: its port, its network and the test mail server's ports, and the images'
# version, which only the repository's compose.yaml reads.
setting HD_HTTP_PORT "$port"
setting HD_SUBNET "$subnet"
setting HD_GREENMAIL_SMTP_PORT "$smtp_port"
setting HD_GREENMAIL_IMAP_PORT "$imap_port"
if [ -n "$version_from_env" ]; then
  setting HD_VERSION "$version"
fi

# The guide's commands up to the first agent, as they are; the agent's address is the one they
# add, and the password the one `hd agent add` prints.
run_try "$try_start" > "$work/try-start.txt" \
  || fail "the trial's commands failed: $(cat "$work/try-start.txt")"
sed 's/^/    | /' "$work/try-start.txt"
agent_email=$(sed -nE 's/.*hd agent add ([^ ]+@[^ ]+) .*/\1/p' <<< "$try_start" | sed -n 1p)
[ -n "$agent_email" ] || fail "the trial's commands add no agent: $try_start"
agent_password=$(sed -n 's/^password: //p' "$work/try-start.txt" | sed -n 1p)
[ -n "$agent_password" ] || fail "hd agent add printed no password: $(cat "$work/try-start.txt")"
[ "$(services_started)" = "core db dumps-schedule greenmail greenmail-relay" ] \
  || fail "the trial started $(services_started), not the core with db and greenmail"
health
ok "the trial's commands started the core with db and greenmail, and added $agent_email"

# The first sign-in, at the guide's address on the test's port: over plain HTTP to localhost, the
# Secure cookie is kept and sent back by a client that keeps cookies, as curl's jar does.
sign_in_through "http://localhost:$port" curl -sS

# The message of the guide, sent to the test mail server's port on the test's port, reaches the
# inbox, which the agent signed in reads.
grep -qF 'localhost:3025' <<< "$try_message" \
  || fail "the trial's message is not sent to localhost:3025: $try_message"
# GreenMail takes a few seconds to listen once started, which a reader at the browser has spent.
greeted=""
for _ in $(seq 60); do
  if timeout 5 bash -c "exec 3<>/dev/tcp/127.0.0.1/$smtp_port && head -n 1 <&3" 2> /dev/null \
    | grep '^220' > /dev/null; then
    greeted=yes
    break
  fi
  sleep 1
done
[ -n "$greeted" ] || fail "the test mail server does not greet on its port $smtp_port"
run_try "${try_message//localhost:3025/localhost:$smtp_port}" > "$work/try-message.txt" \
  || fail "the trial's message was not sent: $(cat "$work/try-message.txt")"
subject=$(sed -n 's/^Subject: //p' <<< "$try_message" | sed -n 1p)
[ -n "$subject" ] || fail "the trial's message has no subject: $try_message"
in_inbox=""
for _ in $(seq 90); do
  if curl -sS -b "$work/cookies.txt" "http://localhost:$port/api/inbox" > "$work/inbox.json" \
    2> /dev/null && grep -qF "$subject" "$work/inbox.json"; then
    in_inbox=yes
    break
  fi
  sleep 1
done
[ -n "$in_inbox" ] || fail "the trial's message is not in the inbox: $(cat "$work/inbox.json")"
ok "the trial's message, '$subject', is in the inbox the agent reads"

# The trial removed as the guide says: no container and no volume left.
run_try "$try_remove" > "$work/try-remove.txt" \
  || fail "the trial's removal failed: $(cat "$work/try-remove.txt")"
[ -z "$(hd_compose ps -aq)" ] || fail "the trial's removal left containers: $(hd_compose ps -a)"
left=$("$engine" volume ls -q --filter "label=com.docker.compose.project=$project")
[ -z "$left" ] || fail "the trial's removal left the volumes $left"
ok "the trial's removal left no container and no volume of the install"

echo
echo "All checks passed."
