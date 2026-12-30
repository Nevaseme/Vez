# SPDX-License-Identifier: GPL-3.0-or-later
import gemmi
import itertools


def probe(feature):
    import numpy, resvg_py


def read_cell(data):
    check(len(data)<=2000000, "Limit: 2 MB")
    block = gemmi.cif.read_string(data).sole_block()
    check(block.find_values("_atom_site_fract_x"), "Fractional coordinates required")
    st = gemmi.make_small_structure_from_block(block)
    cell = st.cell
    check(st.spacegroup is not None, "Specify a recognized space group")
    check(0 < len(st.sites) <= 512 and 1 < cell.volume < 1000000 and max(cell.a, cell.b, cell.c)<=250,
          "Check the cell dimensions and site count")
    check(all(a.element.atomic_number and 0 <= a.occ <= 1 for a in st.sites), "Check atom types or occupancy")
    st.setup_cell_images()
    return st


def projection(st, plane):
    plane = plane or "3D"
    check(plane in ("3D","ab","ac","bc"), "Choose 3D, ab, ac or bc")
    def show(pt):
        if plane == "3D":
            return (0.866*pt.x-0.5*pt.y, 0.25*pt.x+0.433*pt.y-0.866*pt.z, 0.433*pt.x+0.75*pt.y+0.5*pt.z)
        bases = {"a":(1,0,0),"b":(0,1,0),"c":(0,0,1)}
        x, y = [st.cell.orthogonalize(gemmi.Fractional(*bases[k])) for k in plane]
        e = x.normalized()
        n = x.cross(y).normalized()
        return pt.dot(e), -pt.dot(n.cross(e)), pt.dot(n)
    corners = {v:show(st.cell.orthogonalize(gemmi.Fractional(*v))) for v in itertools.product([0,1], repeat=3)}
    xs, ys, _ = zip(*corners.values())
    scale = min(560/(max(xs)-min(xs)), 390/(max(ys)-min(ys)))
    def pos(v):
        x,y,_ = v
        return 332+scale*(x-(min(xs)+max(xs))/2), 240+scale*(y-(min(ys)+max(ys))/2)
    body = []
    for a,b in itertools.combinations(corners,2):
        if sum(i!=j for i,j in zip(a,b)) == 1:
            x,y = pos(corners[a])
            u,v = pos(corners[b])
            body.append(f'<path d="M{x:.2f},{y:.2f}L{u:.2f},{v:.2f}" stroke="#758396" stroke-width="1.6"/>')
    elements = {}
    sites = []
    for site in st.get_all_unit_cell_sites():
        if not site.occ:
            continue
        f = [t%1 if abs(t-round(t))>1e-7 else 0 for t in site.fract]
        elements.setdefault(site.element.name, len(elements))
        for units in itertools.product(*[(0,1) if t==0 else (t,) for t in f]):
            sites.append((show(st.cell.orthogonalize(gemmi.Fractional(*units))),site.element.name))
        check(len(sites)<=3500 and len(elements)<=14, "Too many atoms to display")
    check(sites, "No occupied sites")
    for pt, atom in sorted(sites,key=lambda s:s[0][2]):
        x,y = pos(pt)
        color = COLORS[elements[atom] % len(COLORS)]
        radius = max(3,min(13,130/math.sqrt(len(sites))))
        body.append(f'<circle cx="{x:.2f}" cy="{y:.2f}" r="{radius:.1f}" fill="{color}" stroke="white"/>')
    for atom,i in elements.items():
        body.append(f'<circle cx="682" cy="{45+30*i}" r="8" fill="{COLORS[i%len(COLORS)]}"/>')
        body.append(label(700, 51+30*i, atom, "start"))
    return figure(body)


def diffraction(st, wavelength):
    check(0.3 <= wavelength <= 3, "Wavelength in Å (0.3–3)")
    dmin = wavelength / (2*math.sin(math.radians(45)))
    check(st.cell.volume/dmin**3 < 22000, "Cell too large for this wavelength")
    # Include every symmetry-equivalent reflection and Friedel mate once.
    hkls = gemmi.make_miller_array(st.cell, st.spacegroup, dmin, unique=False)
    check(len(hkls)*len(st.sites)*len(st.spacegroup.operations()) < 8000000, "Too many reflections")
    st.change_occupancies_to_crystallographic()
    calc = gemmi.StructureFactorCalculatorX(st.cell)
    groups = {}
    for index in hkls:
        hkl = index.tolist()
        theta = math.asin(wavelength / (2 * st.cell.calculate_d(hkl)))
        angle = round(math.degrees(2*theta), 5)
        if not 5 <= angle <= 90:
            continue
        f2 = abs(calc.calculate_sf_from_small_structure(st, hkl))**2
        lp = (1+math.cos(2*theta)**2)/(math.sin(theta)**2*math.cos(theta))
        groups[angle] = groups.get(angle,0) + f2*lp
    top = max(groups.values(), default=0)
    check(math.isfinite(top) and top>0, "No reflections")
    return sorted((a,100*y/top) for a,y in groups.items() if y/top>=0.001)


def run(r):
    st = read_cell(r["data"])
    cell = st.cell
    text = f"{st.spacegroup.hm}    a, b, c = {cell.a:g}, {cell.b:g}, {cell.c:g} Å"
    if r["mode"]=="cell":
        return {"text":text,"svg":projection(st,r["option"])}
    wavelength = float(r["option"] or "1.5406")
    peaks = diffraction(st,wavelength)
    text += f"    λ = {wavelength:g} Å\n2θ (°)    I / Imax (%)"
    rows = [["2θ (°)", "I / Imax (%)"]]+[[f"{x:.3f}", f"{y:.2f}"] for x,y in sorted(peaks,key=lambda p:-p[1])[:20]]
    text += "\n"+"\n".join("    ".join(row) for row in rows[1:])
    return {"svg":plot([("",peaks,"sticks")],"2θ (°)","Relative intensity (%)"),"rows":rows,"text":text}
