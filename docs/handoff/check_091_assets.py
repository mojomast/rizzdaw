"""Check 0.9.1 guide and data assets in an extracted desktop release (Python 3.10+)."""

import argparse
from collections import Counter
import json
from pathlib import Path, PurePosixPath
import posixpath
import re
import stat
import sys
from urllib.parse import unquote


GUIDES = """
agent-guide agent-modulation agent-sound-design first-run flow-automation
forge forge-design forge-playback forge-warp-quality inspire-browser inspire-mixer
listen listen-design mcp modulation modulation-design routing sound-bass styles
""".split()
SCHEMAS = {
    "forge-patch": "set", "listen": "sample_rate_hz", "modulators": "modulators",
    "rizz-preset-v1": "device_type", "rizz-project-v1": "project", "style": "sections",
}
FACTORY = "examples/factory/"
# Category, directory and file type are part of the factory browser contract.
MEDIA = {
    "Samples": (200, "samples/", ".wav"), "Loops": (20, "sessions/", ".wav"),
    "MIDI": (50, "midi/", ".mid"), "Kits": (20, "kits/", ".rack.json"),
    "Templates": (10, "sessions/", ".rizz.json"), "Songs": (3, "sessions/", ".rizz.json"),
}


def asset(root, relative):
    # Check each component before descending, including Windows junctions.
    path = root
    for part in relative.split("/"):
        if (not part or re.search(r'[\\:*?"<>|\x00-\x1f]', part)
                or part.endswith((" ", "."))
                or re.fullmatch(r"CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|(?:COM|LPT)[1-9¹²³]",
                                part.partition(".")[0].rstrip(), re.I)):
            raise ValueError(f"unsafe asset path: {relative!r}")
        path /= part
        info = path.lstat()
        if (stat.S_ISLNK(info.st_mode) or
                getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT):
            raise ValueError(f"linked asset: {path}")
    if not stat.S_ISREG(info.st_mode) or not info.st_size:
        raise ValueError(f"expected nonempty file: {path}")
    return path


def factory_media(root, category, path):
    if not isinstance(category, str) or category not in MEDIA:
        raise ValueError(f"unknown category {category!r}")
    _, folder, suffix = MEDIA[category]
    if not path.startswith(folder) or not path.endswith(suffix):
        raise ValueError(f"expected {category} path {folder}*{suffix}")
    file = asset(root, FACTORY + path)
    if suffix.endswith('.json'):
        data = json.loads(file.read_text(encoding='utf-8-sig'))
        field = 'pads' if category == 'Kits' else 'project'
        kind = list if category == 'Kits' else dict
        valid = isinstance(data, dict) and isinstance(data.get(field), kind) and data[field]
        if valid and category in {'Templates', 'Songs'}:
            project_folder = PurePosixPath(path).parent.as_posix()
            media_entries = data[field].get('media', [])
            if not isinstance(media_entries, list):
                raise ValueError('project media: expected list')
            for index, media in enumerate(media_entries):
                rel = media.get('rel_path') if isinstance(media, dict) else None
                if not isinstance(rel, str) or not rel:
                    raise ValueError(f'project media {index}: missing rel_path')
                combined = posixpath.normpath(posixpath.join(project_folder, rel))
                if (combined in {'.', '..'} or combined.startswith('../')
                        or PurePosixPath(combined).is_absolute()):
                    raise ValueError(f'project media {index}: unsafe rel_path {rel!r}')
                asset(root, FACTORY + combined)
    else:
        with file.open('rb') as stream:
            header = stream.read(22)
        if suffix == '.wav':
            valid = header[:4] == b'RIFF' and header[8:12] == b'WAVE' and file.stat().st_size > 44
        else:
            valid = header[:8] == b'MThd\x00\x00\x00\x06' and header[14:18] == b'MTrk' and file.stat().st_size > 22
    if not valid:
        raise ValueError(f"invalid {category} file")


