#!/usr/bin/env python3
"""Model-independent reference external client for mc-ai mission benchmarks.

Uses ONLY the public loopback HTTP /rpc and /mcp endpoints (stdlib urllib); never imports
mc-ai Java classes. Records JSONL events: tool_call, observation, repair, termination and a
final stats line. Scripted benchmarks are reproducible; an optional real-model adapter is not
enabled here (no model credentials are read or fabricated).
"""
import argparse, json, os, sys, time, urllib.request


class Client:
    def __init__(self, endpoint_file, out, timeout=30.0):
        ep = json.load(open(endpoint_file, encoding="utf-8"))
        self.rpc_url = ep.get("rpcUrl")
        self.mcp_url = ep.get("mcpUrl")
        self.token = ep.get("token", "")
        self.timeout = timeout
        self.out = out
        self.seq = 0
        self.stats = {"observations": 0, "tool_calls": 0, "repairs": 0, "errors": 0}

    def log(self, event, **fields):
        rec = {"ts": int(time.time() * 1000), "event": event}
        rec.update(fields)
        with open(self.out, "a", encoding="utf-8") as f:
            f.write(json.dumps(rec, ensure_ascii=False, sort_keys=True) + "\n")

    def _post(self, url, payload, auth=True):
        data = json.dumps(payload).encode("utf-8")
        headers = {"Content-Type": "application/json"}
        if auth and self.token:
            headers["Authorization"] = "Bearer " + self.token
        req = urllib.request.Request(url, data=data, headers=headers, method="POST")
        with urllib.request.urlopen(req, timeout=self.timeout) as r:
            return json.loads(r.read().decode("utf-8"))

    def rpc(self, method, params=None):
        self.seq += 1
        self.stats["tool_calls"] += 1
        req = {"protocolVersion": "1.0", "requestId": "ref-%d" % self.seq,
               "method": method, "params": params or {}}
        resp = self._post(self.rpc_url, req)
        if not resp.get("ok"):
            err = resp.get("error") or {}
            self.log("tool_call", transport="rpc", method=method, ok=False,
                     errorCode=err.get("code"), errorMessage=err.get("message"))
            raise RuntimeError("%s: %s" % (err.get("code"), err.get("message")))
        data = resp.get("data") if isinstance(resp.get("data"), dict) else {}
        self.log("tool_call", transport="rpc", method=method, ok=True)
        return data

    def mcp(self, method, params=None):
        self.seq += 1
        self.stats["tool_calls"] += 1
        req = {"jsonrpc": "2.0", "id": self.seq, "method": method, "params": params or {}}
        resp = self._post(self.mcp_url, req)
        if resp.get("error"):
            err = resp["error"]
            self.log("tool_call", transport="mcp", method=method, ok=False,
                     errorCode=err.get("code"), errorMessage=err.get("message"))
            raise RuntimeError("MCP %s: %s" % (err.get("code"), err.get("message")))
        result = resp.get("result") if isinstance(resp.get("result"), dict) else {}
        self.log("tool_call", transport="mcp", method=method, ok=True)
        return result

    def mcp_tool(self, name, args=None):
        r = self.mcp("tools/call", {"name": name, "arguments": args or {}})
        content = r.get("content") or []
        if not content:
            raise RuntimeError("MCP tool %s returned no content" % name)
        return json.loads(content[0].get("text", "{}"))


def observe(c, label, args=None):
    data = c.mcp_tool(label, args or {})
    c.stats["observations"] += 1
    c.log("observation", tool=label, summary={k: data.get(k) for k in
          ("type", "open", "size", "fresh", "connected", "sessionId", "worldToken", "dimension") if k in data})
    return data


def submit_and_wait(c, name, key, program, timeout_ms=30000):
    c.stats["tool_calls"] += 1
    params = {"requestId": "ref-task-%d" % (c.seq + 1), "idempotencyKey": key,
              "timeoutMs": timeout_ms, "program": program}
    c.seq += 1
    sub = c.rpc("task.submit", params)
    task_id = sub.get("taskId")
    c.log("action", task=name, taskId=task_id, submitted=True)
    deadline = time.time() + max(5.0, timeout_ms / 1000.0 + 5.0)
    snap = {}
    while time.time() < deadline:
        snap = c.rpc("task.get", {"taskId": task_id})
        st = snap.get("state", "")
        if st in ("COMPLETED", "FAILED", "CANCELLED", "TIMEOUT"):
            break
        time.sleep(0.15)
    c.log("action", task=name, taskId=task_id, finalState=snap.get("state"),
          errorCode=snap.get("errorCode") or snap.get("lastErrorCode"))
    return snap


