"""LLM 客户端、管理器和自定义 Provider 测试"""

from __future__ import annotations

import json
from io import BytesIO
import shutil
from unittest.mock import Mock, patch

import pytest
import yaml

from core.config_center import ConfigCenter
from core.kernel import Kernel
from core.llm_client import (
    LLMClient,
    TrackedLLMClient,
    create_configured_llm_client,
    create_llm_client,
)
from core.llm_manager import LLMConfigManager
from core.llm_providers import base as provider_base
from core.llm_providers.base import AnthropicClient, ConfiguredLLMClient, OpenAIClient
from core.llm_providers.config import (
    LLMProviderConfig,
    _default_api_key_env,
    _infer_api_format,
)
from core.llm_providers.base import OpenRouterClient
from permission.engine import PermissionEngine


# ═══ Shared Helpers ═══

def _write_config(path, *, provider="openai", last_provider=None):
    llm = {
        "provider": provider,
        "providers": {
            "openai": {
                "api_format": "openai",
                "base_url": "https://openai.test/v1",
                "api_key": "sk-openai-secret",
                "model": "gpt-test",
            },
            "anthropic": {
                "api_format": "anthropic",
                "base_url": "https://anthropic.test/v1",
                "api_key": "sk-anthropic-secret",
                "model": "claude-test",
            },
        },
    }
    if last_provider is not None:
        llm["last_provider"] = last_provider
    path.write_text(yaml.safe_dump({"llm": llm}, sort_keys=False), encoding="utf-8")


def _write_custom_config(
    tmp_path, providers: dict, *, current: str = "", last: str = ""
) -> ConfigCenter:
    """Helper: write a config.yaml with given LLM providers and return ConfigCenter."""
    llm: dict = {"providers": providers}
    if current:
        llm["provider"] = current
    if last:
        llm["last_provider"] = last
    config_path = tmp_path / "config.yaml"
    config_path.write_text(
        yaml.safe_dump({"llm": llm}, sort_keys=False),
        encoding="utf-8",
    )
    return ConfigCenter(config_path)


# ═══ LLM Client Tests ═══


