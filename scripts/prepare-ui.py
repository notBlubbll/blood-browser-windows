"""Prepare an isolated, generated Blood UI app with app-local pkg/ui patches.

The pinned Blood UI v0.0.21 packages stay mounted, untouched, in
desktop/ui/.blood/pkgs. This script copies them under the ignored work/ui-build
directory, creates a local Git repository, applies scripts/ui-patches/*.patch
inside pkg/ui only, and lets Blood generate the local frozen package.lock for a
copy of desktop/ui. Nothing under desktop/ui except the final blood-ui.exe is
built or modified by the build script.
"""
import argparse
from datetime import datetime, timezone
from pathlib import Path
import hashlib
import os
import re
import shutil
import stat
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
UI_DIR = ROOT / "desktop" / "ui"
PINNED_LOCK = UI_DIR / "package.lock"
PINNED_PKGS = UI_DIR / ".blood" / "pkgs"
DEFAULT_PATCHES = ROOT / "scripts" / "ui-patches"
WORK_ROOT = ROOT / "work"
WORK_DIR = WORK_ROOT / "ui-build"
SENTINEL_NAME = ".blood-ui-build-generated"
SENTINEL_TEXT = (
    "blood-browser-windows generated Blood UI build directory\n"
    "Created by scripts/prepare-ui.py; safe to regenerate.\n"
)
PATCH_ALLOWED_PATHS = {"win/d3d12_win.c"}

PINNED_COMMIT = "37743b769c9addf5c6ed0357caede6d6e8979992"
PINNED_UI_REF = "refs/tags/v0.0.21"
PINNED_PACKAGES = {
    "abi": ("pkg/abi", "822d120dcbceec703ec52f949cf866719ab88d403ab1f4047490e943cce72209"),
    "ui": ("pkg/ui", "96a58ec2fc01365c7fe0c7a4bc1cd568c806d6e071a1ae2245d0eb0c44297d7d"),
    "ui.authority": ("pkg/ui/authority", "becf2daec2b004e53ab3c192eceb6ccd186e99515ea31cfb2519bf11d78dea8c"),
    "ui.doc": ("pkg/ui/doc", "5b604f3d15ee54015269489d8801e4f8a4d5d52bfffbf588373f41a3d2a0d48a"),
    "ui.handoff": ("pkg/ui/handoff", "587d1706c34fe18da6a54e8c5f68017e59aaa67fbb9d8fd216711550058095f8"),
    "ui.render_plan": ("pkg/ui/render_plan", "61eddfb718b6327c77a9db731d4fb9791fc780d2bcb02c398fdd46bc77cf3791"),
    "ui.tokens": ("pkg/ui/tokens", "f9594aa856c9db604b86ab43435422ca80109320fb6ef6738a1931805bd95277"),
}


def remove_tree(path):
    if not path.exists():
        return

    def make_writable_and_retry(function, name, error):
        os.chmod(name, stat.S_IWRITE)
        function(name)

    shutil.rmtree(path, onerror=make_writable_and_retry)


def is_link(path):
    """True for a symlink or Windows junction/reparse point, without following it."""
    try:
        info = os.lstat(path)
    except FileNotFoundError:
        return False
    if stat.S_ISLNK(info.st_mode):
        return True
    attributes = getattr(info, "st_file_attributes", 0)
    if attributes & getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0):
        return True
    return hasattr(os.path, "isjunction") and os.path.isjunction(path)


def ensure_no_links(tree):
    for current, directories, files in os.walk(tree, topdown=True, followlinks=False):
        for name in directories + files:
            entry = Path(current) / name
            if is_link(entry):
                raise ValueError(f"Refusing to follow link inside generated output: {entry}")


def unique_backup_path():
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    base = WORK_ROOT / f"ui-build.preserved-{stamp}"
    candidate = base
    index = 2
    while candidate.exists() or is_link(candidate):
        candidate = base.with_name(f"{base.name}-{index}")
        index += 1
    if not candidate.parent.resolve() == WORK_ROOT.resolve():
        raise ValueError(f"Unexpected backup path: {candidate}")
    return candidate


