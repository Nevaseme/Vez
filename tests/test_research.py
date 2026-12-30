# SPDX-License-Identifier: GPL-3.0-or-later
"""Offline contracts for the optional research tools. No third-party imports."""
import ast
import tempfile
import zipfile
from pathlib import Path
import re
import runpy
import unittest
from urllib.parse import urlparse

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / "tools" / "research"


class Research(unittest.TestCase):
    def test_pinned_components_and_settings(self):
        parts = set()
        for line in (TOOLS / "packages.tsv").read_text().splitlines():
            name, url, size, digest, uncompressed = line.split("\t")
            self.assertNotIn(name, parts)
            parts.add(name)
            self.assertRegex(name, r"^[a-z0-9-]+$")
            self.assertEqual(urlparse(url).scheme, "https")
            self.assertIn(urlparse(url).hostname, {"www.python.org", "files.pythonhosted.org"})
            self.assertRegex(digest, r"^[a-f0-9]{64}$")
            self.assertGreater(int(uncompressed), int(size))
        cs = (ROOT / "tools/ResearchKit.cs").read_text(encoding="utf-8")
        editor = (ROOT / "src/typst_tools.rs").read_text(encoding="utf-8")
        ids = re.search(r"const RESEARCH: .*? = \[(.*?)\];", editor, re.S)[1]
        modules = re.findall(r'new ResearchKit\("(\w+)","(\w+)","([^"]+)","([^"]+)"\)', cs)
        self.assertCountEqual(re.findall(r'"(\w+)"', ids), [m[0] for m in modules])
        self.assertEqual(parts, {"python"} | {lib for _, _, libs, _ in modules for lib in libs.split()})
        for _, module, _, _ in modules:
            code = "\n".join((TOOLS / f"{f}.py").read_text(encoding="utf-8") for f in ["common", module])
            self.assertLess(len(code), 26000, "keep worker under Windows command-line limit")
            tree = ast.parse(code)
            self.assertTrue({"probe", "run", "main"} <= {n.name for n in tree.body if isinstance(n, ast.FunctionDef)})
            for call in (n for n in ast.walk(tree) if isinstance(n, ast.Call)):
                self.assertNotIn(ast.unparse(call.func).split(".")[-1], {"exec", "eval", "parse_expr", "sympify"})

    def test_platform_matrix(self):
        native = runpy.run_path(str(TOOLS / "portable.py"))
        lock = (TOOLS / "portable.tsv").read_text()
        for os_name, arch in (("Darwin","x86_64"), ("Darwin","arm64"),
                              ("Linux","x86_64"), ("Linux","aarch64")):
            for minor in (12, 13, 14):
                for feature in native["PACKAGES"]:
                    selected = native["select"](lock,feature,os_name,arch,minor)
                    for size,digest,path in selected.values():
                        self.assertRegex(digest, "^[a-f0-9]{64}$")
                        self.assertGreater(size,0)
                        self.assertRegex(path, r"^[a-zA-Z0-9_./+-]+\.whl$")

    def test_portable_writing(self):
        tools = runpy.run_path(str(TOOLS.parent / "writing.py"))
        run = tools["run"]
        self.assertEqual(tools["formula"](r"\frac{a}{b}",False), "$frac(a, b)$")
        self.assertRaises(ValueError,tools["formula"],r"\input{x}",False)
        self.assertIn("#table", [r["text"] for r in run(dict(mode="fix",text="#tabl",start=4))])
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            file = root / "sample.md"
            file.write_text("[[other]]")
            (root / "other.md").write_text("[[sample]]")
            args = dict(root=str(root),file=str(file),text=file.read_text())
            self.assertEqual(run(dict(args,mode="links"))[0]["open"], str(root / "other.md"))
            request = dict(args,mode="review",text="🙌決定",start=4,end=10)
            version = run(request)["version"]
            run(dict(request,action="add",version=version,author="A",comment="B",replacement="C"))
            changed = dict(request,action="apply",version=run(request)["version"],index=0)
            self.assertEqual(run(changed),dict(start=4,end=10,text="C"))
            self.assertRaises(ValueError,run,dict(changed,text="🙌決定決定"))
            self.assertRaises(ValueError,run,dict(changed,action="remove",version=version))
            dest = root/"example.zip"
            run(dict(mode="zip",root=str(root),dest=str(dest),files=[str(file)]))
            with zipfile.ZipFile(dest) as archive:
                self.assertEqual(archive.namelist(),["sample.md"])

    def test_plots(self):
        helpers = runpy.run_path(str(TOOLS / "common.py"))
        values = helpers["numbers"](helpers["lines"]("X,Y\r\n0,5\n1,3\n2,2"), True)
        with self.assertRaises(ValueError):
            helpers["numbers"]([["1","3"],["2","nan"]])
        for reverse in [True, False]:
            svg = helpers["plot"]([("A & B",values,"line")],"Time","Signal",reverse)
            self.assertIn("A &amp; B", svg)
            coords = re.search(r'points="([^"]+)"', svg)[1].split()
            self.assertEqual(float(coords[0].split(",")[0]) > float(coords[-1].split(",")[0]), reverse)

    def test_preserve_peaks(self):
        reduce_line = runpy.run_path(str(TOOLS / "common.py"))["reduce_line"]
        data = [(i, 0) for i in range(50000)]
        data[105] = (105, -80)
        data[106] = (106, 100)
        small = reduce_line(data)
        self.assertLessEqual(len(small), 3200)
        self.assertIn((105, -80), small)
        self.assertIn((106, 100), small)
        self.assertEqual(small, sorted(small))


if __name__ == "__main__":
    unittest.main()
