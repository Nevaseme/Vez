# SPDX-License-Identifier: GPL-3.0-or-later
"""Exercise the isolated native research tools against real wheels on each OS."""
import base64
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

TOOLS = Path(__file__).resolve().parents[1] / "tools"
SCRIPTS = TOOLS / "research"
LOCK = (SCRIPTS / "portable.tsv").read_text(encoding="utf-8").strip().replace("\n", "|")
CASES = {
    "plots": ("charts", {"mode": "line", "data": "x,y\n1,1\n2,4\n3,9"}, "svg"),
    "regression": ("charts", {"mode": "linear", "data": "1,3\n2,5\n3,7\n4,9"}, "rows"),
    "algebra": ("algebra", {"mode": "differentiate", "data": "x^2"}, "math"),
    "diagrams": ("diagrams", {"mode": "mermaid", "data": "flowchart LR\n A --> B"}, "svg"),
    "crystals": ("crystals", {"mode": "cell", "data": """data_c
_cell_length_a 3
_cell_length_b 3
_cell_length_c 3
_cell_angle_alpha 90
_cell_angle_beta 90
_cell_angle_gamma 90
_space_group_name_H-M_alt 'P 1'
loop_
_atom_site_label
_atom_site_type_symbol
_atom_site_fract_x
_atom_site_fract_y
_atom_site_fract_z
C1 C 0 0 0
C2 C .5 .5 .5
"""}, "svg"),
    "spectra": ("spectra", {"mode": "ir", "data": "1100 1\n1200 3\n1300 2\n1400 1"}, "svg"),
    "rdkit": ("rdkit", {"smiles": "CCO", "colors": False}, "fields"),
}


def call(home, name, action, arg=None):
    module, fields, _ = CASES[name]
    source = (SCRIPTS / "portable.py").read_text(encoding="utf-8")
    data = dict.fromkeys("sheet ext x y xlabel ylabel option file".split(), "")
    data.update(arg or fields)
    if name == "rdkit":
        source += "\n" + (TOOLS / "rdkit_worker.py").read_text(encoding="utf-8")
        raw = json.dumps(data)
    else:
        for script in ["common", module]:
            source += "\n" + (SCRIPTS / (script + ".py")).read_text(encoding="utf-8")
        source += "\nmain()\n"
        raw = base64.b64encode(json.dumps(data).encode()).decode()
    result = subprocess.run([sys.executable, "-I", "-S", "-B", "-X", "utf8", "-c", source, name, action],
                            input=LOCK + "\n" + raw + "\n", text=True, capture_output=True,
                            encoding="utf-8", cwd=home, env=dict(os.environ, HOME=home, LOCALAPPDATA=home, USERPROFILE=home), timeout=210)
    assert result.returncode == 0, result.stderr[-800:]
    out = json.loads(result.stdout)
    assert "error" not in out, out.get("error")
    return out


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="vez-tools-") as home:
        for name, (_, _, field) in CASES.items():
            info = call(home, name, "status")
            print(name, info, flush=True)
            assert not info["ready"]
            assert call(home, name, "install")["ready"]
            assert call(home, name, "run")[field]
            if name == "diagrams":
                assert call(home, name, "run", {"mode": "dot", "data": "digraph G { A -> B }"})["svg"]
            if name == "algebra":
                eq = call(home, name, "run", dict(mode="differentiate", x="time_s", data="rate*time_s^2"))
                assert eq["math"] == '$ 2 dot "rate" dot "time_s" $'
            if name == "regression":
                result = call(home, name, "run", dict(mode="linear", sigma="3",
                              data="0,1,1\n1,3,1\n2,5,1\n3,40,1000"))
                assert abs(float(dict(result["rows"])["x^1"]) - 2) < 0.001
                assert call(home, "plots", "remove")["removed"]
                assert call(home, name, "run")[field]
            print(name, "OK", flush=True)
        for name in CASES:
            assert call(home, name, "remove")["removed"]
            assert not call(home, name, "status")["ready"]
