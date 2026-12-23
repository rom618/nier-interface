#!/usr/bin/env python3
import argparse
import datetime
import html
import json
import re
import subprocess
import sys
import os
import time

CLIENT = os.environ.get("NIER_AGENT_CLIENT") or os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.realpath(__file__)))), "nier", "scripts", "agent-client.py")
TODAY = datetime.date.today().isoformat()
TAG = f"item-triage {TODAY}"
SURE = {"done", "test", "step", "meta", "dup", "agent", "move", "reword"}
CLOSING = {"done", "test", "step", "meta", "dup", "close"}
SECTIONS = [
    ("ask", "Your decision", True),
    ("keep", "Only you can do it", True),
    ("close", "I suggest closing", False),
    ("agent", "An agent does it", False),
    ("dup", "Duplicates", False),
    ("move", "Moves to another topic", False),
    ("other", "For another machine's Nier", False),
]
CHOICES = [("now", "do now"), ("later", "later"), ("drop", "drop"), ("done", "done already")]


def call(args, apply=False):
    cmd = [CLIENT, "nier"] + args + (["--apply"] if apply else [])
    for _ in range(2):
        r = subprocess.run(cmd, capture_output=True, text=True)
        if r.returncode == 0:
            return True, r.stdout
        time.sleep(3)
    return False, (r.stdout + r.stderr).strip()[:300]


def get(path):
    ok, out = call(["GET", path])
    if not ok:
        sys.exit(f"GET {path} failed: {out}")
    return json.loads(out)


def topics():
    return {t["id"]: t for t in get("/topics")}


def open_items(topic=None):
    path = "/items?limit=2000" + (f"&topic={topic}" if topic else "")
    d = get(path)
    return [i for i in (d["items"] if isinstance(d, dict) else d) if i["owner"] == "person"]


def cmd_list(a):
    tp = topics()
    now = time.time() * 1000
    out = []
    for i in sorted(open_items(a.topic), key=lambda x: (x["topic_id"], x["id"])):
        t = tp.get(i["topic_id"], {})
        out.append({
            "id": i["id"], "topic": i["topic_id"], "topic_name": t.get("name", "?"),
            "topic_status": t.get("status") or t.get("state") or "", "kind": i["kind"],
            "age_days": int((now - i["created"]) / 86400000), "text": i["text"],
        })
    json.dump(out, sys.stdout, indent=1, ensure_ascii=True)
    print()


def load_state(path):
    if not path:
        return {}, {}
    s = json.load(open(path))
    s = s.get("state", s)
    ticks = {k.split(":d", 1)[1]: v for k, v in s.items() if ":tri:d" in k or k.startswith("tri:d")}
    notes = {k.split(":n", 1)[1]: v for k, v in s.items() if (":tri:n" in k or k.startswith("tri:n")) and v}
    return ticks, notes


def cmd_apply(a):
    verdicts = json.load(open(a.verdicts))
    ticks, notes = load_state(a.state)
    items = {str(i["id"]): i for i in open_items()}
    log, kept = [], []

    def note(i, why):
        return f"{TAG}: {why}"

    def close(i, why):
        ok, out = call(["POST", f"/items/{i}/close", json.dumps({"note": note(i, why)})], a.apply)
        log.append({"id": i, "do": "close", "ok": ok, "why": why, "out": out[:200]})
        print(f"{i} close {'ok' if ok else 'FAILED'}: {why}")

    def to_agent(i, it, text):
        ok, out = call(["POST", "/items", json.dumps({"kind": it["kind"] if it["kind"] in ("later", "check") else "later",
                                                      "owner": "agent", "topic": str(it["topic_id"]), "text": text[:2000]})], a.apply)
        log.append({"id": i, "do": "agent", "ok": ok, "out": out[:200]})
        print(f"{i} to agent {'ok' if ok else 'FAILED'}")
        if ok:
            close(i, f"handed to the agent of topic {it['topic_id']}")

    for i, v in verdicts.items():
        it = items.get(str(i))
        if not it:
            log.append({"id": i, "skip": "not open or not the user's"})
            continue
        verdict, why = v.get("v"), v.get("why", "")
        tick, rnote = ticks.get(str(i)), notes.get(str(i))
        if a.state is None and verdict not in SURE:
            kept.append(i)
            continue
        if tick in ("drop", "done"):
            close(i, f"the user: {tick}" + (f" ({rnote})" if rnote else ""))
        elif tick == "later":
            kept.append(i)
        elif tick == "now":
            if verdict == "keep" and not rnote:
                kept.append(i)
            else:
                to_agent(i, it, f"the user {TODAY} (item-triage) says do it now" + (f": \"{rnote}\"" if rnote else "")
                         + f". Do every step you can; only what needs the user goes back to them as one item. Original item #{i}: {it['text']}")
        elif verdict in CLOSING:
            close(i, why + (f" (duplicate of #{v['into']})" if verdict == "dup" and v.get("into") else ""))
        elif verdict == "agent":
            to_agent(i, it, v.get("text") or it["text"])
        elif verdict == "move":
            ok, out = call(["POST", f"/items/{i}/update", json.dumps({"topic": str(v["topic"])})], a.apply)
            log.append({"id": i, "do": "move", "ok": ok, "out": out[:200]})
            print(f"{i} move to {v['topic']} {'ok' if ok else 'FAILED'}")
        elif verdict == "reword":
            ok, out = call(["POST", f"/items/{i}/update", json.dumps({"text": v["text"]})], a.apply)
            log.append({"id": i, "do": "reword", "ok": ok, "out": out[:200]})
            print(f"{i} reword {'ok' if ok else 'FAILED'}")
            kept.append(i)
        else:
            kept.append(i)
        if rnote and tick not in ("now",):
            log.append({"id": i, "user_note": rnote})
            print(f"{i} the user's note: {rnote}")
    if a.log:
        json.dump(log, open(a.log, "w"), indent=1)
    print("kept open:", sorted(kept, key=int))
    print("applied" if a.apply else "dry run, nothing written: add --apply")


