# SPDX-License-Identifier: GPL-3.0-or-later
"""Run inside the disposable Tools.ps1 fixture. Never launch a desktop editor."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tomllib

base = Path(__file__).resolve().parents[1]
build = base / ".build"
with (base / "manager/Cargo.toml").open("rb") as manifest:
    version = tomllib.load(manifest)["package"]["version"]
root = Path(sys.argv[1]).resolve()
assert root.parent == build and root.name.startswith("tools-")
records = root / "profile"
records.mkdir()
work = root / "CLI 日本語"
install = root / "Vez test"
slot = install / "versions" / "0123456789abcdef"
app = slot / "app"
exe = install / "bin" / "vez.exe"
work.mkdir()
exe.parent.mkdir(parents=True)
(app / "bin").mkdir(parents=True)
(slot / "runtime").mkdir()
shutil.copyfile(build / "manager/Manager.test.exe", install / "Zed-Typst-Manager.exe")
shutil.copyfile(build / "manager/vez.exe", exe)
for name in ("vez.exe", "vez-pdf.exe"):
    shutil.copyfile(build / "editor-test" / name, app / name)
shutil.copyfile(build / "runtime/pdfium.dll", app / "pdfium.dll")
shutil.copyfile(build / "runtime/tinymist.exe", slot / "runtime/tinymist.exe")
state = dict(schema=1, tabs=True, installDir=str(install), current=dict(
    directory=slot.name, tag="v1.33.0-r1", manager="f"*64, index="e"*64, managerVersion="3." + version))
(records / "state.json").write_text(json.dumps(state), encoding="utf-8")


def run(*args, status=0):
    p = subprocess.run([exe, *args], cwd=work, capture_output=True, encoding="utf-8", timeout=40,
                       env={**os.environ, "ZTM_TEST_ROOT": str(records), "TEMP": str(work), "TMP": str(work)})
    assert p.returncode == status, (args, p.returncode, p.stdout, p.stderr)
    if "--json" not in args:
        return p.stdout
    data = json.loads(p.stdout)
    assert not p.stderr and data["ok"] == (status == 0) and data["command"] == args[0], data
    return data


assert f"Vez {version}" in run("-V")
assert "vez COMMAND" in run("--help")
capabilities = run("capabilities", "--json")
assert capabilities["rules"] == "manuscript/4"
assert capabilities["companions"] == {"desktop": False, "pdf": True, "tinymist": True}, capabilities
for cmd in ("open", "preview", "compile", "check", "inspect", "render", "evidence", "fix", "refs", "outline", "stats"):
    assert "--json" in run(cmd, "-h")
    run(cmd, "--bad-option", "--json", status=2)
run("typo", "--json", status=2)
source = "a & b.typ"
chapter = work / "章 1.typ"
pdf = work / "draft 1.pdf"
(work / source).write_text('= Example\n#include "章 1.typ"\n#bibliography("refs.bib")', encoding="utf-8")
chapter.write_text('== Results\nSee @test. #cite(label("a/b"))\n#cite( label( "hidden/key" ), form: none)\n'
                   '\\#cite(label("unused"))\n#if false [#cite(label("unused" + "/extra"))]\n'
                   '// @unused #cite(label("unused"))\n`@unused #cite(label("unused"))`', encoding="utf-8")
(work / "refs.bib").write_text('@book{test, title={Vez}, author={Example}, year={2020}}\n'
                               '@book{a/b, title={Literal}, author={Example}, year={2021}}\n'
                               '@book{hidden/key, title={Silent}, author={Example}, year={2022}}\n'
                               '@article{unused, title={Unused}}', encoding="utf-8")
headings = run("outline", "--json", "--", source)["result"]["headings"]
assert headings[1] == dict(title="Results", file=str(chapter), line=1, level=2)
entries = run("refs", source, "--json")["result"]["entries"]
assert {e["key"]: e["used"] for e in entries} == {"test": True, "a/b": True, "hidden/key": True, "unused": False}, entries
assert [e["key"] for e in run("refs", source, "--bib", "refs.bib", "--unused", "--json")["result"]["entries"]] == ["unused"]
context = run("refs", source, "--context", "--json")["result"]["entries"]
assert next(e for e in context if e["key"] == "test")["citations"][0]["context"]["headingPath"] == ["Example","Results"]
assert run("refs", source, "--duplicates", "--json")["result"]["duplicates"] == []
(work / "rules.json").write_text(json.dumps({"schema":1, "minPages":2, "paper":"letter"}),encoding="utf-8")
for extra in [[], ["--layout"]]:
    result = run("check", source, "--profile", "rules.json", "--strict", "--json", *extra, status=1)
    assert result["pages"] == 1 and result["coverage"]["profile"] == "checked", result
    assert {"VEZ_PAGE_COUNT", "VEZ_PAPER_SIZE"} <= {d.get("code") for d in result["diagnostics"]}
    assert result["coverage"]["layout"] == ("checked" if extra else "not_run")
report = run("check", source, "--root", ".", "--font-path", ".", "--ignore-system-fonts", "--layout", "--json")
assert report["pages"] == 1 and report["coverage"]["layout"] == "checked" and report["rules"] == "manuscript/4"
assert not pdf.exists()
(work / "saved.json").write_text(json.dumps(report), encoding="utf-8")
assert run("check", source, "--font-path", ".", "--ignore-system-fonts", "--layout", "--compare", "saved.json", "--json")["comparison"] == []
test_input = 'x=日本語 "with quotes" & space\\'
assert run("check", source, "--input", test_input, "--source-only", "--json")["conditions"]["inputs"]["x"] == test_input[2:]
assert run("compile", source, "-o", pdf.name, "--json")["result"]["output"] == str(pdf)
assert pdf.read_bytes().startswith(b"%PDF")
assert run("inspect", pdf.name, "--layout", "--json")["result"]["pages"] == 1
assert run("stats", source, "--json")["result"]["characters"] > 5
run("compile", source, "--output", source, "--json", status=2)
run("compile", source, "-o", "--json", status=2)
run("compile", source, "--input", "k=a", "--input", "k=b", "--json", status=2)
chapter.write_text('#set text(font: "NoSuchFontVez")\n#sys.inputs.x #sys.inputs.y', encoding="utf-8")
warning = run("compile", source, "--input", "x=A B", "--input", "y=C=D", "--output", pdf.name, "--json")
assert warning["diagnostics"][0]["severity"] == "warning"
before = pdf.read_bytes()
chapter.write_text("== Results\n日本語 #bad", encoding="utf-8")
error = run("compile", source, "-o", pdf.name, "--json", status=1)["diagnostics"][0]
assert error["path"] == chapter.name and (error["line"], error["column"]) == (2, 6), error
assert pdf.read_bytes() == before and not list(work.glob(".vez-*"))
assert not (work / "a & b.pdf").exists()
run("check", "missing.typ", "--json", status=2)
chapter.write_text("== OK", encoding="utf-8")
run("compile", source, "--json")
assert (work / "a & b.pdf").read_bytes().startswith(b"%PDF")
chapter.write_text("#pagebreak()\n#pagebreak()\nText", encoding="utf-8")
checked = run("check", source, "--layout", "--json")
blank = next(d for d in checked["diagnostics"] if d.get("code") == "VEZ_BLANK_PAGE")
assert blank["origin"] == "vez-pdf" and blank["page"] == 2 and blank["bounds"][:2] == [0, 0]
run("inspect", "refs.bib", "--json", status=2)

subprocess.run([sys.executable, "-B", "-X", "utf8", base / "tests/evidence_cli.py", app / "vez.exe"],
               cwd=work, check=True, timeout=180)

# Capture the exact native client invocation without opening an editor on CI.
(work / "test-client").touch()
subprocess.run(["rustc", "--edition=2024", "--cfg", "client", "-C", "debuginfo=0",
                base / "tests/request_probe.rs", "-o", app / "bin/zed.exe"], check=True)
(app / "Zed.exe").touch()
assert all(run("capabilities", "--json")["companions"].values())
for cmd in ("open", "preview"):
    run(cmd, source, "--json")
    request = (work / "request").read_text(encoding="utf-8-sig").splitlines()
    assert request[-1] == str(work / source) and ("--vez-preview" in request) == (cmd == "preview")
    assert request[request.index("--user-data-dir")+1] == str(records / "data")
    assert request[request.index("--zed")+1] == str(app / "Zed.exe")
print("PASS console entry, shared Rust commands, UI requests, diagnostics and atomic PDF replacement")

# The console installed in bin/ must resolve the selected slot for every call.
# The CLI and client are probes inside this disposable test tree.
def select(**updates):
    (records / "state.json").write_text(json.dumps({**state, **updates}), encoding="utf-8-sig")


previous = {**state["current"], "directory": "fedcba9876543210", "managerVersion": "3.0.3.14"}
old = install / "versions" / previous["directory"] / "app"
old.mkdir(parents=True)
shutil.copyfile(app / "vez.exe", old / "vez.exe")
select(previous=previous, usePrevious=True)
assert "Vez 0.3.14" in run("-V")
assert not run("capabilities", "--json")["companions"]["desktop"]
select(usePrevious=True)
run("open", source, "--json", status=1)
for field, bad in [("tag", "v1.0.0-r00"), ("directory", "../outside"), ("manager", "a"),
                   ("index", "b"), ("managerVersion", "3.0.3.14.0")]:
    select(current={**state["current"], field: bad})
    run("capabilities", "--json", status=1)
select(installDir=str(root))
run("open", source, "--json", status=1)
select(tabs=False)
assert not run("capabilities", "--json")["companions"]["desktop"]
select(current={**state["current"], "managerVersion": "2.9.7.0"})
legacy = run("check", source, "--json", status=1)
assert "active version" in legacy["diagnostics"][0]["message"]
select()
record = records / "integration.json"
official = root / "Zed のテスト" / "Zed.exe"
official.parent.mkdir()
official.touch()
profile = "abcde123" * 4
blocked = records / "Zed.exe"
blocked.touch()
record.write_text(json.dumps({"executable": str(blocked), "profile": profile}), encoding="utf-8")
run("open", source, "--json", status=1)
record.write_text(json.dumps({"executable": str(official), "profile": profile}), encoding="utf-8")
run("open", source, "--json")
request = (work / "request").read_text(encoding="utf-8").splitlines()
assert request[request.index("--zed")+1] == str(official)
assert request[request.index("--user-data-dir")+1] == str(records / "profiles" / profile)
record.write_text(json.dumps({"executable": str(official), "profile": "../outside"}), encoding="utf-8")
run("preview", source, "--json", status=1)
assert f"Vez {version}" in run("-V")
print("PASS native slot selection, rollback, invalid records, legacy errors and integrated profiles")
