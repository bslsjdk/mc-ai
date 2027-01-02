#!/usr/bin/env python3
"""Model-independent reference external client for mc-ai mission benchmarks.

Uses ONLY the public loopback HTTP /rpc and /mcp endpoints (stdlib urllib); never imports
mc-ai Java classes. Records JSONL events: tool_call, observation, repair, termination and a
final stats line. Scripted benchmarks are reproducible; an optional real-model adapter is not
enabled here (no model credentials are read or fabricated).
"""
import argparse, json, os, sys, time, urllib.request, urllib.error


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
        time.sleep(0.5)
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
            got_code = last.get("errorCode") or last.get("lastErrorCode")
            repair = step.get("repair")
            if repair and expect.get("onError") and got_code == expect.get("onError"):
                # Expected failure (e.g. PRECONDITION_FAILED with no side effect): observe and replan/retry.
                c.stats["repairs"] += 1
                c.log("repair", reason=got_code, task=step["submit"], observedFailure=last.get("state"))
                for ob in repair.get("observe", []):
                    observe(c, ob, repair.get("arguments", {}).get(ob, {}) if isinstance(repair.get("arguments"), dict) else {})
                last = submit_and_wait(c, step["submit"] + ":repair", step.get("key", "ref-key-%d" % i) + "-repair",
                                       repair["program"], repair.get("timeoutMs", 30000))
                if repair.get("expectState") and last.get("state") != repair.get("expectState"):
                    raise RuntimeError("step %d repair expected %s got %s" % (i, repair.get("expectState"), last.get("state")))
            elif expect and last.get("state") not in (None, expect.get("state")):
                raise RuntimeError("step %d %s expected %s got %s" % (i, step["submit"], expect.get("state"), last.get("state")))
        elif "call" in step:
            last = c.rpc(step["call"], step.get("params") or {})
        else:
            raise RuntimeError("unknown benchmark step %d" % i)
    return last


