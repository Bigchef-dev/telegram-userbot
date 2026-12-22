#!/usr/bin/env python3
"""Vérifie que le dépôt n'utilise pas de vocabulaire non inclusif ou obsolète.

Les termes sont volontairement limités à des expressions peu ambiguës.
Le script ignore les dépendances, les artefacts de build et les fichiers de verrouillage.
L'option `whitelist` de class-validator est autorisée explicitement car elle fait partie
de l'API tierce et ne peut pas être renommée.
"""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

EXCLUDED_DIRS = {
    ".git",
    "node_modules",
    "target",
    "dist",
    "coverage",
    "data",
    "vendor",
}
EXCLUDED_FILES = {
    "package-lock.json",
    "pnpm-lock.yaml",
    "Cargo.lock",
    "scripts/check_vocabulary.py",
}
BINARY_SUFFIXES = {
    ".png",
    ".jpg",
    ".jpeg",
    ".gif",
    ".webp",
    ".ico",
    ".pdf",
    ".zip",
    ".gz",
    ".db",
    ".sqlite",
    ".woff",
    ".woff2",
    ".ttf",
    ".map",
}

# terme recherché -> remplacement suggéré
TERMS: dict[str, str] = {
    "blacklist": "denylist",
    "white-list": "allowlist",
    "whitelist": "allowlist",
    "slave": "worker / replica",
    "master": "main / primary",
    "sanity": "smoke test / confidence check",
    "dummy": "placeholder / sample",
    "grandfather": "legacy exemption",
    "man-hours": "person-hours",
    "man hours": "person-hours",
    "manpower": "staff",
    "guys": "team / everyone",
    "crazy": "unexpected",
    "insane": "unexpected",
    "guinea pig": "participant",
    "liste noire": "liste de refus",
    "liste blanche": "liste d'autorisation",
    "heures-homme": "heures-personne",
}

ALLOWLIST = [
    # Option obligatoire de ValidationPipe (class-validator).
    re.compile(r"ValidationPipe\([^)]*whitelist", re.IGNORECASE),
]

PATTERNS = {
    term: re.compile(
        rf"(?<![\w]){re.escape(term)}(?![\w])",
        re.IGNORECASE | re.UNICODE,
    )
    for term in TERMS
}


def candidate_files() -> list[Path]:
    try:
        output = subprocess.check_output(
            ["git", "-C", str(ROOT), "ls-files", "--cached", "--others", "--exclude-standard"],
            text=True,
        )
        paths = [ROOT / line for line in output.splitlines() if line.strip()]
    except (OSError, subprocess.CalledProcessError):
        paths = [path for path in ROOT.rglob("*") if path.is_file()]

    result = []
    for path in paths:
        try:
            relative = path.relative_to(ROOT)
        except ValueError:
            continue
        if any(part in EXCLUDED_DIRS for part in relative.parts):
            continue
        if relative.as_posix() in EXCLUDED_FILES:
            continue
        if path.suffix.lower() in BINARY_SUFFIXES:
            continue
        if path.is_file():
            result.append(path)
    return result


def main() -> int:
    findings = 0
    for path in candidate_files():
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            continue
        for line_number, line in enumerate(text.splitlines(), start=1):
            if any(allowlist.search(line) for allowlist in ALLOWLIST):
                continue
            for term, pattern in PATTERNS.items():
                if pattern.search(line):
                    relative = path.relative_to(ROOT)
                    print(
                        f"{relative}:{line_number}: « {term} » → utiliser « {TERMS[term]} »"
                    )
                    findings += 1

    if findings:
        print(
            f"\n{findings} occurrence(s) de vocabulaire à remplacer. "
            "Voir scripts/check_vocabulary.py pour la liste et les exceptions.",
            file=sys.stderr,
        )
        return 1

    print("Vocabulaire inclusif : OK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
