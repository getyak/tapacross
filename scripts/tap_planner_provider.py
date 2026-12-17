#!/usr/bin/env python3
"""List or switch the active TapAcross standard-API planner provider.

Usage:
  python3 scripts/tap_planner_provider.py            # list providers
  python3 scripts/tap_planner_provider.py deepseek   # switch provider

Restart TapAcross after switching.  The bridge process and its thread/start
state are created when the app starts.
"""
import json
import os
import sys


def config_path():
    return os.environ.get("SIDEHAND_PLANNER_CONFIG") or os.path.expanduser(
        "~/.config/sidehand/planner.json"
    )


def main():
    path = config_path()
    with open(path, encoding="utf-8") as handle:
        config = json.load(handle)
    providers = config.get("providers") or {}
    if len(sys.argv) != 2:
        for name, provider in providers.items():
            mark = "*" if name == config.get("active") else " "
            print(f"{mark} {name}\t{provider.get('model', '?')}\t{provider.get('kind', '?')}")
        return 0
    name = sys.argv[1]
    if name not in providers:
        print("Unknown provider:", name, file=sys.stderr)
        print("Available:", ", ".join(providers), file=sys.stderr)
        return 2
    config["active"] = name
    os.chmod(path, 0o600)
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(config, handle, ensure_ascii=False, indent=2)
        handle.write("\n")
    print(f"Active planner: {name} ({providers[name].get('model')}). Restart TapAcross to apply.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
