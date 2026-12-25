"""Raise the app version in Cargo.toml and Cargo.lock, and print it.

Usage: bump-version.py patch|minor|major|finish
"finish" changes nothing and prints the current version.
"""
import pathlib
import re
import sys

bump = sys.argv[1]
root = pathlib.Path(__file__).resolve().parent.parent
toml_path = root / "Cargo.toml"
lock_path = root / "Cargo.lock"

toml = toml_path.read_text(encoding="utf-8")
match = re.search(r'(?m)^version = "(\d+)\.(\d+)\.(\d+)"$', toml)
if not match:
    sys.exit("Could not read the package version from Cargo.toml")
major, minor, patch = map(int, match.groups())
if bump == "finish":
    print(f"{major}.{minor}.{patch}")
    sys.exit()
versions = {
    "patch": (major, minor, patch + 1),
    "minor": (major, minor + 1, 0),
    "major": (major + 1, 0, 0),
}
if bump not in versions:
    sys.exit(f"Unknown version bump: {bump}")
new = ".".join(map(str, versions[bump]))

lock, count = re.subn(
    r'(name = "token-usage"\nversion = ")\d+\.\d+\.\d+(")',
    rf"\g<1>{new}\2",
    lock_path.read_text(encoding="utf-8"),
)
if count != 1:
    sys.exit(f"Expected token-usage in Cargo.lock once, found it {count} times")
toml_path.write_text(
    f'{toml[: match.start()]}version = "{new}"{toml[match.end() :]}', encoding="utf-8"
)
lock_path.write_text(lock, encoding="utf-8")
print(new)
