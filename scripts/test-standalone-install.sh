#!/usr/bin/env bash
# Installs the Helm chart with its own PostgreSQL (postgresql.mode=standalone, ADR 0009) in a
# throwaway kind cluster and checks what only a cluster can show:
#
#   0. before any cluster, that the restore Jobs of docs/kubernetes.md run one script, and that
#      its restore from elsewhere empties the database as they do;
#   1. the install, as docs/kubernetes.md gives it on a new cluster, with no namespace and no
#      CloudNativePG operator: the namespace created first, a Secret created in it, then helm
#      install with --create-namespace and the staging example's values
#      (values-staging.example.yaml), the core's image and the NetworkPolicies; helm install
#      --wait ends with the dumps' claim bound, though kind's StorageClass binds a volume only
#      for its first pod (WaitForFirstConsumer) and no dump has run; the database and the core
#      become ready, /api/health answers that the database is up, the core's log names the
#      connection without TLS, a database dump runs, and with the NetworkPolicy a pod that is
#      neither the core nor the dumps resolves the database's name and gets no answer from it,
#      while one with the labels of the dumps does; and the first sign-in as the guide gives it:
#      its commands show the core's pod and the pod network that covers it, its rollout status
#      returns, its port-forward reaches the UI, its `hd agent add` prints the first agent's
#      password, and that agent signs in; then the restores of the guide, their manifests and
#      commands read from it: into the database a dump was taken of, and changed after it, the
#      restore Job of a file that is no dump and of the dump cut inside its data, and the restore
#      from elsewhere of the cut dump on standard input, each fail and change nothing; the guide's
#      restore of the dump, with the Job and from elsewhere, leaves nothing added after it;
#   2. an upgrade to a later version of the chart, after the guide's dump before upgrading: the
#      generated password is the same, the volume is the same, the new core reaches the database,
#      and a row written before is there; the guide's way back, after a table and a migration of
#      the later version are added, ends with the release at the earlier chart and its core
#      running on the dump, without them; an upgrade that moves the generated password to
#      another key is refused;
#   3. `helm uninstall`: the database's volume and the password's Secret are still there;
#   4. installing again under the same name: the core reaches the same data.
#
# Usage:
#   bash scripts/test-standalone-install.sh CORE_IMAGE
#
# CORE_IMAGE is the core's image as the local Docker holds it, such as hd-core:ci, built with
#   docker build -f deploy/Dockerfile --target core -t hd-core:ci .
# It is loaded into the cluster, which never pulls it. Needs kind, kubectl, helm, docker and curl.
# It prints a line per step and exits with 1 at the first check that fails, after printing the
# state of the cluster.
#
# Environment: CHART (the chart's directory, deploy/chart), CLUSTER (the kind cluster's name,
# hd-standalone), PORT (a free local port for reaching the core, 55467), KEEP_CLUSTER (set to
# keep the cluster afterwards; it is deleted otherwise).
set -euo pipefail

core_image=${1:?usage: test-standalone-install.sh CORE_IMAGE}
root=$(cd "$(dirname "$0")/.." && pwd)
chart=${CHART:-$root/deploy/chart}
cluster=${CLUSTER:-hd-standalone}
port=${PORT:-55467}
namespace=helpdesk
context="kind-$cluster"

work=$(mktemp -d)
forward=""

step() {
  echo
  echo "==> $*"
}

ok() {
  echo "    ok: $*"
}

k() {
  kubectl --context "$context" -n "$namespace" "$@"
}

h() {
  helm --kube-context "$context" -n "$namespace" "$@"
}

# What the cluster holds, for whoever reads the log of a failure.
diagnose() {
  echo
  echo "---- the state of the cluster ----"
  k get all,persistentvolumeclaims,secrets,networkpolicies -o wide || true
  k describe pods || true
  k get events --sort-by=.lastTimestamp || true
  echo "---- the core's log ----"
  k logs deploy/hd-core --tail=100 || true
  k logs deploy/hd-core --tail=100 --previous || true
  echo "---- the database's log ----"
  k logs hd-postgresql-0 --tail=100 || true
}

finish() {
  local status=$?
  if [ -n "$forward" ]; then
    kill "$forward" 2> /dev/null || true
  fi
  if [ "$status" -ne 0 ]; then
    diagnose
  fi
  if [ -z "${KEEP_CLUSTER:-}" ]; then
    kind delete cluster --name "$cluster" > /dev/null 2>&1 || true
  fi
  rm -rf "$work"
  exit "$status"
}
trap finish EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# The values of every install and upgrade here: the staging example as it is, which chooses the
# chart's own PostgreSQL, with the image built here and the NetworkPolicies.
values=(-f "$chart/values-staging.example.yaml"
  --set "core.image.repository=${core_image%:*}" --set "core.image.tag=${core_image##*:}"
  --set networkPolicy.enabled=true)

