# SPDX-License-Identifier: GPL-3.0-or-later
"""Run under a trusted CPython with -I -S -B. No pip or global site-packages."""
import hashlib
import json
import os
import platform
import shutil
import stat
import sys
import tempfile
import zipfile
from pathlib import Path

PACKAGES = {
    "plots": "numpy python_calamine scipy resvg_py",
    "regression": "numpy python_calamine scipy resvg_py",
    "diagrams": "mermaid_rs pygraphviz resvg_py",
    "algebra": "sympy mpmath",
    "crystals": "gemmi numpy resvg_py",
    "spectra": "numpy jcamp resvg_py",
    "rdkit": "rdkit numpy pillow",
}


def require(condition, text):
    if not condition:
        raise ValueError(text)


def select(lock, feature, system, machine, minor):
    require(system in ("Windows", "Darwin", "Linux"), "Unsupported research platform")
    arch = machine
    needs = set(PACKAGES[feature].split())
    if system == "Windows":
        require(machine.lower() in ("amd64", "x86_64"), "Use Windows x64")
        arch = "amd64"
        # The Windows MAT reader is 1.5 MiB. Plots do not require the
        # additional SciPy runtime needed by regression on this platform.
        if feature in ("plots", "regression"):
            needs.add("pymatio")
        if feature == "plots":
            needs.remove("scipy")
    prefix = {"Darwin": "macosx_", "Linux": "manylinux", "Windows": "-win_"}[system]
    packages = {}
    for row in lock.splitlines():
        name, size, digest, path = row.split("\t")
        if name not in needs:
            continue
        filename = path.split("/")[-1]
        if not filename.endswith("py3-none-any.whl"):
            if prefix not in filename or not filename.endswith("_" + arch + ".whl"):
                continue
            if "-abi3-" not in filename and f"-cp3{minor}-cp3{minor}-" not in filename:
                continue
        require(name not in packages, "Ambiguous wheel: " + name)
        packages[name] = (int(size), digest, path)
    missing = needs - packages.keys()
    require(not missing, f"No compatible binary for {system} {machine}, Python 3.{minor}: " + ", ".join(missing))
    return packages


def check_file(path, length, digest):
    require(path.stat().st_size == length, "Unexpected download size")
    with path.open("rb") as stream:
        require(hashlib.file_digest(stream, "sha256").hexdigest() == digest, "SHA-256 mismatch")


def download(spec, target):
    import urllib.request

    class NoRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, *args):
            return None

    size, digest, path = spec
    with urllib.request.build_opener(NoRedirect).open(
            "https://files.pythonhosted.org/packages/" + path, timeout=35) as response:
        with target.open("xb") as stream:
            while block := response.read(131072):
                require(stream.tell() + len(block) <= size, "Oversized download")
                stream.write(block)


def extract(archive, target):
    with zipfile.ZipFile(archive) as wheel:
        require(sum(i.file_size for i in wheel.infolist()) <= 512 << 20, "Oversized wheel")
        for item in wheel.infolist():
            parts = item.filename.split("/")
            require(not stat.S_ISLNK(item.external_attr >> 16) and "\\" not in item.filename
                    and ":" not in item.filename and parts[0]
                    and not {"..", "."}.intersection(parts)
                    and all(p.rstrip(" .") == p for p in parts), "Unsafe wheel entry")
            if item.is_dir():
                continue
            if parts[0].endswith(".data"):
                if len(parts) < 3 or parts[1] not in ("purelib", "platlib"):
                    continue
                parts = parts[2:]
            dest = target.joinpath(*parts)
            dest.parent.mkdir(parents=True, exist_ok=True)
            with wheel.open(item) as src, dest.open("xb") as out:
                shutil.copyfileobj(src, out, 131072)


def linked(path):
    return path.is_symlink() or (os.name == "nt" and path.is_junction())


def owned(root, name):
    require(isinstance(name, str) and len(name) == 64 and
            all(c in "0123456789abcdef" for c in name), "Invalid component name")
    path = root / name
    if not path.exists() and not linked(path):
        return False
    marker = path / ".vez-component"
    require(not linked(path) and path.is_dir() and not linked(marker)
            and marker.is_file() and marker.read_text() == name, "Unexpected component directory")
    return True


def manifest(root, name):
    path = root / (name + ".json")
    require(not linked(path), "Unexpected manifest")
    if not path.exists():
        return []
    data = json.loads(path.read_text(encoding="utf8"))
    require(data["owner"] == "Vez/" + name and isinstance(data["components"], list), "Unknown manifest")
    return data["components"]


def inventory(path):
    files = {}
    for item in path.rglob("*"):
        if linked(item):
            raise ValueError("Unexpected link in a managed component")
        if item.parent == path and item.name in (".vez-files", ".vez-component"):
            continue
        key = item.relative_to(path).as_posix()
        if item.is_dir():
            files[key] = None
        else:
            info = item.stat()
            require(stat.S_ISREG(info.st_mode), "Unexpected special file")
            files[key] = [info.st_size, info.st_mtime_ns]
    return files


