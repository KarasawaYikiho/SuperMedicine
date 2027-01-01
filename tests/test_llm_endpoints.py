"""Exercise real loopback HTTP, streaming and reverse-proxy route selection."""

from __future__ import annotations

import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pytest

from core.config_center import ConfigCenter
from core.llm_client import create_llm_client
from core.llm_manager import LLMConfigManager
from core.llm_providers.config import LLMProviderConfig, is_local_endpoint, validate_base_url
from core.runtime_paths import RuntimePaths
from core.tui.service_bridge import bridge_request


@pytest.fixture
def local_model(monkeypatch):
    requests = []

    class Model(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            requests.append((self.path, self.headers, data))
            if self.path.startswith("/redirect/"):
                self.send_response(302)
                self.send_header("Location", "/wrong-target")
                self.end_headers()
                return
            if self.path.endswith("/responses"):
                answer = {"output_text": "answer"}
                events = [{"type": "response.completed", "response": answer}]
            elif self.path.endswith("/messages"):
                answer = {"content": [{"type": "text", "text": "answer"}]}
                events = [
                    {"type": "content_block_delta", "delta": {"text": "answer"}},
                    {"type": "message_stop"},
                ]
            else:
                answer = {"choices": [{"message": {"content": "answer"}}]}
                events = [{"choices": [{"delta": {"content": "answer"}, "finish_reason": "stop"}]}]
            stream = data.get("stream")
            raw = (
                "".join("data: " + json.dumps(item) + "\n\n" for item in events) if stream
                else json.dumps(answer)
            ).encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream" if stream else "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self):
            requests.append((self.path, self.headers, {}))
            self.send_error(404)

    # A local endpoint must not inherit the OS proxy or ambient provider key.
    monkeypatch.setenv("http_proxy", "http://127.0.0.1:1")
    monkeypatch.setenv("no_proxy", "")
    monkeypatch.setenv("OPENAI_API_KEY", "unrelated-cloud-credential")
    monkeypatch.setenv("ANTHROPIC_API_KEY", "unrelated-cloud-credential")
    with ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
        thread = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.02}, daemon=True)
        thread.start()
        try:
            yield f"http://localhost:{server.server_port}", requests
        finally:
            server.shutdown()
            thread.join(timeout=2)


@pytest.mark.parametrize("api,path", [
    ("openai", "/chat/completions"), ("responses", "/responses"), ("anthropic", "/messages"),
])
@pytest.mark.parametrize("keyed", [True, False])
def test_local_proxy_preserves_route_and_auth_for_json_and_stream(local_model, monkeypatch, api, path, keyed):
    root, requests = local_model
    route = "/model-gateway/v1" + path
    monkeypatch.setenv("EXPLICIT_PROXY_KEY", "test-only-proxy-key")
    client = create_llm_client(
        "anthropic" if api == "anthropic" else "openai", api_format=api,
        base_url=root + route + "/", model="demo", timeout=2,
        **({"api_key_env": "EXPLICIT_PROXY_KEY"} if keyed else {}),
    )
    assert client.complete("test")["content"] == "answer"
    chunks = list(client.chat_stream([{"role": "user", "content": "test"}]))
    assert "".join(chunk["delta"] for chunk in chunks) == "answer"
    assert len(requests) == 2
    for url, headers, payload in requests:
        assert url == route and payload["model"] == "demo"
        assert "unrelated-cloud-credential" not in str(headers)
        if not keyed:
            assert "Authorization" not in headers and "x-api-key" not in headers
        elif api == "anthropic":
            assert headers.get("x-api-key") == "test-only-proxy-key"
        else:
            assert headers.get("Authorization") == "Bearer test-only-proxy-key"


def test_local_proxy_root_is_literal_and_cannot_redirect(local_model):
    root, requests = local_model
    client = create_llm_client("openai", base_url=root, model="demo")
    assert client.complete("test")["content"] == "answer"
    client = create_llm_client("openai", base_url=root + "/redirect", model="demo", api_key="test-key")
    assert client.complete("test")["error"]["code"] == "http_error"
    assert [item[0] for item in requests] == ["/chat/completions", "/redirect/chat/completions"]


@pytest.mark.parametrize("url", [
    "http://127.0.0.1:11434/v1", "http://127.42.7.9:8181/proxy/v1",
    "https://LOCALHOST:1234", "http://[::1]:8080/mapping",
])
def test_only_explicit_loopback_accepts_empty_credentials(url, monkeypatch):
    monkeypatch.delenv("EXPLICIT_PROXY_KEY", raising=False)
    assert is_local_endpoint(url)
    assert LLMProviderConfig.from_mapping("demo", base_url=url, model="m").validation_error() is None
    explicit = LLMProviderConfig.from_mapping("demo", base_url=url, model="m", api_key_env="EXPLICIT_PROXY_KEY")
    assert explicit.validation_error()["error"]["code"] == "missing_api_key"
    remote = LLMProviderConfig.from_mapping("test-remote", base_url="https://localhost.example/v1", model="m")
    assert remote.validation_error()["error"]["code"] == "missing_api_key"