# Waits until the database and the core of the release are ready.
ready() {
  k rollout status statefulset/hd-postgresql --timeout=300s
  k rollout status deployment/hd-core --timeout=600s
}

# Starts the port-forward to the core's Service that docs/kubernetes.md gives, at the test's own
# port, and waits until the core answers through it; stop_forward ends it.
start_forward() {
  local attempt
  k port-forward svc/hd-core "$port:80" > "$work/port-forward.log" 2>&1 &
  forward=$!
  for attempt in $(seq 30); do
    if curl -sS -o /dev/null "http://127.0.0.1:$port/api/health" 2> "$work/curl.txt"; then
      return 0
    fi
    sleep 1
  done
  fail "the core did not answer through the port-forward: $(cat "$work/curl.txt" "$work/port-forward.log")"
}

stop_forward() {
  kill "$forward" 2> /dev/null || true
  wait "$forward" 2> /dev/null || true
  forward=""
}

# Reads /api/health through a port-forward to the core's Service, and expects it to answer that
# the database is up: the core runs a query for it, over the network, with the password.
health() {
  local status
  start_forward
  status=$(curl -sS -o "$work/health.json" -w '%{http_code}' \
    "http://127.0.0.1:$port/api/health" 2> "$work/curl.txt") || status=""
  stop_forward
  [ "$status" = 200 ] \
    || fail "/api/health answered '$status': $(cat "$work/curl.txt" "$work/port-forward.log")"
  grep -qF '"status":"ok"' "$work/health.json" \
    || fail "/api/health did not say ok: $(cat "$work/health.json")"
  ok "/api/health answered 200 $(cat "$work/health.json")"
}

# Runs SQL in the database's own pod.
sql() {
  k exec hd-postgresql-0 -- psql -h 127.0.0.1 -U hd -d hd -v ON_ERROR_STOP=1 -tA -c "$1"
}

# A fingerprint of the generated password, never the password itself.
password_fingerprint() {
  k get secret hd-postgresql -o jsonpath='{.data.password}' | sha256sum | cut -c1-16
}

claim_uid() {
  k get persistentvolumeclaim data-hd-postgresql-0 -o jsonpath='{.metadata.uid}'
}

core_pod_uid() {
  k get pods -l app.kubernetes.io/component=core -o jsonpath='{.items[0].metadata.uid}'
}

note="written by the first install"

expect_row() {
  local found
  found=$(sql "select note from standalone_install_check")
  [ "$found" = "$note" ] || fail "the row written before is not there, but: '$found'"
  ok "the row written by the first install is there"
}

# The Nth block of code (the first by default) of the kind KIND (sh, yaml) in the section of
# docs/kubernetes.md under the heading HEADING, which ends at the next heading of its level or
# above, as it is there but for the indentation of its fence (that of a list); as
# scripts/test-compose.sh reads docs/compose.md. It reads the guide to its end.
guide_block() {
  local heading=$1 kind=$2 n=${3:-1}
  awk -v heading="$heading" -v kind="$kind" -v n="$n" '
    BEGIN { level = index(heading, " ") - 1 }
    { sub(/\r$/, "") }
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
  ' "$root/docs/kubernetes.md"
}

# Runs the commands of docs/kubernetes.md given as the first argument, as they are there, from
# $work/guide, which holds the files they name, against the test's cluster alone: kubectl and helm
# read its kubeconfig. They stop at the first that fails, with its status.
guide_commands() {
  (cd "$work/guide" && KUBECONFIG="$work/kubeconfig" bash -euo pipefail -c "$1")
}

# Writes the restore Job of "Restoring a dump" in docs/kubernetes.md into $work/guide as
# hd-restore.yaml, as it is there with the dump NAME in DUMP.
restore_job() {
  guide_block "#### Restoring a dump" yaml \
    | sed "s/^\( *value: \)hd-20261125T023000Z\.dump\$/\1$1/" > "$work/guide/hd-restore.yaml"
  grep -qx " *value: $1" "$work/guide/hd-restore.yaml" \
    || fail "the restore Job of the guide has no DUMP to set: $(cat "$work/guide/hd-restore.yaml")"
}

# Expects the database to hold what it held before a restore that failed: the table added after
# the dump, and the row written after it beside the first install's.
expect_unchanged() {
  [ "$(sql "select to_regclass('public.added_after_the_dump') is not null")" = t ] \
    || fail "$1 dropped the table added after the dump"
  [ "$(sql "select count(*) from standalone_install_check where note in ('$note', '$later_note')")" \
    = 2 ] || fail "$1 changed the rows written before it: $(sql "select note from standalone_install_check")"
  ok "$1 failed and changed nothing: the table added after the dump and the row written after it are there"
}

