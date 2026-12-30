"""Extract just the pinned compiler into the Actions runner's temporary directory."""
from pathlib import Path
import hashlib
import json
import os
import platform
import shutil
import tarfile
import tempfile
import urllib.request

COMPILERS = {
    ("Linux", "x86_64"): "x86_64-unknown-linux-gnu",
    ("Darwin", "arm64"): "aarch64-apple-darwin",
    ("Darwin", "x86_64"): "x86_64-apple-darwin",
}


def main():
    pins = json.loads((Path(__file__).resolve().parents[2] / "builder/tinymist.json").read_text())
    triple = COMPILERS[platform.system(), platform.machine()]
    expected = pins["archives"][triple]
    version = pins["version"]
    target = Path(os.environ["RUNNER_TEMP"]) / "tinymist"
    url = f"https://github.com/Myriad-Dreamin/tinymist/releases/download/v{version}/tinymist-{triple}.tar.gz"
    with tempfile.TemporaryFile() as archive:
        with urllib.request.urlopen(url, timeout=120) as response:
            shutil.copyfileobj(response, archive)
        archive.seek(0)
        digest = hashlib.sha256()
        for block in iter(lambda: archive.read(1024 * 1024), b""):
            digest.update(block)
        if digest.hexdigest() != expected:
            raise ValueError(f"Unexpected Tinymist checksum for {triple}")
        archive.seek(0)
        with tarfile.open(fileobj=archive, mode="r:gz") as bundle:
            binary, = [m for m in bundle if m.isfile() and Path(m.name).name == "tinymist"]
            with bundle.extractfile(binary) as source, target.open("xb") as output:
                shutil.copyfileobj(source, output)
    target.chmod(0o700)


if __name__ == "__main__":
    main()
