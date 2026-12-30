# SPDX-License-Identifier: GPL-3.0-or-later
"""Single request, JSON on stdin, no access to the manuscript or its path."""
import base64
import json
import os
import sys

os.environ["OPENBLAS_NUM_THREADS"] = "1"
os.environ["OMP_NUM_THREADS"] = "1"
from rdkit import Chem, rdBase
from rdkit.Chem import Crippen, Descriptors, rdMolDescriptors
from rdkit.Chem.Draw import rdMolDraw2D


def describe(value):
    mol = Chem.MolFromSmiles(value)
    if not mol or not 0 < mol.GetNumAtoms() <= 256:
        raise ValueError("Invalid molecule")
    return mol, [
        rdMolDescriptors.CalcMolFormula(mol),
        f"{Descriptors.MolWt(mol):.3f}",
        f"{rdMolDescriptors.CalcExactMolWt(mol):.5f}",
        f"{Crippen.MolLogP(mol):.2f}",
        f"{rdMolDescriptors.CalcTPSA(mol):.2f}",
        str(rdMolDescriptors.CalcNumHBD(mol)),
        str(rdMolDescriptors.CalcNumHBA(mol)),
        Chem.MolToSmiles(mol, isomericSmiles=True),
    ]


def render(mol, colors, svg):
    drawer = (rdMolDraw2D.MolDraw2DSVG if svg else rdMolDraw2D.MolDraw2DCairo)(480, 300)
    if not colors:
        drawer.drawOptions().useBWAtomPalette()
    drawer.drawOptions().clearBackground = False
    drawer.DrawMolecule(mol)
    drawer.FinishDrawing()
    raw = drawer.GetDrawingText()
    if svg:
        raw = raw.encode("utf-8")
    return base64.b64encode(raw).decode("ascii")


if __name__ == "__main__":
    request = json.load(sys.stdin)
    compound, fields = describe(request["smiles"])
    print(json.dumps(dict(version=rdBase.rdkitVersion, fields=fields,
                          svg=render(compound, request["colors"], True),
                          png=render(compound, request["colors"], False))))