def esc(s):
    s = html.escape(s).encode("ascii", "xmlcharrefreplace").decode()
    return re.sub(r"`([^`]+)`", r"<code>\1</code>", s)


def cmd_page(a):
    verdicts = json.load(open(a.verdicts))
    tp = topics()
    items = {str(i["id"]): i for i in open_items()}
    groups = {}
    for i, v in verdicts.items():
        if str(i) in items and v.get("v") in dict((s, 1) for s, _, _ in SECTIONS):
            if a.all or v["v"] not in SURE:
                groups.setdefault(v["v"], []).append((items[str(i)], v))
    secs, total = [], 0
    for key, title, opened in SECTIONS:
        rows = []
        for it, v in sorted(groups.get(key, []), key=lambda x: (tp.get(x[0]["topic_id"], {}).get("name", ""), x[0]["id"])):
            iid = it["id"]
            total += 1
            radios = "".join(f'<label class="c c-{c}"><input type="radio" name="d{iid}" value="{c}"><span>{l}</span></label>' for c, l in CHOICES)
            rows.append(
                f'<li class="it" data-id="{iid}"><div class="meta"><span>#{iid}</span><span class="tn">{esc(tp.get(it["topic_id"], {}).get("name", "?"))}</span>'
                f'<span>{datetime.date.fromtimestamp(it["created"] / 1000).isoformat()}</span></div>'
                f'<div class="txt">{esc(it["text"])}</div>'
                + (f'<div class="why">{esc(v["why"])}</div>' if v.get("why") else "")
                + f'<div class="ch">{radios}</div><input class="nt" type="text" placeholder="note (optional)" data-n="{iid}"></li>')
        if rows:
            secs.append(f'<details class="sec"{" open" if opened else ""}><summary><b>{esc(title)}</b> <span class="cnt"></span></summary><ul>{"".join(rows)}</ul></details>')
    page = PAGE.replace("@@N@@", str(total)).replace("@@DATE@@", TODAY).replace("@@SECTIONS@@", "".join(secs))
    open(a.out, "w").write(page)
    print(total, "items on", a.out)


