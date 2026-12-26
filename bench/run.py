#!/usr/bin/env python3
"""Measures builds of the app side by side: launch, memory, CPU.

    bench/run.py --out results.json --runs 5 rust=path/to/jellocal blood=path/to/other

Builds take turns within every round (A B, then B A), so heat and background load fall on each
alike. Needs bench/mock_server.py running. Each build must have the scenes of src/bench.rs.
Per scene: ms from exec to its `ready` line, then CPU and memory over a window after settling.
"""
import argparse, ctypes, json, os, pathlib, platform, queue, shutil, signal, statistics, subprocess, sys, tempfile, threading, time

HERE = pathlib.Path(__file__).parent
MAC = platform.system() == "Darwin"
WINDOWS = platform.system() == "Windows"
# scene: (seconds to settle after `ready`, seconds measured; None: until it says `scrolled`)
SCENES = {"home": (1.0, 3.0), "library": (1.0, 3.0), "detail": (1.0, 2.0), "scroll": (0.0, None), "play": (3.5, 4.0)}

if MAC:
    libproc = ctypes.CDLL("/usr/lib/libproc.dylib")
    FIELDS = ("uuid0 uuid1 user system pkg_idle interrupt pageins wired resident footprint start exit cuser csystem cpkg_idle "
              "cinterrupt cpageins celapsed diskread diskwrite q0 q1 q2 q3 q4 q5 q6 billed serviced logical_writes "
              "max_footprint instructions cycles billed_energy serviced_energy interval_max runnable").split()

    class Timebase(ctypes.Structure):
        _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]
    tb = Timebase()
    ctypes.CDLL(None).mach_timebase_info(ctypes.byref(tb))

    def sample(pid):
        buf = (ctypes.c_uint64 * 64)()
        if libproc.proc_pid_rusage(pid, 4, ctypes.byref(buf)):
            raise ProcessLookupError(pid)
        r = dict(zip(FIELDS, buf))
        return {"at": time.perf_counter(), "cpu": (r["user"] + r["system"]) * tb.numer / tb.denom / 1e9,
                "mem": r["footprint"] / 2**20, "peak": r["max_footprint"] / 2**20, "rss": r["resident"] / 2**20,
                "instructions": r["instructions"]}
elif WINDOWS:
    from ctypes import wintypes

    class Memory(ctypes.Structure):  # PROCESS_MEMORY_COUNTERS_EX
        _fields_ = [("cb", wintypes.DWORD), ("faults", wintypes.DWORD)] + [
            (n, ctypes.c_size_t) for n in ("peak_rss", "rss", "q0", "q1", "q2", "q3", "pagefile", "peak_pagefile", "private")]
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel.GetProcessTimes.argtypes = [wintypes.HANDLE] + [ctypes.POINTER(wintypes.FILETIME)] * 4
    kernel.K32GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.POINTER(Memory), wintypes.DWORD]

    def sample(pid):
        handle = kernel.OpenProcess(0x1000 | 0x10, False, pid)  # query, read memory
        if not handle:
            raise ProcessLookupError(pid)
        try:
            made, gone, system, user = (wintypes.FILETIME() for _ in range(4))
            m = Memory(cb=ctypes.sizeof(Memory))
            if not kernel.GetProcessTimes(handle, made, gone, system, user) or not kernel.K32GetProcessMemoryInfo(handle, m, m.cb):
                raise ctypes.WinError(ctypes.get_last_error())
        finally:
            kernel.CloseHandle(handle)
        return {"at": time.perf_counter(), "cpu": sum((t.dwHighDateTime << 32) + t.dwLowDateTime for t in (system, user)) / 1e7,
                "mem": m.private / 2**20, "peak": m.peak_pagefile / 2**20, "rss": m.rss / 2**20}
else:
    HZ = os.sysconf("SC_CLK_TCK")

    def sample(pid):
        stat = pathlib.Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
        kb = {}
        for f in ("smaps_rollup", "status"):
            for line in pathlib.Path(f"/proc/{pid}/{f}").read_text().splitlines():
                k, _, v = line.partition(":")
                if v.strip().endswith("kB"):
                    kb[k] = int(v.split()[0])
        return {"at": time.perf_counter(), "cpu": (int(stat[11]) + int(stat[12])) / HZ,
                "mem": (kb["Private_Clean"] + kb["Private_Dirty"]) / 1024, "peak": kb["VmHWM"] / 1024, "rss": kb["VmRSS"] / 1024}


def shipped_plugins(root):
    """The environment for GStreamer with only the plugins a release carries, in a registry of its
    own: a developer's machine can have hundreds more, whose first scan takes longer than a scene."""
    if WINDOWS:  # GStreamer's own folder, found beside its DLLs
        return {"GST_REGISTRY_1_0": str(root / "registry.bin")}
    sys.path.insert(0, str(HERE.parent / "scripts"))
    from gstreamer import PLUGINS
    system = pathlib.Path(subprocess.check_output(["pkg-config", "--variable=pluginsdir", "gstreamer-1.0"], text=True).strip())
    dest = root / "plugins"
    dest.mkdir()
    names = PLUGINS["common"] + PLUGINS["macos"] if MAC else [p.name[6:-3] for p in system.glob("libgst*.so")]
    for name in names:
        file = system / f"libgst{name}.{'dylib' if MAC else 'so'}"
        if file.exists():
            (dest / file.name).symlink_to(file)
        else:
            print(f"no {name} plugin here", file=sys.stderr)
    return {"GST_PLUGIN_SYSTEM_PATH_1_0": str(dest), "GST_PLUGIN_PATH_1_0": "", "GST_REGISTRY_1_0": str(root / "registry.bin")}


