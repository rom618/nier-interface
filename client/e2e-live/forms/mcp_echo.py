import json
import sys

TOOL = {"name": "echo", "description": "Return the given text unchanged.", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}}


def reply(id_, result):
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": id_, "result": result}) + "\n")
    sys.stdout.flush()


for line in sys.stdin:
    try:
        msg = json.loads(line)
    except ValueError:
        continue
    method = msg.get("method")
    if method == "initialize":
        reply(msg["id"], {"protocolVersion": msg["params"].get("protocolVersion", "2024-11-05"), "capabilities": {"tools": {}}, "serverInfo": {"name": "formsrec", "version": "1"}})
    elif method == "tools/list":
        reply(msg["id"], {"tools": [TOOL]})
    elif method == "tools/call":
        text = msg["params"].get("arguments", {}).get("text", "")
        reply(msg["id"], {"content": [{"type": "text", "text": text}]})
    elif "id" in msg:
        reply(msg["id"], {})
