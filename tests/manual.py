# SPDX-License-Identifier: GPL-3.0-or-later
"""Check the GitHub manual without a Zed checkout. --write refreshes machine columns."""
import argparse
import json
import re
from pathlib import Path
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parents[1]
PAGES = ("guide", "features", "actions", "commands", "settings")
SERVER = "lsp.tinymist.settings."


def read(path):
    return (ROOT / path).read_text(encoding="utf-8")


def quoted(text):
    return re.findall(r'"([^"]*)"', text)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def code(value):
    return f"`{value}`"


def palette(action):
    # Zed verifies the actual human_name after compilation.
    namespace, name = action.split("::")
    words = re.findall(r"[A-Z]+(?=[A-Z][a-z]|$)|[A-Z][a-z0-9]*", name)
    return namespace.replace("_", " ") + ": " + " ".join(
        w if len(w) > 1 and w.isupper() else w.lower() for w in words
    )


def commands():
    windows = read("patches/keymaps.patch").split("+++ b/assets/keymaps/default-windows.json", 1)[1]
    apply = "\n".join(l[1:] for l in windows.splitlines() if l.startswith("+"))
    apply += "\n" + "\n".join(read(f"patches/{p}.patch") for p in ("workspace", "zed", "menus", "project_panel", "search"))
    keys = {}
    for line in apply.splitlines():
        if '"bindings":' not in line:
            continue
        for key, action in json.loads(line.strip().rstrip(","))["bindings"].items():
            keys.setdefault(action, []).append(code(key))
    require(keys, "Windows keymap not found")
    ids = set()
    for path in sorted((ROOT / "src").rglob("*")):
        if path.suffix not in (".rs", ".inc"):
            continue
        src = re.sub(r"(?m)^\s*(?:///|#\[action\().*$", "", read(path))
        groups = re.findall(r"actions!\(\s*(\w+),\s*\[(.*?)\]\s*,?\s*\)", src, re.S)
        require(len(groups) == src.count("actions!("), f"unparsed actions in {path}")
        for namespace, body in groups:
            if "$($name),+" in body:
                block = re.search(r"writing_actions!\s*\{([^}]*)\}", src)[1]
                names = re.findall(r'(\w+)\s*=>\s*"[^"]+"', block)
                require(len(names) == block.count("=>"), "unparsed writing command")
                body = body.replace("$($name),+", ",".join(names))
            for name in body.strip().rstrip(",").split(","):
                action = f"{namespace}::{name.strip()}"
                require(name.strip().isidentifier() and action not in ids, action)
                ids.add(action)
    require(ids and not (keys.keys() - ids - {"markdown::OpenPreviewToTheSide"}),
            "missing actions or unexpected keymap target")
    # Vez also binds Markdown preview and redirects the upstream update command.
    ids.update(keys)
    if "auto_update::Check" in apply:
        ids.add("auto_update::Check")
    return {a: (code(palette(a)), ", ".join(keys.get(a, [])) or "—") for a in sorted(ids)}


def cli():
    catalog = json.loads(read("core/src/commands.json"))
    rows = {}
    for name, option in catalog["options"].items():
        alias, value = option.get("alias"), option.get("value")
        rows[name] = (code(alias) if alias else "—",
                      (code(value) + (" …" if option.get("repeat") else "")) if value else "—")
    for name, command in catalog["commands"].items():
        flags = command["flags"]
        require(set(flags) <= catalog["options"].keys() and len(flags) == len(set(flags)),
                f"{name}: invalid or repeated option")
        arg = command["argument"]
        rows[name] = (code(arg) if arg else "—", ", ".join(map(code, flags)))
    require(catalog["commands"] and catalog["options"], "missing CLI metadata")
    return rows