def run_benchmark(c, path):
    steps = json.load(open(path, encoding="utf-8")).get("steps", [])
    last = None
    for i, step in enumerate(steps):
        if "observe" in step:
            last = observe(c, step["observe"], step.get("arguments") or {})
        elif "submit" in step:
            last = submit_and_wait(c, step["submit"], step.get("key", "ref-key-%d" % i),
                                   step["program"], step.get("timeoutMs", 30000))
            expect = step.get("expect") or {}
            if expect and last.get("state") not in (None, expect.get("state")):
                repair = step.get("repair")
                if repair and expect.get("onError") and (last.get("errorCode") or last.get("lastErrorCode")) == expect.get("onError"):
                    c.stats["repairs"] += 1
                    c.log("repair", reason=expect.get("onError"), task=step["submit"])
                    for ob in repair.get("observe", []):
                        observe(c, ob, repair.get("arguments", {}).get(ob, {}) if isinstance(repair.get("arguments"), dict) else {})
                    last = submit_and_wait(c, step["submit"] + ":repair", step.get("key", "ref-key-%d" % i) + "-repair",
                                           repair["program"], repair.get("timeoutMs", 30000))
                elif expect.get("state"):
                    raise RuntimeError("step %d %s expected %s got %s" % (i, step["submit"], expect.get("state"), last.get("state")))
        elif "call" in step:
            last = c.rpc(step["call"], step.get("params") or {})
        else:
            raise RuntimeError("unknown benchmark step %d" % i)
    return last


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--api-endpoint", required=True, help="task service api-endpoint json (rpcUrl/mcpUrl/token)")
    ap.add_argument("--out", default="mission-reference-log.jsonl")
    ap.add_argument("--scenario", choices=["observe", "benchmark"], default="observe")
    ap.add_argument("--task-file", help="benchmark JSON steps file (for --scenario benchmark)")
    ap.add_argument("--timeout", type=float, default=30.0)
    ap.add_argument("--model", action="store_true", help="reserved real-model mode; requires explicit external config (not enabled)")
    args = ap.parse_args()
    if args.model:
        print("ERROR: real-model adapter is not enabled in the scripted reference client; provide a model endpoint/key via lead and an adapter; scripted benchmark does not fabricate model output", file=sys.stderr)
        return 2
    c = Client(args.api_endpoint, args.out, args.timeout)
    started = time.time()
    termination = "OK"
    try:
        tools = c.mcp("tools/list")
        names = [t.get("name") for t in tools.get("tools", []) if isinstance(t, dict)]
        c.log("observation", tool="mcp.tools/list", tools=names)
        if args.scenario == "observe":
            caps = c.rpc("capabilities.get", {})
            c.stats["observations"] += 1
            c.log("observation", tool="capabilities.get", geopath3dVersion=caps.get("geopath3dVersion"),
                  actions=(caps.get("mcai") or {}).get("actions"))
            st = observe(c, "state.get")
            inv = observe(c, "inventory.get")
            ents = observe(c, "entities.get", {"radius": 8})
            p = (st.get("player") or {})
            bx, by, bz = int(p.get("x", 0) // 1), int(p.get("y", 0) // 1), int(p.get("z", 0) // 1)
            observe(c, "blocks.get", {"minX": bx - 1, "minY": by - 1, "minZ": bz - 1,
                                      "maxX": bx + 1, "maxY": by + 1, "maxZ": bz + 1})
            observe(c, "container.get")
        else:
            if not args.task_file:
                raise RuntimeError("--task-file required for benchmark")
            run_benchmark(c, args.task_file)
    except Exception as e:
        termination = "ERROR"
        c.stats["errors"] += 1
        c.log("error", message=str(e))
    c.log("termination", status=termination, elapsedMs=int((time.time() - started) * 1000),
          stats=c.stats)
    print(json.dumps({"termination": termination, **c.stats}))
    return 0 if termination == "OK" else 1


if __name__ == "__main__":
    sys.exit(main())
