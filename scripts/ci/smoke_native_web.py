"""Exercise a trusted native binary on loopback, with synthetic evidence and model."""

from __future__ import annotations

import argparse
import http.client
import json
import re
import subprocess
import tempfile
import threading
import time
from collections.abc import Iterator
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any
from uuid import uuid4

from smoke_native import Runner, SmokeError, require, sha256, validate_binary

KEY = "dummy-private-provider-value"
SOURCE = "Synthetic sample. The marker is quartzprobe."
WS = "/workspaces/review"


class LocalApi:
    def __init__(self, port: int) -> None:
        self.port = port
        self.instance = ""
        self.requests = 0

    def call(
        self,
        path: str,
        data: Any = None,
        *,
        method: str | None = None,
        status: int = 200,
        trusted: bool = True,
        origin: str | None = None,
        stream: bool = False,
    ) -> Any:
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=35)
        headers = {"X-SuperMedicine": "1"} if trusted else {}
        if stream:
            headers["Accept"] = "application/x-ndjson"
        if origin:
            headers["Origin"] = origin
        if self.instance:
            headers["X-Workspace-Instance"] = self.instance
        if isinstance(data, bytes):
            headers["Content-Type"] = "application/octet-stream"
        elif data is not None:
            headers["Content-Type"] = "application/json"
            data = json.dumps(data).encode()
        try:
            self.requests += 1
            verb = method or ("POST" if data is not None else "GET")
            connection.request(verb, "/api/v1" + path, data, headers)
            reply = connection.getresponse()
            raw = reply.read()
            require(KEY.encode() not in raw, "Model secret exposed in a response")
            require(reply.getheader("Cache-Control") == "no-store", "Cacheable API")
            if stream and reply.status == status:
                require(reply.getheader("Content-Type") == "application/x-ndjson", "Stream not negotiated")
                require(raw.endswith(b"\n"), "Unterminated stream")
                return [json.loads(line) for line in raw.splitlines()]
            result = json.loads(raw)
            if reply.status != status:
                code = (
                    result.get("error", {}).get("code")
                    if isinstance(result, dict)
                    else ""
                )
                raise SmokeError(
                    f"{verb} {path} expected {status}, got {reply.status} {code}"
                )
            return result
        finally:
            connection.close()


@contextmanager
def local_web(cli: Runner) -> Iterator[LocalApi]:
    log = cli.root / "web-startup.txt"
    with (
        log.open("wb") as stderr,
        subprocess.Popen(
            [
                str(cli.binary),
                "--data-dir",
                str(cli.database),
                "web",
                "--port",
                "0",
                "--allow-shutdown",
            ],
            cwd=cli.root,
            env=cli.env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=stderr,
        ) as process,
    ):
        try:
            deadline = time.monotonic() + 20
            while time.monotonic() < deadline and process.poll() is None:
                match = re.search(rb"http://127\.0\.0\.1:(\d+)\s", log.read_bytes())
                if match:
                    api = LocalApi(int(match[1]))
                    require(api.call("/health")["status"] == "ok", "Service unhealthy")
                    yield api
                    reply = api.call("/shutdown", method="POST")
                    require(reply["status"] == "closing", "Shutdown not acknowledged")
                    require(process.wait(timeout=8) == 0, "Server exited abnormally")
                    return
                time.sleep(0.05)
            raise SmokeError("Native server did not start on loopback")
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()


@contextmanager
def model_server() -> Iterator[tuple[str, list[bytes]]]:
    calls: list[bytes] = []

    class Model(BaseHTTPRequestHandler):
        def do_POST(self) -> None:
            if (
                self.path != "/v1/chat/completions"
                or self.headers.get("Authorization") != f"Bearer {KEY}"
            ):
                self.send_error(401)
                return
            calls.append(self.rfile.read(int(self.headers["Content-Length"])))
            text = {
                2: '[{"source":1,"quote":"The marker is quartzprobe."}]',
                3: '{"approved":true,"selected":[1]}',
                4: "partial response",
            }.get(len(calls), "The marker is quartzprobe. [1]")
            payload = json.dumps(
                {
                    "choices": [
                        {
                            "message": {"role": "assistant", "content": text},
                            "finish_reason": "length" if len(calls) == 4 else "stop",
                        }
                    ]
                }
            ).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

        def log_message(self, *args: Any) -> None:
            pass

    with ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}/v1", calls
        finally:
            server.shutdown()
            worker.join(timeout=5)


