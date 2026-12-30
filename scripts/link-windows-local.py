"""Build native Windows x64 Blood Browser from Blood's emitted MSVC-targeted IR.

This is the native Windows equivalent of packaging/windows/build-x64.sh. It
compiles the NNNN-<shard>.ll IR shards and generated native C sources with
Clang, builds the Windows packaging C/assembly sources and version resource
with MinGW, and links the executable with Clang + LLD.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import threading

TARGET = "x86_64-pc-windows-msvc"
MINGW_TRIPLE = "x86_64-w64-mingw32"
LINK_TARGET = "x86_64-w64-windows-gnu"
DEFAULT_NATIVE_CFLAGS = ("-O3", "-fms-runtime-lib=dll", f"--target={TARGET}")
LINK_LIBS = (
    "-lmingw32",
    "-lgcc",
    "-lmingwex",
    "-lsynchronization",
    "-lbcrypt",
    "-lws2_32",
    "-lcrypt32",
    "-lucrt",
    "-lmsvcrt",
    "-lkernel32",
)
# Same shard discriminator as:
# sed -n 's/^\([0-9][0-9][0-9][0-9]-[^ ]*\.ll\) [0-9].*/\1/p' MANIFEST.txt
SHARD_RE = re.compile(r"^([0-9]{4}-[^ ]*\.ll) [0-9]")
# Same VERSION line as build-x64.sh's sed expression on pkg/app/main.blood.
VERSION_RE = re.compile(r'^pub const VERSION: str = "([0-9]+\.[0-9]+\.[0-9]+)"$')


class BuildFailure(Exception):
    def __init__(self, message, code=1, output=""):
        super().__init__(message)
        self.code = code
        self.output = output


def command_text(command):
    args = [str(arg) for arg in command]
    return subprocess.list2cmdline(args) if os.name == "nt" else shlex.join(args)


def combined_output(stdout, stderr):
    parts = []
    if stdout:
        parts.append(stdout if stdout.endswith("\n") else stdout + "\n")
    if stderr:
        parts.append(stderr if stderr.endswith("\n") else stderr + "\n")
    return "".join(parts)


def run_command(command, cwd, what, relay=False):
    command = [str(arg) for arg in command]
    try:
        proc = subprocess.run(
            command,
            cwd=str(cwd),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
    except OSError as error:
        raise BuildFailure(f"{what} could not start: {error} ({command_text(command)})", 1)
    if proc.returncode != 0:
        raise BuildFailure(
            f"{what} failed (exit {proc.returncode}): {command_text(command)}",
            1,
            combined_output(proc.stdout, proc.stderr),
        )
    if relay and (proc.stdout or proc.stderr):
        if proc.stdout:
            sys.stdout.write(proc.stdout)
        if proc.stderr:
            sys.stderr.write(proc.stderr)
        sys.stdout.flush()
        sys.stderr.flush()
    return proc


def capture_output(command, what):
    command = [str(arg) for arg in command]
    try:
        proc = subprocess.run(
            command,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
    except OSError as error:
        raise BuildFailure(f"{what} could not start: {error} ({command_text(command)})", 1)
    if proc.returncode != 0:
        raise BuildFailure(
            f"{what} failed (exit {proc.returncode}): {command_text(command)}",
            1,
            combined_output(proc.stdout, proc.stderr),
        )
    return proc.stdout.strip()


def resolve_executable(value, label):
    if value is None:
        raise BuildFailure(f"no {label} specified", 2)
    value = value.strip()
    if len(value) >= 2 and value[0] == value[-1] == '"':
        value = value[1:-1]
    if not value:
        raise BuildFailure(f"no {label} specified", 2)
    candidate = Path(value)
    if candidate.is_file():
        return str(candidate.resolve())
    found = shutil.which(value)
    if found:
        return found
    raise BuildFailure(f"{label} not found: {value}", 2)


def resolve_windres(explicit, gcc):
    if explicit:
        return resolve_executable(explicit, "windres")
    # Scoop's MinGW has only windres.exe, while the Linux packaging script calls
    # x86_64-w64-mingw32-windres. Prefer the triple-prefixed tool when present,
    # checking next to the selected gcc before relying on PATH.
    gcc_dir = Path(gcc).parent
    names = (f"{MINGW_TRIPLE}-windres", "windres", "llvm-windres")
    for name in names:
        for suffix in (".exe", ""):
            candidate = gcc_dir / (name + suffix)
            if candidate.is_file():
                return str(candidate)
    for name in names:
        found = shutil.which(name)
        if found:
            return found
    raise BuildFailure(
        "windres not found (tried x86_64-w64-mingw32-windres, windres, llvm-windres)",
        2,
    )


def resolve_toolchain(args):
    clang_spec = args.cc or os.environ.get("CC") or "clang"
    clang = resolve_executable(clang_spec, "clang")
    gcc_spec = args.gcc or f"{MINGW_TRIPLE}-gcc"
    gcc = resolve_executable(gcc_spec, "MinGW gcc")
    windres = resolve_windres(args.windres, gcc)

    libgcc = capture_output([gcc, "-print-libgcc-file-name"], "MinGW libgcc lookup")
    if not libgcc:
        raise BuildFailure(f"MinGW gcc returned no libgcc path: {gcc}", 1)
    libgcc_path = Path(libgcc)
    if not libgcc_path.is_file():
        raise BuildFailure(f"MinGW libgcc not found: {libgcc_path}", 1)
    gcc_dir = libgcc_path.resolve().parent

    mingw32 = capture_output(
        [gcc, "-print-file-name=libmingw32.a"], "MinGW libmingw32 lookup"
    )
    if not mingw32:
        raise BuildFailure(f"MinGW gcc returned no libmingw32 path: {gcc}", 1)
    mingw32_path = Path(mingw32)
    if not mingw32_path.is_file():
        raise BuildFailure(f"MinGW libmingw32.a not found: {mingw32_path}", 1)
    syslib = mingw32_path.resolve().parent
    return clang, gcc, windres, gcc_dir, syslib


def split_flags(text):
    """Split manifest flags like an unquoted POSIX shell word list.

    Quoted arguments with spaces are accepted too, and backslashes in Windows
    paths are kept literal. This is a superset of build-x64.sh's $cflags.
    """
    tokens = []
    current = []
    quote = None
    for ch in text:
        if quote:
            if ch == quote:
                quote = None
            else:
                current.append(ch)
        elif ch in "'\"":
            quote = ch
        elif ch.isspace():
            if current:
                tokens.append("".join(current))
                current = []
        else:
            current.append(ch)
    if quote:
        raise BuildFailure("unterminated quote in MANIFEST.txt flags", 2)
    if current:
        tokens.append("".join(current))
    return tokens


def resolve_native_source(spec, ir_dir):
    """Resolve a native-src path, tolerating spaces in the path.

    MANIFEST.txt lines are "native-src: <path> <size...>". The Linux script
    uses the first space-delimited token; on Windows a path can contain spaces,
    so prefer an existing path (longest first) before falling back to the
    first token for a clear missing-file error.
    """
    spec = spec.strip()
    if not spec:
        raise BuildFailure("empty native-src line in MANIFEST.txt", 2)
    tokens = spec.split(" ")
    candidates = [tokens[0]]
    for count in range(len(tokens) - 1, 1, -1):
        candidates.append(" ".join(tokens[:count]))
    for candidate in candidates:
        if len(candidate) >= 2 and candidate[0] == candidate[-1] == '"':
            candidate = candidate[1:-1]
        path = Path(candidate)
        if not path.is_absolute():
            path = ir_dir / path
        if path.is_file():
            return candidate, path.resolve()
    return tokens[0], None


def parse_manifest(ir_dir):
    manifest_path = ir_dir / "MANIFEST.txt"
    if not ir_dir.is_dir() or not manifest_path.is_file():
        raise BuildFailure(f"missing IR manifest: {ir_dir}", 2)
    try:
        lines = manifest_path.read_text(encoding="utf-8").splitlines()
    except (OSError, UnicodeError) as error:
        raise BuildFailure(f"cannot read IR manifest {manifest_path}: {error}", 2)
    if not any(line == f"target: {TARGET}" for line in lines):
        raise BuildFailure(f"IR target is not {TARGET}", 2)

    shard_flags = []
    for line in lines:
        if line.startswith("cflags: "):
            shard_flags.extend(split_flags(line[len("cflags: "):]))

    shards = []
    for line in lines:
        match = SHARD_RE.match(line)
        if match:
            shards.append(match.group(1))

    native_sources = []
    native_flags = list(DEFAULT_NATIVE_CFLAGS)
    for line in lines:
        if line.startswith("native-cflags: "):
            native_flags = split_flags(line[len("native-cflags: "):])
        elif line.startswith("native-src: "):
            spec = line[len("native-src: "):]
            source, resolved = resolve_native_source(spec, ir_dir)
            name = source.replace("\\", "/").rsplit("/", 1)[-1]
            if not name:
                raise BuildFailure(f"invalid native-src path: {spec}", 2)
            if resolved is None:
                raise BuildFailure(f"missing native source: {source} (from {ir_dir / 'MANIFEST.txt'})", 2)
            native_sources.append(
                {
                    "source": source,
                    "resolved": resolved,
                    "flags": tuple(native_flags),
                    "object": f"native-{name}.o",
                }
            )
    return shard_flags, shards, native_sources


def check_unique_objects(jobs):
    seen = {}
    for description, name in jobs:
        if name in seen:
            raise BuildFailure(
                f"duplicate object output name {name!r} for {seen[name]} and {description}",
                2,
            )
        seen[name] = description


def write_response_file(path, entries):
    lines = []
    for entry in entries:
        # lld's response parser accepts quoted paths; forward slashes avoid
        # backslash escape ambiguity inside quotes.
        value = str(entry).replace("\\", "/")
        lines.append('"' + value.replace('"', '\\"') + '"')
    with open(path, "w", encoding="utf-8", newline="\n") as handle:
        handle.write("\n".join(lines) + "\n")


def compile_shards(clang, shard_flags, shards, obj_dir, ir_dir, jobs):
    if not shards:
        return []
    stop = threading.Event()
    results = {}

    def compile_one(shard):
        if stop.is_set():
            return shard, None, None
        output = obj_dir / (shard + ".o")
        command = [clang, "-c", *shard_flags, shard, "-o", str(output)]
        try:
            proc = run_command(command, ir_dir, f"compile {shard}")
        except BuildFailure as error:
            stop.set()
            return shard, None, error
        return shard, proc, None

    first_error = None
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        futures = [pool.submit(compile_one, shard) for shard in shards]
        for future in as_completed(futures):
            shard, proc, error = future.result()
            if error is not None:
                if first_error is None:
                    first_error = error
                stop.set()
                continue
            if proc is not None:
                results[shard] = proc
    if first_error is not None:
        raise first_error
    for shard in shards:
        proc = results.get(shard)
        if proc is None:
            raise BuildFailure(f"shard was not compiled: {shard}", 1)
        if proc.stdout:
            sys.stdout.write(proc.stdout)
        if proc.stderr:
            sys.stderr.write(proc.stderr)
    return [obj_dir / (shard + ".o") for shard in shards]


def build(args):
    src_dir = Path(args.src).resolve()
    ir_dir = Path(args.ir).resolve()
    out_path = Path(args.out).resolve()
    if not src_dir.is_dir():
        raise BuildFailure(f"missing source tree: {src_dir}", 2)
    if out_path.exists() and out_path.is_dir():
        raise BuildFailure(f"output path is a directory: {out_path}", 2)

    shard_flags, shards, native_sources = parse_manifest(ir_dir)

    blood0_res = ir_dir / "blood0.res"
    if not blood0_res.is_file():
        raise BuildFailure(f"missing IR resource: {blood0_res}", 2)
    for shard in shards:
        shard_path = ir_dir / shard
        if not shard_path.is_file():
            raise BuildFailure(f"missing IR shard: {shard_path}", 2)

    windows_dir = src_dir / "packaging" / "windows"
    stack_probe = windows_dir / "stack-probe.S"
    roots_c = windows_dir / "roots.c"
    cdp_process = windows_dir / "cdp_process.c"
    cdp_socket = windows_dir / "cdp_socket.c"
    fltused_c = windows_dir / "fltused.c"
    version_rc = windows_dir / "version.rc"
    main_blood = src_dir / "pkg" / "app" / "main.blood"
    for path in (stack_probe, roots_c, cdp_process, cdp_socket, fltused_c, version_rc, main_blood):
        if not path.is_file():
            raise BuildFailure(f"missing source file: {path}", 2)

    try:
        main_text = main_blood.read_text(encoding="utf-8")
    except (OSError, UnicodeError) as error:
        raise BuildFailure(f"cannot read {main_blood}: {error}", 2)
    version = None
    for line in main_text.splitlines():
        match = VERSION_RE.match(line)
        if match:
            version = match.group(1)
            break
    if version is None:
        raise BuildFailure(f"no VERSION in {main_blood}", 2)
    major, minor, patch = version.split(".")

    clang, gcc, windres, gcc_dir, syslib = resolve_toolchain(args)

    static_jobs = [
        ("stack-probe.S", "stack-probe.o", [gcc, "-c", str(stack_probe)]),
        ("roots.c", "roots.o", [gcc, "-O2", "-c", str(roots_c)]),
        ("cdp_process.c", "cdp_process.o", [gcc, "-O2", "-Wall", "-c", str(cdp_process)]),
        ("cdp_socket.c", "cdp_socket.o", [gcc, "-O2", "-Wall", "-c", str(cdp_socket)]),
        ("fltused.c", "fltused.o", [gcc, "-c", str(fltused_c)]),
    ]
    all_objects = [(f"shard {shard}", shard + ".o") for shard in shards]
    all_objects += [
        (f"native source {item['resolved']}", item["object"]) for item in native_sources
    ]
    all_objects += [(source, name) for source, name, _ in static_jobs]
    all_objects.append(("version.rc", "version.res"))
    check_unique_objects(all_objects)

    keep_objects = False
    if args.obj_dir:
        obj_dir = Path(args.obj_dir).resolve()
        if obj_dir.exists() and not obj_dir.is_dir():
            raise BuildFailure(f"object output is not a directory: {obj_dir}", 2)
        obj_dir.mkdir(parents=True, exist_ok=True)
        keep_objects = True
    else:
        temp_parent = os.environ.get("TMPDIR") or None
        obj_dir = Path(tempfile.mkdtemp(prefix="blood-win-obj-", dir=temp_parent))
        keep_objects = args.keep_objects

    temp_output = None
    try:
        print(f"compiling {len(shards)} IR shard(s) with {args.jobs} job(s)", flush=True)
        shard_objects = compile_shards(clang, shard_flags, shards, obj_dir, ir_dir, args.jobs)

        native_objects = []
        for item in native_sources:
            output = obj_dir / item["object"]
            command = [clang, "-c", *item["flags"], item["source"], "-o", str(output)]
            proc = run_command(command, ir_dir, f"compile native source {item['source']}", relay=True)
            native_objects.append(output)

        static_objects = []
        for source_name, object_name, command in static_jobs:
            output = obj_dir / object_name
            run_command([*command, "-o", str(output)], ir_dir, f"compile {source_name}")
            static_objects.append(output)

        version_res = obj_dir / "version.res"
        run_command(
            [
                windres,
                f"-DMAJOR={major}",
                f"-DMINOR={minor}",
                f"-DPATCH={patch}",
                "-O",
                "res",
                str(version_rc),
                str(version_res),
            ],
            ir_dir,
            "compile version.rc",
        )

        objects = sorted(
            shard_objects + native_objects + static_objects,
            key=lambda path: path.name,
        )
        for path in objects + [version_res]:
            if not path.is_file() or path.stat().st_size == 0:
                raise BuildFailure(f"missing compiler output: {path}", 1)

        objects_rsp = obj_dir / "objects.rsp"
        write_response_file(objects_rsp, objects)

        # Native C compiled for the MSVC target with -fms-runtime-lib=dll emits
        # /DEFAULTLIB:oldnames.lib in its .drectve section. ld.lld's MinGW
        # driver searches for liboldnames.a; MinGW-w64 (including the Scoop
        # build) ships libmoldname.a instead, which is an empty placeholder.
        # Supply the same empty archive in the private object directory when
        # the installed MinGW has no liboldnames.a.
        extra_link_args = []
        oldnames_present = any((directory / "liboldnames.a").is_file() for directory in (gcc_dir, syslib))
        if not oldnames_present:
            compat_oldnames = obj_dir / "liboldnames.a"
            if not compat_oldnames.exists():
                compat_oldnames.write_bytes(b"!<arch>\n")
            extra_link_args.append(f"-L{obj_dir}")

        out_path.parent.mkdir(parents=True, exist_ok=True)
        fd, temp_name = tempfile.mkstemp(
            prefix=f".{out_path.stem}.", suffix=".exe", dir=str(out_path.parent)
        )
        os.close(fd)
        temp_output = Path(temp_name)
        temp_output.unlink()

        link_command = [
            clang,
            f"--target={LINK_TARGET}",
            "-fuse-ld=lld",
            "-O3",
            "-Wl,--stack,8388608",
            "-Wl,-Xlink=-force:multipleres",
            "-static",
            "-o",
            str(temp_output),
            f"@{objects_rsp}",
            str(version_res),
            str(blood0_res),
            f"-L{gcc_dir}",
            f"-L{syslib}",
            *extra_link_args,
            *LINK_LIBS,
        ]
        print(
            f"linking {out_path.name} ({len(objects)} object(s), response file {objects_rsp})",
            flush=True,
        )
        run_command(link_command, ir_dir, "link", relay=True)
        if not temp_output.is_file() or temp_output.stat().st_size == 0:
            raise BuildFailure(f"linker produced no output: {out_path}", 1)
        os.replace(temp_output, out_path)
        temp_output = None
        print(f"built {out_path} ({out_path.stat().st_size} bytes)", flush=True)
    finally:
        if temp_output is not None:
            try:
                temp_output.unlink()
            except OSError:
                pass
        if not keep_objects:
            shutil.rmtree(obj_dir, ignore_errors=True)
        else:
            print(f"objects kept in {obj_dir}", flush=True)
    return out_path


def positive_int(value):
    try:
        parsed = int(value)
    except ValueError:
        raise argparse.ArgumentTypeError(f"expected a positive integer, got {value!r}")
    if parsed < 1:
        raise argparse.ArgumentTypeError(f"expected a positive integer, got {value!r}")
    return parsed


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Build Blood Browser for Windows x64 from emitted MSVC-targeted IR."
    )
    parser.add_argument("--src", required=True, help="Blood source tree (contains packaging/windows and pkg/app/main.blood)")
    parser.add_argument("--ir", required=True, help="Emitted MSVC-targeted IR directory (contains MANIFEST.txt)")
    parser.add_argument("--out", required=True, help="Output .exe path")
    parser.add_argument("--jobs", type=positive_int, default=None, help="Maximum parallel compile jobs (default: JOBS env or 8)")
    parser.add_argument("--obj-dir", help="Keep object files and the link response file in this separate directory")
    parser.add_argument("--keep-objects", action="store_true", help="Keep the temporary object directory when --obj-dir is not given")
    parser.add_argument("--cc", help="Clang executable (default: CC env or clang)")
    parser.add_argument("--gcc", help=f"MinGW gcc executable (default: {MINGW_TRIPLE}-gcc)")
    parser.add_argument("--windres", help="windres executable (default: x86_64-w64-mingw32-windres, then windres)")
    args = parser.parse_args(argv)
    if args.jobs is None:
        try:
            args.jobs = positive_int(os.environ.get("JOBS", "8"))
        except argparse.ArgumentTypeError as error:
            parser.error(f"JOBS: {error}")
    try:
        build(args)
    except BuildFailure as error:
        if error.output:
            sys.stderr.write(error.output)
            if not error.output.endswith("\n"):
                sys.stderr.write("\n")
        sys.stderr.write(f"link-windows-local: {error}\n")
        return error.code
    except OSError as error:
        sys.stderr.write(f"link-windows-local: {error}\n")
        return 1
    except KeyboardInterrupt:
        sys.stderr.write("link-windows-local: interrupted\n")
        return 130
    return 0


if __name__ == "__main__":
    sys.exit(main())
