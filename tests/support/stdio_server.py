"""A local MCP server for the tests. It misbehaves in the ways real ones do: a banner on stdout, noise on stderr."""
import json, os, sys, time

print("Welcome to stdio_server!", flush=True)
print("starting", file=sys.stderr, flush=True)
initialized = 0


def send(message):
    print(json.dumps({"jsonrpc": "2.0", **message}), flush=True)


for line in sys.stdin:
    message = json.loads(line)
    method, number, params = message.get("method"), message.get("id"), message.get("params") or {}
    if method == "initialize":
        initialized += 1
        send({"id": number, "result": {"protocolVersion": "2025-11-25", "capabilities": {"tools": {}},
                                       "serverInfo": {"name": "stdio_server", "version": "1.0"}}})
    elif method == "tools/list":
        names = ["echo", "env", "pid", "quit", "slow"]
        send({"id": number, "result": {"tools": [{"name": name, "inputSchema": {"type": "object"}} for name in names]}})
    elif method == "tools/call":
        name = params["name"]
        if name == "quit":
            sys.exit(1)
        if name == "slow":
            token = params["_meta"]["progressToken"]
            send({"method": "notifications/progress", "params": {"progressToken": token, "progress": 1}})
            send({"id": "from-server", "method": "roots/list"})
            assert "error" in json.loads(sys.stdin.readline())
        text = {"echo": params.get("arguments", {}).get("text"), "env": json.dumps(dict(os.environ)),
                "pid": f"{os.getpid()} {initialized}", "slow": "done"}[name]
        send({"id": number, "result": {"content": [{"type": "text", "text": text}]}})
    elif method == "notifications/cancelled":
        print("cancelled", file=sys.stderr, flush=True)
