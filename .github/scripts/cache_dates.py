"""Make Cargo trust the restored build cache.

Cargo decides what to rebuild by comparing file dates. A fresh checkout dates every file "now",
so after a cache restore Cargo rebuilds all of the engines anyway. This script:

  restore  dates every tracked file in the past, then dates "now" only the files changed since the
           commit the cache was built from (target/.cache-commit). Without that record (or if the
           commit is unknown) it changes nothing, and Cargo rebuilds as before: never a stale build.
  record   writes the current commit to target/.cache-commit, after a build.
"""
import os
import subprocess
import sys
import time

MARK = os.path.join("target", ".cache-commit")


def git(*args):
    return subprocess.run(["git", "-c", "core.quotepath=off", *args], capture_output=True, text=True, encoding="utf-8")


def restore():
    if not os.path.exists(MARK):
        print("no cache record: leaving file dates alone (full build)")
        return
    built = open(MARK, encoding="utf-8").read().strip()
    diff = git("diff", "--name-only", built, "HEAD")
    if diff.returncode != 0:
        print(f"cache commit {built} not in history: leaving file dates alone (full build)")
        return
    changed = {p for p in diff.stdout.splitlines() if p}
    old = time.mktime((2000, 1, 1, 0, 0, 0, 0, 0, -1))
    now = time.time()
    files = [p for p in git("ls-files").stdout.splitlines() if p]
    for p in files:
        try:
            t = now if p in changed else old
            os.utime(p, (t, t))
        except OSError:
            pass
    print(f"{len(files)} files dated; {len(changed)} changed since {built[:12]} look new")


def record():
    os.makedirs("target", exist_ok=True)
    head = git("rev-parse", "HEAD").stdout.strip()
    with open(MARK, "w", encoding="utf-8") as f:
        f.write(head)
    print(f"cache built from {head[:12]}")


{"restore": restore, "record": record}[sys.argv[1]]()
