"""Validate the manually selected release version without changing project files."""

import os
from pathlib import Path
import re
import subprocess
import tomllib


STABLE = re.compile(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}")


def parse(value):
    if not STABLE.fullmatch(value):
        raise ValueError(f"Expected stable MAJOR.MINOR.PATCH, got {value!r}")
    return tuple(map(int, value.split(".")))


def validate(previous, current, locked, tags):
    major, minor, patch = parse(previous)
    candidate = parse(current)
    choices = (
        f"{major}.{minor}.{patch + 1}",
        f"{major}.{minor + 1}.0",
        f"{major + 1}.0.0",
    )
    if current not in choices:
        raise ValueError(
            f"From {previous}, manually set package.version to one of {', '.join(choices)}. "
            f"Found {current}. Run cargo check and commit both Cargo files."
        )
    if locked != [current]:
        raise ValueError("Cargo.lock disagrees with Cargo.toml. Run cargo check and commit Cargo.lock.")
    for tag in tags:
        if tag.startswith("v") and STABLE.fullmatch(tag[1:]) and parse(tag[1:]) >= candidate:
            raise ValueError(f"Cannot publish v{current}: tag {tag} is already present.")
    return f"v{current}"


def git(*args):
    return subprocess.check_output(["git", *args], text=True)


def main():
    # PRs compare the proposed merge to the base. Pushes use the previous
    # main tip. A manual retry checks the parent of the selected commit.
    base = os.environ.get("BASE_SHA") or "HEAD^"
    previous = tomllib.loads(git("show", f"{base}:Cargo.toml"))["package"]["version"]
    package = tomllib.loads(Path("Cargo.toml").read_text())["package"]
    packages = tomllib.loads(Path("Cargo.lock").read_text())["package"]
    locked = [entry["version"] for entry in packages
              if entry["name"] == package["name"] and "source" not in entry]
    tags = git("tag", "--list", "v*").splitlines()
    tag = validate(previous, package["version"], locked, tags)
    print(f"Validated {previous} -> {tag}")
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print(f"tag={tag}", file=output)


if __name__ == "__main__":
    try:
        main()
    except ValueError as error:
        raise SystemExit(str(error)) from error
