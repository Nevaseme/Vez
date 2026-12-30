# SPDX-License-Identifier: GPL-3.0-or-later
import re
import unittest

import manual


class Manual(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.files = manual.documents()

    def test_reference(self):
        result = manual.check(self.files.copy())
        print(manual.summary(result), "in English and Japanese")

    def test_choice_help(self):
        # Every preset must explain what the selected value does, in both languages.
        help_text = manual.read("src/setting_help.rs")
        ui = manual.read("src/typst_features.rs")
        for path, (_, _, options) in manual.settings().items():
            if path == "languages.Typst.format_on_save":
                key = "format_on_save"
            elif path.startswith(manual.SERVER):
                key = path.removeprefix(manual.SERVER)
            else:
                continue
            if key in ("exportPdf", "outputPath"):
                continue  # The export buttons use their IDs below.
            for option in re.findall(r"`([^`]+)`", options):
                value = "_" if option.isdigit() else f'"{option}"'
                arm = re.escape(f'("{key}", {value})')
                self.assertRegex(help_text, arm + r'\s*=>\s*tr\(\s*"[^"]+",\s*"[^"]+"', path)
        for button in re.findall(r'(?<!\w)\(\s*"((?:pdf|doi|bib)-[\w-]+)",', ui):
            self.assertRegex(ui, f'"{button}"' + r'\s*=>\s*tr\(\s*"[^"]+",\s*"[^"]+"', button)
        switches = manual.read("src/vez_i18n.rs").split("pub const SWITCHES:")[1].split("];")[0]
        for key in manual.quoted(switches)[2::5]:
            self.assertIn(f'"{key}" =>', help_text)

    def test_omissions_and_stale_items(self):
        for name, catalog in (("commands", manual.cli()), ("actions", manual.commands()), ("settings", manual.settings())):
            for lang in ("", ".ja"):
                path = manual.ROOT / f"docs/{name}{lang}.md"
                text = self.files[path]
                row = next(line for line in text.splitlines() if line.startswith("| `"))
                for replacement in ("", row + "\n" + row, row.replace("`", "`removed", 1),
                                    row.rsplit("|", 2)[0] + "|  |"):
                    with self.subTest(path=path.name, replacement=replacement):
                        with self.assertRaises(ValueError):
                            manual.table(text.replace(row, replacement, 1), catalog, path.name)

    def test_column_drift(self):
        for name, catalog, columns in (
            ("commands", manual.cli(), [1, 2]),
            ("actions", manual.commands(), [1, 2]),
            ("settings", manual.settings(), [1, 2, 3]),
        ):
            path = manual.ROOT / f"docs/{name}.md"
            text = self.files[path]
            row = next(line for line in text.splitlines() if line.startswith("| `") and "—" not in line)
            for col in columns:
                with self.subTest(page=name, column=col):
                    cells = row.split(" | ")
                    cells[col] = "incorrect"
                    edited = text.replace(row, " | ".join(cells), 1)
                    with self.assertRaisesRegex(ValueError, "expected"):
                        manual.table(edited, catalog, name)
                    self.assertEqual(manual.table(edited, catalog, name, write=True), text)

    def test_cli_aliases_and_values(self):
        for lang in ("", ".ja"):
            page = manual.ROOT / f"docs/commands{lang}.md"
            text = self.files[page]
            for old, new in [("`-o`", "`-x`"), ("`KEY=VALUE` …", "`KEY`"), ("`--layout`, ", "")]:
                with self.assertRaises(ValueError):
                    manual.table(text.replace(old, new, 1), manual.cli(), page.name)

    def test_navigation(self):
        page = manual.ROOT / "docs/guide.ja.md"
        original = self.files[page]
        for link, message in (("missing.md", "broken link"), ("features.ja.md#missing", "missing anchor")):
            with self.assertRaisesRegex(ValueError, message):
                manual.links(page, f"[guide]({link})", self.files)
        with self.assertRaisesRegex(ValueError, "section mismatch"):
            manual.check(self.files | {page: original.replace('id="install"', 'id="extra"')})

    def test_shortcuts_in_prose(self):
        for text in ["`ctrl-alt-delete`", "**Ctrl+Alt+X9**", "**F9**"]:
            with self.assertRaisesRegex(ValueError, "unknown shortcut"):
                manual.shortcut_examples(text, manual.commands(), "guide")

    def test_examples(self):
        settings = manual.settings()
        for key, value in [("follow", "true"), ("follow_typo", True), ("source_double_click", "jump")]:
            with self.assertRaises(ValueError):
                manual.validate_example({"vez": {"preview": {key: value}}}, settings)


if __name__ == "__main__":
    unittest.main()
