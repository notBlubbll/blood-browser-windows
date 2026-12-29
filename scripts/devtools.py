"""Reproduce the local DevTools UI from Chromium's versioned frontend service."""
import concurrent.futures
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import time
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / "desktop/devtools"
CACHE = ROOT / "out/devtools-cache"
CHROME = "d5259508ce2741a8a95a777bc5322901f84ffbf2"
FRONTEND = "40da9a2f224cd64c35cc55d804891e70885339ba"
BASE = f"https://chrome-devtools-frontend.appspot.com/serve_rev/@{CHROME}/"
SOURCE = f"https://raw.githubusercontent.com/ChromeDevTools/devtools-frontend/{FRONTEND}/"
SDK = "1.0.4258.31"
SDK_URL = f"https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/{SDK}/microsoft.web.webview2.{SDK}.nupkg"
LOCK = TOOLS / "resources.json"
NOTICES = TOOLS / "notices.json"
HASH = re.compile("[a-f0-9]{64}")
BOOTSTRAP = "./entrypoints/devtools_app/devtools_app.js"
BLOOD_ENTRY = "./blood.js"
CSP = re.compile(r'content="default-src[^"]+"')
CSP_META = """content="default-src 'self' data:;
        style-src 'self' 'unsafe-inline'; object-src 'none'; script-src 'self';
        img-src 'self' data: blob:; frame-src 'self'; connect-src 'self' data:;
        worker-src 'self' blob:; base-uri 'none'; form-action 'none';" """
WEBVIEW2_FILES = ["lib/net462/Microsoft.Web.WebView2.Core.dll",
                   "lib/net462/Microsoft.Web.WebView2.WinForms.dll",
                   "runtimes/win-x64/native/WebView2Loader.dll", "LICENSE.txt", "NOTICE.txt"]


def fetch(url, dest, expected):
    dest.parent.mkdir(parents=True, exist_ok=True)
    if dest.exists() and expected:
        if hashlib.sha256(dest.read_bytes()).hexdigest() == expected:
            return expected
    for i in range(4):
        try:
            with urllib.request.urlopen(url, timeout=40) as response:
                data = response.read()
            break
        except OSError:
            if i == 3:
                raise
            time.sleep(2**i)
    digest = hashlib.sha256(data).hexdigest()
    if expected and digest != expected:
        raise ValueError(f"{url}: unexpected SHA256 {digest}")
    dest.write_bytes(data)
    return digest


def notices(update=False):
    if update:
        url = f"https://api.github.com/repos/ChromeDevTools/devtools-frontend/git/trees/{FRONTEND}?recursive=1"
        with urllib.request.urlopen(url) as response:
            tree = json.load(response)
        if tree["truncated"]:
            raise ValueError("Incomplete license listing")
        paths = {f["path"]: None for f in tree["tree"]
                 if f["path"].startswith("front_end/third_party/")
                 and Path(f["path"]).name.lower().startswith(("license", "copying", "notice"))}
    else:
        paths = json.loads(NOTICES.read_text())
        if not isinstance(paths, dict) or not paths:
            raise ValueError("Notice lock must map file paths to SHA256 hashes")
        for name, digest in paths.items():
            if not re.fullmatch(r"front_end/third_party/[\w./@-]+", name) or ".." in name:
                raise ValueError(name)
            if not isinstance(digest, str) or not HASH.fullmatch(digest):
                raise ValueError(f"Invalid notice hash for {name}")
    def load(name):
        if not re.fullmatch(r"front_end/third_party/[\w./@-]+", name) or ".." in name:
            raise ValueError(name)
        expected = paths[name]
        if not update and (not isinstance(expected, str) or not HASH.fullmatch(expected)):
            raise ValueError(f"Invalid notice hash for {name}")
        return fetch(SOURCE + name, CACHE / name, expected)
    with concurrent.futures.ThreadPoolExecutor(6) as pool:
        paths = dict(zip(paths, pool.map(load, paths)))
    if update:
        NOTICES.write_text(json.dumps(paths, indent=2, sort_keys=True) + "\n")
    return "\n\n".join(f"{SOURCE}{name}\n{(CACHE / name).read_text(encoding='utf-8')}" for name in paths)


