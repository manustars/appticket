#!/usr/bin/env bash
# Checks that no fixed port the tests or the development services listen on is 32768 or above:
# from there up Linux hands ports out to outgoing connections, so that on a CI runner the port is
# now and then taken when the test wants it ("address already in use"). docs/development.md says
# how a new one is chosen.
#
# It reads the files git tracks, but the lock files and docs/research, a record of its day, and
# finds a number from 32768 to 65535 written as a port of this machine:
# - after 127.0.0.1, 0.0.0.0, localhost, [::1] or [::] and a colon, or a comma as Rust gives an
#   address and its port: ("127.0.0.1", <port>), ([127, 0, 0, 1], <port>);
# - before a colon and a container's port, as compose.yaml and -p publish one (<port>:5432);
# - after the word port or ports, alone or as the last part of a name (HTTP_PORT, http-port,
#   nodePort, but not support or import), and the signs between them: PORT:-<port>,
#   HD_HTTP_PORT=<port>, .port(<port>), --port <port>, SMTP_PORT: u16 = <port>.
# Ports of other hosts and other numbers are left alone. It does not see a port written in another
# way, or computed from another one, as scripts/test-compose.sh does from PORT.
#
# Usage:
#   bash scripts/fixed-ports.sh
#
# Needs bash, a POSIX awk and git. It prints a line for the sample and one for the repository's
# files, and exits with 1 when it finds such a port.
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=scripts/cases.sh
source scripts/cases.sh

# high_ports FILE...: each such port of a FILE, as `<file>:<line>\t<port>`.
high_ports() {
  awk '
    /[0-9][0-9][0-9][0-9][0-9]/ {
      line = $0
      end = 0
      while (match(substr(line, end + 1), /[0-9]+/)) {
        start = end + RSTART
        end = start + RLENGTH - 1
        if (RLENGTH != 5) continue
        number = substr(line, start, 5) + 0
        if (number < 32768 || number > 65535) continue
        before = substr(line, 1, start - 1)
        after = substr(line, end + 1)
        if (tolower(before) ~ /(127\.0\.0\.1|0\.0\.0\.0|localhost|\[::1?\])(:|"?, *)$/ \
            || before ~ /\[(127|0), *0, *0, *[01]\], *$/ \
            || before ~ /(^|[^0-9A-Za-z])(port|PORT)[sS]?(: *u16)?[^0-9A-Za-z]+$/ \
            || before ~ /Ports?(: *u16)?[^0-9A-Za-z]+$/ \
            || (before ~ /(^|[^0-9A-Za-z.:_-])$/ && after ~ /^:[0-9][0-9]+([^0-9:.]|$)/))
          print FILENAME ":" FNR "\t" number
      }
    }
  ' "$@"
}

# What the check finds in a sample of each shape: the ports it looks for, and what it lets be.
sample=$(mktemp)
trap 'rm -f "$sample"' EXIT
cat > "$sample" <<'SAMPLE'
postgres://hd:hd@127.0.0.1:32768/hd
http://localhost:65535/ and 0.0.0.0:40001 and [::1]:40002
docker run -p 40003:5432 image
    ports: ["40004:3025", "40005:3143"]
      - "40006:80"
port=${PORT:-40007}
HD_HTTP_PORT=40008
.port(40009)
port-forward --port 40010
TcpStream::connect(("127.0.0.1", 40011))
SocketAddr::from(([127, 0, 0, 1], 40012))
const SMTP_PORT: u16 = 40013;
      nodePort: 40014
postgres://hd:hd@127.0.0.1:32767/hd
port=${PORT:-25479}
      - "127.0.0.1:25432:5432"
https://intranet.example.com:40015
support (55432), import 40001, transport: 40002
192.0.2.10:50000
{"size": "65024", "triggerid": "34001"}
a port from 65536 to 99999, 127.0.0.1:65536
exposes 400120:80 and 127.0.0.1:400130
SAMPLE
expected="$sample:1	32768
$sample:2	65535
$sample:2	40001
$sample:2	40002
$sample:3	40003
$sample:4	40004
$sample:4	40005
$sample:5	40006
$sample:6	40007
$sample:7	40008
$sample:8	40009
$sample:9	40010
$sample:10	40011
$sample:11	40012
$sample:12	40013
$sample:13	40014"
found=$(high_ports "$sample")
[ "$found" = "$expected" ] \
  || problem "in a sample, it finds:"$'\n'"$found"$'\n'"    where it should find:"$'\n'"$expected"
finish "the check finds the ports it looks for, and lets other numbers be"

# This script is left out for its own sample.
mapfile -t files < <(git grep -lI '' -- . ':!*.lock' ':!*package-lock.json' ':!docs/research' \
  ':!scripts/fixed-ports.sh')
[ "${#files[@]}" -gt 0 ] || problem "no file found: the check would find nothing"
found=$(high_ports "${files[@]}")
while IFS=$'\t' read -r place port; do
  [ -z "$place" ] \
    || problem "$place: port $port is in the range Linux gives to outgoing connections; take one below 32768 (docs/development.md)"
done <<< "$found"
finish "${#files[@]} files: no fixed port of this machine from 32768 up"

summary
