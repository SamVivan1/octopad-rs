#!/usr/bin/env python3
"""Read, validate, or bump the single workspace SemVer version in Cargo.toml.

Usage:
    python3 scripts/set_version.py 1.0.0          # update Cargo.toml and Cargo.lock
    python3 scripts/set_version.py --check        # validate Cargo.toml + Cargo.lock
    python3 scripts/set_version.py --check v1.0.0 # also verify tag matches Cargo.toml
"""

import argparse
import os
import re
import subprocess
import sys

SEMVER = re.compile(r"^\d+\.\d+\.\d+$")
WORKSPACE_SECTION = re.compile(r"(?m)^\[workspace\.package\]\s*$")
ANY_SECTION = re.compile(r"(?m)^\[")
VERSION_LINE = re.compile(r'(?m)^(version\s*=\s*")([^"]+)(")')
LOCK_PKG = re.compile(
    r'(?ms)^\[\[package\]\]\s*\nname = "(octopad-(?:core|app))"\s*\nversion = "([^"]+)"'
)


def parse_workspace_version(text):
    ws = WORKSPACE_SECTION.search(text)
    if not ws:
        raise SystemExit("could not find [workspace.package] in Cargo.toml")
    rest = text[ws.end():]
    next_sec = ANY_SECTION.search(rest)
    block = rest[:next_sec.start()] if next_sec else rest
    match = VERSION_LINE.search(block)
    if not match:
        raise SystemExit("could not find version under [workspace.package] in Cargo.toml")
    return match.group(2), ws.end() + match.start(2), ws.end() + match.end(2)


def check_lock(lock_path, expected):
    with open(lock_path, encoding="utf-8") as handle:
        lock_text = handle.read()
    found = dict(LOCK_PKG.findall(lock_text))
    errors = []
    for crate in ("octopad-core", "octopad-app"):
        actual = found.get(crate)
        if actual != expected:
            errors.append(f"Cargo.lock {crate} is {actual!r}, expected {expected!r}")
    return errors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version", nargs="?", help="version X.Y.Z (or expected tag with --check)")
    parser.add_argument("--check", action="store_true", help="exit 2 if versions disagree or are invalid")
    parser.add_argument("--no-lock", action="store_true", help="do not refresh Cargo.lock when setting version")
    parser.add_argument(
        "--root",
        default=os.path.dirname(os.path.dirname(os.path.abspath(__file__))),
    )
    args = parser.parse_args()

    cargo_path = os.path.join(args.root, "Cargo.toml")
    lock_path = os.path.join(args.root, "Cargo.lock")

    with open(cargo_path, encoding="utf-8") as handle:
        cargo_text = handle.read()

    if args.check:
        current, _, _ = parse_workspace_version(cargo_text)
        errors = []
        if not SEMVER.fullmatch(current):
            errors.append(f"Cargo.toml version {current!r} must match X.Y.Z")
        if os.path.exists(lock_path):
            errors.extend(check_lock(lock_path, current))
        else:
            errors.append(f"missing {lock_path}")
        if args.version is not None:
            expected = args.version.removeprefix("v")
            if expected != current:
                errors.append(f"expected version {expected!r} (from {args.version!r}) != Cargo.toml {current!r}")
        if errors:
            for err in errors:
                print(f"error: {err}", file=sys.stderr)
            return 2
        print(current)
        return 0

    if not args.version or not SEMVER.fullmatch(args.version):
        parser.error("expected a strict SemVer version like 1.0.0")

    _, start, end = parse_workspace_version(cargo_text)
    updated = cargo_text[:start] + args.version + cargo_text[end:]
    with open(cargo_path, "w", encoding="utf-8", newline="\n") as handle:
        handle.write(updated)

    if not args.no_lock:
        result = subprocess.run(
            ["cargo", "metadata", "--format-version", "1"],
            cwd=args.root,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
        )
        if result.returncode != 0:
            print(result.stderr, file=sys.stderr, end="")
            return result.returncode

    errors = check_lock(lock_path, args.version) if not args.no_lock else []
    if errors:
        for err in errors:
            print(f"error: {err}", file=sys.stderr)
        return 2
    print(f"Set workspace version to {args.version}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
