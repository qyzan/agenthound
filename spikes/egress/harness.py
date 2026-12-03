#!/usr/bin/env python3
"""S1 harness: short-lived connections + unprivileged sampler, then coverage analysis.

The sampler is scan.c (compiled). Everything else lives here: a TLS/TCP server that
holds each connection open for 200-800 ms, a fake agent that spawns workers making
those connections, and the analysis that answers "did any 2 s sample see it?".

  python3 harness.py smoke              # 1 config, 5 connections
  python3 harness.py run                # full matrix
  python3 harness.py check-closed       # TIME_WAIT attribution probe
"""
import argparse
import json
import os
import pathlib
import random
import socket
import socketserver
import ssl
import subprocess
import sys
import threading
import time

HERE = pathlib.Path(__file__).resolve().parent
OUT = HERE / "out"
SCAN = pathlib.Path(os.environ.get("AGENTHOUND_SCAN", str(OUT / "scan")))

HOLD_LO, HOLD_HI = 0.2, 0.8


def now_ns() -> int:
    return time.monotonic_ns()


class Server(socketserver.ThreadingTCPServer):
    daemon_threads = True
    allow_reuse_address = True


class Hold(socketserver.BaseRequestHandler):
    def handle(self):
        time.sleep(random.uniform(HOLD_LO, HOLD_HI))


def serve() -> int:
    srv = Server(("127.0.0.1", 0), Hold)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, srv.server_address[1]


def append(path, obj):
    line = json.dumps(obj) + "\n"
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o644)
    try:
        os.write(fd, line.encode())
    finally:
        os.close(fd)


def inode_of(sock) -> int:
    link = os.readlink(f"/proc/self/fd/{sock.fileno()}")
    return int(link.split("[")[1].rstrip("]"))


def _connect(args):
    if args.kind == "https":
        s = socket.create_connection(("example.com", 443), timeout=5)
        return ssl.create_default_context().wrap_socket(s, server_hostname="example.com")
    return socket.create_connection(("127.0.0.1", args.port), timeout=5)


def worker(args):
    for _ in range(args.conns):
        try:
            s = _connect(args)
        except OSError as e:
            append(args.out, {"error": str(e), "kind": args.kind})
            continue
        ino = inode_of(s)
        start = now_ns()
        try:
            if args.kind == "https":
                time.sleep(random.uniform(HOLD_LO, HOLD_HI))
                s.sendall(b"GET / HTTP/1.0\r\nHost: example.com\r\n\r\n")
                s.recv(64)
            else:
                s.recv(1)  # b"" once the server closes at the end of its hold
        except OSError:
            pass
        done = now_ns()
        append(args.out, {"inode": ino, "pid": os.getpid(), "start_ns": start, "end_ns": done,
                          "kind": args.kind})
        s.close()


def agent(args):
    errfile = open(str(args.out) + ".err", "w")
    procs = [subprocess.Popen([sys.executable, __file__, "worker",
                               "--port", str(args.port), "--conns", str(args.conns),
                               "--workers", "1", "--kind", args.kind, "--out", args.out],
                              stdout=errfile, stderr=errfile)
             for _ in range(args.workers)]
    for p in procs:
        rc = p.wait()
        print("worker", p.pid, "rc", rc, file=sys.stderr)


def parse_stderr(path):
    out = {}
    for line in pathlib.Path(path).read_text().splitlines():
        for tok in line.split():
            if "=" in tok:
                k, v = tok.split("=", 1)
                try:
                    out[k] = float(v)
                except ValueError:
                    pass
    return out


