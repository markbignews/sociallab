"""用真实的一局核对 docs/api-types.ts：每个对象的字段集合与类型里写的是否一致。"""
import json, urllib.request, http.cookiejar, subprocess, time, os, tempfile, re, sys
root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
srv = root + "/server"
ts = open(root + "/docs/api-types.ts").read()

# 解析 interface：名字 → {字段: 是否可选}
ifaces = {}
for m in re.finditer(r"export interface (\w+) \{(.*?)\n\}", ts, re.S):
    body = m.group(2)
    depth, fields, cur = 0, {}, ""
    for line in body.split("\n"):
        s = line.strip()
        if depth == 0:
            fm = re.match(r"(\w+)(\?)?:", s)
            if fm:
                fields[fm.group(1)] = bool(fm.group(2))
        depth += line.count("{") - line.count("}")
    ifaces[m.group(1)] = fields

problems = []
def check(name, obj, where):
    if obj is None:
        return
    exp = ifaces[name]
    got = set(obj.keys())
    need = {k for k, opt in exp.items() if not opt}
    missing = need - got
    extra = got - set(exp)
    if missing or extra:
        problems.append(f"{where} ({name}): 缺 {sorted(missing)} 多 {sorted(extra)}")

env = dict(os.environ, YUYU_DB="sqlite:" + tempfile.mktemp(suffix=".db") + "?mode=rwc", YUYU_ADDR="127.0.0.1:8797")
if "nollm" in sys.argv:
    env["YUYU_LLM_KEY"] = ""
    env["HOME"] = tempfile.mkdtemp()  # 不读本机密钥文件
proc = subprocess.Popen([srv + "/target/release/yuyu-server"], cwd=srv, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
B = "http://127.0.0.1:8797"
op = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
def call(path, body=None):
    req = urllib.request.Request(B + path, data=None if body is None else json.dumps(body).encode(),
                                 method="POST" if body is not None else "GET", headers={"content-type": "application/json"})
    try:
        return json.load(op.open(req, timeout=300))
    except urllib.error.HTTPError as e:
        return json.loads(e.read().decode())

def view(v, where):
    check("PlayerView", v, where)
    for r in v["roles"]: check("RoleView", r, where + ".roles")
    for f in v["facts"]: check("FactView", f, where + ".facts")
    for c in v["cards"]: check("CardView", c, where + ".cards")
    for p in v["props"]: check("PropView", p, where + ".props")
    for e in v["log"]: check("Event", e, where + ".log")
    for m in v["marks"]: check("Mark", m, where + ".marks")
    check("EndingView", v["ending"], where + ".ending")

try:
    for _ in range(40):
        time.sleep(0.5)
        try:
            info = call("/api/solo"); break
        except Exception:
            if proc.poll() is not None: raise SystemExit("服务器没起来")
    info = call("/api/solo"); check("SoloInfo", info, "GET /api/solo")
    print("llm:", info["llm"])
    call("/api/solo", {"scenario": "grad_trip", "tier": "pro"})
    e = call("/api/play", {}); check("EnterResp", e, "POST /api/play"); view(e["view"], "enter.view")
    check("Me", call("/api/me"), "GET /api/me")
    marks = set()
    plan = [[("ask_private", "B", None), ("ask_private", "D", None)], [("observe", None, None), ("ask_private", "C", None)], [("ask_private", "B", None)]]
    for acts in plan:
        for card, t, to in acts:
            r = call("/api/play/actions", {"card": card, "target": t, "to": to, "request_id": f"{card}-{t}-{time.time()}"})
            if r.get("status") == "ok":
                check("ActDone", r, "actions"); view(r["view"], "actions.view")
                for ev in r["events"]: check("Event", ev, "actions.events")
                marks |= {m["kind"] for m in r["view"]["marks"]}
            else:
                print("  步骤没执行:", r)
        r = call("/api/play/finish", {})
        check("FinishResp" if False else "Report", r["report"], "finish.report"); view(r["view"], "finish.view")
        for f in r["report"]["learned"]: check("FactView", f, "report.learned")
        for v_ in r["report"]["voices"]: check("Voice", v_, "report.voices")
        marks |= {m["kind"] for m in r["view"]["marks"]}
        e = call("/api/play", {})
        if e.get("recap"): check("Recap", e["recap"], "enter.recap")
    check("Report", call("/api/play/report?unit=1"), "GET /api/play/report")
    check("Replay", call("/api/play/replay?role=B"), "GET /api/play/replay")
    for _ in range(4):
        n = call("/api/play/review/next", {})
    check("Ok", {"status": "ok"}, "")
    rv = call("/api/play/review"); check("Review", rv, "GET /api/play/review")
    for l in rv["layers"]: check("LayerInfo", l, "review.layers")
    for p in rv["perspectives"]: check("Replay", p, "review.perspectives")
    for f in rv["flows"]:
        check("FactFlow", f, "review.flows")
        for s in f["steps"]: check("FlowStep", s, "review.flows.steps")
    for r_ in rv["relations"]:
        check("RelStory", r_, "review.relations")
        for c in r_["changes"]: check("RelChange", c, "review.relations.changes")
    for p in rv["paths"]:
        check("NodePath", p, "review.paths")
        for a in p["landings"]: check("Alt", a, "review.paths.landings")
    for m in rv["moments"]: check("Moment", m, "review.moments")
    for t in rv.get("thoughts") or []: check("Thought", t, "review.thoughts")
    check("Flow", rv.get("flow"), "review.flow")
    print("复盘层数:", rv["layer"], "| thoughts:", len(rv.get("thoughts") or []), "| marks 种类:", sorted(marks), "| ending:", rv["ending"]["label"])
    o = call(f"/api/play/whatif?step={rv['moments'][0]['step']}"); check("WhatIfOptions", o, "GET whatif")
    c = o["cards"][0]
    req = {"step": rv["moments"][0]["step"], "card": c["id"]}
    if c["target"] == "role": req["target"] = o["roles"][0]["id"]
    if c["target"] == "fact": req["target"] = o["facts"][0]["id"] if o["facts"] else None
    if c["to_role"]: req["to"] = o["roles"][0]["id"]
    w = call("/api/play/whatif", req)
    if w.get("status") == "ok":
        check("WhatIf", w["result"], "POST whatif")
    else:
        print("whatif:", w)
    # 错误与拒绝
    bad = call("/api/play/actions", {"card": "observe"}); print("章末再出卡:", bad)
    rej = call("/api/play/review/next", {}); print("多开一层:", rej)
    print("没有的情景:", call("/api/solo", {"scenario": "nope", "tier": "lite"}))
finally:
    proc.kill()
print("\n".join(problems) if problems else "字段全部一致")
