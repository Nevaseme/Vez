# SPDX-License-Identifier: GPL-3.0-or-later
import ast
import sympy as sp


def probe(feature):
    check(sp.diff(sp.Symbol("x")**2, sp.Symbol("x")) == 2*sp.Symbol("x"), "SymPy")


# No eval, parse_expr or sympify on user text. Objects are constructed only
# from the grammar below. Reject huge powers before SymPy evaluates them.
functions = {f.__name__: f for f in (sp.sin, sp.cos, sp.tan, sp.asin, sp.acos, sp.atan,
              sp.exp, sp.log, sp.sqrt, sp.Abs, sp.sinh, sp.cosh, sp.tanh)}
functions.update(ln=sp.log, abs=sp.Abs)


def variable(name):
    return (re.fullmatch(r"[a-zA-Z][a-zA-Z0-9_]{0,31}", name)
            and name not in {"pi", "E", "I"} and name not in functions)


def parse(text):
    check(0 < len(text) <= 512, "Limit: 512 characters")
    tree = ast.parse(text.strip().replace("^", "**").replace("π", "pi").replace("−", "-"), mode="eval")
    check(sum(1 for _ in ast.walk(tree)) <= 120, "Expression too complex")

    def read(n):
        if isinstance(n, ast.Constant) and type(n.value) in (int, float):
            check(abs(n.value) <= 10**12 and (n.value == 0 or abs(n.value) >= 1e-16), "Number out of range")
            return sp.Rational(str(n.value))
        if isinstance(n, ast.Name) and (variable(n.id) or n.id in {"pi", "E", "I"}):
            return {"pi": sp.pi, "E": sp.E, "I": sp.I}.get(n.id, sp.Symbol(n.id))
        if isinstance(n, ast.UnaryOp) and isinstance(n.op, (ast.UAdd, ast.USub)):
            v = read(n.operand)
            return -v if isinstance(n.op, ast.USub) else v
        if isinstance(n, ast.Call) and isinstance(n.func, ast.Name) and n.func.id in functions:
            check(len(n.args)==1 and not n.keywords, "Expected a single argument")
            return functions[n.func.id](read(n.args[0]))
        if isinstance(n, ast.BinOp):
            a, b = read(n.left), read(n.right)
            if isinstance(n.op, ast.Add):
                return a+b
            if isinstance(n.op, ast.Sub):
                return a-b
            if isinstance(n.op, ast.Mult):
                return a*b
            if isinstance(n.op, ast.Div):
                return a/b
            if isinstance(n.op, ast.Pow):
                check((b.is_Rational and abs(b)<=100 and b.q<=100) or isinstance(b, sp.Symbol),
                      "Use a small exponent")
                check(a.count_ops()<30 and not any(x.is_Pow for x in sp.preorder_traversal(a)), "Nested powers")
                return a**b
        raise ValueError("Use letters, numbers, + - * / ^ and supported functions")

    out = read(tree.body)
    check(not out.has(sp.nan, sp.zoo, sp.oo, -sp.oo), "Undefined expression")
    return out


def typst(node):
    if node == sp.pi:
        return "pi"
    if node == sp.E:
        return "e"
    if node == sp.I:
        return "i"
    if isinstance(node, sp.Symbol) and len(node.name) > 1:
        # Unquoted words in Typst math look up a definition.
        return json.dumps(node.name)
    if node.is_Integer or isinstance(node, sp.Symbol):
        return str(node)
    if node.is_Rational:
        return f"frac({node.p}, {node.q})"
    if node.is_Add:
        return "(" + " + ".join(typst(a) for a in node.as_ordered_terms()).replace("+ -", "- ") + ")"
    if node.is_Mul:
        if node.could_extract_minus_sign():
            return "-" + typst(-node)
        return " dot ".join(typst(a) for a in node.as_ordered_factors())
    if node.is_Pow:
        a, b = node.args
        if b == sp.S.Half:
            return "sqrt(" + typst(a) + ")"
        return "(" + typst(a) + ")^(" + typst(b) + ")"
    if node.func in functions.values():
        name = {"log": "ln", "Abs": "abs", "asin":"arcsin", "acos":"arccos", "atan":"arctan"}.get(
            node.func.__name__, node.func.__name__)
        return name + "(" + typst(node.args[0]) + ")"
    # Some exact results have no matching native Typst operator.
    check(not node.has(sp.Integral, sp.Derivative, sp.nan, sp.zoo), "No closed-form answer")
    return json.dumps(str(node), ensure_ascii=False)


def run(r):
    var = r["x"] or "x"
    check(variable(var), "Enter a variable such as x or time_s (up to 32 characters)")
    x = sp.Symbol(var)
    parts = r["data"].strip().strip("$").split("=")
    mode = r["mode"]
    check(len(parts)==1 or (len(parts)==2 and mode=="solve"), "Only Solve accepts an equation")
    f = parse(parts[0])
    if mode == "solve":
        if len(parts)==2:
            f -= parse(parts[1])
        check(x in f.free_symbols, "Equation does not depend on variable")
        roots = sp.solveset(f, x, domain=sp.S.Reals)
        check(isinstance(roots, sp.FiniteSet) and len(roots)<=24, "No finite list of real roots")
        result = ", quad ".join(typst(x)+" = "+typst(a) for a in roots)
        text = str(roots)
    else:
        if mode == "integrate":
            bounds = r["option"].split(",") if r["option"] else []
            check(len(bounds) in (0,2), "Use lower,upper")
            out = sp.integrate(f, (x, *map(parse,bounds)) if bounds else x)
        elif mode == "differentiate":
            out = sp.diff(f, x)
        elif mode == "expand":
            check(all(a.exp.is_Integer and abs(a.exp)<=16 for a in f.atoms(sp.Pow))
                  and len(f.free_symbols)<=4, "Expansion too large")
            out = sp.expand(f)
        else:
            out = {"simplify":sp.simplify, "factor":sp.factor}[mode](f)
        check(out.count_ops()<=512, "Result too large")
        result, text = typst(out), str(out)
        if mode=="integrate" and not r["option"]:
            result += " + C"
            text += " + C"
    check(len(result)<=4096 and "#" not in result, "Unsupported result")
    return {"math":"$ "+result+" $","text":text}
