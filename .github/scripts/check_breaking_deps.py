#!/usr/bin/env python3
"""Fails when a pull request changes the major version of a dependency whose
types are part of this crate's API, and the pull request is not marked
breaking. cargo-semver-checks does not see such a change, and release-plz
would make a minor release.

A pull request is marked breaking when one of its commits is, and, if
PR_TITLE is set, its title too (a squash merge uses it as the commit
title). A commit or a title is marked breaking as release-plz reads
Conventional Commits: `type!: ...`, `type(scope)!: ...`, or a
`BREAKING CHANGE:` footer under a `type: ...` subject.

Usage: check_breaking_deps.py [BASE]
BASE defaults to HEAD^1, the base branch side of a pull request merge commit.
"""

import os
import re
import subprocess
import sys
import tomllib

# The crates whose types appear in this crate's public API.
PUBLIC_DEPS = ("reqwest", "http", "serde", "serde_json")

SUBJECT = re.compile(r"[a-z]+(\([^)]*\))?(?P<bang>!)?: \S")
FOOTER = re.compile(r"^BREAKING[ -]CHANGE: ", re.MULTILINE)


def git(*args: str) -> str:
    return subprocess.run(
        ["git", *args], check=True, capture_output=True, text=True
    ).stdout


def requirements(rev: str) -> dict[str, set[str]]:
    """The version requirements of each public dependency at `rev`, from
    `[dependencies]` and every `[target.*.dependencies]`, renames included."""
    manifest = tomllib.loads(git("show", f"{rev}:Cargo.toml"))
    tables = [manifest.get("dependencies", {})]
    tables += [t.get("dependencies", {}) for t in manifest.get("target", {}).values()]
    found: dict[str, set[str]] = {}
    for table in tables:
        for key, spec in table.items():
            if not isinstance(spec, dict):
                spec = {"version": spec}
            name = spec.get("package", key)
            if name in PUBLIC_DEPS:
                found.setdefault(name, set()).add(spec.get("version", ""))
    return found


def compatible(requirement: str) -> str | None:
    """The semver-compatible part of a requirement: "1.4" -> "1",
    "^0.13.2" -> "0.13". None for a range or another form."""
    match = re.fullmatch(r"[\^~=]?\s*(\d+)(?:\.(\d+))?(?:\.\d+)?", requirement)
    if not match:
        return None
    major, minor = match.groups()
    return f"0.{minor or 0}" if major == "0" else major


def is_breaking(message: str) -> bool:
    subject, _, body = message.strip().partition("\n")
    match = SUBJECT.match(subject)
    return bool(match) and (match["bang"] is not None or FOOTER.search(body) is not None)


def main() -> int:
    base = sys.argv[1] if len(sys.argv) > 1 else "HEAD^1"
    old, new = requirements(base), requirements("HEAD")

    changes = []
    for dep in PUBLIC_DEPS:
        before = {compatible(r) for r in old.get(dep, set())}
        after = {compatible(r) for r in new.get(dep, set())}
        if None in before | after:
            requirements_seen = sorted(old.get(dep, set()) | new.get(dep, set()))
            print(
                f"::error::{dep}: cannot read the major version of {requirements_seen}. "
                'Use a plain requirement such as "1" or "0.13", or update this script.'
            )
            return 1
        if before != after:
            changes.append(f"{dep} {sorted(before)} -> {sorted(after)}")
    if not changes:
        print("No public dependency changed its major version.")
        return 0

    commits = git("log", "--no-merges", "--format=%B%x00", f"{base}..HEAD").split("\0")
    commit_marked = any(is_breaking(c) for c in commits if c.strip())
    title = os.environ.get("PR_TITLE")
    title_marked = title is None or is_breaking(title)
    if commit_marked and title_marked:
        print(f"Marked breaking: {', '.join(changes)}.")
        return 0

    missing = [
        what
        for what, marked in (("a commit", commit_marked), ("the PR title", title_marked))
        if not marked
    ]
    print(
        f"::error::{', '.join(changes)}. These types are part of this crate's API, "
        f"so this is a major release: mark {' and '.join(missing)} as breaking "
        "(feat!: ... or a BREAKING CHANGE: footer). See CONTRIBUTING.md."
    )
    return 1


if __name__ == "__main__":
    sys.exit(main())
