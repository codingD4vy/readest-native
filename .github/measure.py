"""Compare isolated Linux app processes on a disposable GitHub runner."""
import json
import os
from pathlib import Path
import signal
import subprocess as sp
import tempfile
import time

out = Path("measurements")
out.mkdir(exist_ok=True)
apps = [("readest", "/usr/bin/readest"), ("030", "previous/readest-native"),
        ("031", "target/release/readest-native")]
group = Path("/sys/fs/cgroup") / f"readest-{os.getpid()}"


def cpu():
    counters = dict(line.split() for line in (group / "cpu.stat").read_text().splitlines())
    return int(counters["usage_usec"]) / 1e6


def measure(name, executable, book, trial, home):
    label = f"{book.stem}-{trial}-{name}"
    data = home / "native"
    data.mkdir()
    (data / "mods.json").write_text('{"welcomed":true}')
    env = dict(os.environ, HOME=str(home), READEST_NATIVE_HOME=str(data),
               XDG_CONFIG_HOME=str(home / ".config"), XDG_CACHE_HOME=str(home / ".cache"),
               XDG_DATA_HOME=str(home / ".local/share"), XDG_STATE_HOME=str(home / ".local/state"))
    # Join before exec so the GPU process, renderers and short-lived children all count.
    with (out / (label + ".log")).open("w") as log:
        app = sp.Popen(["sh", "-c", 'kill -STOP $$; exec "$@"', "reader", executable, str(book)],
                       stdout=log, stderr=log, env=env)
        assert os.WIFSTOPPED(os.waitpid(app.pid, os.WUNTRACED)[1])
        try:
            sp.run(["sudo", "tee", group / "cgroup.procs"], input=str(app.pid),
                   stdout=sp.DEVNULL, check=True, text=True)
            base = cpu()
            start = time.monotonic()
            app.send_signal(signal.SIGCONT)
            time.sleep(7)
            windows = sp.check_output(["wmctrl", "-l"], text=True)
            print(label, windows.strip())
            for line in windows.splitlines():
                if "readest" in line.lower() or len(windows.splitlines()) == 1:
                    sp.run(["wmctrl", "-ir", line.split()[0], "-b", "add,maximized_vert,maximized_horz"], check=True)
            time.sleep(max(0, start + 15 - time.monotonic()))
            mid = cpu()
            idle = time.monotonic()
            time.sleep(15)
            end = cpu()
            seconds = time.monotonic() - idle
            assert app.poll() is None, (label, app.returncode)
            pids = [int(p) for p in (group / "cgroup.procs").read_text().split()]
            # A sandboxed subprocess can disallow reading its memory stats as the same user.
            files = [f"/proc/{pid}/smaps_rollup" for pid in pids]
            mem = sp.check_output(["sudo", "awk", '/^Pss:/ {print $2}', *files], text=True)
            pss = [int(n) for n in mem.split()]
            assert len(pss) == len(pids) > 0
            stats = dict(reader=name, book=book.name, trial=trial, processes=len(pss),
                         pss_kib=sum(pss), start_cpu_s=mid-base, idle_core_percent=100*(end-mid)/seconds)
            print(stats)
            sp.run(["import", "-window", "root", out / (label + ".png")], check=True)
            (out / (label + ".json")).write_text(json.dumps(stats))
        finally:
            app.kill()
            sp.run(["sudo", "tee", group / "cgroup.kill"], input=b"1", stdout=sp.DEVNULL, check=True)
            app.wait()


if __name__ == "__main__":
    sp.run(["lscpu"], check=True)
    sp.run(["sudo", "mkdir", group], check=True)
    try:
        for sample in ["sample-alice.epub", "sample-paper.pdf"]:
            for i in range(3):
                for name, exe in apps[i:] + apps[:i]:
                    with tempfile.TemporaryDirectory() as home:
                        measure(name, exe, Path("core/tests/data", sample).resolve(), i, Path(home))
    finally:
        sp.run(["sudo", "rmdir", group], check=True)
