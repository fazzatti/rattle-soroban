"""Check the local documentation without running any example transactions."""
from pathlib import Path
import re
import subprocess
import tomllib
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


PRIVATE_PATH = re.compile(
    r"(?:^|[./_-])(?:bench(?:es|marks?|marking)?|measurements?|comparisons?|evaluations?|"
    r"profiling|resource[-_]?(?:fees?|usage|reports?|costs?)|rpc[-_]?(?:results|summary)|"
    r"performance[-_]?(?:results|reports?)|rust[-_]?(?:guest|contract)s?)(?=$|[./_-])|"
    r"(?:^|/)(?:testnet|rust|compiler/tests/(?:parity/resources|host/guest))/", re.I
)
# These identifiers also catch measurement code or RPC exports under neutral names.
PRIVATE_DATA = re.compile(
    r"\b(?:cpu[_-]?(?:insns|instructions)|mem(?:ory)?[_-]?bytes|min[_-]?resource[_-]?fee|"
    r"non[_-]?refundable[_-]?fee|inclusion[_-]?fee)\b|\bcriterion_(?:group|main)\s*!|"
    r"#\s*\[\s*bench\s*\]", re.I
)
MARKDOWN = {".md", ".mdx", ".markdown", ".mdown", ".mkd"}
PRIVATE_PROSE = re.compile(
    r"\b(?:benchmarks?|benchmarking|stroops?|resource (?:fees?|measurements?|reports?|usage)|"
    r"(?:CPU|memory|Wasm size|instruction|fee) (?:savings?|reduction|measurements?|results?)|"
    r"CPU (?:instructions|time used)|instructions consumed|memory (?:bytes|usage)|"
    r"transaction (?:costs?|fees?)|(?:target|parity)/resources/)\b|"
    r"\b(?:CPU|memory|instructions|fees?)\b[^.\n]{0,48}\d+(?:\.\d+)?\s*%|"
    r"\d+(?:\.\d+)?\s*%[^.\n]{0,48}\b(?:CPU|memory|instructions|fees?)\b", re.I
)


def check_path(path):
    """Check a repository-relative file path, including files outside examples."""
    if PRIVATE_PATH.search(path.as_posix()):
        raise SystemExit(f"{path}: private work does not belong in the repository")
    if path.parts[0] == "examples":
        if path == Path("examples/README.md"):
            return
        if len(path.parts) != 3 or (path.suffix not in {".rt", ".md"} and path.name != "deploy.sh"):
            raise SystemExit(f"{path}: expected Rattle source, Markdown or deploy.sh")


def check_contents(path, text):
    if PRIVATE_DATA.search(text):
        raise SystemExit(f"{path}: unexpected performance data or test harness")
    if path.suffix.lower() in MARKDOWN:
        prose = " ".join(re.sub(r"[`*_~]", "", text).split())
        if PRIVATE_PROSE.search(prose):
            raise SystemExit(f"{path}: remove private performance material")
    if path.name == "Cargo.toml":
        manifest = tomllib.loads(text)
        types = manifest.get("lib", {}).get("crate-type", [])
        if "cdylib" in types and path != Path("editor/server/Cargo.toml"):
            raise SystemExit(f"{path}: unexpected guest library")
        if manifest.get("bench"):
            raise SystemExit(f"{path}: unexpected Cargo target")
    if path.parts[0] != "examples":
        return
    if path.suffix == ".rt" and not text.startswith("#![dialect(Rust)]\n#![soroban]\n"):
        raise SystemExit(f"{path}: expected a Rattle Soroban module")
    if path.name == "deploy.sh":
        if "stellar contract deploy --network testnet" not in text or "rattle-soroban build " not in text:
            raise SystemExit(f"{path}: expected a verified Testnet deployment")
        if re.search(r"--unverified|\b(?:cargo|python3?|rustc|make|curl|wget)\b", text):
            raise SystemExit(f"{path}: keep this script limited to deployment")
        subprocess.run(["bash", "-n"], input=text, text=True, check=True)


def check_repository():
    names = subprocess.check_output(
        ["git", "ls-files", "-co", "--exclude-standard", "-z"], cwd=ROOT
    )
    docs, examples = [], {}
    # A local cleanup can contain unstaged deletions. A clean CI checkout
    # supplies the complete published tree, including tracked ignored files.
    for name in names.split(b"\0"):
        if not name:
            continue
        path = Path(name.decode())
        file = ROOT / path
        if file.is_symlink():
            if path.parts[0] == "examples":
                raise SystemExit(f"{path}: unexpected example symlink")
            continue
        if not file.is_file():
            continue
        check_path(path)
        example = path.parts[0] == "examples"
        doc = path.suffix.lower() in MARKDOWN
        data = file.read_bytes()
        if b"\0" not in data:
            check_contents(path, data.decode("utf-8"))
        elif example or doc or path.name == "Cargo.toml":
            raise SystemExit(f"{path}: expected plain text")
        if doc:
            docs.append(file)
        if example and len(path.parts) == 3:
            examples.setdefault(path.parent, set()).add(path.name)
    if not examples:
        raise SystemExit("Missing Rattle examples")
    for folder, files in examples.items():
        if "README.md" not in files or not any(f.endswith(".rt") for f in files):
            raise SystemExit(f"{folder}: missing example source or guide")
        guide = (ROOT / folder / "README.md").read_text()
        if ("deploy.sh" in files) != ("deploy.sh" in guide):
            raise SystemExit(f"{folder}: check the deployment instructions")
        if re.search(r"^make\s", guide, re.MULTILINE):
            raise SystemExit(f"{folder}: use the compiler directly")
    return len(examples), sum(check_links(doc) for doc in docs)


if __name__ == "__main__":
    check_installer()
    count, links = check_repository()
    print(f"Checked both installers, {links} local links and {count} Rattle examples.")
