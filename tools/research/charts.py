# SPDX-License-Identifier: GPL-3.0-or-later
def probe(feature):
    import numpy, python_calamine, resvg_py
    if sys.platform == "win32":
        import pymatio
    else:
        import scipy.io
    if feature == "regression":
        from scipy.optimize import curve_fit


def matrix(r):
    import numpy as np
    from itertools import chain
    if r["ext"] == "mat":
        import tempfile
        from pathlib import Path
        with tempfile.TemporaryDirectory() as d:
            name = Path(d) / "data.mat"
            name.write_bytes(base64.b64decode(r["file"]))
            import os
            previous = os.getcwd()
            try:
                os.chdir(d)
                if sys.platform == "win32":
                    import pymatio
                    raw = pymatio.loadmat(name.name)
                else:
                    from scipy.io import loadmat
                    raw = loadmat(name.name)
            finally:
                os.chdir(previous)
        arrays = {k: v for k, v in raw.items() if not k.startswith("_") and isinstance(v, np.ndarray)
                  and v.dtype.kind in "fiu" and v.ndim <= 2 and v.size > 1}
        check(arrays, "No real numeric matrix or vector")
        cols = {k: a.ravel() for k, a in arrays.items() if a.ndim == 1 or 1 in a.shape}
        if not r["sheet"] and len(cols) >= 2 and len(cols) == len(arrays):
            check(len({len(x) for x in cols.values()}) == 1, "Vector lengths must match")
            return chain([list(cols)], zip(*cols.values()))
        key = r["sheet"] or (next(iter(arrays)) if len(arrays) == 1 else "")
        check(key in arrays, "Choose matrix / 行列名: " + ", ".join(arrays)[:180])
        a = arrays[key]
        if key in cols:
            return chain([["index", key]], enumerate(cols[key], 1))
        return iter(a)
    if r["ext"] in ("xlsx", "xls", "xlsb", "ods"):
        from python_calamine import CalamineWorkbook
        book = CalamineWorkbook.from_filelike(io.BytesIO(base64.b64decode(r["file"])))
        check(book.sheet_names, "Empty workbook")
        key = r["sheet"] or book.sheet_names[0]
        check(key in book.sheet_names, "Choose sheet / シート名: " + ", ".join(book.sheet_names)[:180])
        tab = book.get_sheet_by_name(key)
        check(0 < tab.width * tab.height <= 2000000, "Limit: 2 million cells")
        return iter(tab.to_python(skip_empty_area=False))
    return iter(lines(r["data"]))


def read_columns(r, sigma=""):
    rows = matrix(r)
    row = next((list(row) for row in rows if any(str(a or "").strip() or a == 0 for a in row)), [])
    check(2 <= len(row) <= 2000, "Select data with at least two columns")
    def index(key):
        key = key.strip()
        if key.isdecimal():
            check(1 <= int(key) <= len(row), "Column number out of bounds")
            return int(key)-1
        labels = [str(x).strip() for x in row]
        check(labels.count(key) == 1, "Unknown or duplicate column: " + key)
        return labels.index(key)
    cols = [index(r["x"] or "1")] + [index(y) for y in (r["y"] or "2").split(",")]
    check(len(cols) <= 5 and len(set(cols)) == len(cols), "Select different columns, up to four Y series")
    if sigma:
        check(len(cols) == 2, "Select one Y column for regression")
        sd = index(sigma)
        check(sd not in cols, "Select a separate Y standard deviation column")
        cols.append(sd)
    first = [row[i] for i in cols]
    def numeric(x):
        try:
            float(x)
            return True
        except (ValueError, TypeError):
            return False
    header = not any(numeric(x) for x in first)
    names = [str(v) if v is not None else "" for v in first] if header else ["x"]+[f"y{i+1}" for i in cols[1:]]
    def selected():
        if not header:
            yield first
        for row in rows:
            yield [row[i] if i < len(row) else None for i in cols]
    return numbers(selected()), names


