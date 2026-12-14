#!/usr/bin/env bash
# Fails when the commits after $1 change the major version of a dependency
# whose types are part of this crate's API, and none of them is marked
# breaking (`feat!: ...` or a `BREAKING CHANGE:` footer). cargo-semver-checks
# does not see such a change, and release-plz would make a minor release.
#
# Usage: check-breaking-deps.sh <base-commit>
set -euo pipefail

base=$1
public_deps=(reqwest http)

# The version requirement of dependency $2 in Cargo.toml at commit $1.
requirement() {
    git show "$1:Cargo.toml" | python3 -c '
import sys, tomllib
dep = tomllib.load(sys.stdin.buffer)["dependencies"][sys.argv[1]]
print(dep["version"] if isinstance(dep, dict) else dep)' "$2"
}

# The semver-compatible part of a requirement: "1.4" -> "1", "0.13.2" -> "0.13".
major() {
    local version=${1#[\^~=]}
    IFS=. read -r first second _ <<<"$version"
    if [ "$first" = 0 ]; then echo "0.${second:-0}"; else echo "$first"; fi
}

marked_breaking() {
    grep -qE '^[a-z]+(\([^)]*\))?!:|^BREAKING[ -]CHANGE:' <<<"$(git log --format=%B "$base..HEAD")"
}

for dep in "${public_deps[@]}"; do
    # Separate assignments, so a failed read stops the script (set -e).
    old_req=$(requirement "$base" "$dep")
    new_req=$(requirement HEAD "$dep")
    old=$(major "$old_req")
    new=$(major "$new_req")
    [ "$old" = "$new" ] && continue
    if marked_breaking; then
        echo "$dep $old -> $new: marked breaking."
    else
        echo "::error::$dep moves from $old to $new. Its types are part of this crate's API, so this is a major release: mark a commit as breaking (feat!: or a BREAKING CHANGE: footer). See CONTRIBUTING.md."
        exit 1
    fi
done
echo "No public dependency changed its major version without a breaking commit."
