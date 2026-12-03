#!/usr/bin/env python3
"""Rustash performance check (plan §16 Phase 4: 100k-file scan/plan timing).

Builds a corpus of N small files (default 100,000 in 1,000 folders, plus an
excluded node_modules folder), then times the release CLI through:
preview, dry run against an empty target, the first full copy, a no-op run,
a no-op dry run, and an incremental run (10 changed, 5 deleted). Uses its own
RUSTASH_CONFIG / RUSTASH_DATA_DIR inside the work dir; nothing else is touched.

    cargo build --release -p rustash-cli
    python3 tools/perf/perf.py --work target/perf [--files 100000] [--keep]

Prints a Markdown table (wall time, peak RSS of the rustash process, and the
engine's own duration from --output json where available).
"""
import argparse, json, os, resource, shutil, subprocess, sys, time

ap = argparse.ArgumentParser()
ap.add_argument("--work", default="target/perf")
ap.add_argument("--files", type=int, default=100_000)
ap.add_argument("--bin", default="target/release/rustash")
ap.add_argument("--keep", action="store_true", help="keep the corpus afterwards")
a = ap.parse_args()

work = os.path.abspath(a.work)
rustash = os.path.abspath(a.bin)
shutil.rmtree(work, ignore_errors=True)
src, dst = os.path.join(work, "src"), os.path.join(work, "dst")
os.makedirs(dst)
per_dir = 100
dirs = max(1, a.files // per_dir)
t0 = time.time()
for i in range(dirs):
    d = os.path.join(src, f"d{i // 10:03}", f"s{i % 10}")
    os.makedirs(d)
    for f in range(per_dir):
        with open(os.path.join(d, f"file{f:03}.txt"), "wb") as fh:
            fh.write(os.urandom(512))
nm = os.path.join(src, "node_modules", "pkg")
os.makedirs(nm)
for f in range(2000):
    with open(os.path.join(nm, f"m{f}.js"), "w") as fh:
        fh.write("x")
print(f"corpus: {dirs * per_dir} files (+2000 excluded) in {time.time() - t0:.1f} s", file=sys.stderr)

env = dict(os.environ, RUSTASH_CONFIG=os.path.join(work, "config.toml"),
           RUSTASH_DATA_DIR=os.path.join(work, "state"), NO_COLOR="1")
env.pop("XDG_RUNTIME_DIR", None)


def cli(*args, check=True):
    return subprocess.run([rustash, *args], env=env, capture_output=True, text=True, check=check)


cli("config", "init")
cli("config", "add-source", "Big", src)
cli("config", "add-target", "Big", os.path.join(dst, "Big"))
cfg = open(env["RUSTASH_CONFIG"]).read()
# Exclude node_modules for this source (folders rule).
head, sep, tail = cfg.rpartition("\n[[sources.targets]]")
cfg = head + '\n[sources.exclude]\nfolders = ["node_modules"]\n' + sep + tail
open(env["RUSTASH_CONFIG"], "w").write(cfg)
cli("config", "validate")

rows = []


def timed(label, *args):
    before = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    t = time.perf_counter()
    p = subprocess.run([rustash, *args], env=env, capture_output=True, text=True)
    wall = time.perf_counter() - t
    rss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    engine = ""
    if "--output" in args:
        try:
            engine = f"{json.loads(p.stdout)['summary']['duration_ms'] / 1000:.2f} s"
        except Exception:
            pass
    files = ""
    try:
        j = json.loads(p.stdout)
        t0 = j["targets"][0]
        files = f"{t0['copied']} copied, {t0['updated']} updated, {t0['trashed']} trashed"
        if j.get("dry_run") and t0.get("planned"):
            files = "plan: " + ", ".join(f"{k} {v}" for k, v in t0["planned"].items() if isinstance(v, int))
    except Exception:
        pass
    rows.append((label, f"{wall:.2f} s", engine, f"{max(rss, before) / 1024:.0f} MiB" if rss > before else "≤ previous", p.returncode, files))


timed("preview (scan + rules)", "preview", "--source", "Big", "--excluded-only")
timed("dry run, empty target (scan + list + plan)", "run", "--dry-run", "--output", "json")
timed("first run (copy all)", "run", "--output", "json")
timed("no-op run (scan + list + plan, nothing to do)", "run", "--output", "json")
timed("no-op dry run", "run", "--dry-run", "--output", "json")
for i in range(0, 100, 10):
    with open(os.path.join(src, f"d{i:03}", "s0", "file000.txt"), "ab") as fh:
        fh.write(b"changed")
for i in range(5):
    os.remove(os.path.join(src, "d050", f"s{i}", "file001.txt"))
timed("incremental (10 changed, 5 deleted)", "run", "--output", "json")

print(f"| Step ({dirs * per_dir:,} files) | Wall | Engine | Peak RSS | Exit | Result |")
print("|---|---|---|---|---|---|")
for r in rows:
    print("| " + " | ".join(str(x) for x in r) + " |")
if not a.keep:
    shutil.rmtree(work, ignore_errors=True)
