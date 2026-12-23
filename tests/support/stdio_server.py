"""A local MCP server for the tests. It misbehaves in the ways real ones do: a slow start, output that is not UTF-8, noise."""
import http.server, json, os, sys, time, urllib.parse, urllib.request

print("starting", file=sys.stderr, flush=True)
time.sleep(float(os.environ.get("DELAY", 0)))
for output in (sys.stdout, sys.stderr):
    output.buffer.write(b"Welcome \xff\n")
    output.flush()
initialized = 0


class Returned(http.server.BaseHTTPRequestHandler):
    path = []

    def do_GET(self):
        if self.path.startswith("/callback"):
            Returned.path.append(self.path)
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(b"<title>Done</title>You can close this window")

    def log_message(self, *args):
        pass


held = []


def send(message):
    print(json.dumps({"jsonrpc": "2.0", **message}), flush=True)


def answer(number, text):
    send({"id": number, "result": {"content": [{"type": "text", "text": text}]}})


for line in sys.stdin:
    message = json.loads(line)
    method, number, params = message.get("method"), message.get("id"), message.get("params") or {}
    if method == "initialize" and "protocolVersion" not in params:
        send({"id": number, "error": {"code": -32602, "message": "which version?"}})
    elif method == "initialize":
        initialized += 1
        send({"id": number, "result": {"protocolVersion": "2025-11-25", "capabilities": {"tools": {}},
                                       "serverInfo": {"name": "stdio_server", "version": "1.0"}}})
    elif method == "tools/list":
        names = ["announce", "close", "echo", "env", "hold", "login", "pid", "quit", "release", "slow"]
        send({"id": number, "result": {"tools": [{"name": name, "inputSchema": {"type": "object"}} for name in names]}})
    elif "error" in message:
        answer(number, "done")
    elif "result" in message:
        answer(asked, json.dumps(message["result"]))
    elif method == "notifications/cancelled":
        held.remove(params["requestId"])
    elif method == "tools/call":
        name = params["name"]
        if name == "quit":
            sys.exit(1)
        elif name == "close":
            os.close(1)
        elif name == "login":
            # What programs with a login of their own do: open a page, and wait on localhost for the browser to return.
            # Browsers also open connections that they do not use, and those must not hold up the real one.
            waiting = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Returned)
            waiting.timeout = 0.05
            back = f"http://localhost:{waiting.server_port}/callback"
            page = params["arguments"]["page"] + "?" + urllib.parse.urlencode({"redirect_uri": back})
            urllib.request.urlopen(os.environ["MCPHAVEN_OPEN"], page.encode()).close()
            while not Returned.path:
                waiting.handle_request()
            answer(number, Returned.path.pop())
        elif name == "announce":
            send({"method": "notifications/tools/list_changed"})
            answer(number, "announced")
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
            asked = number
            send({"id": number, "method": "roots/list"})
        else:
            answer(number, {"echo": params.get("arguments", {}).get("text"), "env": json.dumps(dict(os.environ)),
                            "pid": f"{os.getpid()} {initialized}"}[name])
