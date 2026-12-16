"""Refresh verified, device-scoped display names from local metadata only."""
import argparse
import json
import os
from pathlib import Path
import tempfile

def index(cache, catalogs, labels):
    known = {}
    for catalog in catalogs:
        for row in catalog.get("apps", []):
            names = known.setdefault(row["bundleId"],set())
            names.update([row["name"],*row.get("aliases",[])])
    entries = {}
    for row in cache["apps"]:
        if row.get("installed_verified") is not True:
            continue
        bundle, name = row["bundle_id"], row["name"]
        names = known.get(bundle,set()).union(labels.get(name,[]))
        names.discard(name)
        if names:
            entries[bundle] = dict(name=name,names=sorted(names))
    return dict(device=cache["device_key"],entries=entries)

if __name__ == "__main__":
    home = Path.home()
    config = home / ".config/sidehand"
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--catalog",type=Path,action="append")
    parser.add_argument("--lexicon",type=Path,default=config/"translations.json")
    args=parser.parse_args()
    def read(path):
        return json.loads(path.read_text())
    catalogs = args.catalog or sorted((home/".codex/plugins/cache/iphone-use-local/iphone-use").glob("*/skills/iphone-use/references/apps.json"),key=lambda f:f.stat().st_mtime)[-1:]
    source=read(home/".local/share/iphone-use/apps-installed-cache.json")
    labels=read(args.lexicon) if args.lexicon.is_file() else {}
    result=index(source, map(read,catalogs), labels)
    config.mkdir(exist_ok=True,parents=True,mode=0o700)
    with tempfile.NamedTemporaryFile(mode="w",dir=config,delete=False) as f:
        json.dump(result,f,ensure_ascii=False)
    os.replace(f.name,config/"localized.json")
    print(len(result["entries"]),"localized entries")
