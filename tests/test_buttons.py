# SPDX-License-Identifier: GPL-3.0-or-later
"""Check Vez's control inventory. This is not a substitute for clicking the UI."""
import os
import re
import shutil
import subprocess
import unittest
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "src"
BUTTON = re.compile(
    r'\b(?:IconButton|Button|ButtonLike|Checkbox|UpdateButton)::new\(\s*'
    r'\(?(?:"([^"]+)"|([^,\n]+))'
)

# Constructor IDs, including the keys of controls built in a loop. Count
# duplicates as separate sites, e.g. the two independent "id" loops.
SITES = {
    "live_render.rs": "typst-problem finish-arrange",
    "native_pdf.rs": "edit-source prev-match commit close-field",
    "pdf_reader.rs": "pdf-dock pdf-page-menu key",
    "reference_view.rs": (
        "check-library inspect-again dismiss-inspector typst-location empty-page "
        "key find-entry reference-kind reference-uses reference-insert label"
    ),
    "pdf_navigator.rs": "nav-close nav-prev nav-next nav-page nav-earlier nav-later nav-target",
    "writing_ui.rs": "key",
    "writing_form.rs": "writing-close writing-submit",
    "writing_picker.rs": "input-cancel input-ok",
    "tinymist_tools.rs": "vez-document-status",
    "report_ui.rs": "restore-draft copy-report close-report",

    "typst_features.rs": (
        'id vez-edit-settings vez-ui-ja pdf-window ElementId::from(feature.marker()) '
        'id id format!("tm-{key}-{value}") ElementId::from(key)'
    ),
    "project_settings.rs": (
        'format!("open-{ext}-{id}") '
        'choose-image-dir vez-project-json toggle-project-fonts remove-project-font '
        'add-project-font project-output clear-project-output'
    ),
    "preview_controls.rs": (
        "follow choose-mode id id typst-page-number out zoom in find export-pdf "
        "prev-page next-page retry dock tools"
    ),
}

# Verify the requested operation without launching an updater, opening a
# browser or changing the developer's default application.
INSTALLATION = {
    "apply-vez-update": 'run("update",cx)',
    "IconName::Warning": "check(w,cx)",
    "typst-update": "check(w,cx)",
    "typst-auto": 'run(ifenabled{"pause"}else{"resume"}',
    "typst-versions": 'run("versions1",',
    "typst-previous": 'confirm("rollback",',
    "typst-releases": 'cx.open_url(',
    "release": "confirm(command.clone(),",
    "older-page": "page.saturating_sub(1)",
    "newer-page": "page+1",
    "typst-integration": "after_exit(action,",
    "import-profile": 'after_exit("import-profile",',
    "typst-default": 'confirm("official",',
    "typst-shortcut": 'run("shortcut",',
    "typst-repair": 'confirm("repair",',
    "typst-help": 'manual_url("guide",',
    "typst-folder": "cx.open_with_system(&folder)",
    "typst-log": "cx.open_with_system(iflog.exists()",
    "typst-language": 'run("language",',
    "typst-setup": "cx.open_url(SETUP)",
}
SITES["updates.rs"] = " ".join(INSTALLATION)


def check_sites(test, name, source):
    matches = list(BUTTON.finditer(source))
    keys = [m[1] or m[2] for m in matches]
    test.assertEqual(Counter(keys), Counter(SITES.get(name, "").split()), name)
    for i, key in enumerate(keys):
        end = matches[i+1].start() if i+1 < len(keys) else len(source)
        body = re.sub(r"\s+", "", source[matches[i].end():end])
        handler = ".menu(" if key in {"choose-mode", "zoom", "tools", "pdf-page-menu"} else ".on_click("
        test.assertTrue(handler in body, f"Missing handler for {name}:{key}")
        if name == "updates.rs":
            test.assertTrue(INSTALLATION[key] in body, f"Unexpected operation for {key}")
            if key == "apply-vez-update":
                test.assertIn('after_exit("restart",w,cx)', body)
    return len(matches)


def src(name):
    return (SRC / name).read_text(encoding="utf8")


