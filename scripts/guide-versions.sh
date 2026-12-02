#!/usr/bin/env bash
# Checks that a reader of the install guides on main knows which version to install and which
# guide matches it, since the guides on main may describe what no release has yet:
# - in docs/kubernetes.md and docs/compose.md, every section that asks for a version (a command
#   with `--version <version>`, or a line `version=1.2.3` or `old=1.2.3` of a script) links the
#   latest release;
# - each of them gives itself at the version's tag before its first block of commands, which is
#   where a reader starts doing what it says;
# - README.md links the latest release, the tags, the install guides and the guides at a tag.
#
# Usage:
#   bash scripts/guide-versions.sh
#
# Needs bash, awk and grep only. It prints one line per case and exits with 1 when any fails.
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=scripts/cases.sh
source scripts/cases.sh

repository=https://github.com/manustars/appticket
latest="$repository/releases/latest"
# What stands for a version in the guides: a placeholder, or the example version 1.2.3.
placeholder='(<version>|1\.2\.3)'
asks='--version <version>|^ *(old|version)=[0-9]+[.][0-9]+[.][0-9]+$'

# sections FILE: FILE with each line after the level-2 heading it is under, as `<heading>\t<line>`
# (the heading empty before the first one), without carriage returns.
sections() {
  tr -d '\r' < "$1" | awk '/^## / { heading = $0 } { print heading "\t" $0 }'
}

for guide in docs/kubernetes.md docs/compose.md; do
  # The headings of the sections that ask for a version, - standing for the start of the page.
  asking=$(sections "$guide" | awk -F '\t' -v asks="$asks" '$2 ~ asks { print ($1 == "" ? "-" : $1) }' | sort -u)
  count=$(grep -c . <<< "$asking" || true)
  # A reworded version line or command would leave nothing to check.
  [ "$count" -gt 0 ] || problem "$guide: no section asks for a version ($asks): the check would find nothing"
  while [ "$count" -gt 0 ] && IFS= read -r heading; do
    [ "$heading" != - ] || heading=""
    # Read whole before grep -q, which stops at the first match: under pipefail, awk killed by
    # the closed pipe would fail the pipeline.
    text=$(sections "$guide" | awk -F '\t' -v h="$heading" '$1 == h')
    grep -qF -- "($latest)" <<< "$text" \
      || problem "$guide, ${heading:-the start of the page}: asks for a version without linking the latest release ($latest)"
  done <<< "$asking"
  finish "$guide: each section that asks for a version links the latest release ($count sections)"

  first_block=$(tr -d '\r' < "$guide" | grep -nE '^ *```(sh|console)$' | sed -n 1p | cut -d: -f1 || true)
  at_tag=$(tr -d '\r' < "$guide" | grep -nE -- "$repository/blob/v$placeholder/$guide" | sed -n 1p | cut -d: -f1 || true)
  if [ -z "$first_block" ]; then
    problem "$guide has no block of commands: the check would find nothing"
  elif [ -z "$at_tag" ]; then
    problem "$guide does not give itself at the version's tag ($repository/blob/v<version>/$guide)"
  elif [ "$at_tag" -gt "$first_block" ]; then
    problem "$guide gives itself at the version's tag at line $at_tag, after its first block of commands at line $first_block"
  fi
  finish "$guide: gives itself at the version's tag before its first block of commands"
done

readme=$(tr -d '\r' < README.md)
for link in "($latest)" "($repository/tags)" "(docs/deploy.md)" "(docs/kubernetes.md)" \
  "(docs/compose.md)" "$repository/tree/v<version>/docs"; do
  grep -qF -- "$link" <<< "$readme" || problem "README.md does not link $link"
done
finish "README.md links the latest release, the tags, the install guides and the guides at a tag"

summary