def reset_generated_output():
    """Create literal work/ui-build, never deleting an unmarked directory.

    Deletion is limited to work/ui-build containing the exact generated sentinel
    and no links. An unmarked preexisting directory is preserved intact by
    renaming it to a unique ignored backup under work/.
    """
    if is_link(WORK_ROOT):
        raise ValueError(f"Refusing symlink or junction at {WORK_ROOT}")
    if WORK_ROOT.exists() and not WORK_ROOT.is_dir():
        raise ValueError(f"Expected a directory at {WORK_ROOT}")
    WORK_ROOT.mkdir(exist_ok=True)
    if WORK_ROOT.resolve() != (ROOT / "work").resolve():
        raise ValueError(f"Unexpected work directory: {WORK_ROOT}")
    if is_link(WORK_DIR):
        raise ValueError(f"Refusing symlink or junction at {WORK_DIR}")
    if WORK_DIR.exists():
        if not WORK_DIR.is_dir():
            raise ValueError(f"Expected a directory at {WORK_DIR}; refusing to touch it")
        sentinel = WORK_DIR / SENTINEL_NAME
        if is_link(sentinel):
            raise ValueError(f"Refusing link at generated sentinel {sentinel}")
        marked = sentinel.is_file() and sentinel.read_text(encoding="utf-8") == SENTINEL_TEXT
        if marked:
            ensure_no_links(WORK_DIR)
            print(f"ui: regenerating marked generated directory {WORK_DIR}", flush=True)
            remove_tree(WORK_DIR)
        else:
            backup = unique_backup_path()
            print(
                f"ui: refusing to delete unmarked {WORK_DIR}; preserving it at {backup}",
                flush=True,
            )
            os.rename(WORK_DIR, backup)
    WORK_DIR.mkdir()
    (WORK_DIR / SENTINEL_NAME).write_text(SENTINEL_TEXT, encoding="utf-8")
    if not WORK_DIR.resolve().is_relative_to(ROOT) or not (WORK_DIR / SENTINEL_NAME).is_file():
        raise ValueError(f"Failed to create generated directory {WORK_DIR}")


def parse_lock(path):
    text = path.read_text(encoding="utf-8")
    deps = {}
    for body in re.findall(r"LockedDep\s*\{(.*?)\}", text, re.S):
        fields = {}
        for key in ("name", "url", "version", "ref", "commit", "hash", "path"):
            match = re.search(rf'\b{key}:\s*"([^"]*)"', body)
            if match:
                fields[key] = match.group(1)
        name = fields.get("name")
        if not name or name in deps:
            raise ValueError(f"Malformed or duplicate dependency in {path}")
        deps[name] = fields
    return deps


def validate_pinned_lock():
    deps = parse_lock(PINNED_LOCK)
    if set(deps) != set(PINNED_PACKAGES):
        raise ValueError(
            f"{PINNED_LOCK} does not pin the expected 7 Blood UI v0.0.21 packages"
        )
    for name, (path, digest) in PINNED_PACKAGES.items():
        dep = deps[name]
        if dep.get("path") != path:
            raise ValueError(f"Unexpected path for {name}: {dep.get('path')!r}")
        if dep.get("hash") != f"blake3:{digest}":
            raise ValueError(f"Unexpected pinned hash for {name}: {dep.get('hash')!r}")
        if dep.get("url") != "https://github.com/anomalyco/blood.git":
            raise ValueError(f"Unexpected pinned URL for {name}: {dep.get('url')!r}")
        if dep.get("commit") != PINNED_COMMIT:
            raise ValueError(f"Unexpected pinned commit for {name}: {dep.get('commit')!r}")
    if deps["ui"].get("ref") != PINNED_UI_REF:
        raise ValueError("Blood UI is not pinned to refs/tags/v0.0.21")
    return deps


def snapshot_vendor():
    """Hash package.lock and every mounted pinned package file."""
    state = {}

    def add(path):
        rel = path.relative_to(UI_DIR).as_posix()
        state[rel] = hashlib.sha256(path.read_bytes()).hexdigest()

    add(PINNED_LOCK)
    if not PINNED_PKGS.is_dir():
        raise ValueError(
            f"Missing mounted vendor packages at {PINNED_PKGS}; run blood pkg fetch in desktop/ui first"
        )
    for path in sorted(PINNED_PKGS.rglob("*")):
        if path.is_file():
            add(path)
        elif path.is_symlink():
            raise ValueError(f"Unexpected symlink in mounted vendor: {path}")
    return state


