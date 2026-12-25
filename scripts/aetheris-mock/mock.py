#!/usr/bin/env python3
"""A fake Aetheris instance (the web server's public routes) for running eDEX-DE against.

Implements the subset of the Aetheris app protocol eDEX-DE's `aetheris-client` uses
(~/Projects/aetheris-app/docs/protocol.md, docs/aetheris-owner-settings-spec.md): the instance check,
the device, the thread list with group rooms, events, the event stream (SSE), the device channel,
writing, control, questions, presence, usage, settings, attachments, and the owner-settings routes
(devices, guests, groups, audit, owner/instance). All data is fictional and kept in memory, so POSTs
change what later GETs return. No dependencies beyond the standard library.

    MOCK_PORT=8787 MOCK_TOKEN=mock-token MOCK_LIVE=1 python3 scripts/aetheris-mock/mock.py

Env: MOCK_PORT (default 8787; PORT is accepted too), MOCK_TOKEN (default "mock-token"), MOCK_LIVE=1
(a worker turn streams in project:aurora-site every few seconds), MOCK_QUIET=1 (no request log),
MOCK_CONTROL_LOG (default /tmp/aemock/control.log: one JSON line per owner-control call, see below).

Owner controls (protocol "Owner controls"): GET /api/a/control, POST /api/a/control/hold,
/api/a/control/stop-agents, /api/a/control/read-now. Each call (and each threads/<id>/control) is
appended to MOCK_CONTROL_LOG and kept in memory for GET /mock/control-log, so a click in eDEX can be
checked against the method, path and body the web app sends. Three messages wait for Aetheris at start
(MOCK_PENDING) so "Read now" shows.

Message tags (like the app's own mock backend): "#silent" is echoed and never answered, "#noreply"
runs a turn that ends without a reply, "#stall" starts a turn and goes quiet.
"""

import datetime as _dt
import itertools
import json
import os
import queue
import random
import sys
import threading
import time
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(os.environ.get("MOCK_PORT") or os.environ.get("PORT") or 8787)
TOKEN = os.environ.get("MOCK_TOKEN", "mock-token")
LIVE = os.environ.get("MOCK_LIVE") == "1"
QUIET = os.environ.get("MOCK_QUIET") == "1"
PING_S = 10
VERSION = "v0.5.31-mock"

LOCK = threading.RLock()
SUBS = set()  # queue.Queue per open /api/a/stream
CHANNELS = set()  # queue.Queue per open /api/device/channel
EVENTS = []
_ids = itertools.count(1000)


def now():
    return time.time()


def rid(prefix, n=6):
    return prefix + "".join(random.choice("0123456789abcdef") for _ in range(n))


def next_sunday_7am():
    d = _dt.datetime.now().replace(hour=7, minute=0, second=0, microsecond=0)
    days = (6 - d.weekday()) % 7 or 7  # Monday=0 … Sunday=6
    return (d + _dt.timedelta(days=days)).timestamp()


# --------------------------------------------------------------------------------------------- data

ME = {"id": 13, "name": "mock-desktop", "kind": "desktop",
      "scopes": ["chat", "status", "notify", "ui", "admin"], "caps": [], "expires_at": None}

T0 = now()


def wk(wid, kind, state, turns, steps, task, activity="", jobs=0, waiting=(), last_ago=60):
    return {"id": wid, "kind": kind, "state": state, "turns": turns, "steps": steps, "task": task,
            "activity": activity, "background": {"jobs": jobs, "waiting_on": list(waiting)},
            "last_activity": T0 - last_ago}


def proj(key, title, cwd, worker, paused=False, state="active", archived=False):
    return {"id": f"project:{key}", "kind": "project", "title": title, "project": key, "cwd": cwd,
            "worker": worker, "paused": paused, "state": state, "archived": archived}


THREADS = {
    "main": {"id": "main", "kind": "main", "title": "Aetheris", "project": None, "cwd": None,
             "worker": None, "paused": False},
}
for t in [
    proj("aurora-site", "aurora-site", "~/Projects/aurora-site",
         wk("w7c3d", "builder", "running", 9, 214, "Rebuild the gallery page with lazy-loaded images",
            "14 steps this turn, last activity 0 min ago: `Bash` pnpm build", last_ago=5)),
    proj("tidepool", "Tidepool", "~/Projects/tidepool",
         wk("w1a2b", "builder", "background", 12, 340, "Fix the sync conflict resolver",
            "Waiting on cargo test, gh run watch", jobs=2, waiting=("cargo test", "gh run watch"),
            last_ago=40)),
    proj("nightjar-cli", "nightjar-cli", "~/Projects/nightjar-cli",
         wk("w5e6f", "planner", "idle", 3, 41, "Plan the v2 config format", last_ago=3600)),
    proj("orchard-api", "orchard-api", "~/Projects/orchard-api",
         wk("w9e01", "builder", "suspended", 4, 52, "Add pagination to /v1/harvests", last_ago=86400),
         paused=True, state="paused"),
    proj("cei", "CEI", "~/Clients/cei",
         wk("w2c4e", "builder", "running", 6, 133, "Migrate the intake form to the new CRM",
            "6 steps this turn, last activity 1 min ago: `Edit` src/forms/intake.tsx", last_ago=70)),
    proj("red-wagon-rentals", "Red Wagon Rentals", "~/Clients/red-wagon-rentals",
         wk("w3d5f", "builder", "idle", 21, 610, "Booking calendar polish", last_ago=7200)),
    proj("andrew-aetheris", "andrew-aetheris", "~/Clients/andrew-aetheris",
         wk("w4e6a", "builder", "background", 2, 37, "Stand up a staging instance",
            "Active 1 min ago", last_ago=75)),
    proj("lackner-boot", "lackner-boot", "~/Clients/lackner/boot",
         wk("w6f7b", "builder", "suspended", 5, 98, "Netboot image for the shop PCs", last_ago=172800)),
    proj("sixinone-docker", "sixinone-docker", "~/Clients/lackner/sixinone-docker",
         wk("w8a9c", "builder", "background", 8, 176, "Compose stack health checks",
            "Waiting on docker compose up", jobs=1, waiting=("docker compose up",), last_ago=20)),
    proj("multiforge", "multiforge", "~/MultiForge", None, state="done", archived=True),
]:
    THREADS[t["id"]] = t

