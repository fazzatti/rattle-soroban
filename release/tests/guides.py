"""Check the local documentation without running any example transactions."""
from pathlib import Path
import re
import shlex
import subprocess
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / "examples"


def check_installer():
    tag = subprocess.check_output(["bash", "release/version.sh"], cwd=ROOT, text=True).strip()
    installer = f"https://github.com/fazzatti/rattle-soroban/releases/download/{tag}/install.sh"
    quick_start = (ROOT / "README.md").read_text().splitlines()
    command = f"curl -fsSL {installer} | bash"
    for line in (command, command + " -s -- --standalone"):
        if line not in quick_start:
            raise SystemExit(f"README.md is missing the {tag} install command: {line}")
    if f"`rattle-soroban {tag[1:]}`" not in (ROOT / "plugin/README.md").read_text():
        raise SystemExit(f"Update the expected plugin version to {tag[1:]}.")


def heading_ids(doc):
    for title in re.findall(r"^#+ +(.*)$", doc.read_text(), re.MULTILINE):
        text = re.sub(r"\[([^]]+)\]\([^)]+\)", r"\1", title.strip().lower())
        yield re.sub(r"[^\w\s-]", "", text).replace(" ", "-")


def check_links(doc):
    count = 0
    for link in re.findall(r"\[[^\[\]]+\]\(([^)\s]+)\)", doc.read_text()):
        path, _, anchor = link.partition("#")
        if re.match(r"\w+:", path):
            continue
        target = (doc.parent / unquote(path)).resolve() if path else doc
        if ROOT not in (target, *target.parents) or not target.exists():
            raise SystemExit(f"{doc.relative_to(ROOT)}: missing local link {link}")
        if target.is_dir() and anchor:
            target /= "README.md"
        if anchor and target.suffix == ".md" and unquote(anchor) not in heading_ids(target):
            raise SystemExit(f"{doc.relative_to(ROOT)}: missing heading {link}")
        count += 1
    return count


def check_example(doc):
    count = 0
    for block in re.findall(r"```(?:sh|bash)\n(.*?)```", doc.read_text(), re.DOTALL):
        for line in block.splitlines():
            if not line.startswith("make "):
                continue
            # Only dry-run plain targets and variable values. Never pass a
            # Markdown command to a shell or allow Make expressions or flags.
            args = shlex.split(line, comments=True)[1:]
            folder = doc.parent
            if args[:1] == ["-C"] and len(args) > 1:
                folder = (folder / args[1]).resolve()
                args = args[2:]
            if folder.parent != EXAMPLES or not (folder / "Makefile").is_file():
                raise SystemExit(f"{doc.relative_to(ROOT)}: unknown example in {line}")
            if not args or any(not re.fullmatch(r"[a-z][\w-]*|[A-Z_]+=\$?[\w.-]+", a) for a in args):
                raise SystemExit(f"{doc.relative_to(ROOT)}: unsupported example command {line}")
            subprocess.run(["make", "-n", *args], cwd=folder, check=True, stdout=subprocess.DEVNULL)
            count += 1
    if not count:
        raise SystemExit(f"{doc.relative_to(ROOT)}: no example commands found")
    return count


if __name__ == "__main__":
    check_installer()
    files = subprocess.check_output(
        ["git", "ls-files", "-co", "--exclude-standard", "-z", "--", "*.md"], cwd=ROOT
    )
    links = sum(check_links(ROOT / file.decode()) for file in files.split(b"\0") if file)
    commands = sum(check_example(p.parent / "README.md") for p in EXAMPLES.glob("*/Makefile"))
    print(f"Checked both installers, {links} local links and {commands} example commands.")
