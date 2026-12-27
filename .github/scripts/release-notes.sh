#!/usr/bin/env bash
# Checks that this code can be released and writes the release text (used by release.yml).
# Usage, from the repo root: release-notes.sh <latest released tag, e.g. v0.2.0> <output file>
set -euo pipefail
latest=$1 out=$2
fail() { echo "::error::$1"; exit 1; }

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' crates/app/Cargo.toml | head -n 1)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "The version in crates/app/Cargo.toml ('$version') is not like 1.2.3."
[[ $latest =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "Cannot read the latest release ('$latest')."
newest=$(printf '%s\n' "$version" "${latest#v}" | sort -V | tail -n 1)
[[ $version != "${latest#v}" && $newest == "$version" ]] ||
  fail "Version $version is not newer than the latest release $latest. Raise it in crates/app/Cargo.toml on dev first."

notes=docs/releases/$version.md
grep -q '[^[:space:]]' "$notes" 2>/dev/null || fail "Release notes are missing: write $notes on dev first."

{
  cat "$notes"
  echo
  cat docs/releases/footer.md
  echo
  echo "[All changes since ${latest#v}](https://github.com/frenzyali/rust-vp/compare/$latest...v$version)"
} > "$out"
if [[ -n ${GITHUB_OUTPUT:-} ]]; then echo "version=$version" >> "$GITHUB_OUTPUT"; fi
echo "Ready to release $version (latest is $latest)."