GROUPS = {
    "andrew": {"id": "andrew", "name": "Andrew", "rules": "Be concise. Nothing ships to production without Ari.",
               "default_agent": "andrew-aetheris", "parent_id": None,
               "agents": ["andrew-aetheris", "cei", "red-wagon-rentals"], "created_at": T0 - 40 * 86400,
               "permissions": {"default": {"edit": "ask", "push": "ask"}, "guest:1": {"answer": "allow"}},
               "sync": {"ok": True, "at": T0 - 600}},
    "lackner-lgi": {"id": "lackner-lgi", "name": "Lackner/LGI", "rules": "",
                    "default_agent": "lackner-boot", "parent_id": "andrew",
                    "agents": ["lackner-boot", "sixinone-docker"], "created_at": T0 - 12 * 86400,
                    "permissions": {}, "sync": {"ok": True, "at": T0 - 600}},
}
GUESTS = {
    1: {"id": 1, "name": "Andrew", "email": "andrew@example.com", "status": "active", "session_gen": 1,
        "created_at": T0 - 40 * 86400, "last_seen": T0 - 1800, "has_password": True, "passkeys": 1,
        "groups": ["andrew"], "invite": None},
    2: {"id": 2, "name": "Sam Ortiz", "email": None, "status": "active", "session_gen": 0,
        "created_at": T0 - 10 * 86400, "last_seen": T0 - 3 * 86400, "has_password": False, "passkeys": 1,
        "groups": ["lackner-lgi"], "invite": None},
    3: {"id": 3, "name": "Jordan", "email": "jordan@example.org", "status": "suspended", "session_gen": 2,
        "created_at": T0 - 30 * 86400, "last_seen": T0 - 20 * 86400, "has_password": True, "passkeys": 0,
        "groups": [], "invite": None},
    4: {"id": 4, "name": "Priya", "email": None, "status": "active", "session_gen": 0,
        "created_at": T0 - 3600, "last_seen": None, "has_password": False, "passkeys": 0,
        "groups": ["lackner-lgi"], "invite": {"expires_at": T0 + 6 * 86400}},
}
TOKENS = {
    1: {"id": 1, "guest_id": 1, "name": "Andrew's Claude", "status": "active", "created_at": T0 - 20 * 86400,
        "expires_at": T0 + 70 * 86400, "last_used": T0 - 5400, "groups": ["andrew"]},
}
DEVICES = {
    13: {**ME, "caps": ["exec", "screenshot", "clipboard", "notify", "open_url", "ui"],
         "created_at": T0 - 60 * 86400, "last_seen": T0, "online": True},
    7: {"id": 7, "name": "Pixel 9", "kind": "android", "scopes": ["chat", "status", "notify", "phone"],
        "caps": ["phone", "voice", "open_url"], "created_at": T0 - 120 * 86400, "last_seen": T0 - 300,
        "expires_at": None, "online": False},
    8: {"id": 8, "name": "Pixel Watch", "kind": "wear", "scopes": ["chat", "status", "notify"], "caps": [],
        "created_at": T0 - 100 * 86400, "last_seen": T0 - 900, "expires_at": None, "online": False},
    11: {"id": 11, "name": "old-laptop", "kind": "desktop", "scopes": ["chat", "status", "notify", "exec"],
         "caps": ["exec", "notify"], "created_at": T0 - 200 * 86400, "last_seen": T0 - 25 * 86400,
         "expires_at": T0 + 9 * 86400, "online": False},
}
AUDIT = [
    {"ts": T0 - 60, "source": "backend", "action": "tool.blocked", "actor": "guest:1", "group": "andrew",
     "detail": "cei: Bash git push origin main (push=ask, waiting for Ari)", "ip": None},
    {"ts": T0 - 1800, "source": "web", "action": "auth.login", "actor": "guest:1", "group": None,
     "detail": "Andrew (passkey)", "ip": "198.51.100.23"},
    {"ts": T0 - 3600, "source": "web", "action": "guest.invite_created", "actor": "owner", "group": None,
     "detail": "Priya", "ip": "203.0.113.5"},
    {"ts": T0 - 7200, "source": "web", "action": "guest.group_added", "actor": "owner", "group": "lackner-lgi",
     "detail": "Priya", "ip": "203.0.113.5"},
    {"ts": T0 - 86400, "source": "backend", "action": "redaction", "actor": "guest:2", "group": "lackner-lgi",
     "detail": "1 secret-looking string removed from a reply", "ip": None},
    {"ts": T0 - 3 * 86400, "source": "web", "action": "device.scopes", "actor": "owner", "group": None,
     "detail": "mock-desktop: chat status notify ui admin", "ip": "203.0.113.5"},
    {"ts": T0 - 20 * 86400, "source": "web", "action": "guest.suspended", "actor": "owner", "group": None,
     "detail": "Jordan", "ip": "203.0.113.5"},
]
SETTINGS = {"voiceReplies": False, "dictation": False, "showThinking": False, "notifyQuestions": True}
USAGE = {
    "enabled": True, "known": True, "level": "green", "used": 57.0, "budget": 60.0, "day": 5,
    "resets_at": next_sunday_7am(), "source": "claude", "fable": 22.0, "as_of": T0 - 300,
    "max_running": 6, "queued": 0, "queue": [],
    "priority_projects": ["aurora-site", "cei", "tidepool"], "priority_chosen": True, "overrides": {},
    "non_priority": "run", "budget_paused": [], "throttle_order": [],
    "line": "usage governor: green, 57% used vs 60% pace", "error": None,
}
QUESTIONS = {}
PRESENCE = {}  # client -> until
ATTACHMENTS = {}
LIVE_TURNS = {}  # thread -> {"turn", "stop"}

CONTROL_LOG_PATH = os.environ.get("MOCK_CONTROL_LOG", "/tmp/aemock/control.log")
CONTROL_LOG = []  # {"ts", "method", "path", "body", "status"} per owner-control call
NO_HOLD = {"active": False, "since": None, "by": "", "reason": "", "source": ""}
CONTROL = {"hold": dict(NO_HOLD), "pending": int(os.environ.get("MOCK_PENDING") or 3), "busy": False,
           "activity": ""}


def log_control(method, path, body, status):
    rec = {"ts": now(), "method": method, "path": path, "body": body, "status": status}
    with LOCK:
        CONTROL_LOG.append(rec)
    if not QUIET:
        sys.stderr.write(f"mock: control {method} {path} {json.dumps(body)} -> {status}\n")
    try:
        os.makedirs(os.path.dirname(CONTROL_LOG_PATH) or ".", exist_ok=True)
        with open(CONTROL_LOG_PATH, "a") as f:
            f.write(json.dumps(rec) + "\n")
    except OSError:
        pass


def live_agents():
    return [t for t in THREADS.values() if t["kind"] == "project" and not t.get("archived") and t.get("worker")
            and t["worker"]["state"] in ("running", "background", "idle")]


def control_state():
    return {"hold": CONTROL["hold"], "main": {"busy": CONTROL["busy"], "pending": CONTROL["pending"],
                                             "activity": CONTROL["activity"]},
            "agents": {"live": len(live_agents()), "cap": USAGE.get("cap", 6) if isinstance(USAGE, dict) else 6}}


def control_event(**data):
    emit("main", "control", data, persist=False)


def ack(text):
    """A live-only acknowledgement on main (no id), as the real server sends after a control."""
    emit("main", "notice", {"text": text, "level": "info"}, persist=False)


# ------------------------------------------------------------------------------------------ events

def _frame(e):
    head = f"id: {e['id']}\n" if "id" in e else ""
    return f"{head}event: {e['kind']}\ndata: {json.dumps(e, separators=(',', ':'))}\n\n"


def emit(thread, kind, data, turn=None, persist=True, ts=None):
    e = {"ts": ts if ts is not None else now(), "thread": thread, "kind": kind}
    if turn:
        e["turn"] = turn
    e["data"] = data
    with LOCK:
        if persist:
            e = {"id": next(_ids), **e}
            EVENTS.append(e)
        for q in list(SUBS):
            q.put(_frame(e))
    return e


def worker_event(tid):
    t = THREADS[tid]
    w = t["worker"]
    if not w:
        return
    emit(tid, "worker_state", {"worker_id": w["id"], "project": t["project"], "state": w["state"],
                               "activity": w["activity"], "background": w["background"],
                               "last_activity": w["last_activity"]})


def threads_changed():
    emit("main", "threads_changed", {}, persist=False)


# --------------------------------------------------------------------------------------- history