def collect(root, candidates):
    used = {v for name in PACKAGES for v in manifest(root, name)}
    for digest in set(candidates) - used:
        if owned(root, digest):
            folder = root / digest
            index = folder / ".vez-files"
            if index.is_file() and not linked(index) and inventory(folder) == json.loads(index.read_text(encoding="utf8")):
                shutil.rmtree(folder)


def acquire(root, exclusive):
    require(not linked(root), "Unexpected tool directory")
    if os.name == "nt":
        import msvcrt
        lock = root / ".vez-lock"
        require(not linked(lock), "Invalid research lock")
        lease = os.open(lock, os.O_CREAT | os.O_RDWR | os.O_BINARY, 0o600)
        try:
            msvcrt.locking(lease, msvcrt.LK_NBLCK if exclusive else msvcrt.LK_NBRLCK, 1)
        except OSError as e:
            os.close(lease)
            raise BlockingIOError from e
        return lease
    import fcntl
    require(root.stat().st_uid == os.getuid(), "Unexpected tool directory")
    lease = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(lease, (fcntl.LOCK_EX if exclusive else fcntl.LOCK_SH) | fcntl.LOCK_NB)
    except OSError:
        os.close(lease)
        raise
    return lease


def setup(lock, feature, action, root, probe, fetch=download):
    import sysconfig
    require(sys.implementation.name == "cpython" and (3, 12) <= sys.version_info[:2] <= (3, 14)
            and not sysconfig.get_config_var("Py_GIL_DISABLED"), "Use standard CPython 3.12–3.14")
    packages = select(lock, feature, platform.system(), platform.machine(), sys.version_info.minor)
    digests = [v[1] for v in packages.values()]
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    # Retain the lease until the worker exits. No persistent process.
    lease = None
    try:
        lease = acquire(root, action in ("remove", "install"))
        previous = manifest(root, feature)
        missing = [spec for spec in packages.values() if not owned(root, spec[1])]
        ready = not missing and previous == digests
        if action == "status":
            return dict(ready=ready, present=bool(previous), size=sum(x[0] for x in missing),
                        packages=", ".join(packages))
        record = root / (feature + ".json")
        if action == "remove":
            if previous:
                record.unlink()
                collect(root, previous)
            return {"removed": True}
        if action == "install":
            created = []
            try:
                with tempfile.TemporaryDirectory(dir=root, prefix=".install-") as temp:
                    work = Path(temp)
                    for spec in missing:
                        digest = spec[1]
                        archive = work / (digest + ".whl")
                        fetch(spec, archive)
                        check_file(archive, *spec[:2])
                        target = work / digest
                        target.mkdir()
                        extract(archive, target)
                        (target / ".vez-files").write_text(json.dumps(inventory(target)))
                        (target / ".vez-component").write_text(digest)
                        target.rename(root / digest)
                        created.append(digest)
                        archive.unlink()
                    sys.path.extend(str(root / d) for d in digests)
                    probe(feature)
                    pending = work / "manifest"
                    pending.write_text(json.dumps({"owner": "Vez/" + feature, "components": digests}))
                    pending.replace(record)
            finally:
                collect(root, previous + created)
            return {"ready": True}
        require(action == "run" and ready, "Install or update this tool first")
        sys.path.extend(str(root / d) for d in digests)
        return lease
    except BlockingIOError as e:
        raise ValueError("Another Vez window is using this tool. Try again shortly.") from e
    finally:
        if lease is not None and (action != "run" or sys.exc_info()[0] is not None):
            os.close(lease)


def verify(feature):
    if feature == "rdkit":
        from rdkit import Chem
        from rdkit.Chem.Draw import rdMolDraw2D
        require(Chem.MolFromSmiles("CCO").GetNumAtoms() == 3, "RDKit")
    elif feature == "algebra":
        import sympy
        require(sympy.diff(sympy.Symbol("x")**2, sympy.Symbol("x")) == 2 * sympy.Symbol("x"), "SymPy")
    else:
        import resvg_py
        if feature in ("plots", "regression"):
            import python_calamine
            if os.name == "nt":
                import pymatio
            else:
                from scipy.io import loadmat
            if feature == "regression":
                from scipy.optimize import curve_fit
        if feature == "diagrams":
            import pygraphviz, mermaid_rs
        if feature == "crystals":
            import gemmi, numpy
        if feature == "spectra":
            import jcamp, numpy


if __name__ == "__main__":
    feature, action = sys.argv[1:3]
    os.environ.update(OPENBLAS_NUM_THREADS="1", OMP_NUM_THREADS="1", MKL_NUM_THREADS="1")
    require(feature in PACKAGES, "Unknown tool")
    if os.name == "nt":
        base = Path(os.environ["LOCALAPPDATA"])
        require(base.is_absolute(), "Missing local application data")
    else:
        base = Path.home() / ("Library/Application Support" if sys.platform == "darwin" else ".local/share")
    root = base / "Vez/Research"
    try:
        outcome = setup(sys.stdin.buffer.readline(65536).decode().replace("|", "\n"), feature, action, root, verify)
    except Exception as e:
        print(json.dumps({"error": str(e)[:400]}))
        sys.exit(0)
    if action != "run":
        print(json.dumps(outcome))
        sys.exit(0)