class Buttons(unittest.TestCase):
    def test_desktop_layouts(self):
        shell = shutil.which("pwsh")
        if not shell and not os.environ.get("GITHUB_ACTIONS"):
            self.skipTest("PowerShell 7 is required for the desktop test harness")
        self.assertTrue(shell, "PowerShell 7 is missing from the CI runner")
        subprocess.run([shell, "-NoProfile", "-NonInteractive", "-File",
                        str(ROOT / "tests/CheckLayout.ps1")], check=True, timeout=30)

    def test_inventory_and_handlers(self):
        files = {p.relative_to(SRC).as_posix() for p in SRC.rglob("*")
                 if p.is_file() and p.name.endswith((".rs", ".rs.inc"))}
        self.assertFalse(SITES.keys() - files)
        toolbar = (ROOT / "patches/toolbar.patch").read_text(encoding="utf8")
        SITES["toolbar.patch"] = "typst-preview"
        try:
            toolbar_count = check_sites(self, "toolbar.patch", "\n".join(
                line[1:] for line in toolbar.splitlines() if line.startswith("+")))
        finally:
            del SITES["toolbar.patch"]
        count = toolbar_count
        for name in sorted(files):
            with self.subTest(name=name):
                count += check_sites(self, name, src(name))
        print(f"{count} GPUI button and checkbox sites checked")

    def test_dynamic_groups(self):
        for name, loop, expected in [
            ("pdf_reader.rs", "key, text, disabled",
             "back forward browse prev goto next out actual in width page find "
             "note copy-notes embed-notes reload window"),
            ("preview_controls.rs", "kind, title",
             "choose outline refs check table writing-grid writing-arrange image writing-cite writing-writing writing-research"),
            ("preview_controls.rs", "id, icon, number", "slide-prev slide-next"),
            ("preview_controls.rs", "id, icon, title, enabled, next", "back forward"),
            ("reference_view.rs", "key, title, action", "citations symbols"),
            ("reference_view.rs", "id, (label, kind)", "All Figures Tables Equations Headings"),
            ("reference_view.rs", "label, next", "Previous Next"),
        ]:
            with self.subTest(loop=loop):
                rows = src(name).split(f"for ({loop}) in [", 1)[1].split("]", 1)[0]
                self.assertCountEqual(re.findall(r'\(\s*"([^"]+)"\s*,', rows), expected.split())

    def test_report_and_window_policy(self):
        files = {p.name: p.read_text(encoding="utf8") for p in SRC.rglob("*.rs")}
        windows = {name for name, code in files.items() if ".open_window(" in code}
        self.assertEqual(windows, {"writing_picker.rs", "preview_controls.rs", "pdf_reader.rs"})
        for name in windows:
            self.assertIn("window_options(", files[name])
            self.assertNotIn("WindowOptions::default()", files[name])
        report = files["report_ui.rs"]
        self.assertIn("ws.toggle_modal(", report)
        self.assertIn("!cx.reduce_motion()", report)
        self.assertIn("Stop recording", report)
        self.assertIn("ws.show_notification(", report)

    def test_native_writing_and_pdf_navigation(self):
        self.assertFalse(list((ROOT / "tools").glob("*.cs")))
        self.assertFalse((ROOT / "builder/Build-Tools.ps1").exists())
        self.assertIn("writing_image::Photo::open", src("writing_native.rs"))
        self.assertIn("writing_picker", src("pdf_navigator.rs"))
        for action in ("move-left", "move-right", "merge", "fill"):
            self.assertIn(f'self.button("{action}"', src("writing_ui.rs"))
        for name in ("Package.py", "Package.ps1"):
            self.assertNotIn("TypstTools", (ROOT / "builder" / name).read_text(encoding="utf8"))

    def test_incomplete_coverage_fails(self):
        sample = ('Button::new("typst-problem", name).on_click(handler)'
                  'Button::new("finish-arrange", name).on_click(handler)')
        check_sites(self, "live_render.rs", sample)
        for broken in (sample + 'Button::new("untested", name).on_click(handler)',
                       sample.replace(".on_click(handler)", ""), ""):
            with self.assertRaises(AssertionError):
                check_sites(self, "live_render.rs", broken)

    def test_core_commands_are_independent_of_the_windows_helper(self):
        entry = src("typst_preview.rs")
        self.assertNotIn("windows_tools", entry)
        for file in SRC.glob("*.rs"):
            code = file.read_text(encoding="utf8")
            self.assertNotIn('helper("TypstTools")', code, file.name)
            self.assertNotIn("windows_tools::", code, file.name)
        for name in ("research.rs", "research_ui.rs", "research_selection.rs", "molecule_source.rs"):
            self.assertNotIn('#[cfg(unix)]\n#[path = "' + name + '"]', entry)
        self.assertNotIn("utf16", src("research_selection.rs"))
        self.assertIn("research_ui::show", src("typst_tools.rs"))
        self.assertIn("writing_native::paste_figure", src("typst_tools.rs"))
        self.assertIn("writing_native::new_document", src("typst_tools.rs"))
        self.assertNotIn("writing_request(", src("typst_tools.rs"))
        for name in ("writing_portable.rs", "writing_form.rs", "writing_sources.rs",
                     "writing_spell.rs", "writing_corrections.rs", "writing_review.rs",
                     "writing_export.rs", "writing_formula.rs"):
            self.assertNotIn("windows_tools::", src(name))
            self.assertNotIn("research::worker", src(name))
            self.assertNotIn('#[cfg(unix)]\\n#[path = "' + name + '"]', entry)

    def test_flush_before_dropping_pdf_pipe(self):
        code = src("paper_pdf.rs").split("stream.write_all(bytes).await?", 1)[1]
        self.assertIn("stream.flush().await?", code.split("let receive", 1)[0])


if __name__ == "__main__":
    unittest.main()