def settings():
    model = read("src/vez_settings.rs")
    ui = read("src/typst_features.rs")
    export = read("src/pdf_export.rs")
    switches = read("src/vez_i18n.rs").split("pub const SWITCHES:")[1].split("];")[0]
    flags = {quoted(fields)[2]: default for fields, default in
             re.findall(r'\(((?:\s*"[^"]*",){5})\s*(true|false),?\s*\)', switches)}
    defaults = {f"vez.{group}.{field}": flags[name] for name, group, field in re.findall(
        r'"([\w-]+)"\s*=>\s*&mut self\.(\w+)\.get_or_insert_default\(\)\.(\w+)', model)}
    require(len(defaults) == len(flags) > 0, "unmapped feature switch")
    for key, default in re.findall(r"(preview\.\w+|pdf\.\w+|japanese_ui)\.unwrap_or\((true|false)\)", ui):
        defaults["vez." + key] = default
    rows = {}

    def add(key, kind, default, choices=()):
        require(key not in rows and (not choices or default in choices), key)
        rows[key] = kind, code(default), ", ".join(map(code, choices)) or "—"

    sections = re.findall(r'section!\((\w+), "([\w.]+)", \{([^}]*)\}\);', model)
    require(len(sections) == model.count("section!(") > 0, "unparsed setting section")
    paths = {name: path for name, path, _ in sections}
    for _, path, body in sections:
        fields = re.findall(r'(\w+): (\w+) => "[^"]+"', body)
        require(len(fields) == body.count("=>"), path)
        for field, kind in fields:
            key = path + "." + field
            if kind in paths:
                require(paths[kind] == key, key)
            elif kind == "bool":
                add(key, "boolean", defaults[key], ["true", "false"])
            elif kind == "String" and field == "image_folder":
                require(re.search(r"w\.image_folder\)\s*\.unwrap_or_default\(\)", ui), key)
                add(key, "string", '""')
            else:
                enum = re.search(r"pub enum " + kind + r" \{([^}]*)\}", model)[1]
                snake = lambda s: re.sub(r"(?<!^)([A-Z])", r"_\1", s).lower()
                default = snake(re.search(r"#\[default\]\s*(\w+)", enum)[1])
                add(key, "string", default, [snake(v) for v in re.findall(r"(\w+),", enum)])

    fields = ui.split("let fields:")[1].split("];")[0]
    presets = {k: quoted(v) for k, v in re.findall(r"let (\w+)[^=;\n]*= &\[([^\]]+)\]", ui)}
    choices = re.findall(r'\(\s*"([\w.]+)",\s*tr\([^)]+\),\s*"(\w+)",\s*(&\[[^\]]*\]|\w+),\s*\)', fields)
    require(len(choices) == fields.count("tr(") > 0, "unparsed Tinymist setting")
    for key, default, options in choices:
        path = "languages.Typst.format_on_save" if key == "format_on_save" else SERVER + key
        kind = "integer" if default.isdigit() else "boolean" if options == "switches" else "string"
        add(path, kind, default, quoted(options) if options.startswith("&") else presets[options])
    triggers = re.findall(r'"pdf-[\w-]+",\s*"(\w+)",\s*tr\(', ui)
    trigger = re.search(r'fn trigger.*?unwrap_or\("(\w+)"\)', export, re.S)[1]
    add(SERVER + "exportPdf", "string", trigger, triggers)
    folders = dict(re.findall(r'pub const (\w+): &str = "([^"]+)"', export))
    paths = re.findall(r'"pdf-[\w-]+",\s*pdf_export::(\w+),', ui)
    default = re.search(r'get\("outputPath"\).*?unwrap_or\(pdf_export::(\w+)\)', ui, re.S)[1]
    add(SERVER + "outputPath", "string", folders[default], [folders[p] for p in paths])
    project = read("src/project_settings.rs").split("fn project_settings(")[1]
    for key, kind in [("fontPaths", "string[]"), ("vezDisabledFonts", "string[]"),
                      ("typstExtraArgs", "string[]"),
                      ("inputs", "object"), ("rootPath", "string")]:
        require(f'"{key}"' in project, key)
        add(SERVER + key, kind, "unset")
    for field in quoted(project.split("for field in [")[1].split("]")[0]):
        require(any(k.split(".")[3:4] == [field] for k in rows), field)
    overrides = json.loads(re.search(
        r'let mut options = json!\((\{"settings":.*\})\);', read("src/typst_preview.rs")
    )[1])
    for key, value in overrides["settings"].items():
        require(rows[SERVER + key][1] == code(value), f"editor default differs: {key}")
    return rows


