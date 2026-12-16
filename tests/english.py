"""Check English surfaces, prompt parity and the archived speech glossary."""

import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1]
HAN = re.compile(r"[\u3400-\u9fff\uf900-\ufaff]")
SURFACES = (
    "*.md", "docs/**/*.md", "native/*.swift", "native/*.plist",
    "companion/*.swift", "companion/*.sh", "static/*", "src/prompts/*.md",
    "src/prompts/en/*.txt", "src/agent.rs", "src/workspace.rs", "src/web.rs",
    "scripts/*.sh", "scripts/*.cjs", "scripts/*.py",
)
# These two files contain screen labels and audio fixtures in their native script.
INPUTS = {"native/OCR.swift", "scripts/speech-bench.py"}


def strings(value):
    if isinstance(value, str):
        yield value
    elif isinstance(value, list):
        for item in value:
            yield from strings(item)
    elif isinstance(value, dict):
        for key, item in value.items():
            yield key
            yield from strings(item)


def check():
    files = {f for pattern in SURFACES for f in ROOT.glob(pattern) if f.is_file()}
    errors = []
    for path in sorted(files):
        name = path.relative_to(ROOT).as_posix()
        if name in INPUTS or path.suffix not in {
            ".md", ".swift", ".plist", ".sh", ".js", ".css", ".html",
            ".txt", ".rs", ".cjs", ".py",
        }:
            continue
        for index, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            if HAN.search(line):
                errors.append(f"{name}:{index} contains untranslated text")
    prompts = ROOT / "src/prompts"
    english = {p.name for p in (prompts / "en").glob("*.txt")}
    if not english or english != {p.name for p in (prompts / "zh").glob("*.txt")}:
        errors.append("English and Mandarin prompt sets differ")
    archive = ROOT / "benchmarks/legacy"
    glosses = json.loads((archive / "glossary.json").read_text(encoding="utf-8"))
    for path in (archive / "zh").glob("*.json*"):
        raw = path.read_text(encoding="utf-8")
        for record in raw.splitlines() if path.suffix == ".jsonl" else [raw]:
            for text in strings(json.loads(record)):
                if HAN.search(text) and (not glosses.get(text) or HAN.search(glosses[text])):
                    errors.append(f"{path.name} needs an English gloss for {text!r}")
    if errors:
        raise SystemExit("\n".join(sorted(set(errors))))
    print(f"English surface checks passed, {len(english)} prompt pairs, {len(glosses)} glosses")


if __name__ == "__main__":
    check()
