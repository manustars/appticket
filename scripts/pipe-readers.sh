#!/usr/bin/env bash
# Checks that the scripts in scripts/ (scripts/*.sh, which CI runs or which a script CI runs
# sources) end no pipeline with one of the readers that stop early it knows: they run under
# set -o pipefail, where `cmd | grep -q text` can fail although the text is there, since grep -q
# exits at the first match, cmd dies of SIGPIPE on its next write, and the pipeline's status is
# cmd's, depending on timing. The inline run: steps of the workflows, which run without pipefail,
# are not checked. The readers it knows, after a single | (not ||), in a pipeline split over
# lines too (a | or a \ at the end of a line):
# - grep with -q, -m, -l or -L, alone or in a group of short options (-Fq, -m1), --quiet,
#   --silent, --max-count, --files-with-matches or --files-without-match;
# - head;
# - awk whose program holds the word exit.
# Other readers that stop early, such as sed with its q command, are not checked. Each reader it
# finds is to read all its input instead (grep ... > /dev/null, grep -c, sed -n 1p for head -n 1,
# an awk that sets a flag and skips the rest rather than exit, or the output captured in a
# variable and grep run on a here-string), or to have a comment saying "safe under pipefail" and
# why, on its lines or right above them. Greps on files and here-strings (<<<) are not pipelines.
# Comments and here-documents are skipped; of text in single quotes only the words are read, such
# as an awk program's exit; text in double quotes is read whole, for a command substitution in
# it, so that a | there, in a message or a case pattern, counts as a pipe: a "safe under pipefail"
# comment is the way out.
#
# Usage:
#   bash scripts/pipe-readers.sh
#
# Needs bash, a POSIX awk and git. It prints one line per script and exits with 1 when a reader
# stops early without such a comment, or when a script leaves a quote or here-document open.
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=scripts/cases.sh
source scripts/cases.sh

