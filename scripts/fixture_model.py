"""Scripted OpenAI-compatible loopback provider shared by frontend checks."""
from http.server import BaseHTTPRequestHandler
import json
import threading

from fixture_http import LoopbackHTTPServer


class LengthLimited(str):
    """Partial answer that ends with the provider's length stop reason."""


def call(name, text=None, **args):
    """A tool call, after `text` when the generation writes some first."""
    reply = (name, {**args, "_roomkit_intent": f"I call {name}"})
    return reply + (text,) if text else reply


class Model:
    """One model reply per request, in order; every request is kept."""

    def __init__(self, replies, *, models=None, usage=None):
        self.replies, self.requests = replies, []
        model = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_GET(self):
                if models is None or self.path != "/v1/models":
                    self.send_error(404)
                    return
                data = json.dumps({"data": [{"id": entry} if isinstance(entry, str) else entry for entry in models]}).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def do_POST(self):
                model.requests.append(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
                index = len(model.requests) - 1
                reply = model.replies[min(index, len(model.replies) - 1)]
                if callable(reply):
                    reply = reply()
                deltas = []
                if isinstance(reply, tuple):
                    name, args, *text = reply
                    if thought := args.get("_thought"):
                        deltas.append({"reasoning_content": thought})
                        args = {key: value for key, value in args.items() if key != "_thought"}
                    deltas += [{"content": line} for line in text]
                    deltas.append({"tool_calls": [{"index": 0, "id": f"call-{index}", "type": "function", "function": {"name": name, "arguments": json.dumps(args)}}]})
                    reason = "tool_calls"
                else:
                    deltas = [{"content": reply}]
                    reason = "length" if isinstance(reply, LengthLimited) else "stop"
                chunks = [{"choices": [{"index": 0, "delta": delta}]} for delta in deltas]
                chunks.append({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}]})
                if usage is not None:
                    chunks.append({"choices": [], "usage": usage})
                body = ("".join("data: " + json.dumps(chunk) + "\n\n" for chunk in chunks) + "data: [DONE]\n\n").encode()
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Content-Length", str(len(body)))
                try:
                    self.end_headers()
                    self.wfile.write(body)
                except (BrokenPipeError, ConnectionResetError):
                    # Interrupting a held model turn closes its HTTP stream.
                    pass

        self.server = LoopbackHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.server.server_port}/v1"

    def close(self):
        self.server.shutdown()
        self.server.server_close()

    def tools(self, index=0):
        return {tool["function"]["name"] for tool in self.requests[index].get("tools", [])}

    def said(self, text):
        """Whether the first request carries `text` in a user message."""
        return any(m.get("role") == "user" and text in json.dumps(m.get("content")) for m in self.requests[0]["messages"])

    def tool_results(self):
        return [message for request in self.requests for message in request["messages"] if message.get("role") == "tool"]
