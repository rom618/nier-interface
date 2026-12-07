#!/usr/bin/env python3
import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request

APPS_FILE = os.path.join(os.path.dirname(os.path.realpath(__file__)), "agent-apps.json")
METHODS = ("GET", "POST", "PATCH", "PUT", "DELETE")

USAGE = """usage:
  agent-client.py APP spec [--json]
  agent-client.py APP GET PATH [k=v ...]
  agent-client.py APP POST|PATCH|PUT|DELETE PATH ['{json}' | k=v ... | k:=json ...] [--apply]
k=v sends v as text; k:=v sends v as JSON (numbers, true/false, lists: ids:=[3,4])
options: --key-file FILE   --json   --apply
non-GET calls send dry_run true unless --apply (then false)
PATH is /api/agent/... or relative to it (/entries)
env: <APP>_URL, <APP>_AGENT_KEY (the key itself, used before any key file), <APP>_KEY_FILE (app upper-cased, - to _)"""


def die(msg, code=1):
    print(msg, file=sys.stderr)
    sys.exit(code)


def load_app(name, key_file):
    with open(APPS_FILE) as f:
        apps = json.load(f)
    if name not in apps:
        die("unknown app %r, known: %s" % (name, ", ".join(sorted(apps))), 2)
    env = name.upper().replace("-", "_")
    url = os.environ.get(env + "_URL") or apps[name]["url"]
    key = "" if key_file else os.environ.get(env + "_AGENT_KEY", "").strip()
    if key:
        return url.rstrip("/"), key
    key_path = key_file or os.environ.get(env + "_KEY_FILE") or apps[name]["key"]
    key_path = os.path.expanduser(key_path)
    try:
        with open(key_path) as f:
            key = f.read().strip()
    except OSError:
        die("key file not readable: %s" % key_path)
    if not key:
        die("key file is empty: %s" % key_path)
    return url.rstrip("/"), key


def norm_path(path):
    path, sep, qs = path.partition("?")
    if not path.startswith("/api/"):
        if not path.startswith("/"):
            path = "/" + path
        path = "/api/agent" + path
    path = "/".join(urllib.parse.quote(urllib.parse.unquote(s), safe=":@!$&'()*+,;=-._~") for s in path.split("/"))
    if qs:
        qs = urllib.parse.urlencode(urllib.parse.parse_qsl(qs, keep_blank_values=True))
    return path + sep + qs


def parse_value(v):
    try:
        return json.loads(v)
    except ValueError:
        return v


def request(url, key, method, path, query=None, body=None):
    full = url + path
    if query:
        full += ("&" if "?" in full else "?") + urllib.parse.urlencode(query)
    data = None
    headers = {"Authorization": "Bearer " + key, "Accept": "application/json"}
    if body is not None:
        data = json.dumps(body).encode()
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(full, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=120) as r:
            status, raw = r.status, r.read()
    except urllib.error.HTTPError as e:
        status, raw = e.code, e.read()
    except (urllib.error.URLError, OSError) as e:
        die("request failed: %s" % getattr(e, "reason", e))
    try:
        parsed = json.loads(raw) if raw.strip() else None
    except ValueError:
        parsed = {"error": raw.decode("utf-8", "replace")[:500]}
    return status, parsed


def show_error(status, ans):
    print("status: %d" % status)
    if isinstance(ans, dict):
        for k in ("error", "hint"):
            if ans.get(k):
                print("%s: %s" % (k, ans[k]))
        if ans.get("candidates"):
            print("candidates:")
            for c in ans["candidates"]:
                print("  " + (json.dumps(c, ensure_ascii=False) if not isinstance(c, str) else c))
        rest = {k: v for k, v in ans.items() if k not in ("error", "hint", "candidates")}
        if rest:
            print("detail: " + json.dumps(rest, ensure_ascii=False))
    elif ans is not None:
        print("error: %s" % ans)
    sys.exit(1)


def flat(d):
    if not d:
        return "-"
    if not isinstance(d, dict):
        return json.dumps(d, ensure_ascii=False)
    return ", ".join("%s: %s" % (k, v) for k, v in d.items())


def print_spec(spec):
    print("app: %s" % spec.get("app"))
    print("about: %s" % spec.get("about"))
    if spec.get("auth"):
        print("auth: %s" % spec["auth"])
    if spec.get("rules"):
        print("rules:")
        for r in spec["rules"]:
            print("  - %s" % r)
    print()
    for r in spec.get("routes", []):
        print("%s  %s %s" % (r.get("id"), r.get("method"), r.get("path")))
        print("  does: %s" % r.get("does"))
        print("  when: %s" % r.get("when"))
        if r.get("params"):
            print("  params: %s" % flat(r["params"]))
        if r.get("body"):
            print("  body: %s" % flat(r["body"]))
        if r.get("destructive"):
            print("  destructive: yes (dry_run by default)")
        if r.get("errors"):
            print("  errors: %s" % flat(r["errors"]))
        print()
    wf = spec.get("workflows") or []
    if wf:
        print("workflows:")
        for w in wf:
            print("  %s: %s" % (w.get("id"), w.get("when")))
            for i, s in enumerate(w.get("steps", []), 1):
                print("    %d. %s" % (i, s))


def main(argv):
    key_file = None
    as_json = apply = False
    pos = []
    i = 0
    while i < len(argv):
        a = argv[i]
        if a == "--key-file":
            i += 1
            if i >= len(argv):
                die("--key-file needs a value", 2)
            key_file = argv[i]
        elif a.startswith("--key-file="):
            key_file = a.split("=", 1)[1]
        elif a == "--json":
            as_json = True
        elif a == "--apply":
            apply = True
        elif a in ("-h", "--help"):
            print(USAGE)
            return 0
        else:
            pos.append(a)
        i += 1
    if len(pos) < 2:
        die(USAGE, 2)
    app, cmd, rest = pos[0], pos[1], pos[2:]
    url, key = load_app(app, key_file)

    if cmd == "spec":
        status, ans = request(url, key, "GET", "/api/agent")
        if status >= 400:
            show_error(status, ans)
        if as_json:
            print(json.dumps(ans, indent=2, ensure_ascii=False))
        else:
            print_spec(ans)
        return 0

    method = cmd.upper()
    if method not in METHODS:
        die("unknown command %r\n%s" % (cmd, USAGE), 2)
    if not rest:
        die("a path is required\n%s" % USAGE, 2)
    path, args = norm_path(rest[0]), rest[1:]

    if method == "GET":
        query = []
        for a in args:
            if "=" not in a:
                die("GET args must be k=v, got %r" % a, 2)
            k, v = a.split("=", 1)
            query.append((k, v))
        status, ans = request(url, key, method, path, query=query)
    else:
        if len(args) == 1 and args[0].lstrip().startswith("{"):
            try:
                body = json.loads(args[0])
            except ValueError as e:
                die("body is not valid JSON: %s" % e, 2)
            if not isinstance(body, dict):
                die("body must be a JSON object", 2)
        else:
            body = {}
            for a in args:
                if "=" not in a:
                    die("body args must be k=v, k:=json or one JSON object, got %r" % a, 2)
                k, v = a.split("=", 1)
                if k.endswith(":"):
                    body[k[:-1]] = parse_value(v)
                else:
                    body[k] = v
        body["dry_run"] = not apply
        status, ans = request(url, key, method, path, body=body)

    if status >= 400:
        show_error(status, ans)
    print(json.dumps(ans, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