def check_catalog(api: LocalApi) -> list[str]:
    tools = api.call("/tools/scan")["rust"]
    names = [tool["id"] for tool in tools]
    require(len(set(names)) == len(names) >= 34, "Catalog incomplete")
    added = api.call(WS + "/tools", {"selections": names})
    require(added["added_count"] == len(names), "Tools not activated")
    for tool in tools:
        name, params = tool["id"], tool["example"]
        path = WS + "/tools/rust/" + name
        preview = api.call(path + "/prepare", {"dry_run": True, "parameters": params})
        require(
            preview["executed"] is False and preview["tool_id"] == name,
            f"Bad preview {name}",
        )
        result = api.call(path + "/run", params)
        require(
            result["tool_id"] == name and result["backend"] == "rust",
            f"Wrong runtime {name}",
        )
        require(
            result["requires_human_review"] and bool(result["output"]),
            f"Missing output {name}",
        )
        if name == "stats.descriptive":
            require(result["output"]["mean"] == 4.25, "Wrong example mean")
        if name == "r.survival.cox":
            ll = result["output"]["log_likelihood"]
            require(abs(ll + 11.636519718929469) < 1e-8, "Cox reference mismatch")
    return names


def check_records(api: LocalApi, cli: Runner) -> None:
    catalog = cli.run("experiment-record", "templates")
    doc = {
        "format": catalog["format"],
        "template": "flow-cytometry",
        "title": "Archive QA",
        "fields": {"sample": "case-035", "detail1": "A.fcs", "results": "initial"},
    }
    url = WS + "/records"
    api.call(url, dict(doc, template="unknown"), status=422)
    item = api.call(url, doc)
    path = url + "/" + item["id"]
    require(api.call(path)["data"] == doc, "Record changed on read")
    require(api.call(url + "?q=CASE-035")["items"][0]["id"] == item["id"], "Search failed")
    edited = dict(doc, title="Reviewed archive")
    update = {"revision": item["revision"], "data": edited}
    latest = api.call(path, update, method="PUT")
    api.call(path, update, method="PUT", status=409)
    removal = {"revision": item["revision"], "confirm": item["id"]}
    api.call(path, removal, method="DELETE", status=409)
    saved = cli.run("experiment-record", "export", item["id"], ws="review")
    require(saved == edited, "CLI export differs from saved record")
    copy = cli.run("experiment-record", "add", ws="review", payload=saved)
    require(copy["id"] != item["id"] and copy["data"] == edited, "Import overwrote record")
    api.call(path, dict(removal, revision=latest["revision"]), method="DELETE")
    api.call(path, status=404)
    cli.run("experiment-record", "delete", copy["id"], "--confirm", copy["id"],
            "--revision", str(copy["revision"]), ws="review")
    require(not api.call(url)["items"], "Record removal incomplete")


def check_conversation(api: LocalApi, endpoint: str, paper_id: str, question: dict[str, Any]) -> None:
    """Check the shipped HTTP protocol against a real loopback model."""
    data = dict(question, request_id=str(uuid4()), conversation={"budget": 1024})
    events = api.call(endpoint, data, stream=True)
    phases = [event["phase"] for event in events if event["type"] == "phase"]
    require("retrieving" in phases and "generating" in phases, "No reader progress")
    require(events[-1]["type"] == "done", "Missing terminal event")
    chunks = events[len(phases):-1]
    require(chunks and all(event["type"] == "delta" for event in chunks), "Invalid answer stream")
    text = "".join(event["text"] for event in chunks)
    result = events[-1]["result"]
    require(text == "The marker is quartzprobe. [1]" and result["citations"] == [1], "Stream lost a citation")
    context = result["context"]
    require(context["turns"] == 1 and context["used"] > 0 and context["cursor"], "Missing conversation")
    request = {
        "workspace_id": "review", "paper_id": paper_id, "action": "compact",
        "expected_revision": question["expected_revision"], "conversation": {"cursor": context["cursor"]},
    }
    saved = api.call("/chat/context", request)["context"]
    require(saved["compacted"] == 1 and saved["method"] == "model" and saved["summary"], "Summary not saved")
    api.call("/chat/context", dict(request, action="clear", conversation={"cursor": saved["cursor"]}))
    expired = api.call(endpoint, dict(data, request_id=str(uuid4()), conversation=request["conversation"]), stream=True)
    require(expired[-1]["type"] == "error" and expired[-1]["error"]["code"] == "context_expired",
            "Cleared reader context was reused")


