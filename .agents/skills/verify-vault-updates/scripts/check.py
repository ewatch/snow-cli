"""Compile the checked-out vault update functions against a modeled file store."""

import argparse
from pathlib import Path
import re
import subprocess
import tempfile


def extract_function(source: str, name: str) -> str:
    # These top-level functions follow rustfmt's column-zero closing brace.
    matches = re.findall(rf"^pub fn {name}\(.*?^\}}", source, re.MULTILINE | re.DOTALL)
    if len(matches) != 1:
        raise SystemExit(f"Cannot extract {name} from vault.rs. Review the coverage mapping.")
    return matches[0]


def main() -> None:
    scripts = Path(__file__).resolve().parent
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--vault-source", type=Path, default=Path("src/config/vault.rs"))
    args = parser.parse_args()

    source = args.vault_source.read_text(encoding="utf-8")
    functions = [extract_function(source, name) for name in ("set_entry", "delete_entries")]
    with tempfile.TemporaryDirectory(prefix="snow-verify-vault-") as scratch:
        directory = Path(scratch)
        (directory / "vault_updates.rs").write_text("\n\n".join(functions), encoding="utf-8")
        harness = directory / "model.rs"
        harness.write_bytes((scripts / "model.rs").read_bytes())
        executable = directory / "check"
        subprocess.run(["rustc", "--edition=2024", str(harness), "-o", str(executable)], check=True)
        raise SystemExit(subprocess.run([str(executable)], timeout=15).returncode)


if __name__ == "__main__":
    main()