# Expects the database to hold what the dump held, and nothing added after it.
expect_restored() {
  [ "$(sql "select to_regclass('public.added_after_the_dump') is null")" = t ] \
    || fail "$1 left the table added after the dump"
  expect_row
  ok "$1 left nothing added after the dump: the table and the row written after it are gone"
}

# The lines of the restore Job on standard input from its container's args to its security
# context, without their indentation.
job_script() {
  sed -n '/^ *args:$/,/^ *securityContext:$/p' | sed 's/^ *//'
}

# The lines of a restore on standard input that empty the database, without their indentation.
emptying() {
  sed -n '/"BEGIN;"/,/"\\endif"/p' | sed 's/^ *//'
}

# The lines of a restore on standard input that restore the dump and commit only once pg_restore
# has read all of it, without their indentation.
committing() {
  sed -n '/pg_restore --no-owner/,/grep -Fx/p' | sed 's/^ *//'
}
# ---------------------------------------------------------------------------------------------
step "0. The guide's restores run one script, and the help desk keeps what that script empties"
# The Job of Restoring a dump, which the CloudNativePG section reuses, that of To a database of
# your own, and the restore from elsewhere, which differs from them only in reading the dump on
# standard input.
guide_block "#### Restoring a dump" yaml | job_script > "$work/restore-job.txt"
guide_block "### To a database of your own" yaml | job_script > "$work/external-job.txt"
grep -Fx '"  DROP OWNED BY CURRENT_USER;" \' "$work/restore-job.txt" > /dev/null \
  || fail "the restore Job of the guide drops nothing the core's user owns: $(cat "$work/restore-job.txt")"
diff "$work/restore-job.txt" "$work/external-job.txt" > "$work/diff.txt" \
  || fail "the restore Jobs of Restoring a dump and To a database of your own differ: $(cat "$work/diff.txt")"
guide_block "#### Restoring a dump from elsewhere" sh > "$work/elsewhere.txt"
emptying < "$work/restore-job.txt" > "$work/restore-emptying.txt"
emptying < "$work/elsewhere.txt" > "$work/elsewhere-emptying.txt"
[ -s "$work/restore-emptying.txt" ] || fail "the restore Job of the guide empties no database"
diff "$work/restore-emptying.txt" "$work/elsewhere-emptying.txt" > "$work/diff.txt" \
  || fail "the restore from elsewhere empties the database otherwise than the Job: $(cat "$work/diff.txt")"
# The Job's lines that restore and commit, with the dump read from standard input and named
# nowhere, as the restore from elsewhere has them.
committing < "$work/restore-job.txt" | sed -e 's| "/dumps/\$DUMP" \\$| \\|' \
  -e 's|"\\echo restored \$DUMP"$|"\\echo restored"|' -e 's|grep -Fx "restored \$DUMP"$|grep -Fx restored|' \
  > "$work/restore-committing.txt"
committing < "$work/elsewhere.txt" | sed "s|' < hd-20261125T023000Z\.dump\$||" \
  > "$work/elsewhere-committing.txt"
grep -F '"COMMIT;"' "$work/restore-committing.txt" > /dev/null \
  || fail "the restore Job of the guide commits nothing: $(cat "$work/restore-job.txt")"
diff "$work/restore-committing.txt" "$work/elsewhere-committing.txt" > "$work/diff.txt" \
  || fail "the restore from elsewhere restores and commits otherwise than the Job: $(cat "$work/diff.txt")"
