#!/usr/bin/env python3
"""GitHub-based coordination CLI for parallel native-decompilation agents.

All state lives in GitHub issues/comments/labels; nothing is stored in a shared
local file. Every mutating command writes a machine-readable HTML marker plus a
human-readable status comment, so another agent or main-agent can inspect claims
and progress directly in the issue timeline.

Usage:
  python3 tools/agent_coord.py labels                  # create missing labels
  python3 tools/agent_coord.py start 42 --agent w1     # claim + isolated worktree
  python3 tools/agent_coord.py status                  # inspect work-package issues + claims
  python3 tools/agent_coord.py next                    # list ready unclaimed work packages
  python3 tools/agent_coord.py progress 10 --agent w1 --message "inventory done"
  python3 tools/agent_coord.py block 10 --agent w1 --reason "needs decision"
  python3 tools/agent_coord.py submit 10 --agent w1 --pr https://... --message "ready"
  python3 tools/agent_coord.py release 10 --agent w1 --reason "handoff"

Worktree rules: never work in the shared checkout. `start` creates a dedicated
git worktree under /tmp/opencode (override with --root) and claims the issue.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_REPO = os.environ.get("AGENT_COORD_REPO", "LPuehringerStudent/Mathcrab")
MARKER_RE = re.compile(r"<!--\s*agent-coord:(\{.*?\})\s*-->", re.S)

LABELS = {
    "track:units": ("1d76db", "Units and dimensional analysis"),
    "track:core": ("5319e7", "AST, values and evaluation engine"),
    "track:parser": ("0e8a16", "Linear text parser"),
    "track:document": ("fbca04", "Worksheet document model and file formats"),
    "track:render": ("d93f0b", "Math typesetting and layout"),
    "track:cli": ("bfd4f2", "Command-line interface"),
    "track:app": ("c5def5", "Desktop application"),
    "track:docs": ("f9d0c4", "Plan, RFCs and documentation"),
    "work-package": ("bfdadc", "Claimable implementation work package"),
    "status:backlog": ("e4e669", "Not ready yet; depends on another work package or RFC"),
    "status:ready": ("0e8a16", "Ready for an agent to claim"),
    "status:claimed": ("fbca04", "Claimed by an agent (lease active)"),
    "status:blocked": ("d93f0b", "Claimed but blocked; see latest issue comment"),
    "status:review": ("5319e7", "Submitted for review (PR open)"),
}


class CoordError(RuntimeError):
    pass


def now_utc() -> datetime:
    return datetime.now(timezone.utc).replace(microsecond=0)


def iso(dt: datetime) -> str:
    return dt.astimezone(timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")


def parse_iso(s: str) -> datetime:
    return datetime.fromisoformat(s.replace("Z", "+00:00"))


def run(cmd: list[str], input_text: str | None = None, check: bool = True) -> str:
    proc = subprocess.run(cmd, input=input_text, capture_output=True, text=True)
    if check and proc.returncode != 0:
        raise CoordError(f"{' '.join(cmd[:3])} failed: {proc.stderr.strip() or proc.stdout.strip()}")
    return proc.stdout


def gh_json(args: list[str]):
    out = run(["gh", *args])
    return json.loads(out) if out.strip() else None


def comment(repo: str, issue: int, body: str) -> str:
    with tempfile.NamedTemporaryFile("w", suffix=".md", delete=False, encoding="utf-8") as f:
        f.write(body)
        path = f.name
    try:
        return run(["gh", "issue", "comment", str(issue), "--repo", repo, "--body-file", path]).strip()
    finally:
        os.unlink(path)


def get_issue(repo: str, issue: int) -> dict:
    return gh_json([
        "issue", "view", str(issue), "--repo", repo,
        "--json", "number,title,state,body,labels,comments,assignees,url,updatedAt",
    ])


def label_names(issue: dict) -> set[str]:
    return {l["name"] for l in issue.get("labels", [])}


def update_labels(repo: str, issue: int, add: set[str], remove: set[str]) -> None:
    cur = label_names(get_issue(repo, issue))
    add = sorted(add - cur)
    remove = sorted(remove & cur)
    if not add and not remove:
        return
    cmd = ["gh", "issue", "edit", str(issue), "--repo", repo]
    for l in add:
        cmd += ["--add-label", l]
    for l in remove:
        cmd += ["--remove-label", l]
    run(cmd)


def all_events(issue: dict) -> dict[str, dict]:
    events: dict[str, dict] = {}
    for c in issue.get("comments", []):
        for m in MARKER_RE.finditer(c.get("body", "")):
            try:
                ev = json.loads(m.group(1))
            except json.JSONDecodeError:
                continue
            agent = ev.get("agent")
            if agent:
                ev["_comment_author"] = (c.get("author") or {}).get("login", "")
                ev["_created"] = c.get("createdAt", "")
                events[agent] = ev
    return events


def active_claims(issue: dict) -> dict[str, dict]:
    now = now_utc()
    out: dict[str, dict] = {}
    for agent, ev in all_events(issue).items():
        typ = ev.get("type")
        if typ in ("release", "submit"):
            continue
        exp = ev.get("expires")
        if exp and parse_iso(exp) <= now:
            continue
        out[agent] = ev
    return out


def require_claim(issue: dict, agent: str) -> dict:
    claims = active_claims(issue)
    if agent not in claims:
        others = ", ".join(f"{a}({c.get('branch','?')})" for a, c in claims.items()) or "none"
        raise CoordError(f"agent '{agent}' does not hold an active claim; active claims: {others}")
    return claims[agent]


def marker_body(ev: dict, lines: list[str]) -> str:
    return "\n".join(lines) + "\n\n<!-- agent-coord:" + json.dumps(ev, separators=(",", ":")) + " -->\n"


def cmd_labels(args: argparse.Namespace) -> int:
    existing = {l["name"] for l in gh_json(["label", "list", "--repo", args.repo, "--limit", "200", "--json", "name"])}
    created = []
    for name, (color, desc) in LABELS.items():
        if name in existing:
            continue
        if args.dry_run:
            print(f"would create label {name}")
            continue
        run(["gh", "label", "create", name, "--repo", args.repo, "--color", color, "--description", desc])
        created.append(name)
    if args.dry_run:
        missing = sum(1 for n in LABELS if n not in existing)
        print(f"dry-run: {len(LABELS)} labels checked, {missing} missing: "
              + ", ".join(n for n in LABELS if n not in existing))
    else:
        print(f"labels ready: {len(LABELS) - len(created)} existing, {len(created)} created"
              + (f" ({', '.join(created)})" if created else ""))
    return 0


def cmd_claim(args: argparse.Namespace) -> int:
    issue = get_issue(args.repo, args.issue)
    if issue["state"] != "OPEN":
        raise CoordError(f"issue #{args.issue} is {issue['state']}")
    claims = active_claims(issue)
    others = {a: c for a, c in claims.items() if a != args.agent}
    if others and not args.steal:
        detail = "; ".join(f"{a} branch={c.get('branch','?')} expires={c.get('expires','?')}" for a, c in others.items())
        raise CoordError(f"issue #{args.issue} already claimed ({detail}); use --steal only after coordinating")
    if args.agent in claims and not args.steal:
        # idempotent re-claim refreshes the lease
        pass
    now = now_utc()
    exp = now + timedelta(hours=args.ttl_hours)
    ev = {
        "type": "claim", "agent": args.agent, "issue": args.issue,
        "branch": args.branch or claims.get(args.agent, {}).get("branch", ""),
        "worktree": args.worktree or claims.get(args.agent, {}).get("worktree", ""),
        "at": iso(now), "expires": iso(exp), "ttl_hours": args.ttl_hours, "steal": bool(args.steal),
    }
    if args.steal and others:
        ev["stolen_from"] = sorted(others)
    if args.dry_run:
        print(json.dumps({"action": "claim", "issue": args.issue, "claim": ev}, indent=2))
        return 0
    lines = [
        f"**[agent:{args.agent}]** claimed #{args.issue} for `{ev['branch'] or 'unassigned branch'}`.",
        f"Worktree: `{ev['worktree'] or 'not recorded'}` · lease {args.ttl_hours}h → `{ev['expires']}`",
    ]
    if ev.get("stolen_from"):
        lines.insert(1, f"Takeover from: {', '.join(ev['stolen_from'])} (previous lease stale/released by coordinator).")
    comment(args.repo, args.issue, marker_body(ev, lines))
    update_labels(args.repo, args.issue, {"status:claimed"}, {"status:ready", "status:blocked", "status:review"})
    print(f"claimed #{args.issue} as {args.agent}; expires {ev['expires']}")
    return 0


def cmd_progress(args: argparse.Namespace) -> int:
    issue = get_issue(args.repo, args.issue)
    claim = require_claim(issue, args.agent)
    now = now_utc()
    exp = now + timedelta(hours=args.ttl_hours)
    ev = {
        "type": "progress", "agent": args.agent, "issue": args.issue,
        "branch": claim.get("branch", ""), "worktree": claim.get("worktree", ""),
        "at": iso(now), "expires": iso(exp), "ttl_hours": args.ttl_hours,
        "note": args.message,
    }
    if args.dry_run:
        print(json.dumps({"action": "progress", "issue": args.issue, "event": ev}, indent=2))
        return 0
    comment(args.repo, args.issue, marker_body(ev, [
        f"**[agent:{args.agent}]** progress on #{args.issue}: {args.message}",
        f"Lease renewed {args.ttl_hours}h → `{ev['expires']}`",
    ]))
    update_labels(args.repo, args.issue, {"status:claimed"}, {"status:ready", "status:blocked", "status:review"})
    print(f"progress posted on #{args.issue}; lease expires {ev['expires']}")
    return 0


def cmd_block(args: argparse.Namespace) -> int:
    issue = get_issue(args.repo, args.issue)
    claim = require_claim(issue, args.agent)
    now = now_utc()
    exp = now + timedelta(hours=args.ttl_hours)
    ev = {
        "type": "block", "agent": args.agent, "issue": args.issue,
        "branch": claim.get("branch", ""), "worktree": claim.get("worktree", ""),
        "at": iso(now), "expires": iso(exp), "ttl_hours": args.ttl_hours,
        "reason": args.reason,
    }
    if args.dry_run:
        print(json.dumps({"action": "block", "issue": args.issue, "event": ev}, indent=2))
        return 0
    comment(args.repo, args.issue, marker_body(ev, [
        f"**[agent:{args.agent}]** blocked on #{args.issue}: {args.reason}",
        f"Lease held until `{ev['expires']}`; coordinator/another agent should weigh in.",
    ]))
    update_labels(args.repo, args.issue, {"status:blocked"}, {"status:claimed", "status:ready", "status:review"})
    print(f"blocked #{args.issue} ({args.agent}); expires {ev['expires']}")
    return 0


def cmd_release(args: argparse.Namespace) -> int:
    issue = get_issue(args.repo, args.issue)
    claim = active_claims(issue).get(args.agent)
    if claim is None:
        raise CoordError(f"agent '{args.agent}' holds no active claim on #{args.issue}")
    ev = {"type": "release", "agent": args.agent, "issue": args.issue,
          "at": iso(now_utc()), "reason": args.reason or ""}
    if args.dry_run:
        print(json.dumps({"action": "release", "issue": args.issue, "event": ev}, indent=2))
        return 0
    comment(args.repo, args.issue, marker_body(ev, [
        f"**[agent:{args.agent}]** released #{args.issue}" + (f": {args.reason}" if args.reason else "."),
        "Issue returned to the ready queue.",
    ]))
    update_labels(args.repo, args.issue, {"status:ready"}, {"status:claimed", "status:blocked", "status:review"})
    print(f"released #{args.issue}")
    return 0


def cmd_submit(args: argparse.Namespace) -> int:
    issue = get_issue(args.repo, args.issue)
    claim = require_claim(issue, args.agent)
    ev = {
        "type": "submit", "agent": args.agent, "issue": args.issue,
        "branch": claim.get("branch", ""), "pr": args.pr,
        "at": iso(now_utc()), "note": args.message or "",
    }
    if args.dry_run:
        print(json.dumps({"action": "submit", "issue": args.issue, "event": ev}, indent=2))
        return 0
    comment(args.repo, args.issue, marker_body(ev, [
        f"**[agent:{args.agent}]** submitted #{args.issue} for review.",
        f"PR: {args.pr}" + (f" — {args.message}" if args.message else ""),
    ]))
    update_labels(args.repo, args.issue, {"status:review"}, {"status:claimed", "status:blocked", "status:ready"})
    print(f"submitted #{args.issue}: {args.pr}")
    return 0


def list_issues(repo: str, state: str, label: str | None) -> list[dict]:
    cmd = ["issue", "list", "--repo", repo, "--state", state, "--limit", "100",
           "--json", "number,title,labels,url,updatedAt"]
    if label:
        cmd += ["--label", label]
    return gh_json(cmd) or []


def issue_with_claim(repo: str, item: dict) -> dict:
    full = get_issue(repo, item["number"])
    return full


def cmd_status(args: argparse.Namespace) -> int:
    items = list_issues(args.repo, "open", args.label)
    rows = []
    for item in items:
        full = issue_with_claim(args.repo, item)
        claims = active_claims(full)
        labels = sorted(label_names(full))
        status = next((l for l in labels if l.startswith("status:")), "-")
        rows.append({
            "number": full["number"], "title": full["title"], "status": status,
            "labels": labels,
            "claims": {a: {"branch": c.get("branch", ""), "expires": c.get("expires", ""),
                           "type": c.get("type", "")} for a, c in claims.items()},
            "url": full.get("url", ""),
        })
    if args.json:
        print(json.dumps(rows, indent=2))
        return 0
    if not rows:
        print("no matching open issues")
        return 0
    for r in rows:
        claim_str = "; ".join(f"{a}@{c['branch'] or '?'} ({c['expires']})" for a, c in r["claims"].items()) or "-"
        print(f"#{r['number']} [{r['status']}] {r['title']} | claims: {claim_str}")
    return 0


def cmd_next(args: argparse.Namespace) -> int:
    label = args.label or "status:ready"
    items = list_issues(args.repo, "open", label)
    ready = []
    for item in items:
        full = issue_with_claim(args.repo, item)
        labels = label_names(full)
        if "status:ready" not in labels:
            continue
        if active_claims(full):
            continue
        ready.append({"number": full["number"], "title": full["title"], "url": full.get("url", ""),
                      "labels": sorted(labels)})
    ready.sort(key=lambda x: x["number"])
    if args.json:
        print(json.dumps(ready, indent=2))
        return 0
    if not ready:
        print("no unclaimed status:ready issues")
        return 0
    for r in ready[: args.limit]:
        print(f"#{r['number']} {r['title']} -> {r['url']}")
    return 0


def cmd_worktree(args: argparse.Namespace) -> int:
    issue = get_issue(args.repo, args.issue)
    if issue["state"] != "OPEN":
        raise CoordError(f"issue #{args.issue} is {issue['state']}")
    claims = active_claims(issue)
    others = {a: c for a, c in claims.items() if a != args.agent}
    if others and not args.steal:
        raise CoordError(f"issue #{args.issue} already claimed by {list(others)}; use --steal after coordinating")
    title = re.sub(r"^(?:WP-\d+[: ]*|Native WP:)", "", issue["title"], flags=re.I).strip()
    slug = re.sub(r"[^a-z0-9]+", "-", title.lower()).strip("-")[:32] or f"issue-{args.issue}"
    branch = args.branch or f"{args.track}/issue-{args.issue}-{slug}"
    root = Path(args.root)
    root.mkdir(parents=True, exist_ok=True)
    safe_agent = re.sub(r"[^A-Za-z0-9_.-]+", "-", args.agent)
    path = root / f"agent-{safe_agent}-issue-{args.issue}"
    if path.exists():
        raise CoordError(f"worktree path already exists: {path}")
    check_branch = subprocess.run(["git", "-C", str(ROOT), "show-ref", "--verify", "--quiet",
                                   f"refs/heads/{branch}"])
    if check_branch.returncode == 0:
        raise CoordError(f"local branch already exists: {branch}")
    if args.dry_run:
        print(json.dumps({"branch": branch, "worktree": str(path), "issue": args.issue,
                          "agent": args.agent}, indent=2))
        return 0
    run(["git", "-C", str(ROOT), "fetch", "origin", "main"])
    run(["git", "-C", str(ROOT), "worktree", "add", "-b", branch, str(path), "origin/main"])
    ns = argparse.Namespace(repo=args.repo, issue=args.issue, agent=args.agent, branch=branch,
                            worktree=str(path), ttl_hours=args.ttl_hours, steal=args.steal,
                            dry_run=False)
    try:
        cmd_claim(ns)
    except CoordError:
        print(f"warning: worktree created at {path}, but claim failed; clean up or coordinate", file=sys.stderr)
        raise
    print(f"worktree: {path}\nbranch:   {branch}\nagent:    {args.agent}")
    return 0


def build_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--repo", default=DEFAULT_REPO)
    sub = ap.add_subparsers(dest="cmd", required=True)

    p = sub.add_parser("labels", help="create missing coordination labels")
    p.add_argument("--dry-run", action="store_true")
    p.set_defaults(func=cmd_labels)

    p = sub.add_parser("start", help="create an isolated worktree and claim an issue")
    p.add_argument("issue", type=int)
    p.add_argument("--agent", required=True, help="stable agent id (shared gh account safe)")
    p.add_argument("--track", default="wp")
    p.add_argument("--branch", default=None)
    p.add_argument("--root", default=os.environ.get("AGENT_WORKTREE_ROOT", "/tmp/opencode"))
    p.add_argument("--ttl-hours", type=float, default=8.0)
    p.add_argument("--steal", action="store_true")
    p.add_argument("--dry-run", action="store_true")
    p.set_defaults(func=cmd_worktree)

    p = sub.add_parser("claim", help="claim an issue (posts a lease marker)")
    p.add_argument("issue", type=int)
    p.add_argument("--agent", required=True)
    p.add_argument("--branch", default="")
    p.add_argument("--worktree", default="")
    p.add_argument("--ttl-hours", type=float, default=8.0)
    p.add_argument("--steal", action="store_true")
    p.add_argument("--dry-run", action="store_true")
    p.set_defaults(func=cmd_claim)

    p = sub.add_parser("progress", help="post progress and renew your claim lease")
    p.add_argument("issue", type=int)
    p.add_argument("--agent", required=True)
    p.add_argument("--message", required=True)
    p.add_argument("--ttl-hours", type=float, default=8.0)
    p.add_argument("--dry-run", action="store_true")
    p.set_defaults(func=cmd_progress)

    p = sub.add_parser("block", help="mark your claimed issue blocked")
    p.add_argument("issue", type=int)
    p.add_argument("--agent", required=True)
    p.add_argument("--reason", required=True)
    p.add_argument("--ttl-hours", type=float, default=8.0)
    p.add_argument("--dry-run", action="store_true")
    p.set_defaults(func=cmd_block)

    p = sub.add_parser("release", help="release your claim back to ready")
    p.add_argument("issue", type=int)
    p.add_argument("--agent", required=True)
    p.add_argument("--reason", default="")
    p.add_argument("--dry-run", action="store_true")
    p.set_defaults(func=cmd_release)

    p = sub.add_parser("submit", help="submit claimed issue for review with a PR link")
    p.add_argument("issue", type=int)
    p.add_argument("--agent", required=True)
    p.add_argument("--pr", required=True)
    p.add_argument("--message", default="")
    p.add_argument("--dry-run", action="store_true")
    p.set_defaults(func=cmd_submit)

    p = sub.add_parser("status", help="show open issues + active claims")
    p.add_argument("--label", default="work-package")
    p.add_argument("--json", action="store_true")
    p.set_defaults(func=cmd_status)

    p = sub.add_parser("next", help="list unclaimed status:ready issues")
    p.add_argument("--label", default=os.environ.get("AGENT_READY_LABEL", "status:ready"))
    p.add_argument("--limit", type=int, default=20)
    p.add_argument("--json", action="store_true")
    p.set_defaults(func=cmd_next)

    return ap


def main(argv: list[str] | None = None) -> int:
    ap = build_parser()
    args = ap.parse_args(argv)
    # allow --repo after subcommand too by reading from args if present
    try:
        return args.func(args)
    except CoordError as e:
        print(f"agent_coord: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