def exercise(api: LocalApi, cli: Runner) -> dict[str, Any]:
    api.call("/status", trusted=False, status=403)
    api.call("/shutdown", method="POST", trusted=False, status=403)
    api.call("/workspaces", {"id": "bad"}, origin="https://example.invalid", status=403)
    require(api.call("/workspaces") == [], "Cross-origin write accepted")
    api.instance = api.call("/workspaces", {"id": "review"})["instance_id"]
    check_records(api, cli)
    require(api.call("/status")["multi_agent"] is False, "Unexpected default")
    note = api.call(
        WS + "/experiences", {"title": "Draft", "summary": "First", "confirm": True}
    )
    path = WS + "/experiences/" + note["id"]
    updated = api.call(
        path, {"revision": note["revision"], "summary": "Second"}, method="PATCH"
    )
    removal = {
        "scope": "workspace",
        "confirm": note["id"],
        "revision": note["revision"],
    }
    api.call(path, removal, method="DELETE", status=409)
    require(api.call(path)["summary"] == "Second", "Stale removal lost the edit")
    api.call(path, dict(removal, revision=updated["revision"]), method="DELETE")
    names = check_catalog(api)
    with model_server() as (url, calls):
        profile = {
            "provider": "local",
            "model": "demo",
            "api_format": "openai",
            "base_url": url,
            "api_key": KEY,
        }
        api.call("/llm/providers", profile)
        revision = api.call("/status")["model"]["revision"]
        question = {
            "workspace_id": "review",
            "message": "quartzprobe",
            "expected_revision": revision,
        }
        failure = api.call("/chat", question, status=422)
        require(failure["error"]["code"] == "insufficient_evidence", "Wrong refusal")
        paper = api.call(WS + "/papers/upload?filename=source.txt", SOURCE.encode())[
            "paper"
        ]
        hit = api.call(WS + "/search?q=quartzprobe")[0]
        require(hit["paper_id"] == paper["id"] and hit["text"] == SOURCE, "Bad source")
        api.call("/chat", dict(question, expected_revision="expired"), status=409)
        require(not calls, "Premature dispatch")
        answer = api.call("/chat", question)
        require(
            answer["citations"] == [1] and answer["sources"][0]["text"] == SOURCE,
            "Bad citation",
        )
        require(
            answer["requires_human_review"] and not answer["claim_support_checked"],
            "Unsupported trust claim",
        )
        multi = dict(question, agent_mode="multi")
        failed = api.call("/chat", multi, status=422)
        require(
            failed["error"]["code"] == "incomplete_response", "Partial answer accepted"
        )
        require(len(api.call(WS + "/dialog-history")) == 1, "Failure published")
        resumed = api.call("/chat", dict(multi, resume=True))
        require(
            resumed["roles"] == ["delta", "alpha", "beta", "gamma"], "Incomplete review"
        )
        require(len(calls) == 5, "Checkpoint replayed approved requests")
        require(
            all(
                KEY.encode() not in req and paper["id"].encode() not in req
                for req in calls
            ),
            "Leaked internal fields",
        )
        history = api.call(WS + "/dialog-history")
        require(
            len(history) == 2 and "quartzprobe" not in json.dumps(history),
            "Incorrect history",
        )
        runs = cli.run("history", "--runs", ws="review")
        require(
            sorted((r["status"], r["attempts"]) for r in runs)
            == [
                ("insufficient_evidence", 1),
                ("model_changed", 1),
                ("success", 1),
                ("success", 2),
            ]
            and "quartzprobe" not in json.dumps(runs),
            "Incorrect audit",
        )
        path = WS + "/papers/" + paper["id"]
        page = api.call(path + "/pages/1")
        require(page["text"] == SOURCE and page["paper_id"] == paper["id"], "Reader page mismatch")
        selected = {
            "message": "Explain the marker.",
            "selection": "The marker is quartzprobe.",
            "page": 1,
            "expected_revision": revision,
        }
        endpoint = path + "/ask"
        api.call(endpoint, dict(selected, selection="forged text"), status=422)
        require(len(calls) == 5, "Unverified text reached the model")
        first = api.call(endpoint, selected)
        require(
            first["sources"][0]["text"] == selected["selection"]
            and first["sources"][0]["paper_id"] == paper["id"]
            and first["citations"] == [1]
            and b"Synthetic sample" not in calls[-1],
            "Selected passage scope changed",
        )
        follow = {
            "message": "Where does it appear?",
            "page": 1,
            "expected_revision": revision,
            "history": [
                {"role": "user", "content": selected["message"]},
                {"role": "assistant", "content": first["output"]},
            ],
        }
        second = api.call(endpoint, follow)
        require(
            second["sources"][0]["page"] == 1 and selected["message"].encode() in calls[-1],
            "Reader lost page or conversation history",
        )
        check_conversation(api, endpoint, paper["id"], selected)
        require(len(calls) == 9, "Unexpected model calls for reader and summary")
        api.call(path, {"confirm": paper["id"]}, method="DELETE")
        api.call(endpoint, selected, status=404)
        api.call("/chat", question, status=422)
        require(len(calls) == 9, "Withheld evidence was dispatched")
    api.call(WS, {"confirm": "review"}, method="DELETE")
    instance = api.call("/workspaces", {"id": "review"})["instance_id"]
    api.call(WS + "/papers", status=409)
    api.instance = instance
    for route in ["/papers", "/runs", "/dialog-history", "/experiences"]:
        require(api.call(WS + route) == [], f"Recreated workspace inherited {route}")
    require(api.call(WS + "/tools")["rust"] == [], "Stale tool activation")
    return {"requests": api.requests, "tools": names, "model_calls": len(calls)}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    binary = parser.parse_args().binary.resolve(strict=True)
    validate_binary(binary)
    with tempfile.TemporaryDirectory(prefix="sm-native-web-") as tmp:
        cli = Runner(Path(tmp).resolve(strict=True), binary)
        with local_web(cli) as api:
            report = exercise(api, cli)
        report["requests"] = api.requests
        print(json.dumps({"ok": True, "sha256": sha256(binary), **report}))


if __name__ == "__main__":
    main()
