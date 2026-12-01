#!/usr/bin/env bash
# Checks the links between the repository's Markdown pages, so that a section renamed, moved to
# another page or removed leaves no link behind that leads nowhere: every inline link of a page
# that git tracks (`[text](target)`, outside blocks of code and code spans) whose target is not
# an address (`https:`, `mailto:` and the like) leads to a file or directory of the repository,
# and its `#anchor`, when it has one, to a heading of the page it names (or of its own page, for
# `(#anchor)`), as GitHub makes the anchors: the heading's text in lower case, without its
# punctuation, its spaces as dashes, and `-1`, `-2` after the second and later headings of the
# same text. The links of the Compose install's pages that go up out of deploy/compose are
# checked as they are in the repository; scripts/test-package-compose.sh checks what they
# become in the archive.
#
# Usage:
#   bash scripts/guide-links.sh
#
# Needs git, bash 4 or later, a POSIX awk (mawk will do), grep, tr, cut, wc, mktemp, dirname and
# rm. It prints one line per page with links, and exits with 1 when a link leads nowhere, or
# when its anchor is that of a directory, which has no headings.
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=scripts/cases.sh
source scripts/cases.sh

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Each page's lines outside blocks of code, as `<line>\t<text>`, without carriage returns. A
# block opens with a fence of three or more backticks or tildes, indented or not, and closes with
# a fence of the same character, at least as long, with nothing after it: a ``` inside a ````
# block, or a ~~~ inside a ``` block, is a line of the block.
prose() {
  tr -d '\r' < "$1" | awk '
    {
      line = $0
      sub(/^ */, "", line)
      char = substr(line, 1, 1)
      run = 0
      if (char == "`" || char == "~")
        while (substr(line, run + 1, 1) == char) run++
    }
    fence == "" && run >= 3 { fence = char; opened = run; next }
    fence != "" && char == fence && run >= opened && substr(line, run + 1) ~ /^ *$/ {
      fence = ""; next
    }
    fence == "" { print NR "\t" $0 }
  '
}

# anchors PAGE: the anchors of PAGE's headings, one per line, as GitHub makes them.
anchors() {
  prose "$1" | cut -f2- | awk '
    /^#+ / && match($0, /^#+/) && RLENGTH <= 6 {
      text = $0
      sub(/^#+ +/, "", text); sub(/ +#+ *$/, "", text)
      # A link in a heading keeps its text.
      while (match(text, /\[[^]]*\]\([^)]*\)/)) {
        link = substr(text, RSTART, RLENGTH)
        sub(/\]\(.*/, "", link); sub(/^\[/, "", link)
        text = substr(text, 1, RSTART - 1) link substr(text, RSTART + RLENGTH)
      }
      text = tolower(text)
      gsub(/[^a-z0-9 _-]/, "", text)
      gsub(/ /, "-", text)
      anchor = text
      if (text in seen) anchor = text "-" seen[text]
      seen[text]++
      print anchor
    }
  '
}

# links PAGE: PAGE's inline links whose target is no address, as `<line>\t<target>`, the
# target without a title.
links() {
  prose "$1" | awk -F '\t' '
    {
      number = $1
      text = substr($0, length(number) + 2)
      # Code spans hold no links.
      gsub(/`[^`]*`/, "", text)
      while (match(text, /\]\([^) ]+( "[^"]*")?\)/)) {
        target = substr(text, RSTART + 2, RLENGTH - 3)
        text = substr(text, RSTART + RLENGTH)
        sub(/ ".*/, "", target)
        if (target ~ /^[a-z][a-z0-9+.-]*:/ || target ~ /^</) continue
        print number "\t" target
      }
    }
  '
}

git ls-files -- '*.md' > "$work/pages"
[ -s "$work/pages" ] || problem "git tracks no Markdown page"
finish "the repository's Markdown pages ($(wc -l < "$work/pages" | tr -d ' '))"

total=0
declare -A anchors_of=()
read_pages=0
while IFS= read -r page; do
  links "$page" > "$work/links"
  count=$(wc -l < "$work/links" | tr -d ' ')
  [ "$count" -gt 0 ] || continue
  total=$((total + count))
  dir=$(dirname "$page")
  while IFS=$'\t' read -r number target; do
    path=${target%%#*}
    anchor=""
    [[ $target != *'#'* ]] || anchor=${target#*#}
    if [ -z "$path" ]; then
      file=$page
    else
      file="$dir/$path"
      # A path from the root of the repository, which GitHub resolves so.
      [[ $path != /* ]] || file=".$path"
      if [ ! -e "$file" ]; then
        problem "$page:$number: $target: no file $path"
        continue
      fi
    fi
    if [ -n "$anchor" ]; then
      # A directory has no headings of its own: link the page that holds the heading.
      if [ -d "$file" ]; then
        problem "$page:$number: $target: an anchor of a directory, which has no headings"
        continue
      fi
      # An anchor of a file of another kind, such as a line of a file (#L12), is not checked.
      [[ $file == *.md ]] || continue
      # Each page's anchors once, however many links lead to it, in a file numbered in the order
      # the pages are first read.
      if [ -z "${anchors_of[$file]:-}" ]; then
        read_pages=$((read_pages + 1))
        anchors_of[$file]="$work/anchors-$read_pages"
        anchors "$file" > "${anchors_of[$file]}"
      fi
      grep -Fx -- "$anchor" "${anchors_of[$file]}" > /dev/null \
        || problem "$page:$number: $target: no heading of $file has the anchor #$anchor"
    fi
  done < "$work/links"
  finish "$page: $count links lead to their files and headings"
done < "$work/pages"

[ "$total" -gt 0 ] || problem "no link found: the check would find nothing"
finish "the pages hold $total links between them"

summary
