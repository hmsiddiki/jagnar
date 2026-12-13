#!/usr/bin/env python3
"""The release gate (PLAN-RUNNER-V2 step 46): the gate plans run side by side on one test master.

usage: python3 -I gate.py <data dir of the test master> <run folder> [plan folder ...]

For each plan (default: every g* folder beside this file) the script makes a scratch project in <run folder>
(seed files, PLAN.md, one git commit), adds it to the master, and goes through the window's start the same way:
the plan's judge reads the plan, the plan agent proposes the start form, the form is signed (grants and checks
yes, a choice gets its first quick pick or is left to the steps, a secret from the plan's answers.json), and the
run starts with the owner's last kept run start (agent, models, mode). The model questions the window asks go to
the agent CLI (`claude -p`) with the start's planner model. Owner questions raised during the run are answered
once with the plan's "reply" (and confirmed when the answer comes back as a card).

Per plan it reports: steps done and set aside, form items asked, owner questions in the run, send-backs (with their
reasons, to read for report-only items), cost. Everything goes to <run folder>/gate-report.json.
"""
import json, os, shutil, socket, sqlite3, subprocess, sys, threading, time

HERE = os.path.dirname(os.path.abspath(__file__))
DATA, RUN = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
PLANS = sys.argv[3:] or sorted(d for d in os.listdir(HERE) if d.startswith("g") and os.path.isdir(os.path.join(HERE, d)))
T0 = time.time()
os.makedirs(RUN, exist_ok=True)
LOG = open(os.path.join(RUN, "gate.log"), "a")
LOCK = threading.Lock()


def log(*a):
    line = "[%6.0f] " % (time.time() - T0) + " ".join(str(x) for x in a)
    with LOCK:
        print(line, flush=True)
        LOG.write(line + "\n")
        LOG.flush()


def call(cmd, args=None, timeout=300):
    m = json.load(open(os.path.join(DATA, "master.json")))
    s = socket.create_connection(("127.0.0.1", m["port"]), timeout=timeout)
    f = s.makefile("rw")
    f.write(json.dumps({"token": m["token"], "from": "cli"}) + "\n")
    f.write(json.dumps({"id": 1, "cmd": cmd, "args": args or {}}) + "\n")
    f.flush()
    try:
        for line in f:
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            if msg.get("id") == 1:
                if msg.get("err") is not None and "ok" not in msg:
                    raise RuntimeError(f"{cmd}: {msg['err']}")
                return msg.get("ok")
    finally:
        s.close()
    raise RuntimeError(cmd + ": no answer")


def kept_start():
    d = os.path.join(DATA, "run-starts")
    fs = sorted((os.path.join(d, x) for x in os.listdir(d) if x.endswith(".json")), key=os.path.getmtime)
    k = json.load(open(fs[-1]))
    k["rules"] = {}
    return k


START = kept_start()
PLANNER = START.get("plannerModel") or START.get("defaultModel") or "claude-sonnet-5-5"
CLAUDE = shutil.which("claude", path=os.path.expanduser("~/.local/bin") + os.pathsep + os.environ.get("PATH", ""))


def ask(root, prompt):
    """One model question, as the window's planner.ask: read-only tools in the project folder."""
    r = subprocess.run([CLAUDE, "-p", "--model", PLANNER, "--output-format", "text",
                        "--allowedTools", "Read", "Grep", "Glob"],
                       input=prompt, capture_output=True, text=True, cwd=root, timeout=1800)
    if r.returncode != 0:
        raise RuntimeError("model question failed: " + (r.stderr or r.stdout)[-400:])
    return r.stdout


def make_project(name):
    src = os.path.join(HERE, name)
    root = os.path.join(RUN, name)
    if os.path.exists(root):
        raise SystemExit(f"{root} exists already: give a new run folder")
    os.makedirs(root)
    if os.path.isdir(os.path.join(src, "seed")):
        shutil.copytree(os.path.join(src, "seed"), root, dirs_exist_ok=True)
    shutil.copy(os.path.join(src, "PLAN.md"), os.path.join(root, "PLAN.md"))
    g = ["git", "-c", "user.name=Gate Test", "-c", "user.email=gate@test.invalid"]
    subprocess.run(["git", "init", "-q"], cwd=root, check=True)
    subprocess.run(["git", "add", "-A"], cwd=root, check=True)
    subprocess.run(g + ["commit", "-qm", "start"], cwd=root, check=True)
    os.makedirs(os.path.join(RUN, "gate-shared"), exist_ok=True)
    return root, call("projects_add", {"path": root})


