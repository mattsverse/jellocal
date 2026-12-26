#!/usr/bin/env python3
"""Times builds: bench/builds.py rust|blood SOURCE TARGET [--clean] [--runs N]

`--clean` starts from nothing but the toolchain (its prebuilt standard library stays, for both) and
the downloaded packages. Without it, an earlier build is reused and one line of a view changes before
each run, as in everyday work. Compiler caches (sccache, mbx, Blood's object cache) are off or start
empty. Prints wall and CPU seconds, and the biggest process' memory.
"""
import argparse, json, os, pathlib, platform, shutil, statistics, subprocess, sys, time

ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
ap.add_argument("kind", choices=["rust", "blood"])
ap.add_argument("source", type=pathlib.Path)
ap.add_argument("target", type=pathlib.Path, help="where builds go, in a folder of their own (jellocal-KIND)")
ap.add_argument("--clean", action="store_true")
ap.add_argument("--dev", action="store_true", help="unoptimized, as while working on it")
ap.add_argument("--runs", type=int, default=3)
a = ap.parse_args()
# --clean empties it, and TARGET may have other things in it.
a.target = a.target / f"jellocal-{a.kind}"
env = {k: v for k, v in os.environ.items() if k == "CARGO_HOME" or not k.startswith(("RUSTC_W", "CARGO_"))}
UNIT = 1024 if platform.system() == "Linux" else 1  # of ru_maxrss, in bytes
if a.kind == "rust":
    view, line = a.source / "src/ui.rs", '"Your account has no libraries'
    cmd = ["cargo", "build", "--locked", "--offline"] + ([] if a.dev else ["--release"])
    env["CARGO_TARGET_DIR"] = str(a.target)
else:
    view, line = a.source / "app/view.blood", '"Your account has no libraries'
    cmd = ["blood", "--db", str(a.target / "db"), "build", "jellocal.main", "-o", str(a.target / "jellocal")] + (["--dev"] if a.dev else [])
    env["BLOOD_OBJ_CACHE"] = "0"
text = view.read_text()
if line not in text:
    sys.exit(f"{view} has no line to change")


def build():
    start = time.perf_counter()
    with subprocess.Popen(cmd, cwd=a.source, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True) as p:
        said = p.stdout.read()
        _, status, used = os.wait4(p.pid, 0)  # this build's own: RUSAGE_CHILDREN keeps the highest peak of all so far
        p.returncode = os.waitstatus_to_exitcode(status)
    wall = time.perf_counter() - start
    if p.returncode:
        sys.exit(said[-3000:])
    return {"wall_s": wall, "cpu_s": used.ru_utime + used.ru_stime, "peak_mb": used.ru_maxrss * UNIT / 2**20}


runs = []
try:
    if a.clean:
        for _ in range(a.runs):
            shutil.rmtree(a.target, ignore_errors=True)
            a.target.mkdir(parents=True)
            runs.append(build())
    else:
        a.target.mkdir(parents=True, exist_ok=True)
        build()
        for n in range(a.runs):
            view.write_text(text.replace(line, f'"{"." * (n + 1)}Your account has no libraries'))
            runs.append(build())
finally:
    view.write_text(text)
print(json.dumps({"kind": a.kind, "clean": a.clean, "dev": a.dev, "runs": a.runs,
                  **{k: round(statistics.median(r[k] for r in runs), 2) for k in runs[0]}}))