ok "the restore Jobs run the same script, and the restore from elsewhere runs it on standard input"
# What that script relies on (docs/kubernetes.md, after Restoring a dump): the help desk keeps all
# it has in the schema public, the only one the first superuser's branch empties, with no
# extension, and no large object, whose restore pg_restore commits in a transaction of its own,
# past the commit of the dump's end.
grep -niE 'create[[:space:]]+(schema|extension)' "$root"/core/migrations/*.sql > "$work/schemas.txt" \
  || true
[ ! -s "$work/schemas.txt" ] || fail "the core's migrations create a schema or an extension, which" \
  "the restore of docs/kubernetes.md does not empty in the chart's own PostgreSQL: change the" \
  "restore, in every copy, and its test: $(cat "$work/schemas.txt")"
grep -rniE '\blo_(creat|create|import|from_bytea|open|put)\b|\boid\b' "$root/core/migrations" \
  "$root/core/src" > "$work/large-objects.txt" || true
[ ! -s "$work/large-objects.txt" ] || fail "the core keeps large objects, which pg_restore restores" \
  "in a transaction of their own: change the restore of docs/kubernetes.md, in every copy, so that" \
  "a failed restore still changes nothing: $(cat "$work/large-objects.txt")"
ok "the core's migrations create no schema and no extension, and the core keeps no large object"

# ---------------------------------------------------------------------------------------------
step "Tools"
kind version
helm version --short
kubectl version --client

step "Create the kind cluster $cluster and load the core's image $core_image"
kind create cluster --name "$cluster" --wait 180s
kind load docker-image "$core_image" --name "$cluster"
# For the guide's commands, which name no context.
kind get kubeconfig --name "$cluster" > "$work/kubeconfig"
mkdir "$work/guide"

# ---------------------------------------------------------------------------------------------
step "1. Install the chart as the guide does, with the staging example, waiting with --wait"
binding=$(k get storageclass standard -o jsonpath='{.volumeBindingMode}')
if [ "$binding" != WaitForFirstConsumer ]; then
  fail "kind's StorageClass binds volumes $binding: the install would not show the claim waiting"
fi
if kubectl --context "$context" get crd clusters.postgresql.cnpg.io > /dev/null 2>&1; then
  fail "the cluster knows CloudNativePG's Cluster: the install would not show it needs no operator"
fi
# docs/kubernetes.md, "The namespace" and "Secrets to create": the namespace first, then its
# Secrets (the guide's mail Secret, which the staging example's test mail server leaves unused).
kubectl --context "$context" create namespace "$namespace"
k create secret generic hd-mail \
  --from-literal=imap-url='imaps://helpdesk%40example.com:PASSWORD@imap.example.com/INBOX' \
  --from-literal=smtp-url='smtps://helpdesk%40example.com:PASSWORD@smtp.example.com'
ok "the namespace $namespace and the Secret hd-mail created, as the guide says"
# "Install": --create-namespace, with the namespace already there.
h install hd "$chart" --create-namespace "${values[@]}" --wait --timeout 600s
phase=$(k get pvc hd-dumps -o jsonpath='{.status.phase}')
[ "$phase" = Bound ] || fail "the dumps' claim is $phase after the install"
ok "helm install --wait ended, into the namespace created before, with the dumps' claim bound \
before any dump"
ready
ok "the database and the core are ready"

# The kubelet says of each image whether it pulled it or found it on the node.
k get events --field-selector reason=Pulled \
  -o jsonpath='{range .items[*]}{.message}{"\n"}{end}' > "$work/pulled.txt"
grep -F "\"$core_image\"" "$work/pulled.txt" > "$work/core-pulled.txt" \
  || fail "no event about the core's image: $(cat "$work/pulled.txt")"
if grep -vqF 'already present on machine' "$work/core-pulled.txt"; then
  fail "the core's image was pulled, not the one loaded into the cluster: $(cat "$work/core-pulled.txt")"
fi
ok "the core runs the image loaded into the cluster: $(sed -n 1p "$work/core-pulled.txt")"

health

# The line of the core's log that names the choice.
k logs deployment/hd-core -c core > "$work/core.log"
warning=$(grep -m 1 -F 'sslmode disable (set by HD_DATABASE_SSLMODE)' "$work/core.log" || true)
[ -n "$warning" ] || fail "the core's log does not name the connection without TLS"
ok "the core's log names the choice: $warning"

sql "create table standalone_install_check (note text)" > /dev/null
sql "insert into standalone_install_check values ('$note')" > /dev/null
expect_row

step "1a. The database dumps are on by default: take one now"
k get cronjob hd-dumps -o name
k create job --from=cronjob/hd-dumps hd-dump-now
k wait --for=condition=complete job/hd-dump-now --timeout=300s
k logs job/hd-dump-now | tee "$work/dump.txt"
grep -q '^dumped hd-.*\.dump' "$work/dump.txt" || fail "the dump job did not write a dump"
ok "pg_dump reached the database with the generated password and wrote a dump"

step "1b. With the NetworkPolicy, a pod that is neither the core nor the dumps gets no answer"
image=$(k get statefulset hd-postgresql -o jsonpath='{.spec.template.spec.containers[0].image}')

# database_answer POD LABELS: runs a pod with these labels that asks the database's Service
# whether it accepts connections. Leaves in $code how the pod ended (pg_isready's own status: 0
# when the server accepts connections, 2 when nothing answers; 9 when the pod cannot even resolve
# the Service's name) and in $answer what it printed: the address the name resolved to, then
# pg_isready's line.
database_answer() {
  local pod=$1 labels=$2 phase attempt
  k run "$pod" --image="$image" --restart=Never --labels="$labels" --command -- sh -c \
    'getent hosts hd-postgresql || exit 9; pg_isready -h hd-postgresql -p 5432 -t 10' > /dev/null
  for attempt in $(seq 60); do
    phase=$(k get pod "$pod" -o jsonpath='{.status.phase}')
    if [ "$phase" = Succeeded ] || [ "$phase" = Failed ]; then
      break
    fi
    sleep 2
  done
  answer=$(k logs "$pod" | tr '\n' ' ')
  code=$(k get pod "$pod" -o jsonpath='{.status.containerStatuses[0].state.terminated.exitCode}')
  k delete pod "$pod" > /dev/null
}

service_address=$(k get service hd-postgresql -o jsonpath='{.spec.clusterIP}')

database_answer outsider run=outsider
# The name resolved, so that no answer is the policy's doing and not the name service's.
grep -qF "$service_address " <<< "$answer" \
  || fail "the outsider did not resolve hd-postgresql to $service_address (ended with '$code'): $answer"
[ "$code" = 2 ] || fail "the outsider's pg_isready ended with '$code' ($answer), expected 2: no answer"
ok "the outsider resolved the Service's name and got no answer (pg_isready ended with 2: $answer)"

# What the guide tells whoever restores a dump by hand: a pod with the labels of the dumps.
database_answer restorer \
  app.kubernetes.io/name=hd,app.kubernetes.io/instance=hd,app.kubernetes.io/component=dumps
[ "$code" = 0 ] || fail "a pod with the dumps' labels ended with '$code' ($answer), expected 0"
ok "a pod with the labels of the dumps reaches the database (pg_isready ended with 0: $answer)"

step "1c. The first sign-in, as the guide gives it"
# docs/kubernetes.md, "Install": the commands that show the pods' addresses, and the parts of the
# pod network the nodes have, for trustedProxies; the core's pod stands for the ingress
# controller's, which the cluster does not run.
core_address=$(k get pods -l app.kubernetes.io/component=core -o jsonpath='{.items[0].status.podIP}')
kubectl --context "$context" get pods -A -o wide > "$work/pods.txt"
grep -qE "^$namespace +hd-core-[^ ]+ .* $core_address " "$work/pods.txt" \
  || fail "kubectl get pods -A -o wide does not show the core's pod at $core_address: $(cat "$work/pods.txt")"
ok "kubectl get pods -A -o wide shows the core's pod at $core_address"
networks=$(kubectl --context "$context" get nodes -o jsonpath='{.items[*].spec.podCIDR}{"\n"}')
# in_network ADDRESS NETWORK: whether an IPv4 address is in a network such as 192.0.2.0/24.
in_network() {
  local a b c d n w x y z bits=${2#*/}
  IFS=. read -r a b c d <<< "$1"
  IFS=. read -r w x y z <<< "${2%/*}"
  n=$(( (a << 24 | b << 16 | c << 8 | d) ^ (w << 24 | x << 16 | y << 8 | z) ))
  [ "$bits" -eq 0 ] || [ $(( n >> (32 - bits) )) -eq 0 ]
}
covered=""
for network in $networks; do
  if in_network "$core_address" "$network"; then
    covered=$network
  fi