# readers FILE: each reader of FILE that stops early, as `<file>:<line>\t<reader>\t<hit|kept>`, at
# the first line of its pipeline, kept when a comment says it is safe under pipefail; and, as
# `<file>:<line>\t<quote|here-document>\topen`, a quote or here-document that FILE leaves open,
# which would have hidden the rest of it from the check.
readers() {
  awk '
    END {
      if (quote != "") print FILENAME ":" first "\tquote\topen"
      else if (heredoc != "") print FILENAME ":" opened "\there-document\topen"
    }
    function check(   s, n, segment, i, command, m, word, j, start) {
      s = text
      # A || ends a command, as a ; does, and is no pipe.
      gsub(/\|\|/, ";", s)
      n = split(s, segment, "|")
      for (i = 2; i <= n; i++) {
        # The command after the pipe (or a |&), up to the end of its words.
        command = segment[i]
        sub(/^&/, "", command)
        if (match(command, /[;&)]/)) command = substr(command, 1, RSTART - 1)
        m = split(command, word, /[ \t]+/)
        start = (word[1] == "") ? 2 : 1
        if (word[start] == "head") {
          found("head")
        } else if (word[start] == "grep") {
          for (j = start + 1; j <= m && word[j] != "--"; j++)
            if (word[j] ~ /^-[A-Za-z]*[qmlL]/ \
                || word[j] ~ /^--(quiet|silent|max-count|files-with)/) {
              found("grep " word[j])
              break
            }
        } else if (word[start] == "awk") {
          for (j = start + 1; j <= m; j++)
            if (word[j] == "exit") {
              found("awk with exit")
              break
            }
        }
      }
    }
    function found(reader) {
      print FILENAME ":" first "\t" reader "\t" (safe ? "kept" : "hit")
    }
    function flush() {
      if (text != "") check()
      text = ""
      safe = 0
    }
    heredoc != "" {
      line = $0
      sub(/\r$/, "", line)
      if (strip) sub(/^\t+/, "", line)
      if (line == heredoc) heredoc = ""
      next
    }
    {
      sub(/\r$/, "")
      if (text == "" && quote == "") {
        if ($0 ~ /^[ \t]*#/) {
          if (tolower($0) ~ /safe under pipefail/) above = 1
          next
        }
        if ($0 ~ /^[ \t]*$/) { above = 0; next }
        first = FNR
        safe = above
        above = 0
      }
      # The line with a Q where a quote opens, without its comment, and of the text in single
      # quotes only its words, such as the exit of an awk program.
      out = ""
      continued = 0
      len = length($0)
      for (i = 1; i <= len; i++) {
        c = substr($0, i, 1)
        if (quote == "'\''") {
          if (c == "'\''") quote = ""
          else out = out (c ~ /[A-Za-z0-9_]/ ? c : " ")
        } else if (quote == "\"") {
          if (c == "\\") i++
          else if (c == "\"") quote = ""
          else out = out c
        } else if (c == "\\") {
          if (i == len) continued = 1
          i++
          out = out " "
        } else if (c == "'\''" || c == "\"") {
          quote = c
          out = out "Q "
        } else if (c == "#" && (i == 1 || substr($0, i - 1, 1) ~ /[ \t;|&(]/)) {
          if (tolower(substr($0, i)) ~ /safe under pipefail/) safe = 1
          break
        } else {
          out = out c
        }
      }
      text = text " " out
      if (out ~ /(^|[^<])<<-?[ \t]*[A-Za-z_Q]/ \
          && match($0, /(^|[^<])<<-?[ \t]*['\''"]?[A-Za-z_][A-Za-z_0-9]*/)) {
        heredoc = substr($0, RSTART, RLENGTH)
        sub(/^[^<]*<</, "", heredoc)
        strip = sub(/^-/, "", heredoc)
        gsub(/[ \t'\''"]/, "", heredoc)
        opened = FNR
        flush()
      } else if (!continued && quote == "" && text !~ /\|[ \t]*$/) {
        flush()
      }
    }
  ' "$@"
}

# What the check finds in a sample of each shape: the readers it looks for, and those it lets be.
sample=$(mktemp)
trap 'rm -f "$sample"' EXIT
cat > "$sample" <<'SAMPLE'
logs | grep -q text
logs | grep -Fq text
logs | grep -m1 text
logs | grep --quiet text
logs | grep --max-count=1 text
logs |
  grep -qE text
logs \
  | head -n 1
first=$(logs | head -n 1)
logs | grep text > /dev/null
logs | grep -c text
grep -q text <<< "$logs"
grep -q text file
logs || grep -q text
echo 'logs | grep -q text'
# logs | grep -q text
# Safe under pipefail: logs writes one line, in one go.
logs | grep -q text
logs | head -n 1 || true  # safe under pipefail: only what head prints is used.
logs |
  # A comment inside a pipeline.
  grep -q text
first="$(logs | head -n 1)"
lines='a quoted string
over two lines'
logs | grep -q text
logs | grep -l text
logs | awk '/text/ { print; exit }'
logs | awk -v n=1 '
  /text/ { exit }
'
logs | awk '{ print }'
awk '/text/ { exit }' file
SAMPLE
expected="$sample:1	grep -q	hit
$sample:2	grep -Fq	hit
$sample:3	grep -m1	hit
$sample:4	grep --quiet	hit
$sample:5	grep --max-count=1	hit
$sample:6	grep -qE	hit
$sample:8	head	hit
$sample:10	head	hit
$sample:19	grep -q	kept
$sample:20	head	kept
$sample:21	grep -q	hit
$sample:24	head	hit
$sample:27	grep -q	hit
$sample:28	grep -l	hit
$sample:29	awk with exit	hit
$sample:30	awk with exit	hit"
found=$(readers "$sample")
[ "$found" = "$expected" ] \
  || problem "in a sample, it finds:"$'\n'"$found"$'\n'"    where it should find:"$'\n'"$expected"
finish "the check finds the readers it looks for, and lets the others be"

mapfile -t files < <(git ls-files 'scripts/*.sh')
fix="let it read all its input (grep ... > /dev/null, sed -n 1p for head -n 1, a flag in place"
fix+=" of awk's exit), or say in a comment why it is safe under pipefail"
for file in "${files[@]}"; do
  kept=0
  found=$(readers "$file")
  while IFS=$'\t' read -r place reader verdict; do
    case $verdict in
      kept) kept=$((kept + 1)) ;;
      open) problem "$place: a $reader opened here is never closed; the check reads no further" ;;
      hit) problem "$place: $reader after a pipe can stop early, and fail the pipeline; $fix" ;;
    esac
  done <<< "$found"
  finish "$file: no reader after a pipe stops early ($kept said safe under pipefail)"
done

[ "${#files[@]}" -gt 0 ] || problem "no script found: the check would find nothing"
finish "${#files[@]} scripts read"

summary