def seed():
    """Plausible, fictional history: built with timestamps in the past, ids increasing."""
    clock = [T0 - 6 * 3600]

    def at(dt):
        clock[0] += dt
        return clock[0]

    def msg(th, role, text, source, turn=None, dt=20, **extra):
        return emit(th, "message", {"role": role, "text": text, "source": source, **extra}, turn, ts=at(dt))

    def finished_turn(th, actor, label, think, calls, reply, source, dt=30, status="done"):
        turn = rid("t")
        start = at(dt)
        emit(th, "turn_start", {"actor": actor, "label": label}, turn, ts=start)
        emit(th, "thinking", {"block": 0, "text": think, "seconds": 4.2}, turn, ts=at(5))
        tools = bash = 0
        for name, kind, inp, summary, out, err in calls:
            cid = rid("toolu_", 10)
            emit(th, "tool_call", {"call_id": cid, "name": name, "input": inp, "kind": kind,
                                   "summary": summary, "parent": None}, turn, ts=at(3))
            emit(th, "tool_result", {"call_id": cid, "output": out, "is_error": err,
                                     "truncated": False}, turn, ts=at(6))
            if kind == "bash":
                bash += 1
            else:
                tools += 1
        if reply:
            emit(th, "message", {"role": "assistant", "text": reply, "source": source}, turn, ts=at(8))
        end = at(2)
        emit(th, "turn_end", {"seconds": round(end - start, 1), "thinking_seconds": 4, "tool_calls": tools,
                              "bash_calls": bash, "status": status, "cost_usd": round(random.uniform(0.2, 3), 2)},
             turn, ts=end)
        return turn

    # main
    msg("main", "user", "Morning. What's on fire?", "app", surface="desktop-app", client_id="c-seed1", dt=0)
    finished_turn("main", "aetheris", "",
                  "Check the workers and the usage governor before answering; summarise in a few lines.",
                  [("workers", "tool", {"action": "list"}, "workers list",
                    "w7c3d [builder] aurora-site: running, 9 turns\nw1a2b [builder] tidepool: background (cargo test)\n"
                    "w2c4e [builder] cei: running", False),
                   ("Bash", "bash", {"command": "uptime && df -h / | tail -1", "description": "Host load and disk"},
                    "Host load and disk", " 08:14:02 up 12 days,  3:01,  load average: 1.12, 0.98, 0.91\n"
                    "/dev/nvme0n1p2  915G  402G  467G  47% /", False)],
                  "Nothing on fire.\n\n- **aurora-site** is rebuilding the gallery page.\n"
                  "- **Tidepool** is waiting on `cargo test` and a CI run.\n- **CEI** is migrating the intake form.\n\n"
                  "Usage is green (57% of the week, pace 60%).", "aetheris")
    msg("main", "system", "Worker events: tidepool pushed 2 commits; nightjar-cli asked a question.", "events",
        dt=900)
    msg("main", "assistant", "nightjar-cli wants a decision on the config format (TOML or YAML). "
        "I'd pick TOML; the question is in its thread.", "aetheris", urgency="normal", dt=40)
    msg("main", "user", "Ok. Pause orchard-api until Monday please.", "voice", dt=1200)
    finished_turn("main", "aetheris", "", "Pause the project and confirm.",
                  [("project_state", "tool", {"project": "orchard-api", "state": "paused"},
                    "orchard-api → paused", "ok", False)],
                  "Paused **orchard-api**. It resumes with your next message there.", "aetheris")
    emit("main", "notice", {"text": "Discord reconnected after a 40 s gap.", "level": "warn"}, ts=at(600))

    # tidepool: a finished turn, background jobs still going
    th = "project:tidepool"
    msg(th, "user", "Fix the conflict resolver: two edits to the same note within a second lose one.",
        "aetheris", dt=60)
    finished_turn(th, "w1a2b", "builder w1a2b",
                  "The resolver compares mtime only; equal-second edits tie and the second wins. "
                  "Use the vector clock first, mtime as the tiebreak.",
                  [("Grep", "tool", {"pattern": "fn resolve", "path": "src"}, "fn resolve in src",
                    "src/sync/resolve.rs:42: pub fn resolve(a: &Note, b: &Note) -> Resolution {", False),
                   ("Read", "tool", {"file_path": "~/Projects/tidepool/src/sync/resolve.rs"},
                    "src/sync/resolve.rs", "42  pub fn resolve(a: &Note, b: &Note) -> Resolution {\n"
                    "43      if a.mtime >= b.mtime { Resolution::KeepA } else { Resolution::KeepB }\n44  }", False),
                   ("Edit", "tool", {"file_path": "src/sync/resolve.rs", "old_string": "if a.mtime >= b.mtime",
                                     "new_string": "match a.clock.partial_cmp(&b.clock)"},
                    "src/sync/resolve.rs", "Applied 1 edit.", False),
                   ("Bash", "bash", {"command": "cargo test sync::", "description": "Sync tests"}, "Sync tests",
                    "running 14 tests\n..............\ntest result: ok. 14 passed; 0 failed", False),
                   ("Bash", "bash", {"command": "git push && gh run watch", "description": "Push and watch CI",
                                     "run_in_background": True}, "Push and watch CI",
                    "Command running in background with ID: b7", False)],
                  "Fixed: the resolver now orders by vector clock and only falls back to mtime on a true tie. "
                  "14 sync tests pass; CI is running.", "worker")
    emit(th, "notice", {"text": "Tidepool: resolver fix pushed, waiting for CI.", "level": "info",
                        "source": "worker_note", "urgency": "low"}, ts=at(30))

    # nightjar-cli: a pending question (also in main)
    th = "project:nightjar-cli"
    msg(th, "user", "Plan the v2 config format; keep v1 files loading.", "aetheris", dt=300)
    finished_turn(th, "w5e6f", "planner w5e6f", "Two candidates; need the owner's call before writing the plan.",
                  [("Read", "tool", {"file_path": "~/Projects/nightjar-cli/docs/config.md"}, "docs/config.md",
                    "# Config (v1)\nINI-style sections, flat keys…", False)],
                  "I have a plan sketch; one decision first (asked separately).", "worker")
    qid = "q_" + rid("", 8)
    q = {"qid": qid, "worker_id": "w5e6f", "project": "nightjar-cli",
         "question": "Config v2: TOML or YAML? v1 INI files will keep loading either way.",
         "options": ["TOML", "YAML", "Keep INI, add includes"], "urgency": "normal"}
    QUESTIONS[qid] = {**q, "answer": None}
    qts = at(10)
    emit(th, "question", q, ts=qts)
    emit("main", "question", q, ts=qts)

    # orchard-api (paused, suspended)
    th = "project:orchard-api"
    msg(th, "user", "Add cursor pagination to /v1/harvests.", "app", dt=200, client_id="c-seed2")
    finished_turn(th, "w9e01", "builder w9e01", "Cursor on (created_at, id); keep offset for one release.",
                  [("Bash", "bash", {"command": "pytest -q tests/test_harvests.py", "description": "Harvest tests"},
                    "Harvest tests", "FAILED tests/test_harvests.py::test_cursor_roundtrip - KeyError: 'next'\n"
                    "1 failed, 11 passed in 2.31s", True)],
                  "One test fails (the cursor isn't returned on the last page). Paused at your request; "
                  "I'll pick it up from here.", "worker", status="error")
    emit(th, "notice", {"text": "pause by the owner", "level": "info"}, ts=at(30))

    # small histories for the rest
    for key, ask, reply in [
        ("cei", "Move the intake form onto the new CRM fields.", "Mapping done for 14 of 18 fields; doing the rest."),
        ("red-wagon-rentals", "Polish the booking calendar on mobile.", "Done: the week view scrolls horizontally "
         "and the day cells are 44 px tall. Deployed to staging."),
        ("andrew-aetheris", "Stand up the staging instance.", "Staging is up behind the proxy; TLS issued."),
        ("lackner-boot", "Build a netboot image for the shop PCs.", "Image builds; PXE menu tested in a VM."),
        ("sixinone-docker", "Add health checks to the compose stack.", "Health checks added; bringing it up."),
        ("multiforge", "Wrap up and archive.", "Final release tagged; archived."),
        ("aurora-site", "Rebuild the gallery page with lazy-loaded images.", "Starting with the image component."),
    ]:
        th = f"project:{key}"
        w = THREADS[th]["worker"]
        msg(th, "user", ask, "aetheris", dt=120)
        finished_turn(th, w["id"] if w else "aetheris", f"{w['kind']} {w['id']}" if w else "",
                      "Short plan, then do it.",
                      [("Bash", "bash", {"command": "git status --short", "description": "Working tree"},
                        "Working tree", " M src/app.ts\n?? notes.md", False)],
                      reply, "worker" if w else "aetheris")

    # group rooms
    for gid, lines in {
        "andrew": [("guest", 1, "Andrew", "Can the CEI form go live Friday?", "cei"),
                   ("agent", "cei", "CEI (agent)", "Likely yes: 4 fields left to map. Ari approves the deploy.", None),
                   ("owner", None, "Ari", "Friday works if staging looks right Thursday.", "room")],
        "lackner-lgi": [("guest", 2, "Sam Ortiz", "Shop PC 3 didn't netboot this morning.", "lackner-boot"),
                        ("agent", "lackner-boot", "lackner-boot (agent)",
                         "It got a DHCP lease but no PXE offer; checking the switch port's helper address.", None)],
    }.items():
        for typ, aid, tag, text, to in lines:
            actor = {"type": typ, **({"id": aid} if aid is not None else {}), "name": tag.replace(" (agent)", "")}
            emit(f"group:{gid}", "message",
                 {"role": "assistant" if typ == "agent" else "user", "text": text, "actor": actor,
                  "sender_tag": tag, **({"to": to} if to else {})}, ts=at(90))

    # aurora-site: a turn still running (open tool call, no turn_end)
    th = "project:aurora-site"
    msg(th, "user", "Also make the thumbnails 3 columns on tablets.", "app", dt=60, client_id="c-seed3")
    turn = rid("t")
    emit(th, "turn_start", {"actor": "w7c3d", "label": "builder w7c3d"}, turn, ts=at(4))
    emit(th, "thinking", {"block": 0, "text": "Breakpoint at 768 px; the grid is in Gallery.tsx.", "seconds": 2.0},
         turn, ts=at(3))
    cid = rid("toolu_", 10)
    emit(th, "tool_call", {"call_id": cid, "name": "Edit", "kind": "tool", "summary": "src/components/Gallery.tsx",
                           "input": {"file_path": "src/components/Gallery.tsx", "old_string": "grid-cols-2",
                                     "new_string": "grid-cols-2 md:grid-cols-3"}, "parent": None}, turn, ts=at(3))
    emit(th, "tool_result", {"call_id": cid, "output": "Applied 1 edit.", "is_error": False, "truncated": False},
         turn, ts=at(2))
    emit(th, "message", {"role": "assistant", "text": "Grid updated; building to check the bundle size.",
                         "source": "worker"}, turn, ts=at(2))
    cid = rid("toolu_", 10)
    emit(th, "tool_call", {"call_id": cid, "name": "Bash", "kind": "bash", "summary": "Production build",
                           "input": {"command": "pnpm build", "description": "Production build"}, "parent": None},
         turn, ts=at(3))
    LIVE_TURNS[th] = {"turn": turn, "stop": False, "seed": True}

    # Shift the whole history so the open turn's last step was a few seconds ago.
    shift = (now() - 8) - clock[0]
    for e in EVENTS:
        e["ts"] += shift

