#!/usr/bin/env bash
# Names a release and writes its notes (.github/workflows/release.yml, docs/releases.md).
#
#   tools/release.sh next-tag              # v0.1.4: the patch after the last tag on Cargo.toml's line
#   tools/release.sh notes TAG HEAD OUT    # OUT/title.txt and OUT/body.md
#
# The release line is MAJOR.MINOR of [workspace.package] version in Cargo.toml: 0.1.0 there means
# tags v0.1.0, v0.1.1, ... The patch in the file is never bumped: the workflow gives the build its
# version. For a new line, change the file to 0.2.0.
# Notes list the commits since the tag before HEAD by their titles: "feat: ..." under New,
# "fix: ..." under Fixed, the others (docs, chore, refactor, ...) are left out.
# Needs git history with tags.
set -euo pipefail
cd "$(dirname "$0")/.."

line() {
  sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\([0-9]*\.[0-9]*\)\..*/\1/p' Cargo.toml | head -1
}

next_tag() {
  local line last
  line=$(line)
  [[ -n "$line" ]] || { echo "no [workspace.package] version in Cargo.toml" >&2; exit 1; }
  last=$(git tag --list "v$line.*" | sed -n "s/^v${line//./\\.}\.\([0-9][0-9]*\)$/\1/p" | sort -n | tail -1)
  echo "v$line.$(( ${last:--1} + 1 ))"
}

# The commits of one kind as bullets: "feat(cookies): add a jar" -> "- Add a jar (4e5d2f2)".
bullets() {
  local kind=$1 range=$2
  git log --no-merges --reverse --format='%h%x09%s' "$range" |
    awk -F '\t' -v kind="$kind" '
      {
        title = $2
        if (!match(title, "^" kind "(\\([^)]*\\))?!?:[ \t]*")) next
        title = substr(title, RLENGTH + 1)
        sub(/[ \t.]+$/, "", title)
        if (title == "") next
        print "- " toupper(substr(title, 1, 1)) substr(title, 2) " (" $1 ")"
      }'
}

notes() {
  local tag=$1 head=$2 out=$3 previous range new fixed
  mkdir -p "$out"
  previous=$(git describe --tags --abbrev=0 --match 'v[0-9]*' "$head" 2>/dev/null || true)
  range=${previous:+$previous..}$head
  new=$(bullets feat "$range")
  fixed=$(bullets fix "$range")
  echo "REST Manager ${tag#v}" > "$out/title.txt"
  {
    [[ -n "$previous" ]] || printf 'The first release of REST Manager.\n\n'
    [[ -n "$new$fixed" || -z "$previous" ]] || printf 'Rebuilt from the latest main.\n\n'
    [[ -z "$new" ]] || printf '### New\n%s\n\n' "$new"
    [[ -z "$fixed" ]] || printf '### Fixed\n%s\n\n' "$fixed"
    cat <<'FOOTER'
### Install
Download the archive for your system below and extract it.
- **macOS**: move `REST Manager.app` to Applications. It is not notarized by Apple, so before the first start run `xattr -dr com.apple.quarantine "/Applications/REST Manager.app"`.
- **Linux, Windows**: run `rest-manager`.

`SHA256SUMS` has the checksums of the archives.
FOOTER
  } > "$out/body.md"
}

case "${1:-}" in
  next-tag) next_tag ;;
  notes) [[ $# == 4 ]] || { echo "usage: $0 notes TAG HEAD OUT" >&2; exit 1; }; notes "$2" "$3" "$4" ;;
  *) echo "usage: $0 next-tag | notes TAG HEAD OUT" >&2; exit 1 ;;
esac
