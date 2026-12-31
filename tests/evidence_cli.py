# SPDX-License-Identifier: GPL-3.0-or-later
"""Exercise the packaged editor's CLI, compiler and PDF text worker together."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile


def thumbnails(worker, pdf):
    for page, expected in [(1, 3), (3, 1), (4, 0), (0, 0)]:
        reply = subprocess.run([worker, "pdf-thumbnails", pdf, str(page)],
                               stdin=subprocess.DEVNULL, capture_output=True, timeout=20)
        if not expected:
            assert reply.returncode != 0 and not reply.stdout
            continue
        assert not reply.returncode and not reply.stderr
        end = 4 + int.from_bytes(reply.stdout[:4], "little")
        header = json.loads(reply.stdout[4:end])
        assert header["pages"] == 3 and len(header["items"]) == expected
        for width, height, layout in header["items"]:
            assert 0 < width <= 192 and 0 < height <= 248 and isinstance(layout, str)
            assert abs(width / height - 210 / 297) < 0.01
            frame = reply.stdout[end:end + width * height * 4]
            assert len(frame) == width * height * 4 and min(frame) < 247
            end += len(frame)
        assert end == len(reply.stdout)


def render(run, root, pdf, compiler_args):
    out = root / "図"
    image = run("render", pdf, "--pages", "2-3,1", "-o", out)["result"]
    assert image["pages"] == 3 and image["dpi"] == 144
    assert [i["page"] for i in image["images"]] == [2, 3, 1]
    for item in image["images"]:
        path = Path(item["path"])
        assert path.name == f"page-{item['page']:04}.png" and path.parent.samefile(out)
        data = path.read_bytes()
        assert data[:8] == b"\x89PNG\r\n\x1a\n"
        assert int.from_bytes(data[16:20], "big") == item["width"] == 1191
        assert int.from_bytes(data[20:24], "big") == item["height"] == 1684
    crop = root / "chart.png"
    cropped = run("render", pdf, "--dpi", "72", "--crop", "30,50,130,100", "--output", crop)
    assert [(i["width"], i["height"]) for i in cropped["result"]["images"]] == [(100, 50)]
    for flags in [("--pages", "1,2"), ("--pages", "1,1"), ("--pages", "3-2"), ("--pages", "4"),
                  ("--pages", "0"), ("--pages", "1-33"), ("--pages", "1-4294967295"),
                  ("--dpi", "71"), ("--dpi", "301"), ("--crop", "10,0,1,20"),
                  ("--crop", "-10,0,100,100"), ("--crop", "1,2,3,9999")]:
        invalid = root / "invalid.png"
        run("render", pdf, *flags, "-o", invalid, code=2)
        assert not invalid.exists()
    crop.write_bytes(b"do not replace")
    run("render", pdf, "-o", crop, code=2)
    assert crop.read_bytes() == b"do not replace"
    source = root / "layout.typ"
    source.write_text('Content#pagebreak()#pagebreak()More', encoding="utf-8")
    args = ["check", source, "--ignore-system-fonts", *compiler_args]
    run(*args, "--render-issues", out, code=2)
    before = run(*args, "--layout")
    issues = root / "issues"
    result = run(*args, "--layout", "--render-issues", issues)
    images = result.pop("renderedPages")
    assert result == before and [i["page"] for i in images] == [2], (result, images)
    assert list(issues.iterdir()) == [issues / "page-0002.png"]
    assert Path(images[0]["path"]).samefile(issues / "page-0002.png")
    print("PASS selected pages, crops, invalid inputs and layout-only issue images")


def mapping(run, root, compiler_args):
    main = root / "mapping.typ"
    main.write_text("""= Introduction
The diagram in @fig confirms the observation.
#pagebreak()
= Method
More
#pagebreak()
= Results
More
#pagebreak()
= Evaluation
#figure(rect(width:35mm,height:8mm),caption:[Trial]) <fig>
This follows #ref(<fig>) in the analysis.
""", encoding="utf-8")
    check = ["check", main, "--layout", "--ignore-system-fonts", *compiler_args]
    mapped = run(*check)
    assert mapped["coverage"]["pageMapping"] == "checked"
    assert [h["page"] for h in mapped["headings"]] == [1, 2, 3, 4]
    assert [r["page"] for r in mapped["references"]] == [1, 4]
    assert all(len(r["bounds"]) == 4 for r in mapped["references"])
    assert mapped["labels"][0]["page"] == 4
    assert [(d["referencePage"], d["page"]) for d in mapped["diagnostics"]
            if d["code"] == "VEZ_FLOAT_DRIFT"] == [(1, 4)]
    output = root / "drift"
    strict = run(*check, "--strict", "--render-issues", output, code=1)
    assert [image["page"] for image in strict["renderedPages"]] == [4]
    main.write_text("""= Repeated
