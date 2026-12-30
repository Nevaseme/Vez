# SPDX-License-Identifier: GPL-3.0-or-later
"""One explicit writing command, no site packages, network or shell."""
import difflib
import hashlib
import json
import itertools
from pathlib import Path
import re
import os
import subprocess
import sys
import tempfile
import zipfile

MATH = dict(infty="infinity", pm="plus.minus", cdot="dot.op", le="lt.eq", ge="gt.eq",
            leq="lt.eq", geq="gt.eq", neq="eq.not", to="arrow.r", rightarrow="arrow.r",
            leftarrow="arrow.l", partial="diff", int="integral", prod="product",
            dots="dots.h", ldots="dots.h", left="", right="")
SYMBOLS = set(("alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi pi rho "
               "sigma tau upsilon phi chi psi omega Gamma Delta Theta Lambda Xi Pi Sigma Phi Psi "
               "Omega sin cos tan log ln exp lim min max det in sum approx times nabla").split())
BUILTINS = ("align assert bibliography box cite circle columns emph enum equation figure grid heading "
            "hide highlight image include import link list math numbering outline page pagebreak par place "
            "rect ref section set show stack strong sub super table text underline upper lower v block "
            "linebreak footnote raw smallcaps stroke").split()


def check(condition, message):
    if not condition:
        raise ValueError(message)


def formula(raw, inline):
    s = raw.strip()
    block = False
    for a, b in (("$$", "$$"), ("$", "$"), ("\\[", "\\]"), ("\\(", "\\)")):
        if s.startswith(a) and s.endswith(b):
            s, inline, block = s[len(a):-len(b)], False, a in ("$$", "\\[")
            break
    check(0 < len(s) <= 16000, "Select a LaTeX formula.")
    i = 0

    def parse(depth):
        nonlocal i
        check(depth < 48, "Formula is too deeply nested.")
        parts = []

        def arg():
            nonlocal i
            while i < len(s) and s[i].isspace():
                i += 1
            check(s[i:i+1] == "{", "Expected {…}")
            i += 1
            return parse(depth + 1)

        while i < len(s):
            c = s[i]
            i += 1
            if c == "}":
                check(depth, "Extra }")
                return "".join(parts).strip()
            if c == "{":
                c = "(" + parse(depth + 1) + ")"
            elif c == "\\":
                j = i
                while i < len(s) and s[i].isalpha():
                    i += 1
                cmd = s[j:i]
                if not cmd and i < len(s) and s[i] in ",;:! ":
                    i += 1
                    c = " "
                elif cmd in ("frac", "tfrac", "dfrac"):
                    c = f"frac({arg()}, {arg()})"
                elif cmd in ("sqrt", "hat", "bar", "vec", "dot", "ddot", "tilde"):
                    c = f"{cmd}({arg()})"
                else:
                    check(cmd in MATH or cmd in SYMBOLS, "Unsupported command: \\" + cmd)
                    c = MATH.get(cmd, cmd)
            else:
                check(c not in '#@$"%', "Unsupported formula syntax")
            if not c:
                continue
            if parts and parts[-1][-1].isalpha() and c[0].isalpha():
                parts.append(" ")
            parts.append(c)
        check(not depth, "Missing }")
        return "".join(parts).strip()
    result = parse(0)
    return result if inline else ("$ " + result + " $" if block else "$" + result + "$")


def corrections(text, pos):
    start = text.rfind("\n", 0, pos) + 1
    line = text[start:text.find("\n", pos) if "\n" in text[pos:] else len(text)]
    check(len(line) <= 8192, "Select a shorter line.")
    out = []

    def offer(s):
        if s != line and s not in out:
            out.append(s)

    for token in re.finditer(r"([#@])([\w:.-]{1,100})", line):
        if token.start() <= pos-start <= token.end():
            words = BUILTINS if token[1] == "#" else re.findall(r"<([\w:.-]{1,100})>", text)[:4096]
            if token[2] not in words:
                for key in difflib.get_close_matches(token[2], words, n=4):
                    offer(line[:token.start(2)] + key + line[token.end():])
    stack = []
    quote = escape = dollar = False
    for i, c in enumerate(line):
        if escape:
            escape = False
        elif c == "\\":
            escape = True
        elif c == '"':
            quote = not quote
        elif not quote:
            if line.startswith("//", i):
                break
            if c == "$":
                dollar = not dollar
            if c in "([{":
                stack.append(")]}"["([{".index(c)])
            elif stack and stack[-1] == c:
                stack.pop()
            if dollar and i and re.fullmatch("[α-ωΑ-Ω][a-zA-Z]", line[i-1:i+1]) and len(out)<30:
                offer(line[:i]+" "+line[i:])
    else:
        offer(line + ('"' if quote else "") + "".join(reversed(stack)) + ("$" if dollar else ""))
    return [{"label": row, **edit(text, start, start+len(line), row)} for row in out]