done
[ -n "$covered" ] || fail "the pod network '$networks' does not cover the core's pod at $core_address"
ok "the nodes' pod network $networks covers the core's pod at $core_address"

# "The first sign-in": the wait for the core, then the port-forward of the chart's notes.
k rollout status deploy/hd-core
start_forward
status=$(curl -sS -o "$work/index.html" -w '%{http_code}' "http://127.0.0.1:$port/" \
  2> "$work/curl.txt") || status=""
[ "$status" = 200 ] || fail "the UI answered '$status': $(cat "$work/curl.txt" "$work/port-forward.log")"
grep -qF '<div id="root">' "$work/index.html" || fail "/ is not the UI: $(head -c 300 "$work/index.html")"
ok "the port-forward reaches the UI"

# The guide's command, as it is: the first agent's password is generated and printed.
k exec deploy/hd-core -- hd agent add agent@example.com --name "Ada Agent" > "$work/agent.txt"
agent_password=$(sed -n 's/^password: //p' "$work/agent.txt")
[ -n "$agent_password" ] || fail "hd agent add printed no password: $(cat "$work/agent.txt")"
ok "hd agent add, as the guide gives it, printed the first agent's password"

# The session cookie is Secure, which curl does not send back over http: it is read from the
# headers and sent as one, as a browser does to localhost.
status=$(curl -sS -o "$work/answer.txt" -D "$work/headers.txt" -w '%{http_code}' \
  -H 'Content-Type: application/json' \
  --data "{\"email\":\"agent@example.com\",\"password\":\"$agent_password\"}" \
  "http://127.0.0.1:$port/api/session")
