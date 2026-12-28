"""Prepare a detached upstream worktree with the Windows patches applied."""
import argparse
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
URL = "https://github.com/context-dot-dev/blood-browser.git"


def git(cwd, *args):
    return subprocess.check_output(
        ["git", "-c", "core.autocrlf=false", *args], cwd=cwd, text=True
    ).strip()


def prepare(root, ref="main", url=URL):
    if not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._/-]*", ref):
        raise ValueError("Expected an upstream branch, tag or full commit SHA")
    upstream = root / "upstream"
    work = root / "work"
    source = work / "source"
    if not upstream.exists():
        git(root, "clone", "--depth=1", "--no-tags", url, str(upstream))
    if not (upstream / ".git").exists() or git(upstream, "remote", "get-url", "origin") != url:
        raise ValueError("Unexpected upstream checkout; check upstream/ and its origin")
    git(upstream, "fetch", "--no-tags", "--depth=1", "origin", ref)
    sha = git(upstream, "rev-parse", "--verify", "FETCH_HEAD^{commit}")
    work.mkdir(exist_ok=True)
    patches = sorted((root / "patches").glob("*.patch"))
    state = work / "prepared.txt"
    def check_source():
        if not (source / ".git").is_file() or not state.is_file():
            raise ValueError("Unmanaged work/source; move it aside before preparing")
        common = git(source, "rev-parse", "--path-format=absolute", "--git-common-dir")
        if Path(common).resolve() != (upstream / ".git").resolve():
            raise ValueError("Unexpected worktree owner")
        head = git(source, "rev-parse", "HEAD")
        tree = git(source, "write-tree")
        if (state.read_text().split() != [head, tree]
                or git(source, "branch", "--show-current")
                or git(source, "diff", "--name-only")
                or git(source, "ls-files", "--others")):
            raise ValueError("Local changes in work/source; save edits and restore the prepared state first")
    if source.exists():
        check_source()
    # Validate in a fresh worktree before replacing the last successful preparation.
    candidate = work / "candidate"
    if candidate.exists():
        raise ValueError("work/candidate already exists; inspect it before retrying")
    git(upstream, "worktree", "add", "--quiet", "--detach", str(candidate), sha)
    try:
        for patch in patches:
            print(f"Applying {patch.name}", flush=True)
            git(candidate, "apply", "--index", str(patch))
        tree = git(candidate, "write-tree")
        if source.exists():
            check_source()
            # Only the previously staged patch set can be present at this point.
            git(upstream, "worktree", "remove", "--force", str(source))
        git(upstream, "worktree", "move", str(candidate), str(source))
    finally:
        if candidate.exists():
            git(upstream, "worktree", "remove", "--force", str(candidate))
    state.write_text(f"{sha}\n{tree}\n", encoding="ascii")
    print(f"Prepared {source} at {sha} with {len(patches)} patch(es)")
    return sha


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ref", default="main", help="Upstream branch, tag or full SHA")
    try:
        prepare(ROOT, parser.parse_args().ref)
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"prepare: {error}")
