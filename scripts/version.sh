#!/usr/bin/env bash
# Single source of truth for the project version: [workspace.package] version in rust/Cargo.toml.
# Every crate inherits it, the Python package reads it through maturin (dynamic version),
# and kapetl.__version__ and the User-Agent come from CARGO_PKG_VERSION.
#
#   scripts/version.sh show            print the version
#   scripts/version.sh check [TAG]     check that path dependencies, Cargo.lock and CHANGELOG.md agree;
#                                      with TAG (e.g. v0.2.0), also that the tag names this version
#   scripts/version.sh bump X.Y.Z      set the version everywhere and open a CHANGELOG.md section
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
manifest=$root/rust/Cargo.toml
lock=$root/rust/Cargo.lock
changelog=$root/CHANGELOG.md
crates="kapetl-types kapetl-parse kapetl-net kapetl-store kapetl-documents kapetl kapetl-py"
semver='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?$'

current() {
  awk '/^\[workspace.package\]/{s=1;next} /^\[/{s=0} s && /^version *=/{gsub(/[" ]/,"",$0); sub(/version=/,""); print; exit}' "$manifest"
}

fail() { echo "error: $*" >&2; exit 1; }

check() {
  local v tag=${1:-} bad=0
  v=$(current)
  [[ $v =~ $semver ]] || fail "workspace version '$v' is not SemVer"
  # Path dependencies carry a version for crates.io; it must follow the workspace version.
  while read -r line; do
    dep=$(sed -E 's/^([a-z-]+).*/\1/' <<<"$line")
    dv=$(sed -E 's/.*version = "([^"]+)".*/\1/' <<<"$line")
    if [[ $dv != "$v" ]]; then echo "error: $dep path dependency has version $dv, workspace has $v" >&2; bad=1; fi
  done < <(grep -E '^kapetl-[a-z]+ = \{ path = ' "$manifest")
  for c in $crates; do
    lv=$(awk -v n="$c" '$0=="name = \""n"\""{getline; gsub(/version = |"/,""); print; exit}' "$lock")
    if [[ $lv != "$v" ]]; then echo "error: Cargo.lock has $c $lv, workspace has $v (run cargo update --workspace)" >&2; bad=1; fi
  done
  # crates.io refuses a crate without a description; publish = false crates are not uploaded
  for toml in "$root"/rust/crates/*/Cargo.toml; do
    grep -q '^publish = false' "$toml" && continue
    grep -q '^description = ' "$toml" || { echo "error: ${toml#$root/} has no description (crates.io needs one)" >&2; bad=1; }
  done
  grep -qE "^## \[$(sed 's/[.]/\\./g' <<<"$v")\]" "$changelog" \
    || { echo "error: CHANGELOG.md has no '## [$v]' section" >&2; bad=1; }
  if [[ -n $tag && $tag != "v$v" ]]; then echo "error: tag $tag does not match version $v (expected v$v)" >&2; bad=1; fi
  [[ $bad == 0 ]] || exit 1
  echo "version $v is consistent${tag:+ with tag $tag}"
}

bump() {
  local new=${1:-} old
  [[ $new =~ $semver ]] || fail "usage: scripts/version.sh bump X.Y.Z[-pre] (SemVer)"
  old=$(current)
  [[ $new != "$old" ]] || fail "version is already $new"
  sed -i.bak -E "/^\[workspace.package\]/,/^\[/ s/^version = \"[^\"]+\"/version = \"$new\"/" "$manifest"
  sed -i.bak -E "s/^(kapetl-[a-z]+ = \{ path = \"[^\"]+\", version = )\"[^\"]+\"/\1\"$new\"/" "$manifest"
  rm -f "$manifest.bak"
  (cd "$root/rust" && cargo update --workspace --offline >/dev/null 2>&1 || cargo update --workspace >/dev/null)
  # the fuzz crate is a separate workspace that depends on the crates by path
  if [[ -f $root/rust/fuzz/Cargo.lock ]]; then
    (cd "$root/rust/fuzz" && cargo update --workspace --offline >/dev/null 2>&1 || cargo update --workspace >/dev/null)
  fi
  # Turn [Unreleased] into the new section and open a fresh [Unreleased] above it.
  if ! grep -qE "^## \[$(sed 's/[.]/\\./g' <<<"$new")\]" "$changelog"; then
    awk -v v="$new" -v d="$(date -u +%F)" '
      !done && /^## \[Unreleased\]/ {print; print ""; print "## [" v "] - " d; done=1; next} {print}' \
      "$changelog" >"$changelog.tmp" && mv "$changelog.tmp" "$changelog"
    awk -v v="$new" -v o="$old" '
      /^\[Unreleased\]: / {print "[Unreleased]: https://github.com/develooper1994/kap-cli/compare/v" v "...HEAD";
                           print "[" v "]: https://github.com/develooper1994/kap-cli/compare/v" o "...v" v; next} {print}' \
      "$changelog" >"$changelog.tmp" && mv "$changelog.tmp" "$changelog"
  fi
  check
  echo "next: review CHANGELOG.md, commit \"Release v$new\", merge into dev, then dev into main;"
  echo "      release.yml tags v$new and publishes when it reaches main"
}

case ${1:-} in
  show) current ;;
  check) check "${2:-}" ;;
  bump) bump "${2:-}" ;;
  *) sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
