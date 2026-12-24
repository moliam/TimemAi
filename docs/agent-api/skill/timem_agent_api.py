#!/usr/bin/env python3
"""Minimal Timem Agent API client (standard library only).

Commands: ask, wait, status, outputs. See SKILL.md. Env: TIMEM_BASE, TIMEM_TOKEN.
"""
import argparse
import json
import os
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

EXIT_BUSY, EXIT_ERROR = 2, 3


def _base():
    base = os.environ.get("TIMEM_BASE", "").rstrip("/")
    if not base:
        sys.exit("TIMEM_BASE is not set (e.g. http://127.0.0.1:5177)")
    return base


def _token():
    return os.environ.get("TIMEM_TOKEN") or None


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


OPENER = urllib.request.build_opener(NoRedirect())


def call(method, path, body=None, timeout=10.0, token=None, base=None):
    base = base or _base()
    token = token or _token()
    headers = {"Accept": "application/json"}
    if token:
        headers["Authorization"] = f"Bearer {token}"
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(base + "/api/agent/v1" + path, data=data, method=method, headers=headers)
    try:
        with OPENER.open(req, timeout=timeout) as resp:
            return resp.status, json.loads(resp.read() or b"{}")
    except urllib.error.HTTPError as e:
        try:
            payload = json.loads(e.read() or b"{}")
        except ValueError:
            payload = {}
        return e.code, payload


def emit(payload):
    print(json.dumps(payload, ensure_ascii=False))


def result(session_id, request_id, wait_ms=0, timeout=10.0, token=None, base=None):
    return call(
        "GET",
        f"/sessions/{urllib.parse.quote(session_id)}/requests/{urllib.parse.quote(request_id)}?wait_ms={int(wait_ms)}",
        timeout=timeout + 5,
        token=token,
        base=base,
    )


def wait(session_id, request_id, timeout=300.0, token=None, base=None):
    deadline = time.monotonic() + timeout
    while True:
        remaining = max(0, deadline - time.monotonic())
        chunk = int(min(remaining, 25.0) * 1000)
        status, payload = result(session_id, request_id, chunk, timeout=25.0, token=token, base=base)
        if status != 200:
            emit(payload)
            return EXIT_ERROR
        if payload.get("outcome") or remaining <= 0:
            emit(payload)
            return 0
        # Keep polling with bounded server-side waits until the deadline.


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--base", help="Host base URL (default $TIMEM_BASE)")
    parser.add_argument("--token", help="WebUI token for remote --public hosts (default $TIMEM_TOKEN)")
    sub = parser.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("ask", help="submit a question")
    a.add_argument("session_id")
    a.add_argument("text")
    a.add_argument("--request-id", help="stable id for idempotent retries")
    a.add_argument("--wait", type=float, metavar="SEC", help="also wait up to SEC for the answer")
    w = sub.add_parser("wait", help="wait for a request's final answer")
    w.add_argument("session_id")
    w.add_argument("request_id")
    w.add_argument("--timeout", type=float, default=300.0)
    for name in ("status", "outputs"):
        p = sub.add_parser(name)
        p.add_argument("session_id")
    args = parser.parse_args(argv)
    common = {"token": args.token, "base": args.base}
    if args.cmd == "ask":
        body = {"text": args.text}
        request_id = args.request_id or f"req_{uuid.uuid4().hex}"
        body["request_id"] = request_id
        status, payload = call("POST", f"/sessions/{urllib.parse.quote(args.session_id)}/requests", body, **common)
        if status == 409:
            emit(payload)
            return EXIT_BUSY
        if status not in (200, 202):
            emit(payload)
            return EXIT_ERROR
        if not args.wait:
            emit(payload)
            return 0
        return wait(args.session_id, request_id, args.wait, **common)
    if args.cmd == "wait":
        return wait(args.session_id, args.request_id, args.timeout, **common)
    path = "status" if args.cmd == "status" else "outputs"
    status, payload = call("GET", f"/sessions/{urllib.parse.quote(args.session_id)}/{path}", **common)
    emit(payload)
    return 0 if status == 200 else EXIT_ERROR


if __name__ == "__main__":
    sys.exit(main())
