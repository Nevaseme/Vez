# SPDX-License-Identifier: GPL-3.0-or-later
def probe(feature):
    import pygraphviz, mermaid_rs, resvg_py


def run(r):
    data = r["data"].strip()
    check(0 < len(data) < 24000, "Limit: 24,000 characters")
    check(not re.search(r'(?i)(?:https?://|file:|javascript:|@import|<\s*(?:img|script|image)|\bclick\s+)',data),
          "No external links, images or scripts")
    if r["mode"] == "mermaid":
        import mermaid_rs
        check("%%{" not in data and not data.startswith("---"), "Directives are disabled")
        # 0.1.3 quotes a font family inside an XML attribute with double quotes.
        svg = mermaid_rs.render(data).replace(', "Segoe UI",', ', Segoe UI, Yu Gothic UI,')
    else:
        import pygraphviz as gv
        # Only in-memory layouts. Do not pass any graph-specified options or
        # allow Graphviz to load resources referenced by HTML or attributes.
        check(not re.search(r'(?i)(?:<[^\-]|\\\r?\n|"\s*\+\s*"|(?:image|shapefile|fontpath|href|url|stylesheet|layout|epsf)\b)', data),
              "Use plain DOT without HTML, images or external resources")
        g = gv.AGraph(string=data)
        check(0 < len(g.nodes()) <= 500 and len(g.edges()) <= 1500, "Graph size")
        svg = g.draw(format="svg", prog="dot").decode("utf-8")
        # Graphviz sizes the viewport in points. Keep its numeric viewBox
        # when rasterizing with the same units used by the other tools.
        svg = re.sub(r'(width|height)="([0-9.]+)pt"', r'\1="\2"', svg)
    svg = svg[svg.index("<svg"):]
    return {"svg":svg, "text": "Mermaid" if r["mode"]=="mermaid" else "Graphviz DOT"}