[ "$status" = 204 ] || fail "the sign-in was answered $status: $(cat "$work/answer.txt")"
token=$(tr -d '\r' < "$work/headers.txt" | sed -n 's/^[Ss]et-[Cc]ookie: hd_session=\([^;]*\).*/\1/p')
[ -n "$token" ] || fail "the sign-in set no session cookie: $(cat "$work/headers.txt")"
status=$(curl -sS -o "$work/session.json" -w '%{http_code}' -H "Cookie: hd_session=$token" \
  "http://127.0.0.1:$port/api/session")
[ "$status" = 200 ] || fail "GET /api/session answered $status: $(cat "$work/session.json")"
grep -qF '"email":"agent@example.com"' "$work/session.json" \
  && grep -qF '"administrator":true' "$work/session.json" \
  || fail "the session is not the first agent's, an administrator: $(cat "$work/session.json")"
ok "signed in through the port-forward as the first agent, an administrator"
stop_forward

step "1d. Restore as the guide does: a broken dump changes nothing, a good one leaves nothing added after it"
# Rows enough for the dump's data to run well past its table of contents, so that the dump cut in
# half below is cut inside its data, after pg_restore has sent part of it on.
sql "create table restore_bulk as select g as id, md5(g::text) as note from generate_series(1, 200000) g" > /dev/null
k create job --from=cronjob/hd-dumps hd-dump-before-restore
k wait --for=condition=complete job/hd-dump-before-restore --timeout=300s
k logs job/hd-dump-before-restore > "$work/dump.txt"
dump=$(sed -n 's/^dumped \(hd-[^;]*\.dump\); kept:$/\1/p' "$work/dump.txt")
[ -n "$dump" ] || fail "the dump job named no dump: $(cat "$work/dump.txt")"
ok "took the dump $dump"

# What changes after the dump: a table, as a newer version's migrations add one, and a row.
later_note="written after the dump"
change_after_dump() {
  sql "create table added_after_the_dump (id integer)" > /dev/null
  sql "insert into standalone_install_check values ('$later_note')" > /dev/null
}
change_after_dump

# Two broken dumps beside it on the dumps' volume, which pg_restore rejects: one that is no dump at
# all, and the dump cut in half, whose table of contents pg_restore reads and whose data it does
# not read to the end. The dump and the cut one are copied off the cluster too, for the restore
# from elsewhere.
k apply -f - > /dev/null <<YAML
apiVersion: v1
kind: Pod
metadata:
  name: hd-break-dumps
spec:
  restartPolicy: Never
  containers:
    - name: break
      image: $image
      command: ["sleep", "infinity"]
      volumeMounts:
        - name: dumps
          mountPath: /dumps
  volumes:
    - name: dumps
      persistentVolumeClaim:
        claimName: hd-dumps
YAML
k wait --for=condition=Ready pod/hd-break-dumps --timeout=300s > /dev/null
k exec hd-break-dumps -- sh -c '
  set -eu
  head -c 100000 /dev/urandom > /dumps/broken-garbage.dump
  head -c $(($(wc -c < "/dumps/$1") / 2)) "/dumps/$1" > /dumps/broken-cut.dump
  pg_restore --list /dumps/broken-cut.dump > /dev/null
  if pg_restore --file=/dev/null /dumps/broken-cut.dump 2> /dev/null; then
    echo "pg_restore reads the dump cut in half to its end" >&2
    exit 1
  fi' sh "$dump" || fail "the broken dumps were not made as they should be"
k exec hd-break-dumps -- cat "/dumps/$dump" > "$work/dump-whole"
k exec hd-break-dumps -- cat /dumps/broken-cut.dump > "$work/dump-cut"
k delete pod hd-break-dumps --wait=false > /dev/null
ok "broken-garbage.dump and broken-cut.dump beside $dump, whose table of contents pg_restore reads"

k scale deploy/hd-core --replicas=0
for broken in broken-garbage.dump broken-cut.dump; do
  restore_job "$broken"
  k apply -f "$work/guide/hd-restore.yaml" > /dev/null
  k wait --for=condition=failed job/hd-restore --timeout=300s > /dev/null
  k logs job/hd-restore > "$work/restore.txt"
  k delete job hd-restore > /dev/null
  grep -F 'pg_restore: error:' "$work/restore.txt" > /dev/null \
    || fail "the restore Job of $broken did not fail on pg_restore: $(cat "$work/restore.txt")"
  expect_unchanged "the guide's restore Job of $broken ($(tr '\n' ' ' < "$work/restore.txt"))"