def edit(s, a, b, replacement):
    return dict(start=len(s[:a].encode()), end=len(s[:b].encode()), text=replacement)


def digest(text):
    return hashlib.sha256(text.encode()).hexdigest()


def context(text, a, b):
    left, right = text[max(0, a-24):a].encode("utf-16-le"), text[b:b+24].encode("utf-16-le")
    before, after = left[-48:], right[:48]
    if before and 220 <= before[1] <= 223:
        before = left[-50:]
    if after and 216 <= after[-1] <= 219:
        after = right[:50]
    return digest(before.decode("utf-16-le")+text[a:b]+after.decode("utf-16-le"))


def review(req, text, a, b):
    path = Path(req["file"]+".vez-review.json")
    check(not path.is_symlink(), "Review file is a symlink.")
    if path.exists():
        check(path.is_file() and path.stat().st_size <= 2097152, "Invalid review file.")
        data = path.read_bytes()
        rows = json.loads(data.decode("utf-8-sig"))
    else:
        data, rows = b"", []
    version = hashlib.sha256(data).hexdigest()
    op = req.get("action", "list")
    if op == "list":
        return {"rows": rows, "version": version}
    check(version == req["version"], "Comments changed. Open the review again.")
    if op == "add":
        check(a < b and len(text[a:b].encode("utf-16-le")) <= 131070, "Select a short passage.")
        rows.append(dict(quote=text[a:b], at=len(text[:a].encode("utf-16-le"))//2,
                         document=digest(text), context=context(text, a, b)))
        index = len(rows)-1
    else:
        index = req["index"]
    row = rows[index]
    if op == "apply":
        q = row["quote"]
        check(q and isinstance(row["replacement"], str), "Select a suggestion.")
        if row["document"] == digest(text):
            i = len(text.encode("utf-16-le")[:row["at"]*2].decode("utf-16-le"))
            check(text[i:i+len(q)] == q, "Text changed.")
        else:
            i = text.find(q)
            check(i >= 0 and text.find(q,i+1)<0 and row["context"] == context(text, i, i+len(q)),
                  "The original text changed or matches more than once.")
        return edit(text, i, i+len(q), row["replacement"])
    if op == "remove":
        del rows[index]
    else:
        check(req["comment"] or req.get("replacement") is not None, "Enter a comment or suggestion.")
        row.update(author=req["author"], comment=req["comment"], replacement=req.get("replacement"))
    body = json.dumps(rows, ensure_ascii=False).encode()
    check(len(body)<=2097152, "Review is too large.")
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as temp:
        tmp = Path(temp.name)
        temp.write(body)
    try:
        if data:
            check(not path.is_symlink() and path.read_bytes()==data, "Review changed.")
            os.replace(tmp, path)
        elif os.name=="nt":
            os.rename(tmp,path)
        else:
            os.link(tmp, path)
    finally:
        tmp.unlink(missing_ok=True)
    return {}


def documents(root, suffixes):
    count = 0
    for folder, dirs, files in os.walk(root, followlinks=False):
        dirs[:] = [d for d in dirs if not d.startswith(".") and d not in ("target","node_modules","build")]
        count += len(files)+len(dirs)
        check(count <= 30000, "Choose a smaller folder.")
        for name in sorted(files):
            path = Path(folder) / name
            if not name.startswith(".") and path.suffix.lower() in suffixes and not path.is_symlink() and path.is_file():
                yield path


