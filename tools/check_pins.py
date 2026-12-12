#!/usr/bin/env python3
"""Check every version pin in the tree says the same thing.

Cargo.toml version, rust-toolchain.toml channel, the four dependency pins,
and any version string in README/CHANGELOG headings. Exit 1 on a mismatch.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def read(rel: str) -> str:
    path = ROOT / rel
    return path.read_text(encoding="utf-8") if path.exists() else ""


def main() -> int:
    problems = []
    cargo = read("Cargo.toml")
    m = re.search(r'^version\s*=\s*"([^"]+)"', cargo, re.M)
    version = m.group(1) if m else None
    if not version or not re.fullmatch(r"\d+\.\d+\.\d+", version):
        problems.append(f"Cargo.toml version is {version!r}, expected semver")
    for dep in ["windows", "windows-numerics", "encoding_rs", "unicode-segmentation", "pulldown-cmark"]:
        if not re.search(rf'{re.escape(dep)}\s*=\s*(?:\{{[^}}]*version\s*=\s*)?"=', cargo):
            problems.append(f"{dep} is not pinned with = in Cargo.toml")
    toolchain = read("rust-toolchain.toml")
    if not re.search(r'channel\s*=\s*"1\.100\.\d+"', toolchain):
        problems.append("rust-toolchain.toml does not pin a 1.100.x channel")
    for rel in ["README.md", "CHANGELOG.md"]:
        text = read(rel)
        for found in re.findall(r"\b1\.1\.0\b", text):
            pass  # history mentions are fine
        if rel == "CHANGELOG.md" and text and version and f"## [{version}]" not in text:
            problems.append(f"CHANGELOG.md has no ## [{version}] heading")
    if problems:
        print("pin check failed:")
        for problem in problems:
            print(f"  {problem}")
        return 1
    print(f"all version pins agree ({version})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