def analyse(conns_path, samples_path):
    conns = [json.loads(l) for l in pathlib.Path(conns_path).read_text().splitlines() if l.strip()]
    errors = [c for c in conns if "inode" not in c]
    conns = [c for c in conns if "inode" in c]
    if errors:
        print("connection errors:", len(errors), errors[0].get("error"), file=sys.stderr)
    samples = []
    for line in pathlib.Path(samples_path).read_text().splitlines():
        parts = line.split()
        if len(parts) >= 3:
            samples.append((int(parts[0]), int(parts[1]), int(parts[2])))
    covered, delays = 0, []
    for c in conns:
        hits = [ts for (ts, _pid, ino) in samples if ino == c["inode"] and c["start_ns"] <= ts <= c["end_ns"]]
        if hits:
            covered += 1
            delays.append((min(hits) - c["start_ns"]) / 1e6)
    delays.sort()
    p50 = delays[len(delays) // 2] if delays else None
    return {
        "connections": len(conns),
        "covered": covered,
        "coverage_pct": round(100.0 * covered / len(conns), 1) if conns else 0.0,
        "delay_p50_ms": round(p50, 1) if p50 is not None else None,
        "samples": len(samples),
    }


def run_config(cfg, conns_path, samples_path, agent_out):
    srv, port = serve()
    try:
        agentlog = open(str(agent_out) + ".log", "w")
        a = subprocess.Popen([sys.executable, __file__, "agent", "--port", str(port),
                              "--conns", str(cfg["conns"]), "--workers", str(cfg["workers"]),
                              "--kind", cfg["kind"], "--out", str(conns_path)],
                             stdout=agentlog, stderr=agentlog)
        time.sleep(0.8)  # let the agent start before sampling begins
        s = subprocess.Popen([str(SCAN), "--interval-ms", str(cfg["interval"]),
                              "--mode", cfg["mode"], "--root", str(a.pid),
                              "--tree-refresh", str(cfg.get("refresh", 1)),
                              "--duration-ms", "120000", "--out", str(samples_path)],
                             stderr=open(str(samples_path) + ".err", "w"))
        a.wait()
        s.terminate()
        s.wait(timeout=20)
    finally:
        srv.shutdown()
        srv.server_close()
    stats = parse_stderr(str(samples_path) + ".err")
    res = analyse(conns_path, samples_path)
    res.update({k: stats.get(k) for k in
                ("cpu_pct", "tick_avg_us", "tick_max_us", "pids_per_tick",
                 "established_per_tick", "ctxt_voluntary_per_s", "time_wait_per_tick")})
    res.update({"mode": cfg["mode"], "interval_ms": cfg["interval"], "kind": cfg["kind"]})
    return res


CONFIGS = [
    {"mode": "full", "interval": 2000, "conns": 50, "workers": 2, "kind": "tcp"},
    {"mode": "full", "interval": 500, "conns": 50, "workers": 2, "kind": "tcp"},
    {"mode": "full", "interval": 250, "conns": 50, "workers": 2, "kind": "tcp"},
    {"mode": "full", "interval": 100, "conns": 50, "workers": 2, "kind": "tcp"},
    {"mode": "tree", "interval": 2000, "conns": 50, "workers": 2, "kind": "tcp"},
    {"mode": "tree", "interval": 250, "conns": 50, "workers": 2, "kind": "tcp"},
    {"mode": "tree", "interval": 100, "conns": 50, "workers": 2, "kind": "tcp"},
    {"mode": "full", "interval": 2000, "conns": 20, "workers": 2, "kind": "https"},
    {"mode": "full", "interval": 250, "conns": 20, "workers": 2, "kind": "https"},
]


def cmd_run(args):
    OUT.mkdir(exist_ok=True)
    results = []
    for i, cfg in enumerate(CONFIGS):
        tag = f"{os.environ.get('AGENTHOUND_TAG', '')}{cfg['kind']}-{cfg['mode']}-{cfg['interval']}"
        conns_path = OUT / f"conns-{tag}.jsonl"
        samples_path = OUT / f"samples-{tag}.jsonl"
        agent_out = OUT / f"agent-{tag}.jsonl"
        for p in (conns_path, samples_path, pathlib.Path(str(samples_path) + ".err"), agent_out):
            p.unlink(missing_ok=True)
        r = run_config(cfg, conns_path, samples_path, agent_out)
        results.append(r)
        print(json.dumps(r), flush=True)
    res_path = OUT / f"results{os.environ.get('AGENTHOUND_TAG', '')}.json"
    res_path.write_text(json.dumps(results, indent=2))
    print("wrote", res_path)


EXTRA = [
    {"mode": "tree", "interval": 500, "conns": 50, "workers": 2, "kind": "tcp", "refresh": 10},
    {"mode": "tree", "interval": 250, "conns": 50, "workers": 2, "kind": "tcp", "refresh": 10},
    {"mode": "tree", "interval": 100, "conns": 50, "workers": 2, "kind": "tcp", "refresh": 10},
]


def cmd_extra(args):
    OUT.mkdir(exist_ok=True)
    for cfg in EXTRA:
        tag = f"{os.environ.get('AGENTHOUND_TAG', '')}{cfg['kind']}-{cfg['mode']}-{cfg['interval']}-r{cfg['refresh']}"
        conns_path = OUT / f"conns-{tag}.jsonl"
        samples_path = OUT / f"samples-{tag}.jsonl"
        for p in (conns_path, samples_path, pathlib.Path(str(samples_path) + ".err"),
                  OUT / f"agent-{tag}.jsonl"):
            p.unlink(missing_ok=True)
        r = run_config(cfg, conns_path, samples_path, OUT / f"agent-{tag}.jsonl")
        print(json.dumps(r), flush=True)


def cmd_smoke(args):
    OUT.mkdir(exist_ok=True)
    cfg = {"mode": "full", "interval": 2000, "conns": 5, "workers": 1, "kind": "tcp"}
    r = run_config(cfg, OUT / "conns-smoke.jsonl", OUT / "samples-smoke.jsonl",
                   OUT / "agent-smoke.jsonl")
    print(json.dumps(r, indent=2))


def tcp_state(inode):
    states = {}
    for f in ("/proc/net/tcp", "/proc/net/tcp6"):
        try:
            for line in pathlib.Path(f).read_text().splitlines()[1:]:
                tok = line.split()
                if len(tok) > 9 and tok[9] == str(inode):
                    states[f] = tok[3]
        except OSError:
            pass
    holders = []
    for pid in os.listdir("/proc"):
        if not pid.isdigit():
            continue
        try:
            for fd in os.listdir(f"/proc/{pid}/fd"):
                try:
                    if os.readlink(f"/proc/{pid}/fd/{fd}") == f"socket:[{inode}]":
                        holders.append(int(pid))
                except OSError:
                    pass
        except OSError:
            pass
    return states, sorted(set(holders))


def cmd_check_closed(args):
    for tag in ("tcp-full-2000", "tcp-full-250", "https-full-250"):
        p = OUT / f"conns-{tag}.jsonl"
        if not p.exists():
            continue
        conns = [json.loads(l) for l in p.read_text().splitlines() if l.strip()]
        for c in conns[-3:]:
            states, holders = tcp_state(c["inode"])
            print(json.dumps({"inode": c["inode"], "state": states, "fd_holders": holders,
                              "state_hex": {k: v for k, v in states.items()}}))


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("agent")
    a.add_argument("--port", type=int)
    a.add_argument("--conns", type=int)
    a.add_argument("--workers", type=int, default=1)
    a.add_argument("--kind", default="tcp")
    a.add_argument("--out", required=True)
    a.set_defaults(fn=agent)
    w = sub.add_parser("worker")
    for name in ("--port", "--conns", "--workers"):
        w.add_argument(name, type=int, default=1)
    w.add_argument("--kind", default="tcp")
    w.add_argument("--out", required=True)
    w.set_defaults(fn=worker)
    r = sub.add_parser("run")
    r.set_defaults(fn=cmd_run)
    e = sub.add_parser("extra")
    e.set_defaults(fn=cmd_extra)
    s = sub.add_parser("smoke")
    s.set_defaults(fn=cmd_smoke)
    c = sub.add_parser("check-closed")
    c.set_defaults(fn=cmd_check_closed)
    args = ap.parse_args()
    args.fn(args)


if __name__ == "__main__":
    main()