# ------------------------------------------------------------------------------------- scripted turns

def _sleep(th, turn, s):
    time.sleep(s)
    lt = LIVE_TURNS.get(th)
    if lt and lt["turn"] == turn and lt["stop"]:
        raise InterruptedError


def stream_text(th, turn, kind, text, block, pause=0.05):
    buf = ""
    for w in text.split(" "):
        buf += w + " "
        if len(buf) > 14:
            emit(th, kind, {"block": block, "text": buf}, turn, persist=False)
            buf = ""
            time.sleep(pause)
    if buf:
        emit(th, kind, {"block": block, "text": buf.rstrip()}, turn, persist=False)


def set_worker(th, **patch):
    w = THREADS.get(th, {}).get("worker")
    if w:
        w.update(patch)
        worker_event(th)


def scripted_turn(th, text, actor, mode=""):
    t = THREADS[th]
    w = t.get("worker") if actor == "worker" else None
    turn = rid("t")
    LIVE_TURNS[th] = {"turn": turn, "stop": False}
    t0 = now()
    src = "worker" if w else "aetheris"
    try:
        emit(th, "turn_start", {"actor": w["id"] if w else "aetheris",
                                "label": f"{w['kind']} {w['id']}" if w else ""}, turn)
        if w:
            set_worker(th, state="running", activity="Turn started", last_activity=now(),
                       background={"jobs": 0, "waiting_on": []})
        threads_changed()
        think = (f'The owner wrote: "{text[:80]}". Check the current state before answering instead of '
                 "guessing, then reply in two or three sentences.")
        stream_text(th, turn, "thinking_delta", think, 0)
        emit(th, "thinking", {"block": 0, "text": think, "seconds": 1.4}, turn)
        cid = rid("toolu_", 10)
        emit(th, "tool_call", {"call_id": cid, "name": "Bash", "kind": "bash", "summary": "Recent commits",
                               "input": {"command": "git log --oneline -3", "description": "Recent commits"},
                               "parent": None}, turn)
        _sleep(th, turn, 0.8)
        if mode == "stall":
            return  # goes quiet forever (open tool call, no turn_end)
        emit(th, "tool_result", {"call_id": cid, "is_error": False, "truncated": False,
                                 "output": "a1b2c3d Gallery: lazy images\n9f8e7d6 Tests for the grid\n"
                                           "5a4b3c2 Bump deps"}, turn)
        if mode != "noreply":
            reply = ("Done. The last three commits are the lazy images, the grid tests and a dependency bump; "
                     "nothing is blocked.\n\n```sh\ngit log --oneline -1\na1b2c3d Gallery: lazy images\n```")
            stream_text(th, turn, "text_delta", reply, 1)
            _sleep(th, turn, 0.1)
            emit(th, "message", {"role": "assistant", "text": reply, "source": src}, turn)
        emit(th, "turn_end", {"seconds": round(now() - t0, 1), "thinking_seconds": 1, "tool_calls": 0,
                              "bash_calls": 1, "status": "done", "cost_usd": 0.12}, turn)
        if w:
            set_worker(th, state="background", activity="Active just now", last_activity=now(),
                       turns=w["turns"] + 1, steps=w["steps"] + 3)
    except InterruptedError:
        emit(th, "turn_end", {"seconds": round(now() - t0, 1), "thinking_seconds": 1, "tool_calls": 0,
                              "bash_calls": 0, "status": "interrupted"}, turn)
        if w:
            set_worker(th, state="idle", activity="", last_activity=now())
    finally:
        if LIVE_TURNS.get(th, {}).get("turn") == turn and mode != "stall":
            LIVE_TURNS.pop(th, None)
        threads_changed()


def room_reply(gid, text, to):
    th = f"group:{gid}"
    g = GROUPS.get(gid)
    if not g or to == "room":
        return
    time.sleep(0.9)
    if to == "aetheris":
        emit(th, "message", {"role": "assistant", "text": "Aetheris here. Noted, I'll take it from here.",
                             "actor": {"type": "aetheris"}, "sender_tag": "Aetheris"})
    else:
        title = THREADS.get(f"project:{to}", {}).get("title", to)
        emit(th, "message", {"role": "assistant", "text": "Got it, Ari.",
                             "actor": {"type": "agent", "id": to, "name": title}, "sender_tag": f"{title} (agent)"})


def live_loop():
    """MOCK_LIVE=1: aurora-site's worker keeps working. Each turn runs a few steps (streamed thinking
    finalised by a `thinking` event, a bash call and its result, streamed text finalised by a message),
    then ends; a new turn starts a few seconds later. The seeded open turn is continued first."""
    th = "project:aurora-site"
    seed = LIVE_TURNS.get(th)
    rounds = itertools.count(1)
    while True:
        time.sleep(3)
        lt = LIVE_TURNS.get(th)
        if lt is not None and not lt.get("seed") and lt is not seed:
            continue  # a scripted turn (the owner wrote) is running there
        if seed is not None and LIVE_TURNS.get(th) is seed:
            turn = seed["turn"]
            # the seeded `pnpm build` call finishes
            open_call = next((e for e in reversed(EVENTS) if e.get("turn") == turn and e["kind"] == "tool_call"), None)
            if open_call:
                emit(th, "tool_result", {"call_id": open_call["data"]["call_id"], "is_error": False,
                                         "truncated": False, "output": "vite v6.0.3 building for production...\n"
                                         "✓ 412 modules transformed.\n✓ built in 7.81s"}, turn)
            block = 10
        else:
            turn = rid("t")
            emit(th, "turn_start", {"actor": "w7c3d", "label": "builder w7c3d"}, turn)
            block = 0
        seed = None
        cur = {"turn": turn, "stop": False, "seed": True}  # "seed": interrupt ends it directly
        LIVE_TURNS[th] = cur
        t0 = now()
        bash = 0
        try:
            for step in range(3):
                if LIVE_TURNS.get(th) is not cur:
                    raise InterruptedError
                n = next(rounds)
                set_worker(th, state="running", last_activity=now(),
                           activity=f"{(step + 1) * 4} steps this turn, last activity 0 min ago: `Bash` pnpm build")
                think = ["Check which chunk grew and whether the lazy loader is tree-shaken.",
                         "The tablet breakpoint needs a visual check; run the Playwright snapshot for 768 px.",
                         "Snapshots match; write a short summary for the owner."][step]
                stream_text(th, turn, "thinking_delta", think, block, pause=0.25)
                emit(th, "thinking", {"block": block, "text": think, "seconds": 2.5}, turn)
                block += 1
                time.sleep(1.5)
                if LIVE_TURNS.get(th) is not cur:
                    raise InterruptedError
                cmd, out = [("pnpm build --report", "dist/gallery.js   41.2 kB │ gzip: 13.9 kB\n"
                                                    "dist/index.js     88.7 kB │ gzip: 29.3 kB"),
                            ("pnpm exec playwright test gallery --project=tablet",
                             "Running 4 tests using 2 workers\n  4 passed (9.2s)"),
                            ("git add -A && git commit -m 'Gallery: 3 columns on tablets'",
                             f"[main {rid('', 7)}] Gallery: 3 columns on tablets\n 2 files changed, 9 insertions(+), 3 deletions(-)")][step]
                cid = rid("toolu_", 10)
                emit(th, "tool_call", {"call_id": cid, "name": "Bash", "kind": "bash", "summary": cmd.split(" &&")[0],
                                       "input": {"command": cmd, "description": cmd.split(" ")[0]}, "parent": None}, turn)
                time.sleep(2.5)
                if LIVE_TURNS.get(th) is not cur:
                    raise InterruptedError
                emit(th, "tool_result", {"call_id": cid, "is_error": False, "truncated": False, "output": out}, turn)
                bash += 1
            reply = ("Done: thumbnails are 3 columns from 768 px, the gallery chunk stays at 41 kB "
                     f"(14 kB gzipped), tablet snapshots pass. Committed. (round {n})")
            stream_text(th, turn, "text_delta", reply, block, pause=0.15)
            emit(th, "message", {"role": "assistant", "text": reply, "source": "worker"}, turn)
            emit(th, "turn_end", {"seconds": round(now() - t0, 1), "thinking_seconds": 8, "tool_calls": 0,
                                  "bash_calls": bash, "status": "done", "cost_usd": 0.31}, turn)
            if LIVE_TURNS.get(th) is cur:
                LIVE_TURNS.pop(th, None)
            set_worker(th, state="background", activity="Active just now", last_activity=now())
            threads_changed()
            time.sleep(8)
        except InterruptedError:
            # control:interrupt already ended the turn (it pops the entry and emits turn_end); a message
            # from the owner replaced it with a scripted turn: end this one here.
            if LIVE_TURNS.get(th) is not None:
                emit(th, "turn_end", {"seconds": round(now() - t0, 1), "thinking_seconds": 2, "tool_calls": 0,
                                      "bash_calls": bash, "status": "interrupted"}, turn)
            time.sleep(30)