class TestOpenRouterClient:
    """测试 OpenRouter LLM 客户端"""

    def test_init_defaults(self):
        """测试默认初始化"""
        client = OpenRouterClient()
        assert client.model == "anthropic/claude-3.5-sonnet"

    def test_init_custom_model(self):
        """测试自定义模型"""
        client = OpenRouterClient(model="openai/gpt-4o")
        assert client.model == "openai/gpt-4o"

    def test_complete_without_api_key(self):
        """无 API Key 时返回错误"""
        client = OpenRouterClient(api_key="")
        result = client.complete("Hello")
        assert result["content"] == ""
        assert "error" in result

    def test_chat_mock_response(self):
        """模拟 API 响应"""
        client = OpenRouterClient(api_key="test-key")
        with patch.object(
            client,
            "chat",
            return_value={
                "content": "Hello, I am Claude.",
                "model": "anthropic/claude-3.5-sonnet",
                "usage": {"prompt_tokens": 5, "completion_tokens": 10},
            },
        ):
            result = client.chat([{"role": "user", "content": "Hi"}])
            assert result["content"] == "Hello, I am Claude."
            assert result["model"] == "anthropic/claude-3.5-sonnet"

    def test_complete_mock_response(self):
        """模拟 Complete 调用"""
        client = OpenRouterClient(api_key="test-key")
        with patch.object(
            client,
            "_openai_request",
            return_value={
                "content": "Response text",
                "model": "anthropic/claude-3.5-sonnet",
                "usage": {},
            },
        ):
            result = client.complete("Test prompt", temperature=0.5)
            assert result["content"] == "Response text"

    def test_inherits_from_configured_llm_client(self):
        """确认 OpenRouterClient 继承自 ConfiguredLLMClient"""
        assert issubclass(OpenRouterClient, ConfiguredLLMClient)

    def test_has_chat_stream_method(self):
        """确认 OpenRouterClient 有 chat_stream() 方法（继承自 ConfiguredLLMClient）"""
        client = OpenRouterClient(api_key="test-key")
        assert hasattr(client, "chat_stream")
        assert callable(client.chat_stream)

    def test_chat_stream_routes_to_openai_stream(self):
        """确认 OpenRouter 流式请求路由到 _openai_stream_request（因为 api_format=openai）"""
        client = OpenRouterClient(api_key="test-key")
        assert client.config.api_format == "openai"
        assert hasattr(client, "_openai_stream_request")

    def test_chat_stream_mock_response(self):
        """模拟 OpenRouter 流式响应"""
        client = OpenRouterClient(api_key="test-key")
        fake_chunks = [
            {"model": "anthropic/claude-3.5-sonnet", "choices": [{"delta": {"content": "Hello"}, "finish_reason": None}]},
            {"model": "anthropic/claude-3.5-sonnet", "choices": [{"delta": {"content": " world"}, "finish_reason": None}]},
            {"model": "anthropic/claude-3.5-sonnet", "choices": [{"delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 5, "completion_tokens": 10}},
        ]
        with patch.object(client, "_post_json_stream", return_value=iter(fake_chunks)):
            chunks = list(client.chat_stream([{"role": "user", "content": "Hi"}]))
            # 应该有两个文本增量块 + 一个 finish_reason 块
            assert len(chunks) == 3
            assert chunks[0]["delta"] == "Hello"
            assert chunks[1]["delta"] == " world"
            assert chunks[2]["finish_reason"] == "stop"
            assert all(c["model"] == "anthropic/claude-3.5-sonnet" for c in chunks)

    def test_chat_stream_error_no_api_key(self):
        """无 API Key 时流式请求返回错误"""
        client = OpenRouterClient(api_key="")
        chunks = list(client.chat_stream([{"role": "user", "content": "Hi"}]))
        assert len(chunks) == 1
        assert "error" in chunks[0]


class TestLLMFactory:
    """测试 LLM 工厂函数"""

    def test_create_openrouter(self):
        """创建 OpenRouter 客户端"""
        client = create_llm_client("openrouter", api_key="test-key", model="test-model")
        assert isinstance(client, OpenRouterClient)
        assert client.model == "test-model"

    def test_create_openai(self):
        client = create_llm_client("openai", api_key="test-key", model="gpt-test")
        assert isinstance(client, OpenAIClient)
        assert client.model == "gpt-test"

    def test_create_anthropic(self):
        client = create_llm_client("anthropic", api_key="test-key", model="claude-test")
        assert isinstance(client, AnthropicClient)
        assert client.model == "claude-test"

    def test_create_unsupported(self):
        """未配置 api_format 的自定义 Provider 默认使用 OpenAI 格式"""
        client = create_llm_client("unsupported")
        assert isinstance(client, OpenAIClient)
        assert client.config.provider == "unsupported"

    def test_create_custom_openai_format_provider_from_config(self):
        client = create_llm_client(
            "local-openai-compatible",
            config={
                "api_format": "openai",
                "base_url": "https://local-openai.test/v1",
                "api_key": "test-key",
                "model": "local-gpt",
            },
        )

        assert isinstance(client, OpenAIClient)
        assert client.model == "local-gpt"

    def test_create_custom_anthropic_format_provider_from_config(self):
        client = create_llm_client(
            "local-anthropic-compatible",
            config={
                "api_format": "anthropic",
                "base_url": "https://local-anthropic.test/v1",
                "api_key": "test-key",
                "model": "local-claude",
            },
        )

        assert isinstance(client, AnthropicClient)
        assert client.model == "local-claude"


class TestTrackedLLMClientDiagnostics:
    def test_missing_usage_emits_debug_diagnostic(self, caplog):
        class FakeClient(LLMClient):
            def chat(self, messages, **kwargs):
                return {"content": "ok", "model": "fake-model"}

            def complete(self, prompt, **kwargs):
                return {"content": "ok", "model": "fake-model"}

        class FakeTracker:
            def record(self, *args, **kwargs):
                raise AssertionError("missing usage should not be recorded")

        caplog.set_level("DEBUG", logger="core.llm_client")
        TrackedLLMClient(FakeClient(), "fake", FakeTracker()).chat(
            [{"role": "user", "content": "hi"}]
        )

        assert "LLM usage unavailable or malformed" in caplog.text


class TestStreamingEndToEnd:
    """流式模式端到端测试"""

    def test_openai_sse_format_parsing(self, monkeypatch):
        """OpenAI SSE 格式解析：多行 data: {...}\\n\\n 格式，mock 返回标准 SSE 流"""
        client = OpenAIClient(
            api_key="test-key",
            base_url="https://openai.test/v1",
            model="gpt-fake",
        )

        sse_lines = [
            b'data: {"id":"chatcmpl-123","model":"gpt-fake","choices":[{"index":0,"delta":{"content":"Hello"},"finish_reason":null}]}\n',
            b"\n",
            b'data: {"id":"chatcmpl-123","model":"gpt-fake","choices":[{"index":0,"delta":{"content":" world"},"finish_reason":null}]}\n',
            b"\n",
            b'data: {"id":"chatcmpl-123","model":"gpt-fake","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":2}}\n',
            b"\n",
            b"data: [DONE]\n",
            b"\n",
        ]

        class FakeStreamResponse:
            def __enter__(self):
                return self

            def __exit__(self, *args):
                return False

            def __iter__(self):
                return iter(sse_lines)

        monkeypatch.setattr(
            "urllib.request.urlopen",
            lambda req, timeout: FakeStreamResponse(),
        )

        chunks = list(client.chat_stream([{"role": "user", "content": "Hi"}]))

        assert len(chunks) == 3
        assert chunks[0]["delta"] == "Hello"
        assert chunks[0]["model"] == "gpt-fake"
        assert chunks[1]["delta"] == " world"
        assert chunks[2]["finish_reason"] == "stop"
        assert chunks[2]["usage"]["prompt_tokens"] == 5
        assert chunks[2]["usage"]["completion_tokens"] == 2

    def test_anthropic_sse_format_parsing(self, monkeypatch):
        """Anthropic SSE 格式解析：event: + data: 两行格式，event: 行被正确跳过"""
        client = AnthropicClient(
            api_key="test-key",
            base_url="https://anthropic.test/v1",
            model="claude-fake",
        )

        sse_lines = [
            b"event: message_start\n",
            b'data: {"type":"message_start","message":{"model":"claude-fake","usage":{"input_tokens":10}}}\n',
            b"\n",
            b"event: content_block_delta\n",
            b'data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}\n',
            b"\n",
            b"event: content_block_delta\n",
            b'data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":" world"}}\n',
            b"\n",
            b"event: message_delta\n",
            b'data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":15}}\n',
            b"\n",
            b"event: message_stop\n",
            b'data: {"type":"message_stop"}\n',
            b"\n",
        ]

        class FakeStreamResponse:
            def __enter__(self):
                return self

            def __exit__(self, *args):
                return False

            def __iter__(self):
                return iter(sse_lines)

        monkeypatch.setattr(
            "urllib.request.urlopen",
            lambda req, timeout: FakeStreamResponse(),
        )

        chunks = list(client.chat_stream([{"role": "user", "content": "Hi"}]))

        assert len(chunks) == 3
        assert chunks[0]["delta"] == "Hello"
        assert chunks[0]["model"] == "claude-fake"
        assert chunks[1]["delta"] == " world"
        assert chunks[2]["finish_reason"] == "end_turn"
        # Anthropic 累积 usage: message_start 的 input_tokens + message_delta 的 output_tokens
        assert chunks[2]["usage"]["input_tokens"] == 10
        assert chunks[2]["usage"]["output_tokens"] == 15

    def test_stream_fallback_to_chat(self):
        """chat_stream 默认回退到 chat（基类 LLMClient 无原生流式时降级）"""

        class FakeClient(LLMClient):
            def chat(self, messages, **kwargs):
                return {
                    "content": "fallback response",
                    "model": "fake-model",
                    "usage": {"prompt_tokens": 1, "completion_tokens": 2},
                }

            def complete(self, prompt, **kwargs):
                return {"content": "ok", "model": "fake-model"}

        client = FakeClient()
        chunks = list(client.chat_stream([{"role": "user", "content": "Hi"}]))

        assert len(chunks) == 1
        assert chunks[0]["content"] == "fallback response"
        assert chunks[0]["model"] == "fake-model"

    def test_stream_error_mid_stream(self, monkeypatch):
        """流式错误处理：连接中途断开时，已 yield 的内容后紧接 error chunk"""
        client = OpenAIClient(
            api_key="test-key",
            base_url="https://openai.test/v1",
            model="gpt-fake",
        )

        class FlakyStreamResponse:
            def __enter__(self):
                return self

            def __exit__(self, *args):
                return False

            def __iter__(self):
                yield b'data: {"id":"chatcmpl-123","model":"gpt-fake","choices":[{"index":0,"delta":{"content":"Hello"},"finish_reason":null}]}\n'
                yield b"\n"
                raise ConnectionError("Connection reset by peer")

        monkeypatch.setattr(
            "urllib.request.urlopen",
            lambda req, timeout: FlakyStreamResponse(),
        )

        chunks = list(client.chat_stream([{"role": "user", "content": "Hi"}]))

        # 第一个 chunk 是正常内容，第二个是 generic Exception handler 产生的 error
        assert len(chunks) == 2
        assert chunks[0]["delta"] == "Hello"
        assert "error" in chunks[1]

    def test_tracked_client_stream_usage_recording(self):
        """TrackedLLMClient 流式 usage 记录：从最后一个 chunk 提取 usage 并记录"""

        class FakeStreamClient(LLMClient):
            def chat(self, messages, **kwargs):
                return {"content": "ok", "model": "fake-model", "usage": {}}

            def complete(self, prompt, **kwargs):
                return {"content": "ok", "model": "fake-model"}

            def chat_stream(self, messages, **kwargs):
                yield {
                    "delta": "Hello",
                    "model": "fake-model",
                    "usage": {"prompt_tokens": 5, "completion_tokens": 0},
                }
                yield {
                    "delta": " world",
                    "model": "fake-model",
                    "usage": {"prompt_tokens": 5, "completion_tokens": 5},
                }
                yield {
                    "delta": "",
                    "model": "fake-model",
                    "usage": {"prompt_tokens": 5, "completion_tokens": 10},
                    "finish_reason": "stop",
                }

        records = []

        class FakeTracker:
            def record(self, provider, model, *, prompt_tokens, completion_tokens):
                records.append(
                    {
                        "provider": provider,
                        "model": model,
                        "prompt_tokens": prompt_tokens,
                        "completion_tokens": completion_tokens,
                    }
                )

        client = TrackedLLMClient(FakeStreamClient(), "fake-provider", FakeTracker())
        chunks = list(client.chat_stream([{"role": "user", "content": "Hi"}]))

        # 所有 chunk 都应被 yield
        assert len(chunks) == 3
        assert chunks[0]["delta"] == "Hello"
        assert chunks[1]["delta"] == " world"
        assert chunks[2]["finish_reason"] == "stop"

        # usage 从最后一个 chunk 提取并记录
        assert len(records) == 1
        assert records[0]["provider"] == "fake-provider"
        assert records[0]["model"] == "fake-model"
        assert records[0]["prompt_tokens"] == 5
        assert records[0]["completion_tokens"] == 10


def test_stream_multiline_sse_trailing_usage_and_generation_limits(monkeypatch):
    client = OpenAIClient(api_key="fixture", base_url="https://model.test/v1", model="local",
                          temperature=0, max_tokens=256, top_p=0.8)
    tracker = Mock()
    stream = (
        b': keep-alive\n\ndata: {"choices":\ndata: [{"delta":{"content":"ok"}}]}\n\n'
        b'data: {"choices":[{"finish_reason":"stop"}]}\n\n'
        b'data: {"choices":[],"usage":{"prompt_tokens":3,"completion_tokens":2}}\n\n'
        b'data: [DONE]\n\n'
    )
    def send(req, timeout):
        payload = json.loads(req.data)
        assert payload["temperature"] == 0 and payload["top_p"] == 0.8
        assert payload["max_tokens"] == 180
        return BytesIO(stream)
    monkeypatch.setattr("urllib.request.urlopen", send)
    chunks = list(TrackedLLMClient(client, "demo", tracker).chat_stream(
        [{"role": "user", "content": "hello"}], max_tokens=180
    ))
    assert chunks[0]["delta"] == "ok" and chunks[-1]["finish_reason"] == "stop"
    tracker.record.assert_called_once_with("demo", "local", prompt_tokens=3, completion_tokens=2)


def test_partial_usage_updates_merge_without_double_counting():
    wrapped, tracker = Mock(), Mock()
    wrapped.chat_stream.return_value = [
        {"model": "fixture", "usage": {"input_tokens": 11}},
        {"usage": {"completion_tokens": 3}},
        {"usage": {"output_tokens": 7}},
        {"finish_reason": "stop"},
    ]
    client = TrackedLLMClient(wrapped, "demo", tracker)
    assert len(list(client.chat_stream([]))) == 4
    tracker.record.assert_called_once_with("demo", "fixture", prompt_tokens=11, completion_tokens=7)


@pytest.mark.parametrize(("api", "stream", "code"), [
    ("openai", b'data: {"choices":[{"delta":{"content":"partial"}}]}\n\n', "incomplete_response"),
    ("openai", b'data: {"choices":[{"finish_reason":"length"}]}\n\n', "incomplete_response"),
    ("openai", b'data: 123\n\n', "invalid_response"),
    ("openai", b'data: broken\n\n', "invalid_response"),
    ("openai", b'data: ' + b'x' * 260, "invalid_response"),
    ("responses", b'data: {"type":"response.failed"}\n\n', "incomplete_response"),
    ("anthropic", b'data: {"type":"message_start"}\n\n', "incomplete_response"),
    ("anthropic", b'data: {"type":"error","error":{"message":"fixture"}}\n\n', "provider_error"),
])
def test_incomplete_or_invalid_stream_cannot_succeed(monkeypatch, api, stream, code):
    client = create_llm_client("demo", api_format=api, api_key="fixture",
                               base_url="https://model.test/v1", model="local")
    monkeypatch.setattr(provider_base, "MAX_PROVIDER_RESPONSE_BYTES", 256)
    monkeypatch.setattr("urllib.request.urlopen", lambda req, timeout: BytesIO(stream))
    chunks = list(client.chat_stream([{"role": "user", "content": "hello"}]))
    assert chunks[-1]["error"]["code"] == code
    assert "fixture" not in str(chunks)


def test_provider_edit_is_validated_before_mutation_and_reaches_responses_payload(tmp_path):
    path = tmp_path / "config.yaml"
    manager = LLMConfigManager(ConfigCenter(path))
    params = {"base_url": "https://model.test/v1", "model": "local", "api_key": "fixture",
              "api_format": "responses", "max_tokens": 120}
    assert manager.add_provider("demo", params, set_current=True)["ok"]
    before = path.read_bytes()
    assert not manager.add_provider("demo", {"model": ""}, set_current=True)["ok"]
    assert manager.get_current_provider()["model"] == "local" and path.read_bytes() == before
    assert manager.add_provider("demo", {"temperature": 0})["ok"]
    client = LLMConfigManager(ConfigCenter(path)).create_client()
    with patch.object(ConfiguredLLMClient, "_post_json", return_value={"output_text": "ok"}) as post:
        assert client.complete("test")["content"] == "ok"
    payload = post.call_args.args[1]
    assert payload["max_output_tokens"] == 120 and payload["temperature"] == 0


@pytest.mark.parametrize("options", [
    {"api_format": "invalid"}, {"temperature": True}, {"api_format": "anthropic", "temperature": 1.2},
    {"max_tokens": 3.2}, {"api_format": "responses", "max_output_tokens": -1}, {"timeout": 0},
    {"api_format": "responses", "max_output_tokens": 2, "max_tokens": 5},
    {"top_k": 8}, {"api_format": "anthropic", "top_k": False},
    {"frequency_penalty": "nan"}, {"presence_penalty": 3},
])
def test_one_off_invalid_options_fail_before_request(options):
    client = OpenRouterClient(api_key="fixture")
    messages = [{"role": "user", "content": "hello"}]
    with patch("urllib.request.urlopen") as post:
        assert client.chat(messages, **options)["error"]["code"] == "invalid_provider_options"
        assert list(client.chat_stream(messages, **options))[0]["error"]["code"] == "invalid_provider_options"
        post.assert_not_called()


def test_stored_and_override_options_share_validation_without_echoing_input():
    from core.llm_providers.config import LLMProviderConfig

    cfg = LLMProviderConfig.from_mapping("demo", api_format="responses", max_output_tokens=77)
    assert cfg.generation == {"max_tokens": 77}
    client = ConfiguredLLMClient(cfg)
    assert client._request_options({"max_output_tokens": 82})[1] == {"max_tokens": 82}
    for api, name in (("anthropic", "top_k"), ("openai", "presence_penalty")):
        cfg = LLMProviderConfig.from_mapping("demo", api_format=api, **{name: "private-text"})
        assert cfg.option_error and "private-text" not in cfg.option_error
        with pytest.raises(ValueError, match=f"^Invalid provider option: {name}$"):
            client._request_options({"api_format": api, name: "private-text"})


def test_request_timeout_is_scoped_and_response_errors_are_sanitized(monkeypatch):
    client = OpenRouterClient(api_key="fixture", timeout=5)
    calls = []

    def respond(req, timeout):
        calls.append(timeout)
        return BytesIO(b'{"error":{"message":"fixture"}}')

    monkeypatch.setattr("urllib.request.urlopen", respond)
    for options in ({"timeout": 2}, {}):
        answer = client.complete("hello", **options)
        assert answer["error"]["code"] == "provider_error" and "fixture" not in str(answer)
    assert calls == [2, 5]


def test_partial_update_keeps_legacy_format_but_not_credentials_on_endpoint_change(tmp_path):
    cc = _write_custom_config(tmp_path, {"demo": {
        "format": "anthropic", "base_url": "https://model.test/v1", "api_key": "fixture",
        "model": "demo", "headers": {"X-Account": "test"},
    }})
    manager = LLMConfigManager(cc, restore_on_startup=False)
    assert manager.add_provider("demo", {"temperature": 0.5})["ok"]
    assert cc.get_llm_provider_config("demo")["api_format"] == "anthropic"
    assert manager.add_provider("demo", {"base_url": "https://other.test/v1"})["ok"]
    updated = cc.get_llm_provider_config("demo")
    assert "api_key" not in updated and "headers" not in updated


def test_optional_usage_cannot_discard_an_answer():
    wrapped = Mock()
    tracker = Mock()
    client = TrackedLLMClient(wrapped, "demo", tracker)
    for count in ("not a count", -1, True):
        wrapped.chat.return_value = {"content": "done", "usage": {"input_tokens": count}}
        assert client.chat([])["content"] == "done"
    tracker.record.assert_not_called()
    tracker.record.side_effect = OSError("storage unavailable")
    wrapped.chat.return_value = {"content": "done", "usage": {"input_tokens": 2}}
    assert client.chat([])["content"] == "done"


class TestUnifiedProviderConfig:
    def test_openai_missing_api_key_structured_error(self):
        client = create_llm_client(
            "openai", api_key="", base_url="https://example.test/v1"
        )
        result = client.complete("Hello")
        assert result["error"]["code"] == "missing_api_key"

    def test_openai_config_does_not_inject_real_provider_defaults(self):
        config = LLMProviderConfig.from_mapping("openai", {})

        assert config.base_url == ""
        assert config.model == ""

    def test_anthropic_missing_base_url_structured_error(self):
        client = create_llm_client("anthropic", api_key="test-key", base_url="")
        result = client.complete("Hello")
        assert result["error"]["code"] == "missing_base_url"

    def test_error_does_not_expose_api_key(self):
        secret = "sk-test-secret"
        config = LLMProviderConfig.from_mapping("openai", {"api_key": secret})
        result = config.error("request_error", f"failed with {secret}")
        assert secret not in str(result)
        assert "<redacted>" in str(result)

    def test_safe_dict_redacts_secret_headers(self):
        config = LLMProviderConfig.from_mapping(
            "openai",
            {
                "api_key": "sk-test-secret",
                "headers": {"Authorization": "Bearer sk-test-secret"},
            },
        )
        safe = config.safe_dict()
        assert safe["api_key"] == "<redacted>"
        assert safe["headers"]["Authorization"] == "<redacted>"

    def test_openai_chat_request_uses_config_without_real_network(self, monkeypatch):
        secret = "sk-test-openai-fake-key"
        captured = {}

        class FakeResponse:
            def __enter__(self):
                return self

            def __exit__(self, exc_type, exc, tb):
                return False

            def read(self):
                return json.dumps(
                    {
                        "model": "gpt-fake",
                        "choices": [{"message": {"content": "local fake response"}}],
                        "usage": {"prompt_tokens": 1, "completion_tokens": 2},
                    }
                ).encode("utf-8")

        def fake_urlopen(request, timeout):
            captured["url"] = request.full_url
            captured["headers"] = dict(request.header_items())
            captured["payload"] = json.loads(request.data.decode("utf-8"))
            captured["timeout"] = timeout
            return FakeResponse()

        monkeypatch.setattr("urllib.request.urlopen", fake_urlopen)

        client = create_llm_client(
            "openai",
            api_key=secret,
            base_url="https://openai.local.test/v1",
            model="gpt-fake",
            timeout=3,
        )
        result = client.chat(
            [{"role": "user", "content": "hello"}], temperature=0.2, max_tokens=7
        )

        assert result["content"] == "local fake response"
        assert captured["url"] == "https://openai.local.test/v1/chat/completions"
        assert captured["headers"]["Authorization"] == f"Bearer {secret}"
        assert captured["payload"] == {
            "model": "gpt-fake",
            "messages": [{"role": "user", "content": "hello"}],
            "temperature": 0.2,
            "max_tokens": 7,
        }
        assert captured["timeout"] == 3

    def test_anthropic_request_uses_messages_api_without_real_network(
        self, monkeypatch
    ):
        secret = "anthropic-test-fake-key"
        captured = {}

        class FakeResponse:
            def __enter__(self):
                return self

            def __exit__(self, exc_type, exc, tb):
                return False

            def read(self):
                return json.dumps(
                    {
                        "model": "claude-fake",
                        "content": [{"type": "text", "text": "anthropic local fake"}],
                        "usage": {"input_tokens": 1, "output_tokens": 2},
                    }
                ).encode("utf-8")

        def fake_urlopen(request, timeout):
            captured["url"] = request.full_url
            captured["headers"] = dict(request.header_items())
            captured["payload"] = json.loads(request.data.decode("utf-8"))
            captured["timeout"] = timeout
            return FakeResponse()

        monkeypatch.setattr("urllib.request.urlopen", fake_urlopen)

        client = create_llm_client(
            "anthropic",
            api_key=secret,
            base_url="https://anthropic.local.test/v1",
            model="claude-fake",
            timeout=4,
        )
        result = client.chat(
            [
                {"role": "system", "content": "system boundary"},
                {"role": "user", "content": "hello"},
            ],
            temperature=0.1,
            max_tokens=9,
        )

        assert result["content"] == "anthropic local fake"
        assert captured["url"] == "https://anthropic.local.test/v1/messages"
        captured_headers = {
            key.lower(): value for key, value in captured["headers"].items()
        }
        assert captured_headers["x-api-key"] == secret
        assert captured["payload"] == {
            "model": "claude-fake",
            "max_tokens": 9,
            "messages": [{"role": "user", "content": "hello"}],
            "system": "system boundary",
            "temperature": 0.1,
        }
        assert captured["timeout"] == 4

    def test_config_mapping_reads_provider_env_without_exposing_secret(
        self, monkeypatch
    ):
        secret = "sk-test-env-only-secret"
        monkeypatch.setenv("OPENAI_API_KEY", secret)

        client = create_llm_client(
            "openai",
            config={"base_url": "https://env.local.test/v1", "model": "gpt-env"},
        )

        assert isinstance(client, OpenAIClient)
        assert client.config.api_key == secret
        assert client.config.safe_dict()["api_key"] == "<redacted>"
        assert secret not in str(client.config.safe_dict())

    def test_provider_url_rejects_credentials_before_network(self, monkeypatch):
        def fail_urlopen(*args, **kwargs):
            raise AssertionError("unsafe provider URL must not reach network")

        monkeypatch.setattr("urllib.request.urlopen", fail_urlopen)
        client = create_llm_client(
            "openai",
            api_key="sk-test-secret",
            base_url="https://user:password@example.test/v1",
            model="gpt-fake",
        )

        result = client.chat([{"role": "user", "content": "hello"}])

        assert result["error"]["code"] == "invalid_base_url"
        assert "credentials" in result["error"]["message"]
        assert "sk-test-secret" not in str(result)

    def test_provider_response_size_limit_returns_structured_error(self, monkeypatch):
        class OversizedResponse:
            def __enter__(self):
                return self

            def __exit__(self, exc_type, exc, tb):
                return False

            def read(self, size=None):
                return b"{" + (b"a" * provider_base.MAX_PROVIDER_RESPONSE_BYTES) + b"}"

        monkeypatch.setattr(
            "urllib.request.urlopen", lambda request, timeout: OversizedResponse()
        )
        client = create_llm_client(
            "openai",
            api_key="sk-test-secret",
            base_url="https://example.test/v1",
            model="gpt-fake",
        )

        result = client.chat([{"role": "user", "content": "hello"}])

        assert result["error"]["code"] == "invalid_response"
        assert "maximum supported size" in result["error"]["message"]

    def test_configured_factory_uses_config_center_runtime_provider(self, tmp_path):
        config_path = tmp_path / "config.yaml"
        config_path.write_text(
            yaml.safe_dump(
                {
                    "llm": {
                        "provider": "openai",
                        "last_provider": "anthropic",
                        "providers": {
                            "openai": {
                                "api_format": "openai",
                                "base_url": "https://openai.test/v1",
                                "api_key": "sk-openai",
                                "model": "gpt-test",
                            },
                            "anthropic": {
                                "api_format": "anthropic",
                                "base_url": "https://anthropic.test/v1",
                                "api_key": "sk-anthropic",
                                "model": "claude-test",
                            },
                        },
                    }
                },
                sort_keys=False,
            ),
            encoding="utf-8",
        )

        client = create_configured_llm_client(ConfigCenter(config_path))

        assert isinstance(client._wrapped, AnthropicClient)
        assert client.config.provider == "anthropic"

    def test_api_key_is_redacted_across_config_validation_and_client_error_path(self):
        secret = "sk-full-redaction-secret"
        provider_config = {
            "api_format": "openai",
            "base_url": "https://redaction.local.test/v1",
            "api_key": secret,
            "model": "gpt-redaction",
            "headers": {"Authorization": f"Bearer {secret}", "X-Api-Key": secret},
        }
        config = LLMProviderConfig.from_mapping("openai", provider_config)
        client = create_llm_client("openai", config=provider_config)

        safe_config = config.safe_dict()
        error = config.error(
            "request_error",
            f"Authorization failed for Bearer {secret}; api_key={secret}",
        )
        client_error = client.config.error("request_error", f"token={secret}")

        assert safe_config["api_key"] == "<redacted>"
        assert safe_config["headers"]["Authorization"] == "<redacted>"
        assert safe_config["headers"]["X-Api-Key"] == "<redacted>"
        assert secret not in str(safe_config)
        assert secret not in str(error)
        assert secret not in str(client_error)
        assert "<redacted>" in str(error) or "[REDACTED]" in str(error)


# ═══ LLM Manager Tests ═══


def test_manager_adds_lists_and_redacts_providers(tmp_path):
    config_path = tmp_path / "config.yaml"
    manager = LLMConfigManager(ConfigCenter(config_path), restore_on_startup=False)

    result = manager.add_provider(
        "openai",
        {
            "base_url": "https://openai.test/v1",
            "api_key": "sk-new-secret",
            "model": "gpt-test",
        },
        set_current=True,
    )

    assert result["ok"] is True
    providers = manager.list_providers()
    assert providers["openai"]["api_key"] == "[REDACTED]"
    assert "sk-new-secret" not in str(providers)
    assert ConfigCenter(config_path).get_llm_current_provider_name() == "openai"


def test_cli_add_switch_and_list_are_secret_safe_and_persist_current(
    tmp_path, monkeypatch, caplog
):
    from cli_entry import CLI

    secret = "sk-cli-manager-secret"
    monkeypatch.chdir(tmp_path)
    monkeypatch.setenv(
        "SM_CONFIG", str(tmp_path / ".supermedicine" / "config.yaml")
    )
    caplog.set_level("INFO", logger="Cli")

    add_result = CLI().llm_add(
        "cli-provider",
        base_url="https://cli-provider.local.test/v1",
        api_key=secret,
        model="cli-model",
        headers={"Authorization": f"Bearer {secret}", "X-Trace": "safe"},
        set_current=True,
    )
    switch_result = CLI().llm_switch("cli-provider")
    list_result = CLI().llm_list()
    reloaded = ConfigCenter(tmp_path / ".supermedicine" / "config.yaml")

    assert add_result["ok"] is True
    assert switch_result["ok"] is True
    assert list_result["current_provider"] == "cli-provider"
    assert list_result["last_provider"] == "cli-provider"
    assert list_result["providers"]["cli-provider"]["api_key"] == "[REDACTED]"
    assert (
        list_result["providers"]["cli-provider"]["headers"]["Authorization"]
        == "<redacted>"
    )
    assert reloaded.get_llm_current_provider_name() == "cli-provider"
    assert reloaded.get_llm_last_provider_name() == "cli-provider"
    assert reloaded.get_llm_provider_config("cli-provider")["api_key"] == secret
    assert secret not in str(add_result)
    assert secret not in str(switch_result)
    assert secret not in str(list_result)
    assert secret not in caplog.text


def test_switch_provider_persists_current_and_last_provider(tmp_path):
    config_path = tmp_path / "config.yaml"
    _write_config(config_path, provider="openai")
    manager = LLMConfigManager(ConfigCenter(config_path))

    result = manager.switch_provider("anthropic")

    assert result["ok"] is True
    reloaded = ConfigCenter(config_path)
    assert reloaded.get_llm_current_provider_name() == "anthropic"
    assert reloaded.get_llm_last_provider_name() == "anthropic"


def test_startup_restores_last_provider_before_install_default(tmp_path):
    config_path = tmp_path / "config.yaml"
    _write_config(config_path, provider="openai", last_provider="anthropic")

    manager = LLMConfigManager(ConfigCenter(config_path))

    assert manager.get_current_provider()["provider"] == "anthropic"


def test_startup_uses_install_default_when_no_last_provider(tmp_path):
    config_path = tmp_path / "config.yaml"
    _write_config(config_path, provider="openai")

    manager = LLMConfigManager(ConfigCenter(config_path))

    assert manager.get_current_provider()["provider"] == "openai"


def test_kernel_exposes_manager_and_restores_last_provider(tmp_path):
    config_path = tmp_path / "config.yaml"
    _write_config(config_path, provider="openai", last_provider="anthropic")
    policies_dir = tmp_path / "policies"
    policies_dir.mkdir()
    shutil.copyfile(
        PermissionEngine.default_policy_path(),
        policies_dir / PermissionEngine.DEFAULT_POLICY_FILENAME,
    )

    kernel = Kernel(
        config_path=config_path,
        plugins_dir="plugins",
        policies_dir=policies_dir,
    )

    assert kernel.llm_manager.get_current_provider()["provider"] == "anthropic"


def test_incomplete_provider_returns_structured_secret_safe_error(tmp_path):
    config_path = tmp_path / "config.yaml"
    secret = "sk-should-not-leak"
    config_path.write_text(
        yaml.safe_dump(
            {
                "llm": {
                    "provider": "broken",
                    "providers": {
                        "broken": {"base_url": "", "api_key": secret, "model": ""},
                    },
                }
            }
        ),
        encoding="utf-8",
    )
    manager = LLMConfigManager(ConfigCenter(config_path))

    result = manager.switch_provider("broken")

    assert result["ok"] is False
    assert result["error"]["code"] == "missing_base_url"
    assert set(result["error"]["details"]["missing"]) == {"base_url", "model"}
    assert secret not in str(result)


def test_list_style_providers_survive_startup_and_can_switch_and_create_client(
    tmp_path,
):
    config_path = tmp_path / "config.yaml"
    config_path.write_text(
        yaml.safe_dump(
            {
                "llm": {
                    "provider": "local-openai",
                    "last_provider": "local-anthropic",
                    "providers": [
                        {
                            "provider": "local-openai",
                            "api_format": "openai",
                            "base_url": "https://local-openai.test/v1",
                            "api_key": "sk-local-openai-secret",
                            "model": "local-gpt",
                        },
                        {
                            "provider": "local-anthropic",
                            "api_format": "anthropic",
                            "base_url": "https://local-anthropic.test/v1",
                            "api_key": "sk-local-anthropic-secret",
                            "model": "local-claude",
                        },
                    ],
                }
            },
            sort_keys=False,
        ),
        encoding="utf-8",
    )

    manager = LLMConfigManager(ConfigCenter(config_path))

    providers = manager.list_providers()
    assert sorted(providers) == ["local-anthropic", "local-openai"]
    assert providers["local-openai"]["api_key"] == "[REDACTED]"
    assert "sk-local-openai-secret" not in str(providers)
    assert manager.get_current_provider()["provider"] == "local-anthropic"

    switch_result = manager.switch_provider("local-openai")
    client = manager.create_client()

    assert switch_result["ok"] is True
    assert isinstance(client, LLMClient)
    reloaded = ConfigCenter(config_path)
    assert sorted(reloaded.get_llm_providers()) == ["local-anthropic", "local-openai"]
    assert reloaded.get_llm_current_provider_name() == "local-openai"


def test_create_client_uses_restored_last_provider_not_install_default(tmp_path):
    config_path = tmp_path / "config.yaml"
    _write_config(config_path, provider="openai", last_provider="anthropic")

    client = LLMConfigManager(ConfigCenter(config_path)).create_client()

    assert isinstance(client, LLMClient)
    assert client.config.provider == "anthropic"
    assert client.config.model == "claude-test"


def test_create_client_after_switch_uses_new_current_provider(tmp_path):
    config_path = tmp_path / "config.yaml"
    _write_config(config_path, provider="openai", last_provider="anthropic")
    manager = LLMConfigManager(ConfigCenter(config_path))

    manager.switch_provider("openai")
    client = manager.create_client()

    assert isinstance(client, LLMClient)
    assert client.config.provider == "openai"
    assert client.config.model == "gpt-test"


def test_create_client_without_llm_config_returns_actionable_secret_safe_error(
    tmp_path,
):
    config_path = tmp_path / "config.yaml"
    config_path.write_text(yaml.safe_dump({"project": "missing-llm"}), encoding="utf-8")

    result = LLMConfigManager(ConfigCenter(config_path)).create_client()

    assert result["ok"] is False
    assert result["error"]["code"] == "missing_provider"
    assert "install.py --init" in result["error"]["message"]
    assert ".supermedicine/config.yaml" in result["error"]["message"]
    assert "supermedicine llm add/switch" in result["error"]["message"]
    assert "TUI" in result["error"]["message"]
    assert "sk-" not in str(result).lower()


# ═══ Custom Provider Tests ═══


class TestCustomOpenAIFormatProvider:
    """Test custom provider using OpenAI API format."""

    def test_custom_openai_format_provider(self, tmp_path):
        """Create config with custom provider 'deepseek' using api_format='openai',
        verify LLMConfigManager.create_client() returns an OpenAIClient instance
        with client.config.provider == 'deepseek'."""
        cc = _write_custom_config(
            tmp_path,
            providers={
                "deepseek": {
                    "api_format": "openai",
                    "base_url": "https://api.deepseek.com/v1",
                    "api_key": "sk-deepseek-test",
                    "model": "deepseek-chat",
                },
            },
            current="deepseek",
        )
        manager = LLMConfigManager(cc)
        client = manager.create_client()

        assert isinstance(client._wrapped, OpenAIClient)
        assert client.config.provider == "deepseek"
        assert client.config.model == "deepseek-chat"


class TestCustomAnthropicFormatProvider:
    """Test custom provider using Anthropic API format."""

    def test_custom_anthropic_format_provider(self, tmp_path):
        """Create config with custom provider 'my-claude' using api_format='anthropic',
        verify LLMConfigManager.create_client() returns an AnthropicClient instance
        with client.config.provider == 'my-claude'."""
        cc = _write_custom_config(
            tmp_path,
            providers={
                "my-claude": {
                    "api_format": "anthropic",
                    "base_url": "https://my-claude-proxy.example.com/v1",
                    "api_key": "sk-claude-test",
                    "model": "claude-3-sonnet",
                },
            },
            current="my-claude",
        )
        manager = LLMConfigManager(cc)
        client = manager.create_client()

        assert isinstance(client._wrapped, AnthropicClient)
        assert client.config.provider == "my-claude"
        assert client.config.model == "claude-3-sonnet"


class TestProviderNameInferredFormat:
    """Test _infer_api_format function with various provider names."""

    def test_provider_name_inferred_format(self):
        """Test _infer_api_format maps provider names to the correct API format."""
        # Anthropic-family providers
        assert _infer_api_format("anthropic") == "anthropic"
        assert _infer_api_format("claude-proxy") == "anthropic"

        # OpenAI-compatible providers
        assert _infer_api_format("deepseek") == "openai"
        assert _infer_api_format("zhipu") == "openai"
        assert _infer_api_format("ollama") == "openai"
        assert _infer_api_format("my-custom-provider") == "openai"


class TestCustomProviderNoWhitelistError:
    """Verify create_llm_client accepts custom providers without whitelist errors."""

    def test_custom_provider_no_whitelist_error(self):
        """create_llm_client('deepseek', config={...}) should NOT raise ValueError."""
        client = create_llm_client(
            "deepseek",
            config={
                "api_format": "openai",
                "base_url": "https://api.deepseek.com/v1",
                "api_key": "sk-test",
                "model": "deepseek-chat",
            },
        )
        assert isinstance(client, OpenAIClient)
        assert client.config.provider == "deepseek"


class TestEnvVarGeneratedForCustomProvider:
    """Test _default_api_key_env generates correct environment variable names."""

    def test_env_var_generated_for_custom_provider(self):
        """Test _default_api_key_env returns correct env var for known and custom providers."""
        assert _default_api_key_env("openai") == "OPENAI_API_KEY"
        assert _default_api_key_env("anthropic") == "ANTHROPIC_API_KEY"
        assert _default_api_key_env("deepseek") == "DEEPSEEK_API_KEY"