def run_model(c, goal, max_turns=12):
    base = os.environ.get("MCAI_MODEL_BASE_URL", "").rstrip("/")
    key = os.environ.get("MCAI_MODEL_API_KEY", "")
    model = os.environ.get("MCAI_MODEL_NAME", "")
    if not base or not key or not model:
        raise RuntimeError("MCAI_MODEL_BASE_URL / MCAI_MODEL_API_KEY / MCAI_MODEL_NAME missing; no model credentials are read or fabricated")
    url = base + "/chat/completions"
    tools = []
    def tool(name, desc, props=None, required=None):
        return {"type": "function", "function": {"name": name, "description": desc,
                "parameters": {"type": "object", "properties": props or {}, "required": required or []}}}
    tools.append(tool("state.get", "Latest real player/world state with freshness."))
    tools.append(tool("inventory.get", "Real inventory snapshot."))
    tools.append(tool("entities.get", "Nearby entities.", {"radius": {"type": "integer"}}))
    tools.append(tool("blocks.get", "Bounded real blocks around player.", {k: {"type": "integer"} for k in
        ("minX", "minY", "minZ", "maxX", "maxY", "maxZ")}, ["minX", "minY", "minZ", "maxX", "maxY", "maxZ"]))
    tools.append(tool("container.get", "Current open container/menu snapshot (open=false when none)."))
    tools.append(tool("capabilities.get", "GeoPath3D + mc-ai capability matrix."))
    tools.append(tool("service.metrics", "Service metrics."))
    tools.append(tool("task.submit", "Submit a task program.", {"requestId": {"type": "string"}, "idempotencyKey": {"type": "string"},
        "program": {"type": "object"}, "timeoutMs": {"type": "integer"}}, ["requestId", "idempotencyKey", "program"]))
    tools.append(tool("task.get", "Get task state/actions.", {"taskId": {"type": "string"}}, ["taskId"]))
    tools.append(tool("task.list", "List tasks."))
    messages = [
        {"role": "system", "content": "You are an external AI controlling a real Minecraft player only through the provided tools. Observe before acting; use task programs with SELECT_SLOT/BREAK_BLOCK/PLACE_BLOCK/USE_ITEM/INTERACT_ENTITY/DROP_ITEM/OPEN_INVENTORY/CLOSE_SCREEN/CLICK_SLOT/MOVE_ITEM/EQUIP_ITEM/ATTACK_ENTITY; verify results and replan on failures; stop when done or blocked and state the true final state."},
        {"role": "user", "content": goal},
    ]
    for turn in range(max_turns):
        body = json.dumps({"model": model, "messages": messages, "tools": tools, "tool_choice": "auto"}).encode("utf-8")
        req = urllib.request.Request(url, data=body, headers={"Content-Type": "application/json", "Authorization": "Bearer " + key}, method="POST")
        c.stats["tool_calls"] += 1
        try:
            with urllib.request.urlopen(req, timeout=c.timeout) as r:
                resp = json.loads(r.read().decode("utf-8"))
        except urllib.error.HTTPError as e:
            c.log("error", message="model HTTP %s" % e.code)
            raise RuntimeError("model HTTP %s" % e.code)
        choice = (resp.get("choices") or [{}])[0]
        msg = choice.get("message") or {}
        c.log("model_call", turn=turn, model=model, usage=resp.get("usage"), finishReason=choice.get("finish_reason"),
              toolCalls=[tc.get("function", {}).get("name") for tc in (msg.get("tool_calls") or [])])
        messages.append(msg)
        tcs = msg.get("tool_calls") or []
        if not tcs:
            c.log("termination_reason", reason="model_final_message", text=msg.get("content", ""))
            return "OK"
        for tc in tcs:
            name = (tc.get("function") or {}).get("name", "")
            try:
                args = json.loads((tc.get("function") or {}).get("arguments") or "{}")
            except Exception:
                args = {}
            try:
                if name.startswith("task.") or name in ("capabilities.get", "service.metrics", "state.get",
                                                        "inventory.get", "entities.get", "blocks.get", "container.get"):
                    result = c.rpc(name, args)
                else:
                    result = c.mcp_tool(name, args)
                c.log("tool_result", name=name, ok=True)
            except Exception as e:
                result = {"error": str(e)}
                c.log("tool_result", name=name, ok=False, error=str(e))
            if not name.startswith("task.") and name.endswith(".get"):
                c.stats["observations"] += 1
                c.log("observation", tool=name)
            messages.append({"role": "tool", "tool_call_id": tc.get("id", ""), "content": json.dumps(result)})
    return "MAX_TURNS"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--api-endpoint", required=True, help="task service api-endpoint json (rpcUrl/mcpUrl/token)")
    ap.add_argument("--out", default="mission-reference-log.jsonl")
    ap.add_argument("--scenario", choices=["observe", "benchmark", "model"], default="observe")
    ap.add_argument("--task-file", help="benchmark JSON steps file (for --scenario benchmark)")
    ap.add_argument("--timeout", type=float, default=30.0)
    ap.add_argument("--model", action="store_true", help="OpenAI-compatible model mode (requires MCAI_MODEL_BASE_URL/MCAI_MODEL_API_KEY/MCAI_MODEL_NAME)")
    ap.add_argument("--goal", help="goal text for --model mode")
    args = ap.parse_args()
    if args.model and not args.goal:
        print("ERROR: --model requires --goal; model credentials come from environment and are never logged", file=sys.stderr)
        return 2
    c = Client(args.api_endpoint, args.out, args.timeout)
    started = time.time()
    termination = "OK"
    try:
        tools = c.mcp("tools/list")
        names = [t.get("name") for t in tools.get("tools", []) if isinstance(t, dict)]
        c.log("observation", tool="mcp.tools/list", tools=names)
        if args.model:
            termination = run_model(c, args.goal)
        elif args.scenario == "observe":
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
