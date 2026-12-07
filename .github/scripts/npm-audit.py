#!/usr/bin/env python3
"""`npm audit --audit-level=high` for clients/, less the advisories listed in ALLOWED.

    cd clients && python3 ../.github/scripts/npm-audit.py

It runs `npm audit --json` in the current directory and fails (exit status 1) when an advisory
of high or critical severity that ALLOWED doesn't name affects any package of the tree,
devDependencies included: Electron and the Capacitor runtime ship in the apps but are
devDependencies, so `--omit=dev` would skip them. An allowed advisory is printed as a notice;
one npm no longer reports is printed as a warning, so its entry gets removed.

An advisory belongs in ALLOWED only when no fixed version exists and the code it affects does
not ship in the apps, with that reason next to it. Remove the entry once a fix is out and the
lockfile has it. Standard library only.
"""

import json
import subprocess
import sys

# Advisory URL -> why it is allowed for now.
# node-tar 7.x: every fix is in tar 8, which node-gyp (through electron-builder's rebuild of
# node-pty) cannot use: with tar 8 the rebuild fails unpacking Electron's headers. tar reaches
# clients/ only through build tools (node-gyp, electron-builder, the Capacitor CLI) unpacking
# archives they download themselves, so it does not ship in the apps.
TAR_7 = (
    "node-tar 7.x: fixed only in tar 8, which node-gyp cannot use yet; build tools only "
    "(node-gyp, electron-builder, Capacitor CLI), not shipped in the apps"
)
ALLOWED = {
    "https://github.com/advisories/GHSA-25mm-r35j-6hgm": TAR_7,
    "https://github.com/advisories/GHSA-343g-5v7x-x325": TAR_7,
    "https://github.com/advisories/GHSA-3wwj-8j6r-q339": TAR_7,
    "https://github.com/advisories/GHSA-4pf9-5fpx-xmr6": TAR_7,
    "https://github.com/advisories/GHSA-5qxq-cgm8-6j7r": TAR_7,
    "https://github.com/advisories/GHSA-6wwr-g865-f46r": TAR_7,
    "https://github.com/advisories/GHSA-72fp-85cc-g945": TAR_7,
    "https://github.com/advisories/GHSA-7c32-79xj-j3jp": TAR_7,
    "https://github.com/advisories/GHSA-9239-v992-p74f": TAR_7,
    "https://github.com/advisories/GHSA-98v3-7xjr-fg83": TAR_7,
    "https://github.com/advisories/GHSA-9hmx-4f52-v64x": TAR_7,
    "https://github.com/advisories/GHSA-ffhw-4r4q-5cwv": TAR_7,
    "https://github.com/advisories/GHSA-gvrf-jx37-rjv5": TAR_7,
    "https://github.com/advisories/GHSA-hqgx-p3r3-2cfg": TAR_7,
    "https://github.com/advisories/GHSA-jmj2-9c5q-vw73": TAR_7,
    "https://github.com/advisories/GHSA-mhqm-9wj8-w7r4": TAR_7,
    "https://github.com/advisories/GHSA-mpg7-vg3p-wc3m": TAR_7,
    "https://github.com/advisories/GHSA-qv2w-fc3h-pm27": TAR_7,
    "https://github.com/advisories/GHSA-rgjp-p5j7-w36x": TAR_7,
    "https://github.com/advisories/GHSA-wpwg-r92p-fjjh": TAR_7,
    "https://github.com/advisories/GHSA-xm6h-2993-3ch9": TAR_7,
}

FAILING = ("high", "critical")


def main() -> int:
    run = subprocess.run(["npm", "audit", "--json"], capture_output=True, text=True)
    try:
        report = json.loads(run.stdout)
    except json.JSONDecodeError:
        sys.stderr.write(run.stderr)
        print("::error::npm audit did not answer with JSON")
        return 1
    if "error" in report or "vulnerabilities" not in report:
        print(f"::error::npm audit failed: {json.dumps(report.get('error', report))[:500]}")
        return 1
    # The advisories themselves: a package that is only vulnerable through another names that
    # package in `via` (a string); the advisory is an object in the affected package's `via`.
    advisories = {}
    for name, vuln in report["vulnerabilities"].items():
        for via in vuln.get("via", []):
            if isinstance(via, dict) and via.get("url"):
                entry = advisories.setdefault(
                    via["url"], (via.get("severity", ""), via.get("title", ""), set())
                )
                entry[2].add(name)
    failed = False
    for url, (severity, title, packages) in sorted(advisories.items()):
        if severity not in FAILING:
            continue
        where = ", ".join(sorted(packages))
        if url in ALLOWED:
            print(f"::notice::allowed {severity} advisory {url} ({where}): {ALLOWED[url]}")
        else:
            print(f"::error::{severity} advisory {url} ({where}): {title}")
            failed = True
    for url in sorted(set(ALLOWED) - set(advisories)):
        print(f"::warning::{url} is allowed in .github/scripts/npm-audit.py but npm audit no "
              "longer reports it: remove its entry")
    counts = report.get("metadata", {}).get("vulnerabilities", {})
    print(f"npm audit: {counts}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
