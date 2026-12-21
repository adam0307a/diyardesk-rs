#!/usr/bin/env python3
"""Verify release version consistency across manifests and security documentation."""

from __future__ import annotations

import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent


def main() -> int:
    ver_data = json.loads((ROOT / "tools" / "version.json").read_text(encoding="utf-8"))
    version = str(ver_data["version"]).strip()
    parts = version.split(".")
    if len(parts) != 3 or not all(p.isdigit() for p in parts):
        print(f"ERROR: tools/version.json version '{version}' is not semver X.Y.Z", file=sys.stderr)
        return 1
    series = f"{parts[0]}.{parts[1]}.x"
    errors: list[str] = []

    win_cargo = (ROOT / "native" / "diyardesk-win" / "Cargo.toml").read_text(encoding="utf-8")
    m = re.search(r'(?ms)^\[package\].*?^version\s*=\s*"([^"]+)"', win_cargo)
    if not m or m.group(1) != version:
        errors.append(
            f"native/diyardesk-win/Cargo.toml version={m.group(1) if m else None!r} != {version!r}"
        )

    pkgbuild = (ROOT / "linux" / "packaging" / "arch" / "PKGBUILD").read_text(encoding="utf-8")
    m = re.search(r"(?m)^pkgver=([^\s]+)", pkgbuild)
    if not m or m.group(1) != version:
        errors.append(
            f"linux/packaging/arch/PKGBUILD pkgver={m.group(1) if m else None!r} != {version!r}"
        )

    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    if f"v{version}" not in readme:
        errors.append(f"README.md does not mention v{version}")

    security = (ROOT / "SECURITY.md").read_text(encoding="utf-8")
    if f"`{series}`" not in security:
        errors.append(f"SECURITY.md does not list supported series `{series}`")

    if errors:
        for err in errors:
            print(f"ERROR: {err}", file=sys.stderr)
        return 1

    print(f"OK version sync: {version} (series {series})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