PAGE = """<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Open items triage</title>
<style>
:root{--bg:#f7f7f5;--card:#fff;--fg:#222;--mut:#777;--line:#e3e3df;--acc:#3b6ea5;--now:#2e7d4f;--later:#8a6d1f;--drop:#a33;--done:#555}
@media (prefers-color-scheme:dark){:root{--bg:#17181a;--card:#202225;--fg:#ddd;--mut:#999;--line:#33363a;--acc:#7aa7d9;--now:#5cbf85;--later:#d1b25a;--drop:#e07070;--done:#aaa}}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--fg);font:15px/1.45 system-ui,sans-serif}
main{max-width:860px;margin:0 auto;padding:16px 16px 96px}
h1{font-size:20px;margin:4px 0}
.lead{color:var(--mut);margin:0 0 12px}
.sec{margin:14px 0;background:var(--card);border:1px solid var(--line);border-radius:8px}
.sec summary{padding:10px 12px;cursor:pointer}
.cnt{color:var(--mut);font-size:13px}
ul{list-style:none;margin:0;padding:0}
.it{border-top:1px solid var(--line);padding:10px 12px}
.it.decided{opacity:.55}
.meta{display:flex;gap:8px;font-size:12px;color:var(--mut);margin-bottom:3px}
.tn{padding:0 6px;border-radius:9px;border:1px solid var(--line)}
.txt{overflow-wrap:anywhere}
code{font-size:13px;background:var(--bg);padding:0 3px;border-radius:3px}
.why{font-size:13px;color:var(--mut);margin-top:4px;border-left:3px solid var(--acc);padding-left:6px}
.ch{display:flex;flex-wrap:wrap;gap:6px;margin-top:8px}
.c input{position:absolute;opacity:0}
.c span{display:inline-block;padding:3px 10px;border:1px solid var(--line);border-radius:14px;font-size:13px;cursor:pointer}
.c-now input:checked+span{background:var(--now);color:#fff;border-color:var(--now)}
.c-later input:checked+span{background:var(--later);color:#fff;border-color:var(--later)}
.c-drop input:checked+span{background:var(--drop);color:#fff;border-color:var(--drop)}
.c-done input:checked+span{background:var(--done);color:#fff;border-color:var(--done)}
.nt{width:100%;margin-top:6px;font:inherit;font-size:13px;padding:4px 6px;border:1px solid var(--line);border-radius:5px;background:var(--bg);color:var(--fg)}
</style></head><body><main>
<h1>Open items triage</h1>
<p class="lead">@@N@@ items, @@DATE@@. Open sections need you. In folded sections my suggestion applies unless you tick something. do now: sent to its topic's agent (with your note); later: stays; drop and done already: closed.</p>
@@SECTIONS@@
</main>
<script>
const K=k=>"tri:"+k;
function ld(k){try{return localStorage.getItem(K(k))}catch(e){return null}}
function sv(k,v){try{v?localStorage.setItem(K(k),v):localStorage.removeItem(K(k))}catch(e){}}
const items=[...document.querySelectorAll('.it')];
items.forEach(li=>{
 const id=li.dataset.id;
 const d=ld('d'+id); if(d){const r=li.querySelector('input[value="'+d+'"]'); if(r) r.checked=true;}
 const ni=li.querySelector('.nt'); const n=ld('n'+id); if(n) ni.value=n;
 li.querySelectorAll('input[type=radio]').forEach(r=>r.addEventListener('click',()=>{
  if(ld('d'+id)===r.value){r.checked=false;sv('d'+id,null)}else sv('d'+id,r.value);upd();}));
 ni.addEventListener('input',()=>sv('n'+id,ni.value.trim()));
});
function upd(){
 items.forEach(li=>li.classList.toggle('decided',!!ld('d'+li.dataset.id)));
 document.querySelectorAll('.sec').forEach(s=>{const l=[...s.querySelectorAll('.it')];
  s.querySelector('.cnt').textContent=l.filter(x=>!ld('d'+x.dataset.id)).length+' of '+l.length+' undecided';});
}
if(window.plans&&window.plans.on) window.plans.on(()=>{items.forEach(li=>{const d=ld('d'+li.dataset.id);li.querySelectorAll('input[type=radio]').forEach(r=>r.checked=r.value===d)});upd()});
upd();
</script></body></html>
"""


def main():
    p = argparse.ArgumentParser(description="Triage the user's open Nier items through the agent routes.")
    sub = p.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("list", help="the user's open items as JSON (id, topic, topic_name, topic_status, kind, age_days, text)")
    s.add_argument("--topic")
    s = sub.add_parser("apply", help="apply verdicts.json (dry run unless --apply); with --state, the user's ticks win")
    s.add_argument("verdicts")
    s.add_argument("--state", help="state JSON: the page's saved ticks, or {\"tri:d<id>\": now|later|drop|done, \"tri:n<id>\": note} built from form answers")
    s.add_argument("--log", help="write a JSON log here")
    s.add_argument("--apply", action="store_true")
    s = sub.add_parser("page", help="write the checklist page for the verdicts the user must see")
    s.add_argument("verdicts")
    s.add_argument("out")
    s.add_argument("--all", action="store_true", help="also show the sure verdicts")
    a = p.parse_args()
    {"list": cmd_list, "apply": cmd_apply, "page": cmd_page}[a.cmd](a)


if __name__ == "__main__":
    main()