Compare @fig carefully.
#pagebreak()
= Repeated
#figure(rect(width:35mm,height:8mm),caption:[Trial]) <fig>
Compare @fig carefully.
= Other <unused>
""", encoding="utf-8")
    result = run(*check)
    assert result["coverage"]["pageMapping"] == "unverifiable"
    assert all(h["page"] is None for h in result["headings"][:2])
    assert all(r["page"] is None for r in result["references"] + result["labels"])
    assert not any(d["code"] == "VEZ_FLOAT_DRIFT" for d in result["diagnostics"])
    print("PASS PDF bookmarks, both reference forms, drift and ambiguous destinations")


def form_image(worker, root):
    """A one-inch square bitmap inside two scaled and translated PDF forms."""
    def stream(header, content):
        return (b"<< " + header + b" /Length " + str(len(content)).encode() + b" >>\nstream\n"
                + content + b"\nendstream")
    form = b"/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources << /XObject << /Child "
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R "
        b"/Resources << /XObject << /Parent 5 0 R >> >> >>",
        stream(b"", b"q 2 0 0 2 10 30 cm /Parent Do Q"),
        stream(form + b"6 0 R >> >>", b"q 3 0 0 3 5 4 cm /Child Do Q"),
        stream(form + b"7 0 R >> >>", b"q 12 0 0 12 0 0 cm /Child Do Q"),
        stream(b"/Type /XObject /Subtype /Image /Width 100 /Height 100 /BitsPerComponent 8 "
               b"/ColorSpace /DeviceGray", b"\x44" * 10000),
    ]
    data = bytearray(b"%PDF-1.7\n")
    xref = [b"0000000000 65535 f \n"]
    for index, obj in enumerate(objects, 1):
        xref.append(f"{len(data):010d} 00000 n \n".encode())
        data += f"{index} 0 obj\n".encode() + obj + b"\nendobj\n"
    start = len(data)
    data += b"xref\n0 8\n" + b"".join(xref)
    data += f"trailer\n<< /Size 8 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n".encode()
    path = root / "nested.pdf"
    path.write_bytes(data)
    report = subprocess.run([worker, "pdf-report", path, "manuscript"], stdin=subprocess.DEVNULL,
                            capture_output=True, timeout=20, check=True)
    image, = json.loads(report.stdout)["images"]
    assert image["page"] == 1 and image["dpi"] == 100 and image["bounds"] == [20, 190, 92, 262], image


def quality(run, root, args):
    main = root / "quality.typ"
    # Use the cropped test image generated by render, with an explicit
    # physical width so the check is independent of embedded PNG metadata.
    run("render", root / "study.pdf", "--crop", "70,75,170,125", "--dpi", "144",
        "-o", root / "pixel.png")
    main.write_text('#set text(font: ("Libertinus Serif", "New Computer Modern"))\n'
                    'Quality\n#figure(image("pixel.png",width:72pt),caption:[Test])', encoding="utf-8")
    base = ["check", main, "--ignore-system-fonts", *args]
    normal = run(*base, "--layout")
    assert not any(d.get("code") in {"VEZ_FONT_FALLBACK","VEZ_LOW_DPI_IMAGE"} for d in normal["diagnostics"])
    profile = root / "submission.json"
    profile.write_text('{"schema":1,"pdfStandard":"a-2b","minImageDpi":300}', encoding="utf-8")
    for options in [[], ["--layout"]]:
        result = run(*base, "--profile", "submission.json", *options)
        assert result["conditions"]["pdfStandard"] == "a-2b" and result["coverage"]["profile"] == "checked"
        warning, = [d for d in result["diagnostics"] if d.get("code") == "VEZ_LOW_DPI_IMAGE"]
        assert 199 < warning["dpi"] < 201 and len(warning["bounds"]) == 4 and warning["page"] == 1
    run(*base, "--profile", "submission.json", "--pdf-standard", "a-3b", code=2)
    run(*base, "--pdf-standard", "invalid", code=2)
    run("check", main, "--source-only", "--pdf-standard", "a-2b", code=2)
    out = root / "archival.pdf"
    archive = run("compile", main, "--ignore-system-fonts", "--pdf-standard", "a-2b", "-o", out, *args)
    assert archive["conditions"]["pdfStandard"] == "a-2b" and out.read_bytes().startswith(b"%PDF-")
    main.write_text('#set text(font: "Missing-Font-Vez")\nTest\n#image("pixel.png",width:144pt)', encoding="utf-8")
    bad = run(*base, "--layout")
    codes = [d.get("code") for d in bad["diagnostics"]]
    assert "VEZ_LOW_DPI_IMAGE" in codes and codes.count("VEZ_FONT_FALLBACK") == 1
    print("PASS effective image DPI, primary font, PDF/A and submission profile")


def check(exe, root, compiler=None):
    def run(*args, code=0):
        result = subprocess.run([exe, *args, "--json"], cwd=root, capture_output=True,
                                stdin=subprocess.DEVNULL, timeout=90)
        reply = json.loads(result.stdout)
        if result.returncode != code or result.stderr or reply.get("ok") != (code == 0):
            raise ValueError((args, result.returncode, reply, result.stderr))
        return reply

    original = root / "original.typ"
    original.write_text('#set page(paper: "a4")\nIntroduction#pagebreak()Control group: 1.3 times. '
                        'The flow reached 31.3 units.#pagebreak()#rect(width:15mm,height:5mm)', encoding="utf-8")
    pdf = root / "study.pdf"
    args = ["--tinymist", compiler] if compiler else []
    run("compile", original, "--ignore-system-fonts", "-o", pdf, *args)
    sha = hashlib.sha256(pdf.read_bytes()).hexdigest()
    render(run, root, pdf, args)
    mapping(run, root, args)
    quality(run, root, args)
    form_image(exe.with_name("vez-pdf" + exe.suffix), root)
    thumbnails(exe.with_name("vez-pdf" + exe.suffix), pdf)
    assert sha == hashlib.sha256(pdf.read_bytes()).hexdigest()
    source = root / "原稿.typ"
    source.write_text('測定 1.30 times\n@study\n\n#bibliography("refs.bib")', encoding="utf-8")
    (root / "refs.bib").write_text('@book{study, title={Trial}, author={Author}, year=2024, '
                                  'file={https://example.invalid/never-open.pdf}}', encoding="utf-8")
    command = ["evidence", source, "--key", "study"]
    hit = run(*command, "--query", "flow reached")["result"]
    assert hit["sha256"] == sha and hit["path"] == "study.pdf" and hit["noTextPages"] == 1
    assert hit["matches"][0]["page"] == 2 and "31.3" in hit["matches"][0]["quote"]
    assert len(hit["matches"][0]["pdfBounds"]) == 4
    assert not run(*command, "--query", "made up", "--pdf", "study.pdf")["result"]["matches"]
    run(*command, "--pdf", "../study.pdf", code=2)
    run("evidence", source, "--key", "unknown", "--pdf", "study.pdf", code=2)
    run(*command, "--key", "study", code=2)
    run("stats", source, "--strict", code=2)
    checks = []
    for i, (page, phrase) in enumerate([(2, "Control group: 1.3 times."), (1, "Control group: 1.3 times."),
                                        (2, "Fabricated 1.3 times."), (3, "Control 1.3"), (4, "Control 1.3")]):
        checks.append(dict(id=f"r{i}", file=source.name, claim="測定 1.30", pdf=pdf.name, cite="study",
                           page=page, quote=phrase, value="1.3", sha256=sha))
    manifest = source.with_suffix(".vez.json")
    manifest.write_text(json.dumps({"schema": 2, "checks": checks}), encoding="utf-8")
    check_args = ["check", source, "--source-only", "--strict"]
    result = run(*check_args, code=1)
    assert result["coverage"]["pdfQuote"] == "unverifiable"
    assert [k["reason"] for k in result["findings"]] == [
        "quote_value_match", "quote_not_in_pdf", "quote_not_in_pdf", "pdf_no_text_layer", "pdf_page_missing"]
    bounds = result["findings"][0]["evidence"]["pdfBounds"]
    assert 0 < bounds[0] < bounds[2] < 596 and 0 < bounds[1] < bounds[3] < 843
    assert run(*command)["result"]["matches"][0]["pdfBounds"] == bounds
    manifest.write_text(json.dumps({"schema": 2, "checks": checks[:1]}), encoding="utf-8")
    assert run(*check_args)["coverage"]["pdfQuote"] == "checked"
    source.write_text('The result was\n  reproducible. @study\n\n#bibliography("refs.bib")', encoding="utf-8")
    qualitative = dict(id="text", file=source.name, kind="qualitative", claim="The result was reproducible.",
                       pdf=pdf.name, cite="study", page=2, quote="Control group", sha256=sha)
    manifest.write_text(json.dumps({"schema":2,"checks":[qualitative]}),encoding="utf-8")
    proof = run(*check_args)["findings"][0]
    assert proof["kind"] == "qualitative" and proof["observed"] is None and proof["expected"] is None
    assert proof["reason"] == "quote_found" and proof["evidence"]["quoteStatus"] == "found"
    source.write_text('The result was reproducible.\n\n@study\n\n#bibliography("refs.bib")', encoding="utf-8")
    assert run(*check_args, code=1)["findings"][0]["reason"] == "citation_missing"
    source.write_text('測定 1.30 times\n@study\n\n#bibliography("refs.bib")', encoding="utf-8")
    manifest.write_text(json.dumps({"schema": 2, "checks": checks[:1]}), encoding="utf-8")
    pdf.write_bytes(pdf.read_bytes() + b"\n% changed\n")
    assert run(*check_args, code=1)["findings"][0]["reason"] == "pdf_changed"
    assert not run(*command)["result"]["matches"]
    print("PASS local PDF query, citation checks, page bounds, stale PDF and no text layer")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="vez-evidence-") as tmp:
        check(Path(sys.argv[1]).resolve(), Path(tmp).resolve(),
              Path(sys.argv[2]).resolve() if len(sys.argv) > 2 else None)