def sign_form(pid, root, answers):
    f = call("plan_run_start_form", {"projectId": pid, "file": "PLAN.md"})
    if not f.get("plan"):
        raise RuntimeError("not a v2 plan")
    if f.get("needsRead"):
        q = call("plan_run_judge_read_prompt", {"projectId": pid, "file": "PLAN.md"})
        took = call("plan_run_judge_read_take", {"projectId": pid, "file": "PLAN.md", "answer": ask(root, q)})
        log(pid[:8], "judge read:", json.dumps(took)[:200])
    q = call("plan_run_start_form_prompt", {"projectId": pid, "file": "PLAN.md"})
    form = call("plan_run_start_form_propose", {"projectId": pid, "file": "PLAN.md", "answer": ask(root, q)})
    later = set(form.get("later") or [])
    items = [i for i in form.get("items", []) if i["kind"] != "never" and not i.get("answer") and i["id"] not in later]
    out = []
    for i in items:
        opts = [o for o in (i.get("body") or {}).get("options") or [] if isinstance(o, str) and o]
        if i["kind"] in ("grant", "check"):
            out.append({"id": i["id"], "answer": "yes", "values": {}})
        elif i["kind"] == "choice":
            out.append({"id": i["id"], "answer": "given", "values": {"answer": opts[0]}} if opts
                       else {"id": i["id"], "answer": "skip", "values": {}})
        elif all(n in answers["secrets"] for n in i.get("secrets") or []) and i.get("secrets"):
            out.append({"id": i["id"], "answer": "given", "values": {n: answers["secrets"][n] for n in i["secrets"]}})
        elif (i.get("body") or {}).get("found"):
            out.append({"id": i["id"], "answer": "found", "values": {}})
        else:
            out.append({"id": i["id"], "answer": "skip", "values": {}})
    call("plan_run_start_form_sign", {"projectId": pid, "file": "PLAN.md", "answers": out})
    return [{"kind": i["kind"], "words": i["words"][:160], "answer": a["answer"]} for i, a in zip(items, out)]


def open_blockers(pid):
    with sqlite3.connect(os.path.join(DATA, "jagnar.db"), timeout=10) as c:
        return c.execute("select b.id, b.kind, b.detail from v2_blockers b join v2_plans p on p.id=b.plan_id "
                         "where p.project_id=? and b.status='open'", (pid,)).fetchall()


def run_plan(name, result):
    try:
        answers = json.load(open(os.path.join(HERE, name, "answers.json")))
        root, proj = make_project(name)
        pid = proj["id"]
        log(name, "project", pid)
        form = sign_form(pid, root, answers)
        log(name, "form signed:", len(form), "items")
        st = json.loads(json.dumps(START))
        st.update({"projectName": name, "file": "PLAN.md", "resume": None, "checkFirst": None})
        o = st.setdefault("options", {})
        o.update({"fromLine": 0, "onlyOne": False, "budgetUsd": 0, "mode": "auto"})
        for k in ("waitBefore", "extraChecks", "ranges"):
            o.pop(k, None)
        st.setdefault("turns", {})["baseUrl"] = ""
        call("plan_run_start", {"projectId": pid, "start": st})
        asked, seen, t, idle_was = [], set(), time.time(), False
        while time.time() - t < 3 * 3600:
            time.sleep(15)
            answered = False
            for bid, kind, detail in open_blockers(pid):
                if bid in seen:
                    continue
                seen.add(bid)
                asked.append({"kind": kind, "detail": detail[:300]})
                log(name, "OWNER QUESTION", kind, detail[:200])
                r = call("plan_run_v2_answer", {"projectId": pid, "blockerId": bid, "act": "reply",
                                                "words": answers["reply"]}, timeout=600)
                if r and r.get("kind") == "card":
                    call("plan_run_v2_answer", {"projectId": pid, "blockerId": bid, "act": "reply", "words": "yes"},
                         timeout=600)
                answered = True
            # A run that only waits for the owner is not busy: it counts as ended only when nothing is open for the owner.
            idle = pid not in (call("plan_run_active") or []) and not answered and not open_blockers(pid)
            if idle and idle_was and time.time() - t > 60:
                break
            idle_was = idle
        lines = call("plan_run_v2_timeline", {"projectId": pid, "file": "PLAN.md", "after": 0, "size": 100000}).get("lines", [])
        ev = lambda n: [l for l in lines if l.get("event") == n]
        ended = ev("run_ended")
        result.update({
            "plan": name, "project": pid,
            "form_items": form,
            "owner_questions": asked,
            "done": [l.get("step") for l in ev("step_done")],
            "set_aside": [(l.get("step"), (l.get("text") or "")[:200]) for l in ev("step_set_aside")],
            "send_backs": [(l.get("step"), (l.get("text") or "")[:300]) for l in ev("sent_back")],
            "ended": [(l.get("text") or "") for l in ended],
        })
    except Exception as e:  # one plan's failure is reported, the others go on
        result.update({"plan": name, "error": str(e)})
    log(name, "RESULT", json.dumps(result)[:600])


results = [{} for _ in PLANS]
threads = [threading.Thread(target=run_plan, args=(n, r)) for n, r in zip(PLANS, results)]
for th in threads:
    th.start()
    time.sleep(5)
for th in threads:
    th.join()
json.dump(results, open(os.path.join(RUN, "gate-report.json"), "w"), indent=1)
for r in results:
    print("GATE", r.get("plan"), "| done", r.get("done"), "| set aside", len(r.get("set_aside") or []),
          "| form", len(r.get("form_items") or []), "| questions", len(r.get("owner_questions") or []),
          "| send-backs", len(r.get("send_backs") or []), "|", (r.get("ended") or [r.get("error")])[-1])
