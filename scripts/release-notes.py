"""Print the release notes for a tag that matches the workspace version."""

import argparse
import re

from package import ROOT, package_info


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag")
    args = parser.parse_args()
    version = package_info()["version"]
    if args.tag != f"v{version}":
        parser.error(f"{args.tag} does not match the workspace version v{version}")
    changelog = (ROOT / "CHANGELOG.md").read_text()
    match = re.search(rf"^## {re.escape(version)}\s*\n(.*?)(?=^## |\Z)", changelog, re.M | re.S)
    if not match or not match[1].strip():
        parser.error(f"missing release notes for {version} in CHANGELOG.md")
    print(match[1].strip())


if __name__ == "__main__":
    main()
