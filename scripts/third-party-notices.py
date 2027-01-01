"""Write docs/licenses/THIRD-PARTY.txt: the notices of everything in a build.

Usage: third-party-notices.py [--check]
Run it after changing Cargo.lock. "--check" changes nothing and fails when the
file is out of date. Cargo downloads any package it does not have yet; none of
their code runs.
"""
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "docs/licenses/THIRD-PARTY.txt"
TARGETS = [
    "x86_64-pc-windows-msvc",
    "aarch64-apple-darwin",
    "x86_64-unknown-linux-gnu",
]
# Where a package offers a choice, the first of these it offers is used.
PREFERRED = [
    "Apache-2.0",
    "0BSD",
    "Unlicense",
    "CC0-1.0",
    "Zlib",
    "ISC",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "MIT",
    "Unicode-3.0",
    "BSL-1.0",
    "CDLA-Permissive-2.0",
    "MPL-2.0",
]
NOTICE_FILE = re.compile(r"(licen[sc]e|copying|copyright|notice|^ftl\.txt$)", re.I)
CODE_FILE = {".rs", ".c", ".h", ".toml", ".py", ".sh", ".html"}
# Files that come with a package and are not part of a build.
UNUSED = {
    "tests", "benches", "examples", "scripts", "fonts", "tools",
    "html5lib-tests", "xml5lib-tests", "sqlcipher",
}
MIT = (ROOT / "LICENSE").read_text(encoding="utf-8").split("\n\n", 2)[2]
RULE = "=" * 78


def used_packages():
    """Every package whose code ends up in a build, on any system."""
    used = {}
    for target in TARGETS:
        data = json.loads(
            subprocess.run(
                ["cargo", "metadata", "--locked", "--format-version", "1",
                 "--filter-platform", target],
                cwd=ROOT, check=True, stdout=subprocess.PIPE,
            ).stdout
        )
        packages = {package["id"]: package for package in data["packages"]}
        nodes = {node["id"]: node for node in data["resolve"]["nodes"]}
        waiting, seen = [data["resolve"]["root"]], set()
        while waiting:
            key = waiting.pop()
            package = packages[key]
            # A procedural macro runs while building and is not in the result.
            if key in seen or any("proc-macro" in t["kind"] for t in package["targets"]):
                continue
            seen.add(key)
            if package["source"]:
                used[package["name"], package["version"]] = package
            waiting += [
                dep["pkg"] for dep in nodes[key]["deps"]
                if any(kind["kind"] is None for kind in dep["dep_kinds"])
            ]
    return [used[key] for key in sorted(used)]


def chosen(expression):
    """The licenses to follow, picking one wherever the package offers several."""
    tokens = re.findall(r"[()]|[^\s()]+", expression.replace("/", " OR "))

    def either():
        options = [both()]
        while tokens and tokens[0] == "OR":
            tokens.pop(0)
            options.append(both())
        known = [option for option in options if option <= set(PREFERRED)]
        if not known:
            sys.exit(f"No known license in: {expression}")
        return min(known, key=lambda option: max(map(PREFERRED.index, option)))

    def both():
        needed = one()
        while tokens and tokens[0] == "AND":
            tokens.pop(0)
            needed = needed | one()
        return needed

    def one():
        token = tokens.pop(0)
        if token == "(":
            inner = either()
            tokens.pop(0)
            return inner
        if tokens and tokens[0] == "WITH":
            token = " ".join([token, tokens.pop(0), tokens.pop(0)])
        return {token}

    return either()


def clean(path):
    text = path.read_bytes().decode("utf-8", "replace").lstrip("\ufeff")
    lines = [line.rstrip() for line in text.replace("\f", "").splitlines()]
    return "\n".join(lines).strip("\n")


def is_apache(text):
    return "Apache License" in text[:400] and "TERMS AND CONDITIONS" in text


def notices(package, licenses):
    """The texts a package asks to be passed on, except the Apache License."""
    folder = pathlib.Path(package["manifest_path"]).parent
    texts = []
    for path in sorted(folder.rglob("*")):
        inside = path.relative_to(folder)
        if (
            not path.is_file()
            or not NOTICE_FILE.search(path.name)
            or path.suffix.lower() in CODE_FILE
            or UNUSED & set(inside.parts[:-1])
        ):
            continue
        text = clean(path)
        top = len(inside.parts) == 1
        # Of the licenses a package offers, only the one that was picked.
        if top and licenses == {"Apache-2.0"} and "notice" not in path.name.lower():
            continue
        if top and licenses == {"Unlicense"} and "unlicense" not in path.name.lower():
            continue
        if text and not is_apache(text):
            texts.append(text)
    if not texts and "MIT" in licenses:
        holders = ", ".join(
            re.sub(r"\s*<[^>]*>", "", author) for author in package["authors"]
        ) or f"the {package['name']} authors"
        texts.append(f"MIT License\n\nCopyright (c) {holders}\n\n{MIT.strip()}")
    if not texts and not licenses <= {"Apache-2.0", "CC0-1.0", "0BSD"}:
        sys.exit(f"{package['name']} {package['version']} has no license text")
    return texts


def build():
    packages = used_packages()
    apache, listed, texts = None, [], {}
    for package in packages:
        name = f"{package['name']} {package['version']}"
        licenses = chosen(package["license"] or "")
        listed.append(f"{name} ({' and '.join(sorted(licenses))})")
        for text in notices(package, licenses):
            texts.setdefault(text, []).append(name)
        if apache is None:
            folder = pathlib.Path(package["manifest_path"]).parent
            for path in sorted(folder.glob("LICENSE-APACHE*")):
                if is_apache(clean(path)):
                    apache = clean(path)
    parts = [
        "THIRD-PARTY NOTICES\n\n"
        "Token Usage contains the software below, each part under its own license. The\n"
        "list covers the Windows, macOS and Linux builds, so not every package is in\n"
        "every build. Where a package offers several licenses, the one named here is the\n"
        "one used. The source code of each package is at https://crates.io under its name\n"
        "and version.\n\n"
        "This file is written by scripts/third-party-notices.py.",
        "PACKAGES\n\n" + "\n".join(listed)
        + "\n\nThe Rust standard library (Apache-2.0)",
        "APACHE LICENSE 2.0\n\nFor every package above that names Apache-2.0.\n\n" + apache,
    ]
    for title, file in [
        ("Provider icons, from OpenUsage", "OpenUsage-MIT.txt"),
        ("Provider icons, from the Windows fork of OpenUsage", "OpenUsage-Windows-MIT.txt"),
        ("Figtree, the app's font", "Figtree-OFL.txt"),
    ]:
        parts.append(f"{title}\n\n{clean(OUTPUT.parent / file)}")
    for text, names in texts.items():
        parts.append(", ".join(names) + "\n\n" + text)
    return f"\n\n{RULE}\n\n".join(parts) + "\n"


if __name__ == "__main__":
    text = build()
    if "--check" not in sys.argv[1:]:
        OUTPUT.write_text(text, encoding="utf-8", newline="\n")
        print(f"Wrote {OUTPUT.relative_to(ROOT)}")
    elif OUTPUT.read_text(encoding="utf-8") != text:
        sys.exit("The notices are out of date. Run python3 scripts/third-party-notices.py")
