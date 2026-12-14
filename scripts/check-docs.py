#!/usr/bin/env python3
"""Deterministic checks for this repo's own docs.

Vendored skills under .agents/ are upstream material and are not checked.

    python3 scripts/check-docs.py

Exit status is 1 when an error is found, 0 otherwise. Warnings never fail.
"""

from __future__ import annotations

import os
import re
import subprocess
import sys
import urllib.parse

CANONICAL_REPO = ("kotone-mygo", "image-viewer")
SPECS = ("docs/spec/v1.md", "docs/spec/v1.1.md", "docs/spec/v1.2.md")
VENDORED = ".agents/"

LINK_RE = re.compile(r"!?\[[^\]]*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
SECTION_RE = re.compile(r"§\s*(\d+(?:\.\d+)*)")
REF_ID_RE = re.compile(r"§\s*(\d+(?:\.\d+)*)\s*#\s*(\d+)")
ID_RE = re.compile(r"(?:\d+|R\d+)")
REPO_URL_RE = re.compile(
    r"https?://(?:www\.)?github\.com/([A-Za-z0-9_.-]+)/image-viewer(?![\w-])",
    re.IGNORECASE,
)
BRANCH_RE = re.compile(r"\b((?:prototype|research)/[A-Za-z0-9._-]+)\b")
TICKED_RE = re.compile(r"`([^`\s]+)`")
CRATE_DIR_RE = re.compile(r"^[A-Za-z0-9_.-]+-\d+\.\d+\.\d+$")

ROOT = ""
errors: list[str] = []
warnings: list[str] = []


def error(path: str, line: int | None, message: str) -> None:
    errors.append(f"{path}:{line}: {message}" if line else f"{path}: {message}")


def warn(path: str, line: int | None, message: str) -> None:
    warnings.append(f"{path}:{line}: {message}" if line else f"{path}: {message}")


def git(*args: str) -> str:
    return subprocess.run(
        ["git", *args], check=True, capture_output=True, text=True, cwd=ROOT or None
    ).stdout


def repo_root() -> str:
    return git("rev-parse", "--show-toplevel").strip()


def read(path: str) -> list[str]:
    with open(os.path.join(ROOT, path), encoding="utf-8") as handle:
        return handle.read().splitlines()


def prose(lines: list[str]):
    """Yield (line number, line) outside fenced code blocks."""
    fence = None
    for number, line in enumerate(lines, 1):
        stripped = line.lstrip()
        if fence:
            if stripped.startswith(fence):
                fence = None
            continue
        if stripped.startswith("```") or stripped.startswith("~~~"):
            fence = stripped[:3]
            continue
        yield number, line


def heading_text(raw: str) -> str:
    text = re.sub(r"\[([^\]]+)\]\([^)]*\)", r"\1", raw)
    return text.replace("**", "").replace("__", "").replace("`", "").strip()


def slugify(text: str) -> str:
    out = []
    for char in text.lower():
        if char.isalnum() or char in "-_":
            out.append(char)
        elif char in " \t":
            out.append("-")
    slug = re.sub(r"-{2,}", "-", "".join(out)).strip("-")
    return slug


def slugs(lines: list[str]) -> set[str]:
    seen: dict[str, int] = {}
    found: set[str] = set()
    for _, line in prose(lines):
        match = re.match(r"^#{1,6}\s+(.*)$", line)
        if not match:
            continue
        base = slugify(heading_text(match.group(1)))
        count = seen.get(base, 0)
        seen[base] = count + 1
        found.add(base if count == 0 else f"{base}-{count}")
    return found


def is_delimiters(cells: list[str]) -> bool:
    return bool(cells) and all(re.fullmatch(r":?-+:?", cell) for cell in cells)


def split_cells(line: str) -> list[str]:
    cells: list[str] = []
    buffer: list[str] = []
    in_code = False
    index = 0
    while index < len(line):
        char = line[index]
        if char == "\\" and index + 1 < len(line) and line[index + 1] == "|":
            buffer.append("|")
            index += 2
            continue
        if char == "`":
            in_code = not in_code
        elif char == "|" and not in_code:
            cells.append("".join(buffer))
            buffer = []
            index += 1
            continue
        buffer.append(char)
        index += 1
    cells.append("".join(buffer))
    stripped = line.strip()
    if stripped.startswith("|"):
        cells = cells[1:]
    if stripped.endswith("|") and cells:
        cells = cells[:-1]
    return [cell.strip() for cell in cells]


def check_links(path: str, lines: list[str]) -> None:
    own_slugs = slugs(lines)
    for number, line in prose(lines):
        for target in LINK_RE.findall(line):
            if re.match(r"^[a-z][a-z0-9+.-]*:", target, re.IGNORECASE):
                continue
            if target.startswith("//"):
                continue
            if target.startswith("/"):
                error(path, number, f"absolute link target {target!r}; use a relative path")
                continue
            location, _, fragment = target.partition("#")
            if not location:
                if fragment.startswith("L") and fragment[1:].isdigit():
                    continue
                if fragment and fragment not in own_slugs:
                    error(path, number, f"anchor #{fragment} does not match a heading in {path}")
                continue
            location = urllib.parse.unquote(location)
            resolved = os.path.normpath(os.path.join(os.path.dirname(path), location))
            full = os.path.join(ROOT, resolved)
            if location.endswith("/"):
                if not os.path.isdir(full):
                    error(path, number, f"linked directory {location!r} does not exist")
                continue
            if not os.path.exists(full):
                error(path, number, f"linked file {location!r} does not exist")
                continue
            if fragment and resolved.endswith(".md"):
                if fragment.startswith("L") and fragment[1:].isdigit():
                    continue
                if fragment not in slugs(read(resolved)):
                    error(
                        path,
                        number,
                        f"anchor #{fragment} does not match a heading in {resolved}",
                    )


def check_section_refs(path: str, lines: list[str], known: set[str]) -> None:
    for number, line in prose(lines):
        for ref in SECTION_RE.findall(line):
            if ref not in known:
                error(
                    path,
                    number,
                    f"section reference §{ref} has no matching heading in the spec files",
                )


def fenced_lines(lines: list[str]) -> list[bool]:
    fenced = [False] * len(lines)
    fence = None
    for index, line in enumerate(lines):
        stripped = line.lstrip()
        if fence:
            fenced[index] = True
            if stripped.startswith(fence):
                fence = None
            continue
        if stripped.startswith("```") or stripped.startswith("~~~"):
            fenced[index] = True
            fence = stripped[:3]
    return fenced


def table_rows(lines: list[str], fenced: list[bool]):
    """Yield (header index, body row indices) for every Markdown table."""
    index = 0
    while index < len(lines):
        if (
            not fenced[index]
            and "|" in lines[index]
            and index + 1 < len(lines)
            and not fenced[index + 1]
            and is_delimiters(split_cells(lines[index + 1]))
        ):
            rows = []
            row = index + 2
            while (
                row < len(lines)
                and not fenced[row]
                and lines[row].strip()
                and "|" in lines[row]
            ):
                rows.append(row)
                row += 1
            yield index, rows
            index = row
            continue
        index += 1


def section_at(lines: list[str]) -> list[str | None]:
    """Section number of the nearest numbered heading at or before each line."""
    current = None
    heading_at: dict[int, str] = {}
    for number, line in prose(lines):
        match = re.match(r"^#{1,6}\s+(\d+(?:\.\d+)*)[.\s]", line)
        if match:
            heading_at[number - 1] = match.group(1)
    out: list[str | None] = []
    for index in range(len(lines)):
        if index in heading_at:
            current = heading_at[index]
        out.append(current)
    return out


def check_tables(path: str, lines: list[str]) -> None:
    fenced = fenced_lines(lines)
    for header, rows in table_rows(lines, fenced):
        width = len(split_cells(lines[header]))
        delimiter = split_cells(lines[header + 1])
        if len(delimiter) != width:
            error(
                path,
                header + 2,
                f"table delimiter has {len(delimiter)} columns, header has {width}",
            )
        for row in rows:
            cells = split_cells(lines[row])
            if len(cells) != width:
                error(
                    path,
                    row + 1,
                    f"table row has {len(cells)} columns, header has {width}",
                )


def check_table_ids(
    path: str, lines: list[str], ids_by_section: dict[str, set[int]]
) -> None:
    """Reject repeated numeric/R ids inside a table, and index ids by section."""
    fenced = fenced_lines(lines)
    sections = section_at(lines)
    for header, rows in table_rows(lines, fenced):
        seen: dict[str, int] = {}
        for row in rows:
            cells = split_cells(lines[row])
            if not cells or not ID_RE.fullmatch(cells[0]):
                continue
            ident = cells[0]
            if ident in seen:
                error(
                    path,
                    row + 1,
                    f"table id {ident!r} repeats row {seen[ident] + 1}",
                )
            else:
                seen[ident] = row
        section = sections[header]
        if section is not None:
            ids_by_section.setdefault(section, set()).update(
                int(ident) for ident in seen if ident.isdigit()
            )


def check_id_refs(
    path: str, lines: list[str], ids_by_section: dict[str, set[int]]
) -> None:
    """`§7.2 #3` must name a row of that section's table, when it has one."""
    for number, line in prose(lines):
        for section, ident in REF_ID_RE.findall(line):
            known = ids_by_section.get(section)
            if known is None:
                continue
            if int(ident) not in known:
                error(
                    path,
                    number,
                    f"§{section} #{ident} has no matching table id in that section",
                )


def check_repo_urls(path: str, lines: list[str]) -> None:
    for number, line in enumerate(lines, 1):
        for owner in REPO_URL_RE.findall(line):
            if owner.lower() != CANONICAL_REPO[0]:
                error(
                    path,
                    number,
                    f"repo URL uses owner {owner!r}; this repo is {'/'.join(CANONICAL_REPO)}",
                )


def resolve_branch(branch: str) -> str | None:
    for ref in (branch, f"origin/{branch}"):
        if subprocess.run(
            ["git", "rev-parse", "--verify", "--quiet", f"{ref}^{{commit}}"],
            capture_output=True,
        ).returncode == 0:
            return ref
    return None


def check_branch_paths(path: str, lines: list[str]) -> None:
    for number, line in prose(lines):
        branches = BRANCH_RE.findall(line)
        if not branches:
            continue
        tokens = [
            token
            for token in TICKED_RE.findall(line)
            if "/" in token
            and token not in branches
            and not token.startswith(".")
            and not token.endswith("/")
            and not re.search(r"[*{}<>=$:]", token)
        ]
        for branch in branches:
            ref = resolve_branch(branch)
            if ref is None:
                warn(path, number, f"branch {branch} is not fetched; skipped path check")
                continue
            for token in tokens:
                exists = subprocess.run(
                    ["git", "cat-file", "-e", f"{ref}:{token}"], capture_output=True
                ).returncode == 0
                if not exists:
                    error(
                        path,
                        number,
                        f"`{token}` does not exist on {branch}",
                    )


def check_tracked_artifacts() -> None:
    for path in git("ls-files").splitlines():
        if path.endswith(".crate"):
            error(path, None, "downloaded crate artifact is tracked")
        elif CRATE_DIR_RE.match(path.split("/")[0]) and "/" in path:
            error(path, None, "downloaded crate directory is tracked")


def main() -> int:
    global ROOT
    try:
        ROOT = repo_root()
    except (subprocess.CalledProcessError, FileNotFoundError):
        print("error: not inside a git repository", file=sys.stderr)
        return 1
    tracked = [p for p in git("ls-files").splitlines() if p.endswith(".md")]
    docs = [p for p in tracked if not p.startswith(VENDORED)]

    known_sections: set[str] = set()
    for spec in SPECS:
        if spec not in docs:
            error(spec, None, "spec file is missing; section references cannot be checked")
            continue
        for _, line in prose(read(spec)):
            match = re.match(r"^#{1,6}\s+(\d+(?:\.\d+)*)[.\s]", line)
            if match:
                known_sections.add(match.group(1))

    ids_by_section: dict[str, set[int]] = {}
    for path in docs:
        lines = read(path)
        check_links(path, lines)
        check_section_refs(path, lines, known_sections)
        check_tables(path, lines)
        check_table_ids(path, lines, ids_by_section)
        check_repo_urls(path, lines)
        check_branch_paths(path, lines)
    for path in docs:
        check_id_refs(path, read(path), ids_by_section)
    check_tracked_artifacts()

    for message in warnings:
        print(f"warning: {message}")
    for message in errors:
        print(f"error: {message}")
    print(
        f"checked {len(docs)} docs: {len(errors)} error(s), {len(warnings)} warning(s)"
    )
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