def git(cwd, *args, env=None, check=True):
    command = [
        "git",
        "-c", "core.autocrlf=false",
        "-c", "core.safecrlf=false",
        "-c", "commit.gpgsign=false",
        *args,
    ]
    result = subprocess.run(
        command, cwd=str(cwd), env=env, capture_output=True, text=True, encoding="utf-8", errors="replace"
    )
    if check and result.returncode:
        raise ValueError(
            f"git {' '.join(args)} failed in {cwd} (exit {result.returncode}): "
            f"{(result.stdout + result.stderr).strip()}"
        )
    return result.stdout.strip()


def git_commit_env():
    env = os.environ.copy()
    env.update({
        "GIT_AUTHOR_NAME": "Blood UI Build",
        "GIT_AUTHOR_EMAIL": "blood-ui-build@localhost",
        "GIT_AUTHOR_DATE": "2000-01-01T00:00:00Z",
        "GIT_COMMITTER_NAME": "Blood UI Build",
        "GIT_COMMITTER_EMAIL": "blood-ui-build@localhost",
        "GIT_COMMITTER_DATE": "2000-01-01T00:00:00Z",
        "GIT_TERMINAL_PROMPT": "0",
    })
    return env


def validate_patch(path):
    data = path.read_bytes()
    if not data.strip():
        raise ValueError(f"{path.name}: empty patch")
    if b"\0" in data:
        raise ValueError(f"{path.name}: binary patch is not allowed")
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError as error:
        raise ValueError(f"{path.name}: patch is not UTF-8: {error}") from error
    if "GIT binary patch" in text:
        raise ValueError(f"{path.name}: binary patch is not allowed")
    diff_paths = []
    saw_hunk = False
    for number, line in enumerate(text.splitlines(), 1):
        if line.startswith("diff --git "):
            parts = line.split()
            if len(parts) != 4:
                raise ValueError(f"{path.name}:{number}: malformed diff --git line")
            old, new = parts[2], parts[3]
            if not old.startswith("a/") or not new.startswith("b/"):
                raise ValueError(f"{path.name}:{number}: patch paths must use a/ and b/")
            old, new = old[2:], new[2:]
            if old != new:
                raise ValueError(f"{path.name}:{number}: renames are not allowed")
            if old not in PATCH_ALLOWED_PATHS:
                raise ValueError(
                    f"{path.name}:{number}: patch touches {old!r}; "
                    f"allowed scope is {sorted(PATCH_ALLOWED_PATHS)}"
                )
            diff_paths.append(old)
        elif line.startswith(("rename from ", "rename to ", "copy from ", "copy to ",
                               "new file mode ", "deleted file mode ")):
            raise ValueError(f"{path.name}:{number}: only in-place edits are allowed")
        elif line.startswith("--- ") or line.startswith("+++ "):
            raw = line[4:].split("\t", 1)[0].strip()
            if raw == "/dev/null":
                raise ValueError(f"{path.name}:{number}: file creation/deletion is not allowed")
            prefix = "a/" if line.startswith("--- ") else "b/"
            if not raw.startswith(prefix):
                raise ValueError(f"{path.name}:{number}: malformed patch path {raw!r}")
            target = raw[len(prefix):]
            if target not in PATCH_ALLOWED_PATHS:
                raise ValueError(
                    f"{path.name}:{number}: patch touches {target!r}; "
                    f"allowed scope is {sorted(PATCH_ALLOWED_PATHS)}"
                )
        elif line.startswith("@@ "):
            saw_hunk = True
    if not diff_paths:
        raise ValueError(f"{path.name}: no diff --git header found")
    if not saw_hunk:
        raise ValueError(f"{path.name}: no hunk found")


def blood_env(cache_dir):
    env = os.environ.copy()
    env["BLOOD_PKG_ALLOW_LOCAL"] = "1"
    env["BLOOD_PKG_CACHE"] = str(cache_dir)
    env["GIT_TERMINAL_PROMPT"] = "0"
    return env


def run_blood(blood, cwd, env, *args):
    result = subprocess.run(
        [str(blood), *args], cwd=str(cwd), env=env, capture_output=True, text=True,
        encoding="utf-8", errors="replace"
    )
    output = (result.stdout + result.stderr).strip()
    if output:
        print(output)
    if result.returncode:
        raise ValueError(f"blood {' '.join(args)} failed in {cwd} (exit {result.returncode})")
    return result.stdout