def fit(mode, pts, sigma=None):
    import numpy as np
    from scipy.optimize import curve_fit
    x, y = np.asarray(pts).T
    if sigma is not None:
        sigma = np.asarray(sigma, dtype=float)
        check(sigma.shape == y.shape and np.all(np.isfinite(sigma)) and np.all(sigma > 0),
              "Y standard deviations must be positive and finite")
    check(np.ptp(x) > 0, "X values must vary")
    grid = np.linspace(min(x), max(x), 400)
    degree = {"linear": 1, "quadratic": 2, "cubic": 3}.get(mode)
    if degree:
        check(len(np.unique(x)) > degree, "Too few distinct X values")
        # Polynomial.fit weights the residual, not its square.
        coeff = np.polynomial.Polynomial.fit(
            x, y, degree, w=None if sigma is None else 1 / sigma).convert()
        fn = coeff
        params = [(f"x^{i}" if i else "Intercept", v) for i, v in enumerate(coeff.coef)]
        model = str(coeff)
    else:
        check(len(np.unique(x)) >= 5, "At least five distinct X values are required")
        if mode == "exponential":
            check(np.all(y > 0), "Exponential model needs positive Y")
            model = "y = a exp(b x)"
            b, loga = np.polyfit(x, np.log(y), 1)
            start = [np.exp(loga), b]
            names = ["a", "b"]
            def curve(t, a, b):
                return a * np.exp(b*t)
            bounds = (-np.inf, np.inf)
        else:
            model = "y = c + a exp(−(x − μ)²/(2 σ²))"
            start = [min(y), np.ptp(y), x[np.argmax(y)], np.ptp(x)/5]
            names = ["c", "a", "μ", "σ"]
            def curve(t, c, a, mu, sigma):
                return c + a * np.exp(-0.5*((t-mu)/sigma)**2)
            bounds = ([-np.inf, 0, -np.inf, 1e-15], np.inf)
        values, cov = curve_fit(curve, x, y, p0=start, bounds=bounds, maxfev=5000,
                                sigma=sigma, absolute_sigma=sigma is not None)
        check(np.all(np.isfinite(cov)), "Unstable fit")
        params = list(zip(names, values))
        fn = lambda t: curve(t, *values)
    residual = sum((y-fn(x))**2)
    total = sum((y-y.mean())**2)
    check(np.isfinite(residual) and np.all(np.isfinite(fn(grid))), "Non-finite fit")
    rows = [[k, fmt(v)] for k, v in params]
    if sigma is not None:
        chi2 = np.sum(((y - fn(x)) / sigma)**2)
        check(np.isfinite(chi2), "Invalid weighted residual")
        dof = len(x) - len(params)
        rows += [["Weights", "1 / σᵧ²"], ["χ²", fmt(chi2)], ["df", str(dof)],
                 ["χ² / df", fmt(chi2/dof) if dof > 0 else "—"]]
    suffix = " (unweighted)" if sigma is not None else ""
    rows += [["R²"+suffix, fmt(1-residual/total) if total > 0 else "—"],
             ["RMSE"+suffix, fmt(math.sqrt(residual/len(x)))]]
    return model, rows, list(zip(grid, fn(grid)))


def run(r):
    mode = r["mode"]
    sd = r.get("sigma", "").strip() if mode in ("linear","quadratic","cubic","exponential","gaussian") else ""
    data, names = read_columns(r, sd)
    sigma = None
    if sd:
        sigma = [row.pop() for row in data]
        names.pop()
    xlabel = r["xlabel"] or names[0]
    ylabel = r["ylabel"] or (names[1] if len(names)==2 else "y")
    result = {"text": f"n = {len(data)}    " + ", ".join(names)}
    if mode in ("line", "scatter", "points", "bars"):
        check(mode != "bars" or len(names)==2, "Select one Y column for bars")
        series = [(name, [(row[0], row[i]) for row in data], mode) for i, name in enumerate(names[1:], 1)]
    else:
        check(len(names) == 2, "Select one Y column for regression")
        model, rows, curve = fit(mode, data, sigma)
        if sd:
            rows.insert(0, ["σᵧ column", sd])
        result.update(rows=[["Model", model]]+rows, text=result["text"]+"\n"+model+"\n"+
                      "    ".join(k+" = "+v for k,v in rows))
        series = [(names[1], data, "scatter"), ("Fit", curve, "line")]
    result["svg"] = plot(series, xlabel, ylabel)
    return result
