"""Check repository Markdown navigation and local inline links."""

import re
import subprocess
from pathlib import Path
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]
INDEX = ROOT / "docs/README.md"


def markdown_lines(path):
    fence = None
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        stripped = line.lstrip()
        if fence:
            if stripped.startswith(fence):
                fence = None
        elif stripped.startswith(("```", "~~~")):
            fence = stripped[:3]
        else:
            yield number, line


def main():
    listing = subprocess.check_output(
        ["git", "ls-files", "-co", "--exclude-standard", "-z", "--", "*.md"], cwd=ROOT
    )
    pages = {ROOT / name for name in listing.decode().split("\0") if name}
    headings = {page: set() for page in pages}
    edges = {page: set() for page in pages}
    links = []
    errors = []
    for page in sorted(pages):
        if not page.is_file():
            errors.append(f"Missing page: {page.relative_to(ROOT)}")
            continue
        for number, line in markdown_lines(page):
            title = re.match(r"^#{1,6}\s+(.+)", line)
            if title:
                slug = re.sub(r"[^\w -]", "", title[1].strip().lower()).replace(" ", "-")
                headings[page].add(slug)
            line = re.sub(r"`[^`]*`", "", line)
            for target in re.findall(r"\]\(([^)]+)\)", line):
                url = urlsplit(target)
                if url.scheme or url.netloc:
                    continue
                dest = (page.parent / unquote(url.path)).resolve() if url.path else page
                links.append((page, number, dest, unquote(url.fragment), target))

    for page, number, dest, fragment, target in links:
        if dest in pages:
            edges[page].add(dest)
            if not fragment or fragment in headings[dest]:
                continue
        elif dest.exists() and dest.suffix.lower() != ".md":
            continue
        errors.append(f"{page.relative_to(ROOT)}:{number}: {target}")

    if INDEX not in pages:
        errors.append("Missing docs/README.md")
    visited = set()
    pending = [INDEX]
    while pending:
        page = pending.pop()
        if page not in visited:
            visited.add(page)
            pending.extend(edges.get(page, ()))
    for page in sorted(pages - visited):
        errors.append(f"Unreachable from docs/README.md: {page.relative_to(ROOT)}")
    for error in errors:
        print(error)
    print(f"{len(pages)} pages, {len(links)} local links, {len(errors)} errors")
    return int(bool(errors))


if __name__ == "__main__":
    raise SystemExit(main())
