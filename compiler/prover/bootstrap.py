"""Recover only the pinned upstream Linux proof files from release 0.2.0.

The macOS release embeds the same Linux prover and checked libraries. It
is an archive source on both supported platforms. Never run its launcher
or reuse its compiler, native libraries, SDK tools or macOS runner.
"""

import hashlib
import shutil
import sys
import tarfile
from pathlib import Path, PurePosixPath

SHA256 = "5a704a4495c40459d3ed29ad9b8b4506d7ba13dbf82348c5169e256bb6934240"
# Start of the gzip member in this exact Mach-O file. A different release
# or build requires a new digest, offset and review of the archive layout.
OFFSET = 261112
RESOURCES = {
    "LICENSE", "NOTICE", "UPSTREAM_COMMIT", "notices", "rattle", "theorem.args",
    "antt", "bazel-out", "external", "logic",
}


def recover(launcher, destination):
    digest = hashlib.sha256()
    seen = set()
    with launcher.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
        if digest.hexdigest() != SHA256:
            raise ValueError("unexpected SHA-256 for the v0.2.0 bootstrap archive")
        source.seek(OFFSET)
        with tarfile.open(fileobj=source, mode="r|gz") as archive:
            for member in archive:
                parts = PurePosixPath(member.name).parts
                if len(parts) < 2 or parts[0] != "prover" or parts[1] not in RESOURCES:
                    continue
                if ".." in parts or not (member.isfile() or member.isdir()):
                    raise ValueError(f"unexpected prover resource {member.name}")
                if member.isdir():
                    continue
                output = destination.joinpath(*parts[1:])
                output.parent.mkdir(parents=True, exist_ok=True)
                with archive.extractfile(member) as data, output.open("xb") as writer:
                    shutil.copyfileobj(data, writer)
                output.chmod(0o755 if member.mode & 0o111 else 0o644)
                seen.add(parts[1])
    if seen != RESOURCES:
        raise ValueError(f"missing prover resources {sorted(RESOURCES - seen)}")


if __name__ == "__main__":
    recover(Path(sys.argv[1]), Path(sys.argv[2]))