# ------------------------------------------------------------------------------------- views

def last_of(tid):
    for e in reversed(EVENTS):
        if e["thread"] == tid and e["kind"] in ("message", "question", "notice"):
            text = e["data"].get("text") or e["data"].get("question") or ""
            return {"ts": e["ts"], "preview": text[:120], "event_id": e["id"]}
    return None


def thread_view(t):
    out = dict(t)
    out.setdefault("state", "paused" if t.get("paused") else "active")
    out["archived"] = bool(t.get("archived"))
    out["pending_questions"] = sum(1 for q in QUESTIONS.values()
                                   if not q["answer"] and f"project:{q['project']}" == t["id"])
    out["last"] = last_of(t["id"])
    if t["id"] == "main":
        out["usage"] = USAGE
    return out


def room_view(g):
    working = any((THREADS.get(f"project:{a}", {}).get("worker") or {}).get("state") == "running"
                  for a in g["agents"])
    return {"id": f"group:{g['id']}", "kind": "group", "title": g["name"], "project": None, "cwd": None,
            "worker": None, "paused": False, "archived": False, "state": "running" if working else "none",
            "pending_questions": 0, "last": last_of(f"group:{g['id']}"),
            "group": {"agents": list(g["agents"]), "default_agent": g["default_agent"], "parent_id": g["parent_id"],
                      "members": [GUESTS[m]["name"] for m in members_of(g["id"]) if GUESTS[m]["status"] == "active"]}}


def members_of(gid):
    return [gid_ for gid_, gu in GUESTS.items() if gid in gu["groups"] and gu["status"] != "revoked"]


def thread_list(rooms):
    main = [thread_view(THREADS["main"])]
    projects = [thread_view(t) for k, t in THREADS.items() if k != "main"]
    projects.sort(key=lambda t: (t["archived"], -((t["last"] or {}).get("ts") or 0)))
    out = main + projects
    if rooms:
        out += [room_view(g) for g in sorted(GROUPS.values(), key=lambda g: g["name"])]
    return out


def admin_state():
    groups = []
    for g in sorted(GROUPS.values(), key=lambda g: g["name"]):
        groups.append({**{k: v for k, v in g.items()},
                       "members": [{"id": m, "name": GUESTS[m]["name"], "status": GUESTS[m]["status"]}
                                   for m in members_of(g["id"])]})
    guests = [{**gu, "tokens": [tk for tk in TOKENS.values() if tk["guest_id"] == gu["id"]]}
              for gu in GUESTS.values() if gu["status"] != "revoked"]
    projects = [{"project": t["project"], "title": t["title"], "archived": bool(t.get("archived"))}
                for t in THREADS.values() if t["kind"] == "project"]
    return {"groups": groups, "guests": guests, "projects": projects,
            "actions": ["answer", "edit", "push", "deploy", "outward", "spend", "new_work"], "clashes": [],
            "builtin": {"answer": "allow", "edit": "ask", "push": "ask", "deploy": "ask", "outward": "deny",
                        "spend": "deny", "new_work": "ask"}}


def presence_answer(client):
    t = now()
    for c in [c for c, u in PRESENCE.items() if u < t]:
        PRESENCE.pop(c)
    others = {c: u for c, u in PRESENCE.items() if c != client}
    held = max(others.values()) if others else None
    return {"ok": True, "hold": bool(others), "held_until": int(held) if held else None,
            "pushes_held_until": PRESENCE.get(client),
            "active": [{"client": c, "kind": "desktop" if c == "edex" else "browser",
                        "device_id": 13 if c == "edex" else None, "self": c == client, "until": int(u)}
                       for c, u in PRESENCE.items()]}


def log_audit(action, detail, group=None):
    AUDIT.insert(0, {"ts": now(), "source": "web", "action": action, "actor": f"device:{ME['id']}",
                     "group": group, "detail": f"{detail} (via {ME['name']})", "ip": "127.0.0.1"})


# ------------------------------------------------------------------------------------- HTTP

class Reply(Exception):
    def __init__(self, code, body):
        super().__init__(code)
        self.code, self.body = code, body