done

# "Restoring a dump from elsewhere": the cut dump, on standard input, under the guide's name.
guide_block "#### Restoring a dump from elsewhere" yaml > "$work/guide/hd-restore-pod.yaml"
from_elsewhere=$(guide_block "#### Restoring a dump from elsewhere" sh)
cp "$work/dump-cut" "$work/guide/hd-20261125T023000Z.dump"
if guide_commands "$from_elsewhere" > "$work/restore.txt" 2>&1; then
  fail "the guide's restore from elsewhere of the cut dump went through: $(cat "$work/restore.txt")"
fi
k delete pod hd-restore > /dev/null
grep -F 'pg_restore: error:' "$work/restore.txt" > /dev/null \
  || fail "the restore from elsewhere of the cut dump did not fail on pg_restore: $(cat "$work/restore.txt")"
expect_unchanged "the guide's restore from elsewhere of the cut dump ($(tr '\n' ' ' < "$work/restore.txt"))"

# The guide's restore, its commands as they are: the core stopped, the Job, the core started.
restore_job "$dump"
guide_commands "$(guide_block "#### Restoring a dump" sh)" > "$work/restore.txt" 2>&1 \
  || fail "the guide's restore of $dump failed: $(cat "$work/restore.txt")"
grep -Fx "restored $dump" "$work/restore.txt" > /dev/null \
  || fail "the guide's restore of $dump did not say restored: $(cat "$work/restore.txt")"
ready
expect_restored "the guide's restore Job of $dump"
health

# And from elsewhere, the whole dump.
change_after_dump
cp "$work/dump-whole" "$work/guide/hd-20261125T023000Z.dump"
k scale deploy/hd-core --replicas=0
guide_commands "$from_elsewhere" > "$work/restore.txt" 2>&1 \
  || fail "the guide's restore from elsewhere of $dump failed: $(cat "$work/restore.txt")"
grep -Fx restored "$work/restore.txt" > /dev/null \
  || fail "the guide's restore from elsewhere did not say restored: $(cat "$work/restore.txt")"
k scale deploy/hd-core --replicas=1
ready
expect_restored "the guide's restore from elsewhere of $dump"
health

password_before=$(password_fingerprint)
claim_before=$(claim_uid)
core_before=$(core_pod_uid)
database_before=$(k get pod hd-postgresql-0 -o jsonpath='{.metadata.uid}')
echo "    the password's fingerprint: $password_before; the volume claim: $claim_before"

# ---------------------------------------------------------------------------------------------
step "2. Upgrade the release to a later version of the chart"
# The dump that docs/kubernetes.md, "Upgrades", takes before upgrading: the way back of 2a. It is
# the section's second block of commands, after the upgrade itself; the job it creates says so.
guide_block "## Upgrades" sh 2 > "$work/before-upgrade.sh"
grep -F 'create job --from=cronjob/hd-dumps hd-dump-before-upgrade' "$work/before-upgrade.sh" \
  > /dev/null || fail "the second block of Upgrades is not the dump before upgrading: $(cat "$work/before-upgrade.sh")"
guide_commands "$(cat "$work/before-upgrade.sh")" > "$work/dump.txt" 2>&1 \
  || fail "the guide's dump before the upgrade failed: $(cat "$work/dump.txt")"
before_upgrade=$(sed -n 's/^dumped \(hd-[^;]*\.dump\); kept:$/\1/p' "$work/dump.txt")
[ -n "$before_upgrade" ] || fail "the guide's dump before the upgrade named no dump: $(cat "$work/dump.txt")"
ok "took the dump $before_upgrade before the upgrade, as the guide does"
# A copy of the chart with a later version, as the next release's chart is to this one's: its
# labels change, which a StatefulSet accepts only outside its selector and its volume claim.
cp -r "$chart" "$work/later"
sed -i 's/^version:.*/version: 99.0.0/' "$work/later/Chart.yaml"
h upgrade hd "$work/later" "${values[@]}"
ready
h list
[ "$(h list -o json | grep -c '"chart":"hd-99.0.0"')" = 1 ] || fail "the release is not at the later chart"
ok "the release is at the later chart, and the database and the core are ready"

[ "$(core_pod_uid)" != "$core_before" ] || fail "the upgrade did not start a new core"
ok "the upgrade started a new core"
[ "$(password_fingerprint)" = "$password_before" ] || fail "the upgrade changed the generated password"
ok "the password is the same after the upgrade (fingerprint $(password_fingerprint))"
[ "$(claim_uid)" = "$claim_before" ] || fail "the upgrade replaced the database's volume claim"
ok "the database's volume claim is the same"
[ "$(k get pod hd-postgresql-0 -o jsonpath='{.metadata.uid}')" = "$database_before" ] \
  || fail "the upgrade restarted the database, though nothing of its own changed"