def write_manifest(source_repo, app_dir, rev):
    text = (UI_DIR / "package.blood").read_text(encoding="utf-8")
    pattern = re.compile(r'(Dep\s*\{\s*name:\s*"ui"\s*,\s*source:\s*)\.Blood\b')
    matches = pattern.findall(text)
    if len(matches) != 1:
        raise ValueError(
            f"Expected exactly one local ui dependency in {UI_DIR / 'package.blood'}, found {len(matches)}"
        )
    uri = source_repo.resolve().as_uri()
    text = pattern.sub(lambda m: m.group(1) + f'.Git {{ url: "{uri}", rev: "{rev}", path: "pkg/ui" }}', text, count=1)
    if ".Git {" not in text or uri not in text or rev not in text:
        raise ValueError("Failed to write generated package.blood")
    (app_dir / "package.blood").write_bytes(text.encode("utf-8"))


def copy_pinned_packages(source_repo):
    for name, (path, digest) in PINNED_PACKAGES.items():
        package = PINNED_PKGS / digest
        if not package.is_dir():
            raise ValueError(f"Missing pinned package {name} at {package}")
        destination = source_repo / path
        destination.parent.mkdir(parents=True, exist_ok=True)
        if destination.exists():
            raise ValueError(f"Unexpected existing path while copying {name}: {destination}")
        shutil.copytree(package, destination)


def copy_app(app_dir):
    shutil.copytree(
        UI_DIR,
        app_dir,
        ignore=shutil.ignore_patterns(".blood", "lib", "*.exe", "__pycache__", "*.pyc"),
    )


def validate_generated_lock(lock_path, uri, rev, patched=False):
    deps = parse_lock(lock_path)
    if set(deps) != set(PINNED_PACKAGES):
        raise ValueError("Generated lock does not contain the 7 pinned packages")
    for name, (path, pinned_hash) in PINNED_PACKAGES.items():
        dep = deps[name]
        if dep.get("path") != path:
            raise ValueError(f"Generated lock path mismatch for {name}")
        if dep.get("url") != uri:
            raise ValueError(f"Generated lock URL mismatch for {name}: {dep.get('url')!r}")
        if dep.get("commit") != rev:
            raise ValueError(f"Generated lock commit mismatch for {name}: {dep.get('commit')!r}")
        if not patched and dep.get("hash") != f"blake3:{pinned_hash}":
            raise ValueError(f"Pinned source hash mismatch for {name}: {dep.get('hash')!r}")
    if patched:
        for name, (_, pinned_hash) in PINNED_PACKAGES.items():
            if name == "ui":
                if deps[name].get("hash") == f"blake3:{pinned_hash}":
                    raise ValueError("Patch did not change the pkg/ui content hash")
            elif deps[name].get("hash") != f"blake3:{pinned_hash}":
                raise ValueError(
                    f"Unpatched package {name} changed hash: {deps[name].get('hash')!r}"
                )
    return deps


