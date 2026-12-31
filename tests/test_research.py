# SPDX-License-Identifier: GPL-3.0-or-later
"""Offline contracts for the optional research tools. No third-party imports."""
import ast
from pathlib import Path
import re
import runpy
import unittest
import json
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / "tools" / "research"


class Research(unittest.TestCase):
    def test_pinned_components_and_settings(self):
        native = runpy.run_path(str(TOOLS / "portable.py"))
        cases = runpy.run_path(str(ROOT / "tests/portable_research.py"))["CASES"]
        catalog = (ROOT / "src/tool_catalog.rs").read_text(encoding="utf-8")
        ids = re.findall(r'\(\s*"(\w+)",\s*Research,\s*Typst,', catalog)
        self.assertCountEqual(ids, ["research", "chemistry", *native["PACKAGES"]])
        self.assertCountEqual(cases, native["PACKAGES"])
        ui = (ROOT / "src/research_ui.rs").read_text(encoding="utf-8")
        defined = set()
        for feature, (module, example, _) in cases.items():
            rows = re.search(rf'"{feature}"\s*=>\s*&\[(.*?)\]', catalog, re.S)[1]
            ops = re.findall(r'\(\s*"(\w+)"', rows)
            self.assertIn(example.get("mode", feature), ops)
            self.assertFalse(defined.intersection(ops))
            defined.update(ops)
            code = (TOOLS / "portable.py").read_text(encoding="utf-8")
            if feature == "rdkit":
                code += "\n" + (TOOLS.parent / "rdkit_worker.py").read_text(encoding="utf-8")
            else:
                self.assertIn(f"vez_research/{module}.py", ui)
                code += "".join("\n" + (TOOLS / f"{f}.py").read_text(encoding="utf-8")
                                for f in ["common", module]) + "\nmain()\n"
            # Include interpreter path headroom, quoting and UTF-16 expansion.
            args = ["python.exe", "-I", "-S", "-B", "-X", "utf8", "-c", code, feature, "run"]
            self.assertLess(len(subprocess.list2cmdline(args).encode("utf-16-le")) // 2, 31000)
            tree = ast.parse(code)
            if feature != "rdkit":
                self.assertTrue({"probe", "run", "main"} <= {n.name for n in tree.body if isinstance(n, ast.FunctionDef)})
            for call in (n for n in ast.walk(tree) if isinstance(n, ast.Call)):
                self.assertNotIn(ast.unparse(call.func).split(".")[-1], {"exec", "eval", "parse_expr", "sympify"})
        self.assertEqual(len(defined), 23)
        self.assertLess((TOOLS / "portable.tsv").stat().st_size, 65535)

    def test_corrupt_download_does_not_escape_or_change_the_installation(self):
        native = runpy.run_path(str(TOOLS / "portable.py"))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bad = root / "package.whl"
            bad.write_bytes(b"bad")
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                native["check_file"](bad, 3, "0" * 64)
            with self.assertRaisesRegex(ValueError, "size"):
                native["check_file"](bad, 2, "0" * 64)
            for name in ("../unowned.typ", "/root", "a/../x", r"..\x", "data:extra", "space./x"):
                with zipfile.ZipFile(bad, "w") as archive:
                    archive.writestr(name, b"not allowed")
                with self.assertRaisesRegex(ValueError, "Unsafe"):
                    native["extract"](bad, root / "work")
                self.assertFalse((root / "unowned.typ").exists())
            with zipfile.ZipFile(bad, "w") as archive:
                link = zipfile.ZipInfo("link")
                link.external_attr = 0o120777 << 16
                archive.writestr(link, b"../elsewhere")
            with self.assertRaisesRegex(ValueError, "Unsafe"):
                native["extract"](bad, root / "work")

    def test_remove_respects_ownership_modifications_and_shared_components(self):
        native = runpy.run_path(str(TOOLS / "portable.py"))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            digest = "d" * 64
            folder = root / digest
            folder.mkdir()
            file = folder / "source.py"
            file.write_bytes(b"test")
            with self.assertRaisesRegex(ValueError, "component"):
                native["collect"](root, [digest])
            with self.assertRaises(ValueError):
                native["collect"](root, ["../unowned.typ"])
            (folder / ".vez-component").write_text(digest)
            index = folder / ".vez-files"
            index.write_text(json.dumps(native["inventory"](folder)))
            record = root / "plots.json"
            record.write_text(json.dumps({"owner": "Vez/plots", "components": [digest]}))
            native["collect"](root, [digest])
            self.assertTrue(file.exists())
            record.unlink()
            file.write_bytes(b"changed")
            native["collect"](root, [digest])
            self.assertEqual(file.read_bytes(), b"changed")
            index.write_text(json.dumps(native["inventory"](folder)))
            native["collect"](root, [digest])
            self.assertFalse(folder.exists())

    def test_platform_matrix(self):
        native = runpy.run_path(str(TOOLS / "portable.py"))
        lock = (TOOLS / "portable.tsv").read_text()
        for os_name, arch in (("Darwin","x86_64"), ("Darwin","arm64"),
                              ("Linux","x86_64"), ("Linux","aarch64"), ("Windows","AMD64")):
            for minor in (12, 13, 14):
                for feature in native["PACKAGES"]:
                    selected = native["select"](lock,feature,os_name,arch,minor)
                    for size,digest,path in selected.values():
                        self.assertRegex(digest, "^[a-f0-9]{64}$")
                        self.assertGreater(size,0)
                        self.assertRegex(path, r"^[a-zA-Z0-9_./+-]+\.whl$")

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

    def test_weighted_fit(self):
        try:
            import numpy, scipy
        except ImportError:
            self.skipTest("NumPy and SciPy are optional. Also tested by portable_research.py")
        run = runpy.run_path(str(TOOLS / "charts.py"),
                             init_globals=runpy.run_path(str(TOOLS / "common.py")))["run"]
        data = dict(mode="linear", x="x", y="y", ext="", xlabel="", ylabel="",
                    data="x,y,sd\n0,1,1\n1,3,1\n2,5,1\n3,40,1000")
        self.assertGreater(float(dict(run(data)["rows"])["x^1"]), 10)
        fit = dict(run(dict(data, sigma="sd"))["rows"])
        self.assertAlmostEqual(float(fit["x^1"]), 2, places=3)
        self.assertEqual(fit["df"], "2")
        self.assertAlmostEqual(float(fit["χ²"]), 0.001089, places=6)
        self.assertIn("RMSE (unweighted)", fit)
        for bad in ("0", "-1", "nan", "inf", ""):
            with self.assertRaises(ValueError):
                run(dict(data, sigma="3", data=data["data"].replace("1000", bad)))
        with self.assertRaises(ValueError):
            run(dict(data, sigma="x"))
        exp = dict(run(dict(data, mode="exponential", sigma="sd",
                            data="x,y,sd\n0,1,1\n1,2,1\n2,4,1\n3,8,1\n4,16,1"))["rows"])
        self.assertAlmostEqual(float(exp["b"]), 0.693147, places=5)

    def test_named_symbols(self):
        try:
            import sympy
        except ImportError:
            self.skipTest("SymPy is optional. Also tested by portable_research.py")
        run = runpy.run_path(str(TOOLS / "algebra.py"),
                             init_globals=runpy.run_path(str(TOOLS / "common.py")))["run"]
        request = dict(mode="differentiate", x="time_s", data="rate*time_s^2")
        self.assertEqual(run(request)["math"], '$ 2 dot "rate" dot "time_s" $')
        self.assertIn('"time_s" = 2', run(dict(request, mode="solve", data="time_s=2"))["math"])
        for bad in ("time_s.real", "__import__('sys')", "rate[0]", "foo(1)", "a"*33):
            with self.assertRaises(ValueError):
                run(dict(request, data=bad))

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