def table(text, rows, name, write=False):
    seen = set()
    lines = text.splitlines(keepends=True)
    for i, line in enumerate(lines):
        if not line.startswith("| `"):
            continue
        cells = [v.strip() for v in line.strip().strip("|").split("|")]
        key = cells[0].strip("`")
        where = f"{name}:{i+1} {key}"
        require(key in rows and key not in seen, f"unknown or repeated item {where}")
        seen.add(key)
        values = [code(key), *rows[key]]
        require(len(cells) == 5 and all(cells[len(values):]), f"missing explanation {where}")
        if write:
            lines[i] = "| " + " | ".join(values + cells[len(values):]) + " |\n"
        else:
            require(cells[:len(values)] == values, f"{where} expected {values}")
    require(seen == rows.keys(), f"{name} missing {sorted(rows.keys()-seen)}")
    return "".join(lines)


def links(path, text, files):
    for url in re.findall(r"\]\(([^)\n]+)\)", text):
        if url.startswith(("https://", "http://", "mailto:")):
            continue
        dest, _, fragment = unquote(url).partition("#")
        target = (path.parent / dest).resolve() if dest else path
        require(target.is_relative_to(ROOT) and target.exists(), f"{path.name}: broken link {url}")
        if fragment:
            body = files[target] if target in files else read(target)
            ids = re.findall(r'<a id="([^"]+)"', body)
            for title in re.findall(r"^#+ (.+)$", body, re.M):
                ids.append(re.sub(r"[^\w -]", "", title.lower()).replace(" ", "-"))
            require(fragment in ids, f"{path.name}: missing anchor {url}")


def validate_example(data, settings, prefix=""):
    for key, value in data.items():
        path = prefix + key
        if isinstance(value, dict) and path not in settings:
            validate_example(value, settings, path + ".")
            continue
        require(path in settings, f"unknown example key {path}")
        kind, _, options = settings[path]
        actual = {"boolean": bool, "string": str, "integer": int, "string[]": list, "object": dict}
        require(type(value) is actual[kind], f"wrong example type {path}")
        if kind == "string" and path.startswith("vez.") and options != "—":
            require(code(value) in options.split(", "), f"wrong example value {path}")


def check_controls(files):
    # These toolbar actions do not all have palette IDs.
    tools = read("src/preview_controls.rs")
    pdf = read("src/pdf_reader.rs").split("for (key, text, disabled) in [")[1].split("] {")[0]
    labels = re.findall(r'\("[\w-]+", "([A-Za-z][^"]*)"', pdf)
    items = tools.split("for (kind, title) in [")[1].split("] {")[0]
    labels.extend(re.findall(r'\("[\w-]+", "([^"]+)"\)', items))
    translations = dict(re.findall(r'"([^"]+)" => "([^"]+)"', read("src/locale_ja.rs")))
    for lang in ("", ".ja"):
        text = files[ROOT / f"docs/features{lang}.md"]
        for label in labels:
            title = translations.get(label, label) if lang else label
            require(title.rstrip("…") in text, f"missing control {title} in features{lang}.md")
        commands_text = files[ROOT / f"docs/actions{lang}.md"]
        aliases = re.findall(r'deprecated_aliases = \["([^"]+)"', read("src/updates.rs") + read("src/desktop_updates.rs"))
        require(set(aliases) == set(re.findall(r"`(zed_typst::\w+)`", commands_text)),
                f"check legacy bindings in actions{lang}.md")


def shortcut_examples(text, actions, name):
    # Command references use Zed notation. The guides show Windows key labels.
    keys = {k for _, cell in actions.values() for k in re.findall(r"`([^`]+)`", cell)}
    for key in re.findall(r"`((?:ctrl|alt|shift)-[a-z0-9 -]+)`", text):
        require(key in keys, f"{name} unknown shortcut {key}")
    for key in re.findall(r"\b(Ctrl\+Alt\+[A-Z0-9]+|F\d{1,2})(?![A-Za-z0-9])", text, re.ASCII):
        if key in {"F5", "F11"}:  # Presentation controls are local to the PDF window.
            continue
        require(key.lower().replace("+", "-") in keys, f"{name} unknown shortcut {key}")