def install(update=False):
    if update:
        with urllib.request.urlopen(SOURCE + "config/gni/devtools_grd_files.gni") as response:
            manifest = response.read().decode().split("grd_files_bundled_sources = [")[1].split("]")[0]
        hashes = dict.fromkeys(re.findall(r'"front_end/([^"]+)"', manifest))
        hashes.update({"LICENSE": None, "webview2.nupkg": None})
    else:
        hashes = json.loads(LOCK.read_text())
    special = {"LICENSE": SOURCE + "LICENSE", "webview2.nupkg": SDK_URL}

    def download(name):
        if not re.fullmatch(r"[\w./@-]+", name) or name.startswith("/") or ".." in name:
            raise ValueError(name)
        if not update and not HASH.fullmatch(hashes[name]):
            raise ValueError(f"Invalid resource hash for {name}")
        return fetch(special.get(name, BASE + name), CACHE / name, hashes[name])

    failures = []
    with concurrent.futures.ThreadPoolExecutor(10) as pool:
        jobs = {pool.submit(download, name): name for name in hashes}
        for job in concurrent.futures.as_completed(jobs):
            name = jobs[job]
            try:
                hashes[name] = job.result()
            except Exception as error:
                failures.append(name)
                print(name, error, flush=True)
    if failures:
        raise SystemExit(f"Could not verify {len(failures)} resources")
    if update:
        LOCK.parent.mkdir(parents=True, exist_ok=True)
        LOCK.write_text(json.dumps(hashes, indent=2, sort_keys=True) + "\n")
    print(f"Verified {len(hashes)} DevTools resources at {FRONTEND}")
    return hashes


def harden_entry(html, name):
    if html.count(BOOTSTRAP) != 1:
        raise ValueError(f"{name}: expected exactly one bootstrap script reference")
    matches = CSP.findall(html)
    if len(matches) != 1:
        raise ValueError(f"{name}: expected exactly one Content-Security-Policy meta tag")
    old_csp = matches[0]
    html = html.replace(BOOTSTRAP, BLOOD_ENTRY)
    html = CSP.sub(lambda _: CSP_META, html)
    if BOOTSTRAP in html or html.count(BLOOD_ENTRY) < 1:
        raise ValueError(f"{name}: bootstrap replacement failed")
    if old_csp == CSP_META or html.count(CSP_META) != 1:
        raise ValueError(f"{name}: CSP replacement failed")
    return html


def expected_files(hashes):
    files = {f"frontend/{name}" for name in hashes if name not in ("webview2.nupkg", "LICENSE")}
    files.add("frontend/blood.js")
    files.update({"blood-devtools.exe", "DevTools-LICENSE", "DevTools-THIRD-PARTY.txt"})
    for path in WEBVIEW2_FILES:
        name = Path(path).name
        files.add("WebView2-" + name if name.endswith(".txt") else name)
    return files


def build(hashes, destination):
    dest = destination.resolve()
    if dest.exists() and not dest.is_dir():
        raise ValueError(f"DevTools destination is not a directory: {dest}")
    dest.mkdir(parents=True, exist_ok=True)
    for entry in dest.iterdir():
        if entry.is_dir():
            shutil.rmtree(entry)
        else:
            entry.unlink()
    front = dest / "frontend"
    front.mkdir()
    for name in hashes:
        if name in ("webview2.nupkg", "LICENSE"):
            continue
        path = front / name
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(CACHE / name, path)
    entry = front / "devtools_app.html"
    entry.write_text(harden_entry(entry.read_text(encoding="utf-8"), entry.name), encoding="utf-8")
    shutil.copyfile(TOOLS / "blood.js", front / "blood.js")
    shutil.copyfile(CACHE / "LICENSE", dest / "DevTools-LICENSE")
    (dest / "DevTools-THIRD-PARTY.txt").write_text(notices(), encoding="utf-8")
    with zipfile.ZipFile(CACHE / "webview2.nupkg") as sdk:
        for path in WEBVIEW2_FILES:
            name = Path(path).name
            if name.endswith(".txt"):
                name = "WebView2-" + name
            (dest / name).write_bytes(sdk.read(path))
    compiler = Path(os.environ["SystemRoot"]) / "Microsoft.NET/Framework64/v4.0.30319/csc.exe"
    subprocess.run([compiler, "/nologo", "/platform:x64", "/optimize+", "/target:exe",
                    "/out:blood-devtools.exe", "/r:Microsoft.Web.WebView2.Core.dll",
                    "/r:Microsoft.Web.WebView2.WinForms.dll", "/r:System.Windows.Forms.dll",
                    "/r:System.Drawing.dll", TOOLS / "Host.cs"], cwd=dest, check=True)
    actual = {path.relative_to(dest).as_posix() for path in dest.rglob("*") if path.is_file()}
    expected = expected_files(hashes)
    if actual != expected:
        extra = sorted(actual - expected)
        missing = sorted(expected - actual)
        raise ValueError(f"Unexpected DevTools package contents: extra={extra} missing={missing}")


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("--update-lock", action="store_true")
    parser.add_argument("--build", type=Path)
    args = parser.parse_args()
    if args.build and args.build.resolve() not in (ROOT / "out/Blood Desktop/DevTools",
                                                 ROOT / "out/devtools-test/DevTools"):
        parser.error("Use an isolated DevTools output folder")
    files = install(args.update_lock)
    if args.update_lock:
        notices(True)
    if args.build:
        build(files, args.build)
