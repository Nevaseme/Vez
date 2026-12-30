# SPDX-License-Identifier: GPL-3.0-or-later
def probe(feature):
    import jcamp, resvg_py


def run(r):
    import jcamp
    raw = r["data"].strip()
    ir = r["mode"] == "ir"
    nmr = r["mode"] == "nmr"
    xunit = "ppm" if nmr else "cm⁻¹"
    yunit = "Intensity"
    kind = "line"
    if raw.startswith("##"):
        check(len(re.findall(r"(?im)^##TITLE\s*=", raw)) == 1 and
              not re.search(r"(?im)^##(?:NTUPLES|BLOCKS|PAGE)\s*=",raw), "Select a single XY spectrum")
        for n in re.findall(r"(?im)^##NPOINTS\s*=\s*([^\s]+)",raw):
            check(1 < int(n) <= 200000, "Point count")
        d = jcamp.read(io.BytesIO(raw.encode("utf-8")))
        check(len(d["x"]) == len(d["y"]) == int(d.get("npoints",len(d["x"]))), "Inconsistent point count")
        pts = numbers(zip(d["x"],d["y"]))
        if "peak table" in d:
            kind = "sticks"
        xunit = d.get("xunits",xunit)
        yunit = d.get("yunits",yunit)
    else:
        pts = numbers(lines(raw), skip_header=True)
        check(all(len(row)==2 for row in pts), "Supply two columns")
    xname = "Chemical shift" if nmr else ("Wavenumber" if ir else "Raman shift")
    svg = plot([("",pts,kind)], r["xlabel"] or f"{xname} ({xunit})", r["ylabel"] or yunit, ir or nmr)
    return {"svg":svg, "text":f"n = {len(pts)}    {fmt(pts[0][0])} … {fmt(pts[-1][0])} {xunit}"}