ok "the database was not restarted: nothing of its own changed"
health
expect_row

step "2a. Go back to the previous version as the guide does, with the dump taken before the upgrade"
# What the later version's migrations would leave: a table of its own, and a migration the
# previous core does not know, on which it refuses to start.
sql "create table added_by_the_later_version (id integer)" > /dev/null
sql "insert into _sqlx_migrations (version, description, success, checksum, execution_time)
  values (9999, 'added by the later version', true, decode('00', 'hex'), 0)" > /dev/null
restore_job "$before_upgrade"
for n in 1 2 3; do
  guide_block "### Going back to the previous version" sh "$n"
done > "$work/back.sh"
guide_commands "$(cat "$work/back.sh")" > "$work/back.txt" 2>&1 \
  || fail "the guide's way back failed: $(cat "$work/back.txt")"
grep -Fx "restored $before_upgrade" "$work/back.txt" > /dev/null \
  || fail "the guide's way back did not restore $before_upgrade: $(cat "$work/back.txt")"
earlier=$(sed -n 's/^version: *//p' "$chart/Chart.yaml" | tr -d '\r')
[ "$(h list -o json | grep -c "\"chart\":\"hd-$earlier\"")" = 1 ] \
  || fail "the release is not back at the chart $earlier: $(h list)"
ok "the release is back at the chart $earlier, and its core started on the dump of before the upgrade"
[ "$(sql "select to_regclass('public.added_by_the_later_version') is null")" = t ] \
  || fail "the way back left the table of the later version"
[ "$(sql "select count(*) from _sqlx_migrations where version = 9999")" = 0 ] \
  || fail "the way back left the migration of the later version"
ok "nothing of the later version's schema is left: neither its table nor its migration"
ready
health
expect_row

step "2b. An upgrade that moves the generated password to another key is refused"
# It would generate another password under that key, which the database does not accept.
if h upgrade hd "$work/later" "${values[@]}" --set postgresql.standalone.secretKey=other \
  > "$work/refused.txt" 2>&1; then
  fail "the upgrade with another postgresql.standalone.secretKey went through"
fi
refusal='the Secret hd-postgresql holds the generated password of the chart'"'"'s own PostgreSQL, but not under the key "other" (postgresql.standalone.secretKey)'
grep -qF "$refusal" "$work/refused.txt" \
  || fail "the upgrade was refused with another message: $(cat "$work/refused.txt")"
ok "refused: $(grep -m 1 -oF "$refusal" "$work/refused.txt")"
[ "$(password_fingerprint)" = "$password_before" ] || fail "the refused upgrade changed the password"
[ "$(k get secret hd-postgresql -o jsonpath='{.data.other}')" = "" ] \
  || fail "the refused upgrade added the other key to the Secret"
ok "the Secret is unchanged after the refused upgrade"

# ---------------------------------------------------------------------------------------------
step "3. Uninstall the release"
h uninstall hd --wait --timeout 300s
for attempt in $(seq 90); do
  if [ -z "$(k get pods -l app.kubernetes.io/instance=hd -o name)" ]; then
    break
  fi
  sleep 2
done
[ -z "$(k get statefulsets,deployments,pods -l app.kubernetes.io/instance=hd -o name)" ] \
  || fail "the release's workloads are still there"
ok "the core and the database are gone"
k get persistentvolumeclaims
[ "$(claim_uid)" = "$claim_before" ] || fail "the database's volume claim is not there after helm uninstall"
[ "$(k get persistentvolumeclaim data-hd-postgresql-0 -o jsonpath='{.status.phase}')" = Bound ] \
  || fail "the database's volume claim is no longer bound to its volume"
ok "the database's volume claim data-hd-postgresql-0 is still there, bound to its volume"
[ "$(password_fingerprint)" = "$password_before" ] || fail "the password's Secret is not there after helm uninstall"
ok "the password's Secret is still there, with the same password"

# ---------------------------------------------------------------------------------------------
step "4. Install again under the same name"
h install hd "$chart" "${values[@]}"
ready
[ "$(password_fingerprint)" = "$password_before" ] || fail "installing again changed the password"
ok "the password is the same after installing again"
[ "$(claim_uid)" = "$claim_before" ] || fail "installing again made another volume claim"
ok "the database runs on the volume that was kept"
health
expect_row

echo
echo "The standalone install passed: install, restores, upgrade, the way back, uninstall and install again."