def links(req, text):
    file, root = Path(req["file"]), Path(req["root"])
    notes = list(documents(root, (".md",".markdown")))
    check(len(notes) <= 1500, "Choose a smaller notes folder.")
    found = {}
    note_set = set(notes)
    budget = 32 << 20
    for path in notes:
        if path == file:
            content = text
        else:
            budget -= path.stat().st_size
            check(budget >= 0, "Choose a smaller notes folder.")
            content = path.read_text(encoding="utf-8-sig",errors="replace")
        for link in re.finditer(r"\[\[([^\]\n|#]+)(?:[|#][^\]\n]*)?\]\]",content):
            name = link[1]
            if not name.lower().endswith((".md",".markdown")):
                name += ".md"
            if Path(name).is_absolute():
                continue
            target = Path(os.path.normpath(path.parent/name))
            if path == file and target in note_set:
                found[target] = "→ "
            if target == file:
                found[path] = "← "
    return [dict(label=arrow+str(path.relative_to(root)),open=str(path)) for path,arrow in found.items()]


def spell(text, a, b, language):
    if a == b:
        a, b = 0, len(text)
    check(language in ("en_US","en_GB","fr_FR","de_DE","es_ES","it_IT"),"Unknown dictionary")
    binary = next((p for p in ("/usr/bin/hunspell","/opt/homebrew/bin/hunspell","/usr/local/bin/hunspell") if Path(p).is_file()), None)
    check(binary, "Install Hunspell and the selected dictionary. / Hunspellと辞書をインストールしてください。")
    words = list(itertools.islice(re.finditer(r"[^\W\d_]{2,64}",text[a:b]),8193))
    check(len(words)<=8192, "Select up to 8192 words for spell checking.")
    # The ^ prefix keeps input out of Hunspell's command language.
    process = subprocess.run([binary,"-a","-i","UTF-8","-d",language],cwd="/",
        input="".join("^"+w[0]+"\n" for w in words), text=True, capture_output=True,timeout=12)
    check(process.returncode==0, "Check the installed Hunspell dictionaries.")
    result = []
    for word, line in zip(words, (x for x in process.stdout.splitlines()[1:] if x.strip())):
        if line.startswith("& ") and ": " in line and line.split()[1] == word[0]:
            for replacement in line.split(": ",1)[1].split(", ")[:4]:
                result.append(dict(label=word[0]+" → "+replacement, **edit(text, a+word.start(), a+word.end(),replacement)))
        if len(result) >= 200:
            break
    return result


def run(req):
    mode = req["mode"]
    if mode=="zip":
        root, dest = Path(req["root"]), Path(req["dest"])
        check(dest.suffix.lower()==".zip" and dest.is_absolute(), "Choose a new .zip file.")
        files = [Path(v) for v in req["files"]]
        check(0<len(files)<=2000 and sum(f.stat().st_size for f in files)<=256<<20,"Selection too large")
        for f in files:
            check(f.resolve().is_relative_to(root.resolve()) and not f.is_symlink() and f.is_file(), "Invalid source file")
        with dest.open("xb") as stream:
            try:
                with zipfile.ZipFile(stream,"w",compression=zipfile.ZIP_DEFLATED) as z:
                    for f in files:
                        z.write(f,f.relative_to(root))
            except BaseException:
                dest.unlink()
                raise
        return {}
    text = req.get("text","")
    utf8 = text.encode()
    a,b = (len(utf8[:req.get(k,0)].decode()) for k in ("start","end"))
    if mode=="review":
        return review(req,text,a,b)
    if mode=="math":
        return edit(text,a,b,formula(text[a:b],text[:a].count("$")%2))
    if mode=="links":
        return links(req,text)
    if mode=="fix":
        return corrections(text,a)
    if mode=="spell":
        return spell(text,a,b,req["language"])
    if mode=="notes":
        before,after = req["wrap"]
        return edit(text,a,b,before+text[a:b]+after)
    raise ValueError("Unknown command")


if __name__=="__main__":
    import base64
    sys.stdin.buffer.readline()
    try:
        print(json.dumps(run(json.loads(base64.b64decode(sys.stdin.buffer.readline()))),ensure_ascii=False))
    except Exception as error:
        print(json.dumps({"error":str(error)[:400]}))
