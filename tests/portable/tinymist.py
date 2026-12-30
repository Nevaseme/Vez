"""Extract just the pinned compiler into the Actions runner's temporary directory."""
from pathlib import Path
import hashlib
import os
import platform
import shutil
import tarfile
import tempfile
import urllib.request

# Keep in sync with builder/Runtime.ps1.
COMPILERS = {
    ("Linux", "x86_64"): ("x86_64-unknown-linux-gnu", "579f2c647097190906b0bc2a4b6b118331bf461addcb644676fc1d6e0571f7c6"),
    ("Darwin", "arm64"): ("aarch64-apple-darwin", "2fb28a4d3e31e0e5502cb9243561a94f594bfbd6a3caeed0ead71d2fbbc41669"),
    ("Darwin", "x86_64"): ("x86_64-apple-darwin", "d95aa2621b6b4f5493a22cbfa901a4d3cc1ca225d80e511fe263fa184f57e68d"),
}


def main():
    triple, expected = COMPILERS[platform.system(), platform.machine()]
    target = Path(os.environ["RUNNER_TEMP"]) / "tinymist"
    url = f"https://github.com/Myriad-Dreamin/tinymist/releases/download/v0.15.14/tinymist-{triple}.tar.gz"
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