def check(root):
    errors = []

    def require(name, read=False):
        try:
            path = asset(root, name)
            if read:
                return path.read_text(encoding="utf-8-sig")
        except (OSError, ValueError) as exc:
            errors.append(f"{name}: {exc}")
        return None

    def load(name):
        text = require(name, read=True)
        if text is not None:
            try:
                return json.loads(text)
            except (ValueError, RecursionError) as exc:
                errors.append(f"{name}: {exc}")
        return None

    # Inline links in the release guides. Source review records aren't offline help.
    for guide in GUIDES:
        name = f"docs/{guide}.md"
        text = require(name, read=True) or ""
        for link in re.findall(r"\]\(([^)\n]+)\)", text):
            target = unquote(re.split(r"[#?]", link, maxsplit=1)[0])
            if not target or target.startswith(("https://", "http://", "mailto:")):
                continue
            if target.startswith(("changes/", "evidence/", "next-level/")):
                continue
            if target.startswith("../examples/"):
                require(target[3:])
            else:
                require("docs/" + target.removeprefix("./"))

    for stem, field in SCHEMAS.items():
        name = f"docs/schema/{stem}.schema.json"
        schema = load(name)
        if (not isinstance(schema, dict) or schema.get("type") != "object"
                or schema.get("$schema") != "https://json-schema.org/draft/2020-12/schema"
                or not isinstance(schema.get("properties"), dict)
                or field not in schema["properties"]):
            errors.append(f"{name}: expected object schema with {field}")

    for item in ("Afterglow-Mix.rizz.json", "moonrise.recipe.json", "break.wav", "sub.wav",
                 "chords.wav", "glass.wav"):
        require("examples/afterglow/" + item)
    require("examples/styles/dubstep/README.md")
    for folder, title in [("minimal", "Glass Orchard"), ("dubstep", "Pressure Lock")]:
        name = f"examples/styles/{folder}/style.json"
        pack = load(name)
        if (not isinstance(pack, dict) or pack.get("version") != 1
                or not isinstance(pack.get("meta"), dict) or pack["meta"].get("name") != title
                or not pack.get("tracks") or not pack.get("sections")):
            errors.append(f"{name}: expected {title} v1 style")
    recipe = load("examples/forge/prism-relay.recipe.json")
    if (not isinstance(recipe, dict) or recipe.get("version") != 1
            or not isinstance(recipe.get("actions"), list)
            or not any(isinstance(a, dict) and a.get("op") == "forge" and a.get("track") == "Lead"
                       for a in recipe["actions"])):
        errors.append("Prism Relay: expected v1 Forge action on Lead")

    catalog = load(FACTORY + "catalog.json")
    if not isinstance(catalog, list) or len(catalog) != 303:
        errors.append("factory catalog: expected 303 entries")
    else:
        seen = set()
        counts = Counter()
        for i, row in enumerate(catalog):
            path = row.get("path") if isinstance(row, dict) else None
            if not isinstance(path, str) or path.casefold() in seen:
                errors.append(f"factory row {i}: invalid or duplicate path {path!r}")
                continue
            seen.add(path.casefold())
            try:
                factory_media(root, row.get('category'), path)
                counts[row['category']] += 1
            except (OSError, ValueError, RecursionError) as exc:
                errors.append(f"factory row {i} {path!r}: {exc}")
        for category, (expected, _, _) in MEDIA.items():
            if counts[category] != expected:
                errors.append(f"factory {category}: expected {expected}, got {counts[category]}")
    return errors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="extracted folder containing docs and examples")
    root = parser.parse_args().root
    if not root.is_dir():
        parser.error(f"not a directory: {root}")
    errors = check(root)
    for error in dict.fromkeys(errors):
        print(f"FAIL: {error}", file=sys.stderr)
    if errors:
        return 1
    print(f"OK: {len(GUIDES)} guides, {len(SCHEMAS)} schemas, Prism Relay, 2 styles, 303 factory paths")
    return 0


if __name__ == "__main__":
    sys.exit(main())
