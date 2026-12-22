"""A local MCP server for the tests. It misbehaves in the ways real ones do: a slow start, output that is not UTF-8, noise."""
import json, os, sys, time

print("starting", file=sys.stderr, flush=True)
time.sleep(float(os.environ.get("DELAY", 0)))
for output in (sys.stdout, sys.stderr):
    output.buffer.write(b"Welcome \xff\n")
    output.flush()
initialized = 0
held = []


def send(message):
    print(json.dumps({"jsonrpc": "2.0", **message}), flush=True)


def answer(number, text):
    send({"id": number, "result": {"content": [{"type": "text", "text": text}]}})


for line in sys.stdin:
    message = json.loads(line)
    method, number, params = message.get("method"), message.get("id"), message.get("params") or {}
    if method == "initialize":
        initialized += 1
        send({"id": number, "result": {"protocolVersion": "2025-11-25", "capabilities": {"tools": {}},
                                       "serverInfo": {"name": "stdio_server", "version": "1.0"}}})
    elif method == "tools/list":
        names = ["close", "echo", "env", "hold", "pid", "quit", "release", "slow"]
        send({"id": number, "result": {"tools": [{"name": name, "inputSchema": {"type": "object"}} for name in names]}})
    elif "error" in message:
        answer(number, "done")
    elif method == "notifications/cancelled":
        held.remove(params["requestId"])
    elif method == "tools/call":
        name = params["name"]
        if name == "quit":
            sys.exit(1)
        elif name == "close":
            os.close(1)
        elif name == "hold":
            held.append(number)
        elif name == "release":
            answer(number, str(len(held)))
            while held:
                answer(held.pop(), "released")
        elif name == "slow":
            token = params["_meta"]["progressToken"]
            send({"method": "notifications/progress", "params": {"progressToken": token, "progress": 1}})
            # Answered once the runner has refused this, whatever else arrives in between.
            send({"id": number, "method": "roots/list"})
        else:
            answer(number, {"echo": params.get("arguments", {}).get("text"), "env": json.dumps(dict(os.environ)),
                            "pid": f"{os.getpid()} {initialized}"}[name])