def check(files, write=False):
    catalogs = {"actions": commands(), "commands": cli(), "settings": settings()}
    headings = {}
    tables = {}
    for lang in ["", ".ja"]:
        pages = {name: ROOT / f"docs/{name}{lang}.md" for name in PAGES}
        readme = ROOT / f"README{lang}.md"
        for name, path in pages.items():
            require(f"](docs/{path.name})" in files[readme], f"{readme.name} missing {path.name}")
            text = files[path]
            if name in catalogs:
                files[path] = table(text, catalogs[name], path.name, write)
            shortcut_examples(files[path], catalogs["actions"], path.name)
            sections = re.findall(r'^<a id="([\w-]+)"></a>\n##+ .+$', text, re.M)
            require(sections and len(sections) == len(set(sections)) ==
                    len(re.findall(r"^##+ ", text, re.M)), f"check section ids in {path}")
            require(headings.setdefault(name, sections) == sections, f"section mismatch {path}")
            counts = [len(re.findall(r"^\| ", section, re.M)) for section in text.split('<a id="')]
            require(tables.setdefault(name, counts) == counts, f"table mismatch {path}")
            for example in re.findall(r"```json\n(.*?)\n```", text, re.S):
                data = json.loads(example)
                if name == "commands" and "schema" in data and "command" not in data:
                    require(data["schema"] == 1 and "requiredHeadings" in data, "invalid profile example")
                elif name == "commands":
                    require(data["command"] in catalogs["commands"] and type(data["ok"]) is bool
                            and isinstance(data["diagnostics"], list), "invalid CLI example")
                elif isinstance(data, list):
                    for group in data:
                        for action in group["bindings"].values():
                            require(action in catalogs["actions"], f"unknown action {action} in {path}")
                else:
                    validate_example(data, catalogs["settings"])
            for line in text.splitlines():
                if line.startswith("| "):
                    require(all(c.strip() for c in line.strip("|").split("|")), f"empty cell {path}: {line}")
    check_controls(files)
    for path, text in files.items():
        links(path, text, files)
    menu = read("src/typst_preview.rs")
    routes = dict(re.findall(r'&(\w+), cx\| open_manual\("(\w+)", cx\)', menu))
    require('"{HOME}/blob/main/docs/{page}{suffix}.md"' in menu, "manual URL")
    require(sorted(routes.values()) == sorted(PAGES) and all(
        f"vez::{key}" in catalogs["actions"] and re.search(rf"\),\s*{key},?\s*\)", menu) for key in routes
    ) and "crate::typst_preview::manual_menu()" in read("patches/zed.patch"), "check Help menu")
    return catalogs


def verify_binary(path, actions):
    built = {a["name"]: a["human_name"] for a in json.loads(path.read_bytes())["actions"]}
    own = {k for k in built if k.startswith(("typst::", "vez::"))}
    require(own <= actions.keys(), f"undocumented actions in editor: {own-actions.keys()}")
    for action, (name, _) in actions.items():
        require(action in built and code(built[action]) == name,
                f"{action}: palette name {built.get(action)!r}, expected {name}")


def documents():
    paths = [*ROOT.glob("README*.md"), *(ROOT / "docs").glob("*.md")]
    return {p: read(p) for p in paths}


def summary(catalogs):
    counts = {name: len(rows) for name, rows in catalogs.items()}
    counts["options"] = sum(key.startswith("--") for key in catalogs["commands"])
    counts["commands"] -= counts["options"]
    return ", ".join(f"{n} {name}" for name, n in counts.items())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true")
    parser.add_argument("--actions", type=Path, help="JSON from Zed --dump-all-actions")
    args = parser.parse_args()
    files = documents()
    catalogs = check(files, args.write)
    if args.actions:
        verify_binary(args.actions, catalogs["actions"])
    if args.write:
        for path, body in files.items():
            if body != read(path):
                path.write_text(body, encoding="utf-8", newline="\n")
    print("EN + JA:", summary(catalogs))