def prepare(blood, patches_dir):
    pinned = validate_pinned_lock()
    if not patches_dir.is_dir():
        raise ValueError(f"Patch directory not found: {patches_dir}")
    patches = sorted(patches_dir.glob("*.patch"))
    if not patches:
        raise ValueError(f"No *.patch files found in {patches_dir}")
    for patch in patches:
        validate_patch(patch)

    vendor_before = snapshot_vendor()

    reset_generated_output()
    source_repo = WORK_DIR / "source"
    app_dir = WORK_DIR / "app"
    cache_dir = WORK_DIR / "cache"
    pinned_cache = WORK_DIR / "cache-pinned"
    source_repo.mkdir()

    # Copy all 7 pinned packages, unchanged, into a local generated Git repo.
    for name in ("abi", "ui", "ui.authority", "ui.doc", "ui.handoff", "ui.render_plan", "ui.tokens"):
        path, digest = PINNED_PACKAGES[name]
        destination = source_repo / path
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copytree(PINNED_PKGS / digest, destination)
    (source_repo / "workspace.blood").write_bytes(b'Workspace { members: ["pkg/**"] }\n')
    git(source_repo, "init", "-q", "-b", "main")
    git(source_repo, "config", "core.autocrlf", "false")
    git(source_repo, "config", "core.safecrlf", "false")
    git(source_repo, "config", "core.filemode", "false")
    git(source_repo, "add", "--all")
    git(source_repo, "commit", "-q", "-m", "Pinned Blood UI v0.0.21 source", env=git_commit_env())
    pinned_rev = git(source_repo, "rev-parse", "HEAD")

    # Let Blood hash the copied pinned sources and prove they match package.lock.
    copy_app(app_dir)
    write_manifest(source_repo, app_dir, pinned_rev)
    env = blood_env(pinned_cache)
    run_blood(blood, app_dir, env, "pkg", "lock")
    validate_generated_lock(app_dir / "package.lock", source_repo.resolve().as_uri(), pinned_rev, patched=False)
    print(f"ui: pinned hashes verified for {len(PINNED_PACKAGES)} packages", flush=True)

    # Apply only the app-local ui patches, inside pkg/ui, and verify the scope.
    for patch in patches:
        print(f"Applying {patch.name}", flush=True)
        result = subprocess.run(
            [
                "git", "-c", "core.autocrlf=false", "-c", "core.safecrlf=false",
                "apply", "--check", "--whitespace=nowarn", "--directory=pkg/ui", str(patch),
            ],
            cwd=str(source_repo), capture_output=True, text=True, encoding="utf-8", errors="replace"
        )
        if result.returncode:
            raise ValueError(
                f"{patch.name} does not apply: {(result.stdout + result.stderr).strip()}"
            )
        result = subprocess.run(
            [
                "git", "-c", "core.autocrlf=false", "-c", "core.safecrlf=false",
                "apply", "--whitespace=nowarn", "--directory=pkg/ui", str(patch),
            ],
            cwd=str(source_repo), capture_output=True, text=True, encoding="utf-8", errors="replace"
        )
        if result.returncode:
            raise ValueError(
                f"{patch.name} failed to apply: {(result.stdout + result.stderr).strip()}"
            )
    changed = git(source_repo, "diff", "--name-only").splitlines()
    expected_changed = [f"pkg/ui/{path}" for path in sorted(PATCH_ALLOWED_PATHS)]
    if sorted(changed) != expected_changed:
        raise ValueError(
            f"Patch scope check failed: changed {changed}, expected {expected_changed}"
        )
    untracked = git(source_repo, "ls-files", "--others", "--exclude-standard")
    if untracked:
        raise ValueError(f"Patch created unexpected untracked files: {untracked}")
    git(source_repo, "add", "--all")
    git(source_repo, "commit", "-q", "-m", "Apply app-local Blood UI patches", env=git_commit_env())
    patched_rev = git(source_repo, "rev-parse", "HEAD")
    if patched_rev == pinned_rev:
        raise ValueError("Patches did not change the generated source revision")

    # Fresh generated lock and cache for the patched local Git source.
    write_manifest(source_repo, app_dir, patched_rev)
    (app_dir / "package.lock").unlink()
    remove_tree(app_dir / ".blood")
    env = blood_env(cache_dir)
    run_blood(blood, app_dir, env, "pkg", "lock")
    uri = source_repo.resolve().as_uri()
    deps = validate_generated_lock(app_dir / "package.lock", uri, patched_rev, patched=True)
    ui_hash = deps["ui"]["hash"].split(":", 1)[1]
    built = app_dir / ".blood" / "pkgs" / ui_hash / "win" / "d3d12_win.c"
    if not built.is_file() or built.read_bytes() != (source_repo / "pkg" / "ui" / "win" / "d3d12_win.c").read_bytes():
        raise ValueError("Blood did not mount the patched pkg/ui source")

    vendor_after = snapshot_vendor()
    if vendor_after != vendor_before:
        raise ValueError("Mounted vendor or desktop/ui/package.lock changed during preparation")

    print(f"ui: local source {patched_rev}", flush=True)
    print(f"ui: patched pkg/ui {deps['ui']['hash']}", flush=True)
    print(f"ui: generated app {app_dir}", flush=True)
    print(f"ui: generated cache {cache_dir}", flush=True)
    return app_dir


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--blood", default=None, help="Blood executable")
    parser.add_argument("--patches", default=str(DEFAULT_PATCHES), help="Directory of *.patch files")
    args = parser.parse_args()
    blood = args.blood or shutil.which("blood") or str(Path.home() / ".blood" / "bin" / "blood.exe")
    try:
        prepare(blood, Path(args.patches).resolve())
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        sys.exit(f"prepare-ui: {error}")


if __name__ == "__main__":
    main()