def read_lines(pipe, lines):
    """Each line and when it came, then an empty one. In a thread: Windows can't wait for a pipe."""
    for line in iter(pipe.readline, b""):
        lines.put((time.perf_counter(), line.decode(errors="replace")))
    lines.put((time.perf_counter(), ""))


def line_until(proc, lines, prefix, deadline, log):
    """The next `bench: <prefix>` line and when it came."""
    while True:
        try:
            at, line = lines.get(timeout=max(deadline - time.perf_counter(), 0))
        except queue.Empty:
            raise TimeoutError(f"no `{prefix}` in time:\n" + "".join(log[-15:])) from None
        if not line:
            raise RuntimeError(f"it quit ({proc.wait()}):\n" + "".join(log[-15:]))
        log.append(line)
        if line.startswith(f"bench: {prefix}"):
            return at


def run(binary, scene, profile, gst, quick=False, patience=20):
    settle, window = SCENES[scene]
    if quick and window:
        settle, window = min(settle, 1), 1
    env = {**os.environ, **gst, "JELLOCAL_BENCH": scene, "JELLOCAL_DATA_DIR": str(profile), "HOSTNAME": "bench"}
    start = time.perf_counter()
    proc = subprocess.Popen([binary], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, bufsize=0)
    log = []
    try:
        lines = queue.Queue()
        threading.Thread(target=read_lines, args=(proc.stderr, lines), daemon=True).start()
        ready = line_until(proc, lines, "ready", start + patience, log)
        out = {"ready_ms": (ready - start) * 1000, "ready_cpu_s": sample(proc.pid)["cpu"]}
        time.sleep(settle)
        a = sample(proc.pid)
        if window is None:
            line_until(proc, lines, "scrolled", time.perf_counter() + 20, log)
        else:
            time.sleep(window)
        b = sample(proc.pid)
    finally:
        proc.kill()
        proc.wait()
    took = b["at"] - a["at"]
    out |= {"cpu_pct": 100 * (b["cpu"] - a["cpu"]) / took, "mem_mb": b["mem"], "peak_mb": b["peak"], "rss_mb": b["rss"]}
    if MAC:
        out["minstr_per_s"] = (b["instructions"] - a["instructions"]) / took / 1e6
    return out


def main():
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))  # stop the app being measured too
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", type=pathlib.Path)
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--scenes", default=",".join(SCENES))
    ap.add_argument("--quick", action="store_true", help="short windows, no warm-up: only checks the scenes run")
    ap.add_argument("--port", default="18200")
    ap.add_argument("builds", nargs="+", metavar="name=binary")
    a = ap.parse_args()
    builds = dict(b.split("=", 1) for b in a.builds)
    scenes = a.scenes.split(",")
    root = pathlib.Path(tempfile.mkdtemp(prefix="jellocal-bench-"))
    results = {n: {s: [] for s in scenes} for n in builds}
    try:
        gst = shipped_plugins(root)
        for name, binary in builds.items():
            if "play" in scenes:
                subprocess.run([binary, "--formats"], env={**os.environ, **gst}, stdout=subprocess.DEVNULL, check=True)
            subprocess.run([sys.executable, HERE / "seed_profile.py", root / name, a.port], check=True)
            for scene in () if a.quick else ("home", "scroll", "detail"):  # fills the picture cache; not counted
                if scene in scenes or scene == "home":
                    run(binary, scene, root / name, gst, patience=240)  # a thousand pictures, drawn by the CPU where there is no GPU
        for n in range(a.runs):
            order = list(builds) if n % 2 == 0 else list(builds)[::-1]
            for scene in scenes:
                for name in order:
                    results[name][scene].append(run(builds[name], scene, root / name, gst, a.quick))
            print(f"round {n + 1}/{a.runs}", file=sys.stderr, flush=True)
    finally:
        shutil.rmtree(root, ignore_errors=True)
    summary = {n: {s: {k: [round(statistics.median(r[k] for r in rs), 2), round(min(r[k] for r in rs), 2), round(max(r[k] for r in rs), 2)]
                       for k in rs[0]} for s, rs in by.items()} for n, by in results.items()}
    if a.out:
        a.out.write_text(json.dumps({"host": platform.platform(), "runs": a.runs, "summary": summary, "raw": results}, indent=1))
    for scene in scenes:
        for name in builds:
            print(f"{scene:8} {name:10} " + "  ".join(f"{k}={v[0]:g}" for k, v in summary[name][scene].items()))


main()