def need(cond, code, error, **extra):
    if not cond:
        raise Reply(code, {"error": error, **extra})


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "aetheris-mock/1"

    def log_message(self, fmt, *args):
        if not QUIET:
            sys.stderr.write("mock: %s %s\n" % (self.address_string(), fmt % args))

    # -- plumbing
    def _json(self, code, body):
        data = json.dumps(body).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def _raw_body(self):
        n = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(n) if n else b""

    def _body(self):
        raw = self._raw_body()
        if not raw:
            return {}
        try:
            v = json.loads(raw)
        except ValueError:
            raise Reply(422, {"error": "bad JSON"})
        need(isinstance(v, dict), 422, "body must be an object")
        return v

    def _base_url(self):
        return f"http://{self.headers.get('Host') or f'127.0.0.1:{PORT}'}"

    def do_GET(self):
        self._dispatch("GET")

    def do_POST(self):
        self._dispatch("POST")

    def do_PUT(self):
        self._dispatch("PUT")

    def do_DELETE(self):
        self._dispatch("DELETE")

    def _dispatch(self, method):
        u = urllib.parse.urlsplit(self.path)
        self.q = {k: v[-1] for k, v in urllib.parse.parse_qs(u.query).items()}
        path = u.path.rstrip("/") or "/"
        seg = [urllib.parse.unquote(s) for s in path.split("/")[1:]]
        try:
            public = path in ("/api/instance", "/api/device/pair", "/", "/health")
            if not public:
                need(self.headers.get("Authorization") == f"Bearer {TOKEN}", 401, "unauthorized")
            res = self.route(method, path, seg)
            if res is not None:
                self._json(*res)
        except Reply as r:
            self._json(r.code, r.body)
        except (BrokenPipeError, ConnectionResetError):
            pass

    # -- SSE
    def _sse(self, q, first=(), ping_frame=": ping\n\n", on_close=None):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Cache-Control", "no-cache")
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True
        try:
            self.wfile.write(b": connected\n\n")
            for f in first:
                self.wfile.write(f.encode())
            self.wfile.flush()
            while True:
                try:
                    frame = q.get(timeout=PING_S)
                except queue.Empty:
                    frame = ping_frame
                self.wfile.write(frame.encode())
                self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError, OSError):
            pass
        finally:
            if on_close:
                on_close()

    # -- routes
    def route(self, m, path, seg):
        if path in ("/", "/health"):
            return 200, {"ok": True, "mock": True}
        if path == "/mock/control-log":
            with LOCK:
                return 200, {"calls": list(CONTROL_LOG)}
        if path == "/api/instance":
            return 200, {"name": "Aetheris", "url": self._base_url(), "setup": False, "version": VERSION}
        if path == "/api/device/pair" and m == "POST":
            b = self._body()
            need(b.get("code"), 422, "code required")
            dev = {**ME, "name": b.get("name") or ME["name"]}
            return 200, {"token": TOKEN, "device": {k: dev[k] for k in ("id", "name", "kind", "scopes", "expires_at")},
                         "instance": {"name": "Aetheris", "url": self._base_url()}}
        if path == "/api/device/me":
            return 200, {"device": DEVICES[13] | {"scopes": ME["scopes"]},
                         "instance": {"name": "Aetheris", "url": self._base_url()}, "settings": SETTINGS}
        if path == "/api/device/rotate" and m == "POST":
            return 200, {"token": TOKEN, "expires_at": None}
        if path == "/api/device/presence":
            client = "edex"
            if m == "POST":
                b = self._body()
                need(isinstance(b.get("client"), str) and isinstance(b.get("active"), bool), 422,
                     "client and active required")
                client = b["client"]
                with LOCK:
                    if b["active"]:
                        PRESENCE[client] = now() + 180
                    else:
                        PRESENCE.pop(client, None)
            with LOCK:
                return 200, presence_answer(client)
        if path == "/api/device/channel":
            caps = [c for c in self.q.get("caps", "").split(",") if c]
            scope_of = {"exec": "exec", "open_url": "exec", "screenshot": "context", "clipboard": "context",
                        "notify": "notify", "ui": "ui", "phone": "phone", "voice": "chat"}
            actions = [c for c in caps if scope_of.get(c) in ME["scopes"]]
            DEVICES[13]["caps"] = caps
            DEVICES[13]["online"] = True
            hello = {"ts": now(), "thread": "device", "kind": "hello",
                     "data": {"device": {**{k: ME[k] for k in ("id", "name", "kind", "scopes")}, "caps": caps,
                                         "actions": actions, "since": now()}, "ping_s": PING_S}}
            pres = {"ts": now(), "thread": "device", "kind": "presence", "data": presence_answer("edex")}
            q = queue.Queue()
            CHANNELS.add(q)

            def gone():
                CHANNELS.discard(q)
                DEVICES[13]["online"] = bool(CHANNELS)
            self._sse(q, [f"event: hello\ndata: {json.dumps(hello)}\n\n",
                          f"event: presence\ndata: {json.dumps(pres)}\n\n"], on_close=gone)
            return None
        if path == "/api/device/results" and m == "POST":
            b = self._body()
            need(b.get("status") in ("approved", "denied", "error"), 422, "bad status")
            return 200, {"ok": True}
        if path in ("/api/settings", "/api/a/settings"):
            if m == "PUT":
                b = self._body()
                for k, v in b.items():
                    if k in SETTINGS:
                        SETTINGS[k] = v
            return 200, dict(SETTINGS)

        # owner settings
        if path == "/api/devices":
            return self.devices(m)
        if path in ("/api/guests", "/api/groups"):
            if m == "GET":
                return 200, admin_state()
            return (self.guests if path == "/api/guests" else self.groups)(self._body())
        if path == "/api/audit":
            rows = AUDIT
            if self.q.get("guest"):
                g = self.q["guest"]
                rows = [r for r in rows if r["actor"] in (f"guest:{g}",) or f"guest:{g}" in (r["group"] or "")]
            if self.q.get("group"):
                rows = [r for r in rows if r["group"] == self.q["group"]]
            if self.q.get("before"):
                rows = [r for r in rows if r["ts"] < float(self.q["before"])]
            return 200, {"rows": rows[: int(self.q.get("limit") or 200)]}
        if path == "/api/owner/instance":
            return 200, {"url": self._base_url(), "owner": "Ari", "version": VERSION,
                         "backend": {"version": "0.4.147-mock", "tts": True, "provider": "kokoro", "discord": True},
                         "passkeys": [{"id": "pk_mock1", "name": "Laptop passkey", "created_at": T0 - 90 * 86400,
                                       "last_used": T0 - 86400},
                                      {"id": "pk_mock2", "name": "Phone", "created_at": T0 - 30 * 86400,
                                       "last_used": T0 - 7 * 86400}],
                         "totp": True, "recoveryLeft": 8}

        # the app API
        if seg[:2] == ["api", "a"]:
            return self.app(m, seg[2:])
        raise Reply(404, {"error": "not found"})

    def app(self, m, s):
        p = "/".join(s)
        if p == "info":
            return 200, {"name": "Aetheris", "version": VERSION, "owner": "Ari",
                         "voice": {"tts": False, "provider": ""}, "discord": True}
        if p == "status":
            return 200, {"availability": "dm (normal)", "budget": "API spend today $0.42/$10, month $8.10/$100",
                         "workers": [{**t["worker"], "project": t["project"]} for t in THREADS.values()
                                     if t.get("worker")]}
        if p == "threads":
            with LOCK:
                return 200, {"threads": thread_list(self.q.get("rooms") == "1")}
        if p == "control" and m == "GET":
            with LOCK:
                return 200, control_state()
        if p in ("control/hold", "control/stop-agents", "control/read-now") and m == "POST":
            b = self._body()
            try:
                res = self.owner_control(p, b)
            except Reply as r:
                log_control(m, "/api/a/" + p, b, r.code)
                raise
            log_control(m, "/api/a/" + p, b, res[0])
            return res
        if p == "usage":
            if m == "POST":
                return self.usage_action(self._body())
            return 200, {**USAGE, "candidates": [t["project"] for t in THREADS.values() if t["kind"] == "project"
                                                 and not t.get("archived")]}
        if p == "usage/priority" and m == "PUT":
            b = self._body()
            need(isinstance(b.get("projects"), list), 422, "projects must be a list of project names")
            USAGE["priority_projects"], USAGE["priority_chosen"] = b["projects"], True
            threads_changed()
            return 200, {**USAGE, "candidates": []}
        if p == "stream":
            since = self.q.get("since") or self.headers.get("Last-Event-ID")
            q = queue.Queue()
            with LOCK:
                back = [_frame(e) for e in EVENTS if since is not None and e["id"] > int(since)]
                if len(back) > 2000:
                    newest = EVENTS[-1]["id"]
                    back = [f"id: {newest}\nevent: reset\ndata: "
                            f"{json.dumps({'id': newest, 'ts': now(), 'thread': 'main', 'kind': 'reset', 'data': {}})}\n\n"]
                SUBS.add(q)
            self._sse(q, back, on_close=lambda: SUBS.discard(q))
            return None
        if p == "search":
            needle = (self.q.get("q") or "").strip().lower()
            need(len(needle) >= 3, 422, "q needs at least 3 characters")
            th = self.q.get("thread")
            hits = [e for e in reversed(EVENTS) if e["kind"] == "message" and (not th or e["thread"] == th)
                    and e["data"].get("role") in ("user", "assistant") and needle in e["data"].get("text", "").lower()]
            return 200, {"events": hits[: int(self.q.get("limit") or 20)]}
        if p == "attachments" and m == "POST":
            raw = self._raw_body()
            mime = (self.headers.get("Content-Type") or "application/octet-stream").split(";")[0]
            aid = rid("att_", 16)
            name = urllib.parse.unquote(self.headers.get("X-Filename") or "") or "file"
            meta = {"id": aid, "name": name, "mime": mime, "size": len(raw), "width": None, "height": None}
            ATTACHMENTS[aid] = (raw, meta)
            return 201, {"attachment": meta}
        if len(s) == 2 and s[0] == "attachments":
            need(s[1] in ATTACHMENTS, 404, "unknown attachment")
            raw, meta = ATTACHMENTS[s[1]]
            self.send_response(200)
            self.send_header("Content-Type", meta["mime"])
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)
            return None
        if p == "stt" and m == "POST":
            self._raw_body()
            return 200, {"text": "this is what you said", "seconds": 2.1, "provider": "mock"}
        if p == "tts":
            self._raw_body()
            raise Reply(404, {"error": "voice is off"})
        if len(s) == 3 and s[0] == "threads" and s[2] == "events":
            return self.events(s[1])
        if len(s) == 3 and s[0] == "threads" and s[2] == "messages" and m == "POST":
            return self.message(s[1], self._body())
        if len(s) == 3 and s[0] == "threads" and s[2] == "control" and m == "POST":
            b = self._body()
            try:
                res = self.control(s[1], b.get("action"))
            except Reply as r:
                log_control(m, "/api/a/" + p, b, r.code)
                raise
            log_control(m, "/api/a/" + p, b, res[0])
            return res
        if len(s) == 3 and s[0] == "questions" and s[2] == "answer" and m == "POST":
            b = self._body()
            with LOCK:
                q = QUESTIONS.get(s[1])
                need(q, 404, "unknown question")
                need(not q["answer"], 409, "already answered")
                ans = str(b.get("answer", ""))
                if ans.isdigit() and 1 <= int(ans) <= len(q["options"]):
                    ans = q["options"][int(ans) - 1]
                q["answer"] = ans
            data = {"qid": q["qid"], "answer": ans, "by": "owner"}
            emit(f"project:{q['project']}", "question_answered", data)
            emit("main", "question_answered", data)
            threads_changed()
            return 200, {"ok": True}
        raise Reply(404, {"error": "not found"})

    def events(self, tid):
        is_room = tid.startswith("group:")
        need(tid in THREADS or (is_room and tid[6:] in GROUPS), 404, "unknown thread")
        before = int(self.q["before"]) if self.q.get("before") else None
        limit = max(1, min(500, int(self.q.get("limit") or 200)))
        with LOCK:
            sel = [e for e in EVENTS if e["thread"] == tid and (before is None or e["id"] < before)
                   and (not is_room or e["kind"] in ("message", "notice"))]
        return 200, {"events": sel[-limit:], "more": len(sel) > limit}

    def message(self, tid, b):
        surfaces = ("desktop-web", "mobile-web", "mobile-app", "desktop-sidebar", "desktop-app", "launcher-search",
                    "launcher-chat", "voice-assistant")
        text = b.get("text")
        atts = [ATTACHMENTS[a][1] for a in b.get("attachments") or [] if a in ATTACHMENTS]
        need(isinstance(text, str) and (text.strip() or atts), 422, "text required")
        need(b.get("surface") is None or b["surface"] in surfaces, 422, "surface must be one of " + ", ".join(surfaces))
        if tid.startswith("group:"):
            gid = tid[6:]
            need(gid in GROUPS, 404, "unknown thread")
            g = GROUPS[gid]
            to = b.get("to")
            to = "aetheris" if to == "aetheris" else to if to in g["agents"] else (g["default_agent"] or "room")
            e = emit(tid, "message", {"role": "user", "text": text, "actor": {"type": "owner", "name": "Ari"},
                                      "sender_tag": "Ari", "to": to, "client_id": b.get("client_id"),
                                      **({"attachments": atts} if atts else {})})
            threading.Thread(target=room_reply, args=(gid, text, to), daemon=True).start()
            return 202, {"ok": True, "event_id": e["id"]}
        need(tid in THREADS, 404, "unknown thread")
        t = THREADS[tid]
        if tid == "main" and CONTROL["hold"]["active"]:
            CONTROL["hold"] = dict(NO_HOLD)
            control_event(hold=CONTROL["hold"])
        e = emit(tid, "message", {"role": "user", "text": text, "source": "app", "client_id": b.get("client_id"),
                                  **({"surface": b["surface"]} if b.get("surface") else {}),
                                  **({"attachments": atts} if atts else {})})
        if t.get("paused"):
            t["paused"] = False
            t["state"] = "active"
        threads_changed()
        if "#silent" not in text:
            actor = "worker" if t["kind"] == "project" and t.get("worker") and b.get("to") != "aetheris" \
                and not text.lower().startswith("aetheris") else "aetheris"
            mode = "stall" if "#stall" in text else "noreply" if "#noreply" in text else ""
            threading.Thread(target=scripted_turn, args=(tid, text, actor, mode), daemon=True).start()
        return 202, {"ok": True, "event_id": e["id"]}

    def control(self, tid, action):
        need(action in ("interrupt", "stop", "pause", "resume", "archive", "unarchive"), 422, "bad action")
        need(tid in THREADS, 404, "unknown thread")
        t = THREADS[tid]
        need(t["kind"] == "project", 409, "not for main")
        w = t.get("worker")
        with LOCK:
            if action == "interrupt":
                need(w and tid in LIVE_TURNS, 409, "worker is not running")
                lt = LIVE_TURNS[tid]
                if lt.get("seed"):  # the seeded open turn has no thread to stop: end it here
                    LIVE_TURNS.pop(tid)
                    emit(tid, "turn_end", {"seconds": 60.0, "thinking_seconds": 2, "tool_calls": 1, "bash_calls": 1,
                                           "status": "interrupted"}, lt["turn"])
                    set_worker(tid, state="idle", activity="")
                else:
                    lt["stop"] = True
            elif action == "stop":
                need(w, 409, "no worker")
                set_worker(tid, state="stopped", activity="", background={"jobs": 0, "waiting_on": []})
            elif action == "pause":
                need(not t.get("paused"), 409, "already paused")
                t["paused"], t["state"] = True, "paused"
            elif action == "resume":
                need(t.get("paused"), 409, "not paused")
                t["paused"], t["state"] = False, "active"
            elif action == "archive":
                need(not t.get("archived"), 409, "already archived")
                need(not (w and w["state"] == "running"), 409, "worker is running; interrupt or wait")
                t["archived"], t["state"] = True, "done"
            elif action == "unarchive":
                need(t.get("archived"), 409, "not archived")
                t["archived"], t["state"] = False, "active"
        emit(tid, "notice", {"text": f"{action} by the owner", "level": "info"})
        threads_changed()
        return 200, {"ok": True, "text": f"{t['title']}: {action} done"}

    def owner_control(self, p, b):
        if p == "control/hold":
            action = b.get("action")
            need(action in ("stop", "resume"), 422, "action must be stop or resume")
            with LOCK:
                if action == "resume":
                    CONTROL["hold"] = dict(NO_HOLD)
                    control_event(hold=CONTROL["hold"])
                    ack("Got it — resuming.")
                    return 200, {"ok": True, "hold": CONTROL["hold"]}
                reason = str(b.get("reason") or "")[:200]
                killed = CONTROL["busy"] or bool(LIVE_TURNS.get("main"))
                dropped = CONTROL["pending"]
                CONTROL.update(hold={"active": True, "since": now(), "by": "Ari", "reason": reason, "source": "flag"},
                               busy=False, activity="", pending=0)
                control_event(hold=CONTROL["hold"], inbox={"pending": 0, "busy": False})
                ack("Got it — stopping.")
                return 200, {"ok": True, "hold": CONTROL["hold"], "killed": killed, "tools": 1 if killed else 0,
                             "dropped": dropped}
        if p == "control/stop-agents":
            with LOCK:
                ids = [t["project"] for t in live_agents()]
                need(b.get("confirm") is True, 409, "confirm: true is required", would_stop=ids)
                for t in live_agents():
                    LIVE_TURNS.pop(t["id"], None)
                    set_worker(t["id"], state="stopped", activity="", background={"jobs": 0, "waiting_on": []})
            threads_changed()
            ack("Got it — stopping every agent.")
            n = len(ids)
            return 200, {"ok": True, "stopped": ids,
                         "text": f"Stopped {n} agent{'' if n == 1 else 's'}." if n else "No agents were running."}
        # read-now
        with LOCK:
            n = CONTROL["pending"]
            CONTROL["pending"] = 0
            control_event(inbox={"pending": 0, "busy": n > 0})
        ack("Got it — reading them now.")
        return 200, {"ok": True, "text": f"Reading {n} message{'' if n == 1 else 's'} now." if n
                     else "Nothing is waiting."}

    def usage_action(self, b):
        a = b.get("action")
        if a == "refresh":
            USAGE["as_of"] = now()
        elif a == "set":
            n = b.get("percent")
            need(isinstance(n, (int, float)) and 0 <= n <= 100, 422, "percent must be 0-100")
            USAGE["used"], USAGE["source"] = float(n), "owner"
        elif a == "override":
            need(b.get("project"), 422, "project required")
            USAGE["overrides"][b["project"]] = now() + 3600 * float(b.get("hours") or 24)
        elif a == "clear-override":
            USAGE["overrides"].pop(b.get("project"), None)
        elif a == "clear-queue":
            USAGE["queue"], USAGE["queued"] = [], 0
        elif a == "priorities":
            need(isinstance(b.get("projects"), list), 422, "projects must be a list")
            USAGE["priority_projects"], USAGE["priority_chosen"] = list(dict.fromkeys(map(str, b["projects"]))), True
        else:
            raise Reply(422, {"error": "action must be refresh, set, override, clear-override, clear-queue or priorities"})
        r = USAGE["used"] / max(USAGE["budget"], 1)
        USAGE["level"] = "red" if USAGE["used"] >= 95 or r > 1.35 else "orange" if r > 1.2 else \
            "yellow" if r > 1.05 else "green"
        USAGE["max_running"] = {"green": 6, "yellow": 3, "orange": 2, "red": 1}[USAGE["level"]]
        threads_changed()
        return 200, {"usage": USAGE}

    def devices(self, m):
        if m == "GET":
            return 200, {"devices": sorted(DEVICES.values(), key=lambda d: -d["created_at"])}
        b = self._body()
        a = b.get("action")
        if a == "pair":
            kind = b.get("kind") or "android"
            code = "".join(random.choice("ABCDEFGHJKLMNPQRSTUVWXYZ23456789") for _ in range(8))
            link = "aetheris://pair?" + urllib.parse.urlencode({"server": self._base_url(), "code": code})
            log_audit("device.pair_code", f"{kind} {b.get('name') or ''}".strip())
            return 200, {"code": code, "expiresAt": now() + 600, "link": link,
                         "svg": '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 29 29"><rect width="29" '
                                'height="29" fill="#fff"/><rect x="2" y="2" width="7" height="7"/><rect x="20" y="2" '
                                'width="7" height="7"/><rect x="2" y="20" width="7" height="7"/></svg>'}
        did = b.get("id")
        need(did in DEVICES or a == "reauth-options", 404, "No such device.")
        if a == "revoke":
            d = DEVICES.pop(did)
            log_audit("device.revoked", str(d["id"]))
            return 200, {"ok": True}
        if a == "expiry":
            ttl = b.get("ttlDays")
            DEVICES[did]["expires_at"] = now() + ttl * 86400 if ttl else None
            log_audit("device.expiry", f"{did}: {ttl or 'never'}")
            return 200, {"ok": True, "device": DEVICES[did]}
        if a == "reauth-options":
            return 200, {"password": True}
        if a == "scopes":
            scopes = b.get("scopes") or []
            adding = [x for x in scopes if x not in DEVICES[did]["scopes"]]
            need(not any(x in ("exec", "context", "ui", "phone", "admin") for x in adding), 403,
                 "Confirm with your passkey to grant that.", reauth=True)
            DEVICES[did]["scopes"] = scopes
            log_audit("device.scopes", f"{DEVICES[did]['name']}: {' '.join(scopes) or '(none)'}")
            return 200, {"ok": True, "device": DEVICES[did]}
        raise Reply(400, {"error": "Bad request."})

    def groups(self, b):
        a = b.get("action")
        if a == "create":
            name = (b.get("name") or "").strip()
            need(name, 400, "name required")
            gid = b.get("id") or "".join(c if c.isalnum() else "-" for c in name.lower()).strip("-")[:32] or "group"
            need(gid not in GROUPS, 409, "A group with that id exists.")
            GROUPS[gid] = {"id": gid, "name": name, "rules": "", "default_agent": None, "parent_id": None,
                           "agents": [], "created_at": now(), "permissions": {}, "sync": {"ok": True, "at": now()}}
            log_audit("group.created", name, gid)
            threads_changed()
            return 200, {"ok": True, "group": GROUPS[gid], "state": admin_state()}
        if a == "sync":
            for g in GROUPS.values():
                g["sync"] = {"ok": True, "at": now()}
            return 200, {"ok": True, "state": admin_state()}
        g = GROUPS.get(b.get("gid"))
        need(g, 404, "No such group.")
        if a == "rename":
            g["name"] = b.get("name") or g["name"]
        elif a == "delete":
            GROUPS.pop(g["id"])
            for gu in GUESTS.values():
                gu["groups"] = [x for x in gu["groups"] if x != g["id"]]
            for other in GROUPS.values():
                if other["parent_id"] == g["id"]:
                    other["parent_id"] = None
        elif a == "agents":
            g["agents"] = sorted(set(b.get("projects") or []))
            if g["default_agent"] not in g["agents"]:
                g["default_agent"] = None
        elif a == "default":
            need(b.get("project") is None or b["project"] in g["agents"], 400, "not one of the group's agents")
            g["default_agent"] = b.get("project")
        elif a == "rules":
            g["rules"] = str(b.get("rules") or "")[:8000]
        elif a == "parent":
            par = b.get("parent")
            cur = par
            while cur:
                need(cur != g["id"], 400, "that would make a cycle")
                cur = GROUPS.get(cur, {}).get("parent_id")
            need(par is None or par in GROUPS, 400, "No such parent group.")
            g["parent_id"] = par
        elif a == "permission":
            subj, perm, mode = b.get("subject"), b.get("perm"), b.get("mode")
            row = g["permissions"].setdefault(subj, {})
            if mode is None:
                row.pop(perm, None)
            else:
                row[perm] = mode
        else:
            raise Reply(400, {"error": "Bad request."})
        g["sync"] = {"ok": True, "at": now()}
        log_audit(f"group.{a}", json.dumps({k: v for k, v in b.items() if k != "action"})[:200], g["id"])
        threads_changed()
        return 200, {"ok": True, "synced": True, "state": admin_state()}

    def guests(self, b):
        a = b.get("action")
        extra = {}
        if a == "create":
            name = (b.get("name") or "").strip()
            need(name, 400, "name required")
            gid = max(GUESTS) + 1
            GUESTS[gid] = {"id": gid, "name": name, "email": b.get("email") or None, "status": "active",
                           "session_gen": 0, "created_at": now(), "last_seen": None, "has_password": False,
                           "passkeys": 0, "groups": [g for g in b.get("groups") or [] if g in GROUPS],
                           "invite": {"expires_at": now() + 7 * 86400}}
            extra = {"id": gid, "invite": {"url": f"{self._base_url()}/invite/{rid('inv_', 24)}",
                                           "expires_at": now() + 7 * 86400}}
            log_audit("guest.created", name)
            threads_changed()
            return 200, {"ok": True, **extra, "state": admin_state()}
        if a in ("token-groups", "token-revoke"):
            tk = TOKENS.get(b.get("token"))
            need(tk, 404, "No such token.")
            if a == "token-groups":
                tk["groups"] = [g for g in b.get("groups") or [] if g in GUESTS[tk["guest_id"]]["groups"]]
            else:
                tk["status"] = "revoked"
            log_audit(f"guest.{a.replace('-', '_')}", tk["name"])
            return 200, {"ok": True, "state": admin_state()}
        gu = GUESTS.get(b.get("id"))
        need(gu, 404, "No such guest.")
        if a == "rename":
            gu["name"] = b.get("name") or gu["name"]
        elif a == "groups":
            gu["groups"] = [g for g in b.get("groups") or [] if g in GROUPS]
        elif a == "invite":
            gu["invite"] = {"expires_at": now() + 7 * 86400}
            extra["invite"] = {"url": f"{self._base_url()}/invite/{rid('inv_', 24)}", "expires_at": now() + 7 * 86400}
        elif a == "revoke-invite":
            gu["invite"] = None
        elif a == "suspend":
            gu["status"] = "suspended"
        elif a == "reactivate":
            gu["status"] = "active"
        elif a == "revoke":
            gu["status"], gu["groups"] = "revoked", []
        elif a == "token-create":
            groups = [g for g in b.get("groups") or [] if g in gu["groups"]]
            need(groups, 400, "pick at least one of the guest's groups")
            tid = max(TOKENS or {0: 0}) + 1
            ttl = b.get("ttlDays")
            TOKENS[tid] = {"id": tid, "guest_id": gu["id"], "name": b.get("name") or "Agent", "status": "active",
                           "created_at": now(), "expires_at": now() + ttl * 86400 if ttl else None,
                           "last_used": None, "groups": groups}
            extra["token"] = "agt_" + rid("", 43)
        else:
            raise Reply(400, {"error": "Bad request."})
        log_audit(f"guest.{a.replace('-', '_')}", gu["name"])
        threads_changed()
        return 200, {"ok": True, **extra, "state": admin_state()}


def main():
    seed()
    if LIVE:
        threading.Thread(target=live_loop, daemon=True).start()
    srv = ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
    srv.daemon_threads = True
    print(f"aetheris mock on http://127.0.0.1:{PORT}  token={TOKEN}  live={'on' if LIVE else 'off'}", flush=True)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