@pytest.mark.parametrize("url", [
    "http://localhost.example/v1", "http://127.0.0.1.example/v1", "http://192.168.1.8/v1",
    "http://127.1/v1", "http://localhost:0", "http://[::1]suffix:80", "http://localhost:",
    "http://[::1]:90000", "http://@localhost/v1", "https://user:key@remote.test/v1",
    "http://127.0.0.1/v1?token=secret", "http://127.0.0.1/v1#secret",
    "http://localhost/../v1", "http://localhost/%2e%2e/v1", "http://localhost/a%2fb",
    "http://localhost/v1/api_key%3Dprivate", "http://localhost/%E2%80%AE",
    "http://localhost/%0A", "http://localhost/%", "http://localhost//v1", "file:///v1",
    "https://remote.test/v1\n", "http://localhost\\other/v1",
])
def test_invalid_endpoints_rejected_before_saving_or_sending(tmp_path, url):
    assert not is_local_endpoint(url)
    with pytest.raises(ValueError):
        validate_base_url(url)
    path = tmp_path / "config.yaml"
    manager = LLMConfigManager(ConfigCenter(path))
    rejected = manager.add_provider("demo", {"base_url": url, "model": "m"})
    assert rejected["error"]["code"] == "invalid_base_url" and not path.exists()
    config = LLMProviderConfig.from_mapping("demo", base_url=url, model="m", api_key="fixture")
    assert config.validation_error()["error"]["code"] == "invalid_base_url"
    assert config.safe_dict()["base_url"] == "<invalid>"


def test_configured_local_mapping_survives_restart_and_cannot_inherit_remote_headers(tmp_path, local_model):
    root, requests = local_model
    config = ConfigCenter(tmp_path / "config.yaml")
    manager = LLMConfigManager(config)
    assert manager.add_provider("openai", {
        "base_url": "https://remote.test/v1", "model": "first",
        "api_key": "never-inherit", "headers": {"X-Proxy-Auth": "never-inherit"},
    }, set_current=True)["ok"]
    assert manager.add_provider("openai", {
        "base_url": root + "/mapped/v1/chat/completions", "model": "local",
    }, set_current=True)["ok"]
    persisted = ConfigCenter(config.config_path)
    assert persisted.diagnose_llm_config()["ok"]
    client = LLMConfigManager(persisted).create_client()
    assert client.complete("test")["content"] == "answer"
    route, headers, _ = requests[-1]
    assert route == "/mapped/v1/chat/completions"
    assert "Authorization" not in headers and "X-Proxy-Auth" not in headers
    for suffix in ("/responses", "/messages/chat/completions", "/chat/completions/chat/completions"):
        with pytest.raises(ValueError):
            validate_base_url(root + suffix, "openai")


def test_terminal_accepts_keyless_loopback_but_requires_remote_key_reference(tmp_path):
    paths = RuntimePaths.resolve(project_root=tmp_path, source_root=tmp_path, environ={})
    action = {"operation": "action", "route": "llm"}
    local = bridge_request({
        **action, "value": "add:local http://127.0.0.1:11434/v1 demo timeout=7",
    }, paths)
    assert local["ok"], local
    catalog = bridge_request({"operation": "catalog"}, paths)["data"]
    assert catalog["model_remote"] is False and catalog["chat_model"] == "local / demo"
    remote = bridge_request({**action, "value": "add:remote https://remote.example/v1 demo"}, paths)
    assert remote["error"]["code"] == "invalid_provider_input"

def test_cleared_remote_key_does_not_reactivate_an_ambient_credential(monkeypatch):
    monkeypatch.setenv("OPENAI_API_KEY", "ambient-key")
    config = LLMProviderConfig.from_mapping(
        "openai", model="m", base_url="https://example.test/v1", api_key="", api_key_env="",
    )
    assert not config.api_key and config.validation_error()["error"]["code"] == "missing_api_key"


def test_provider_diagnostics_do_not_record_response_or_request_content(monkeypatch, caplog):
    from io import BytesIO
    from urllib.error import HTTPError

    def reject(request, *, timeout):
        body = BytesIO(b'{"error":{"message":"private-model-echo"}}')
        raise HTTPError(request.full_url, 401, "denied", {}, body)

    monkeypatch.setattr("urllib.request.urlopen", reject)
    client = create_llm_client(
        "openai", base_url="https://example.test/private-route/v1", api_key="fixture",
        model="m", headers={"X-Account": "private-account"},
    )
    caplog.set_level("INFO")
    assert client.complete("private-question")["error"]["code"] == "authentication_failed"
    assert "401" in caplog.text
    assert "private-" not in caplog.text
