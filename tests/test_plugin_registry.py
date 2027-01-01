from __future__ import annotations

from pathlib import Path

import yaml
from core.plugin_registry import PluginRegistry
from plugins.base_plugin import BasePlugin


def _kernel_context():
    return {"security": {"permission_checked": True, "permission_entrypoint": "kernel"}}


class TestAdapterDiscoveryRegistry:
    def test_top_level_adapters_import_exposes_static_metadata_without_platform_imports(
        self,
    ):
        import sys

        for module_name in (
            "adapters",
            "adapters.standalone",
            "adapters.standalone.adapter",
            "adapters.opencode",
            "adapters.opencode.adapter",
            "adapters.claude_code",
            "adapters.claude_code.adapter",
        ):
            sys.modules.pop(module_name, None)

        import adapters

        for module_name in (
            "adapters.standalone.adapter",
            "adapters.opencode.adapter",
            "adapters.claude_code.adapter",
        ):
            assert module_name not in sys.modules

        registrations = adapters.list_adapter_registrations()
        assert {item["platform"] for item in registrations} == {
            "standalone",
            "opencode",
            "claude-code",
        }
        assert adapters.default_adapter_registration()["platform"] == "standalone"

        for registration in registrations:
            assert registration["module"].startswith("adapters.")
            assert "adapter_class" in registration

        for module_name in (
            "adapters.standalone",
            "adapters.opencode",
            "adapters.claude_code",
        ):
            assert module_name not in sys.modules

    def test_adapter_registry_distinguishes_core_and_optional_boundaries(self):
        import adapters

        standalone = adapters.get_adapter_registration("standalone")
        opencode = adapters.get_adapter_registration("opencode")
        claude = adapters.get_adapter_registration("claude-code")

        assert standalone["core"] is True
        assert standalone["default"] is True
        assert standalone["optional"] is False
        assert opencode["optional"] is True
        assert opencode["core"] is False
        assert opencode["requires_core_runtime"] is False
        assert claude["optional"] is True
        assert claude["core"] is False
        assert claude["requires_core_runtime"] is False
        assert adapters.list_adapter_registrations(include_optional=False) == [
            standalone
        ]


def test_workspace_tool_manifests_are_dynamically_discoverable():
    registry = PluginRegistry(Path("plugins"))
    metas = registry.discover()
    names = {meta.name for meta in metas}

    assert {"heatmap", "python-data-analysis", "umap", "r-template"} <= names
    for tool_id in ("heatmap", "python-data-analysis", "umap", "r-template"):
        meta = registry.get_meta(tool_id)
        assert meta is not None
        assert meta.entry in {"runner.py", "runner.R"}
        assert {item["id"] for item in meta.provides} == {f"workspace.tool.{tool_id}"}


class TestPluginRegistry:
    def _create_plugin(self, tmp_path, name="test-plugin"):
        d = tmp_path / name
        d.mkdir(parents=True)
        (d / "plugin.yaml").write_text(
            yaml.dump(
                {
                    "name": name,
                    "version": "0.1.0",
                    "type": "tool",
                    "provides": ["test.action"],
                }
            ),
            encoding="utf-8",
        )
        return d

    def test_discover(self, tmp_path):
        self._create_plugin(tmp_path, "a")
        self._create_plugin(tmp_path, "b")
        assert len(PluginRegistry(tmp_path).discover()) == 2

    def test_invalid_manifest_flags_and_paths_are_diagnosed(self, tmp_path):
        for name, field in (
            ("marked", 'required: "false"'), ("nullable", "disable_supported: null"),
            ("external", "entry: ../main.py"), ("bad-name", "id: [not-a-string]"),
            ("invalid", "id: valid\nname: [not-a-string]"),
        ):
            d = self._create_plugin(tmp_path, name)
            with (d / "plugin.yaml").open("a", encoding="utf-8") as manifest:
                manifest.write(field + "\n")
        registry = PluginRegistry(tmp_path)
        assert registry.discover() == []
        assert len(registry.diagnostics()) == 5

    def test_custom_plugin_loads_its_own_file_despite_builtin_name(self, tmp_path):
        root = tmp_path / "plugins"
        d = self._create_plugin(root, "rag")
        (d / "helper.py").write_text("LABEL = 'custom'\n", encoding="utf-8")
        (d / "main.py").write_text(
            "from .helper import LABEL\ndef execute(action, params): return {'result': LABEL}\n",
            encoding="utf-8",
        )
        registry = PluginRegistry(root)
        registry.discover()
        result = registry.get("rag").execute("test.action", {}, context=_kernel_context())
        assert result["output"] == "custom"

    def test_missing_source_directory_discovers_installed_package_plugins(
        self, tmp_path, monkeypatch
    ):
        installed_plugins = tmp_path / "site-packages" / "plugins"
        self._create_plugin(installed_plugins, "wheel-plugin")
        monkeypatch.setattr(
            "core.plugin_registry.resources.files",
            lambda package: installed_plugins,
        )

        registry = PluginRegistry(tmp_path / "clean-project" / "plugins")
        discovered = registry.discover()

        assert [meta.name for meta in discovered] == ["wheel-plugin"]
        assert registry.get("wheel-plugin") is not None

    def test_load_meta(self, tmp_path):
        self._create_plugin(tmp_path)
        r = PluginRegistry(tmp_path)
        r.discover()
        m = r.get_meta("test-plugin")
        assert m is not None and m.name == "test-plugin" and m.version == "0.1.0"

    def test_get_plugin(self, tmp_path):
        self._create_plugin(tmp_path)
        r = PluginRegistry(tmp_path)
        r.discover()
        p = r.get("test-plugin")
        assert p is not None and isinstance(p, BasePlugin)

    def test_unknown_returns_none(self, tmp_path):
        r = PluginRegistry(tmp_path)
        assert r.get("nope") is None and r.get_meta("nope") is None

    def test_bad_manifest_is_skipped_without_blocking_other_plugins(self, tmp_path):
        self._create_plugin(tmp_path, "good")
        bad = tmp_path / "bad"
        bad.mkdir()
        (bad / "plugin.yaml").write_text("name: [unterminated\n", encoding="utf-8")

        r = PluginRegistry(tmp_path)
        metas = r.discover()

        assert [m.name for m in metas] == ["good"]
        assert r.get("good") is not None
        assert r.diagnostics()[0]["status"] == "skipped"

    def test_python_entry_execute_success(self, tmp_path):
        d = self._create_plugin(tmp_path, "entry-plugin")
        (d / "main.py").write_text(
            "def execute(action, params):\n"
            "    return {'status': 'success', 'action': action, 'result': params}\n",
            encoding="utf-8",
        )
        r = PluginRegistry(tmp_path)
        r.discover()
        result = r.get("entry-plugin").execute("demo.action", {"ok": True}, context=_kernel_context())
        assert result["status"] == "success"
        assert result["output"] == {"ok": True}
        assert result["error"] is None
        assert "contract_version" in result["metadata"]

    def test_direct_plugin_execution_requires_permission_proof_even_during_tests(
        self, tmp_path, monkeypatch
    ):
        d = self._create_plugin(tmp_path, "secured-plugin")
        (d / "main.py").write_text(
            "def execute(action, params, context=None):\n"
            "    return {'status': 'success', 'action': action, 'result': params}\n",
            encoding="utf-8",
        )
        monkeypatch.delenv("SUPERMEDICINE_ALLOW_PLUGIN_DIRECT_EXECUTION", raising=False)
        monkeypatch.setenv("PYTEST_CURRENT_TEST", "fixture")
        r = PluginRegistry(tmp_path)
        r.discover()

        denied = r.get("secured-plugin").execute("demo.action", {"ok": True})
        monkeypatch.setenv("SUPERMEDICINE_ALLOW_PLUGIN_DIRECT_EXECUTION", "true")
        env_denied = r.get("secured-plugin").execute("demo.action", {"ok": True})
        param_denied = r.get("secured-plugin").execute(
            "demo.action", {"ok": True}, {"allow_direct_execution": True}
        )
        allowed = r.get("secured-plugin").execute(
            "demo.action",
            {"ok": True},
            {
                "security": {
                    "permission_checked": True,
                    "permission_entrypoint": "kernel",
                }
            },
        )

        assert denied["status"] == "denied"
        assert env_denied["status"] == "denied"
        assert param_denied["status"] == "denied"
        assert allowed["status"] == "success"

    def test_python_entry_missing_execute_returns_plugin_error(self, tmp_path):
        d = self._create_plugin(tmp_path, "bad-entry-plugin")
        (d / "main.py").write_text("VALUE = 1\n", encoding="utf-8")
        r = PluginRegistry(tmp_path)
        r.discover()
        result = r.get("bad-entry-plugin").execute("demo.action", {}, context=_kernel_context())
        assert result["status"] == "plugin_error"
        assert result["output"] is None
        assert result["error"]

    def test_python_entry_exception_is_structured_plugin_error(self, tmp_path):
        d = self._create_plugin(tmp_path, "faulty-entry-plugin")
        (d / "main.py").write_text(
            "def execute(action, params, context=None):\n"
            "    raise RuntimeError('boom')\n",
            encoding="utf-8",
        )
        r = PluginRegistry(tmp_path)
        r.discover()
        result = r.get("faulty-entry-plugin").execute("demo.action", {}, context=_kernel_context())
        assert result["status"] == "plugin_error"
        assert result["plugin"] == "faulty-entry-plugin"
        assert result["action"] == "demo.action"
        assert result["output"] is None
        assert "boom" in result["error"]

    def test_medical_statistics_plugins_expose_prototype_boundary_contract(self):
        r = PluginRegistry("plugins")
        r.discover()
        py_result = r.get("python-stats").execute(
            "stats.descriptive", {"data": [1, 2, 3]}, context=_kernel_context()
        )
        survival_result = r.get("r-survival").execute(
            "r.survival.km", {"times": [1, 2, 3], "events": [1, 0, 1]}, context=_kernel_context()
        )
        for result in (py_result, survival_result):
            assert result["status"] == "success"
            assert result["metadata"]["audit"]["interface_only"] is True
            assert result["metadata"]["audit"]["prototype_path"] is True
            assert (
                result["metadata"]["contract"]["stage"]
                == "prototype-interface-tests-only"
            )
            assert result["metadata"]["requires_human_review"] is True
            assert "source data" in result["metadata"]["medical_boundary"]

    def test_rag_interface_manifest_actions_execute_with_stable_shape(self, tmp_path):
        r = PluginRegistry("plugins")
        metas = r.discover()
        meta = r.get_meta("rag-interface")
        assert meta is not None
        assert meta.name in [item.name for item in metas]
        assert {item["id"] for item in meta.provides} == {
            "rag.query",
            "rag.context.store",
            "rag.context.retrieve",
        }

        result = r.get("rag-interface").execute(
            "rag.query",
            {
                "query": "hypertension cardiovascular",
                "top_k": 1,
                "storage_dir": str(tmp_path / "rag"),
                "documents": [
                    {
                        "id": "doc-1",
                        "title": "Hypertension review",
                        "source": "local-test-index",
                        "text": "hypertension diabetes cardiovascular risk",
                    }
                ],
            }, context=_kernel_context(),
        )

        assert result["status"] == "success"
        assert result["plugin"] == "rag-interface"
        assert result["action"] == "rag.query"
        output = result["output"]
        assert output["status"] == "success"
        assert output["items"][0]["source"] == "local-test-index"
        assert output["items"][0]["title"] == "Hypertension review"
        assert "score" in output["items"][0]
        assert "snippet" in output["items"][0]
        assert output["errors"] == []
        assert "metadata" in output

    def test_rag_interface_invalid_input_is_structured_plugin_error(self):
        r = PluginRegistry("plugins")
        r.discover()

        result = r.get("rag-interface").execute("rag.query", {"query": ""}, context=_kernel_context())

        assert result["status"] == "plugin_error"
        assert result["output"] is None
        assert "Invalid rag-interface input" in result["error"]

    def test_harness_core_manifest_actions_execute_with_stable_shape(self, tmp_path):
        checkpoint_task = tmp_path / "checkpoints" / "task-1" / "step-1"
        checkpoint_task.mkdir(parents=True)
        (checkpoint_task / "status.json").write_text(
            '{"state": "completed"}', encoding="utf-8"
        )

        r = PluginRegistry("plugins")
        metas = r.discover()
        meta = r.get_meta("harness-core")
        assert meta is not None
        assert meta.name in [item.name for item in metas]
        assert {item["id"] for item in meta.provides} == {
            "harness.runtime.health",
            "harness.integration.checkpoint",
            "harness.integration.checkpoint_all",
            "harness.monitor.permission_audit",
            "harness.monitor.denied_actions",
            "harness.monitor.anomaly",
            "harness.monitor.performance",
            "harness.monitor.failure_patterns",
        }

        result = r.get("harness-core").execute(
            "harness.integration.checkpoint",
            {"checkpoint_dir": str(tmp_path / "checkpoints"), "task_id": "task-1"}, context=_kernel_context(),
        )

        assert result["status"] == "success"
        assert result["plugin"] == "harness-core"
        assert result["action"] == "harness.integration.checkpoint"
        assert result["output"]["complete"] is True
        assert result["output"]["structurally_complete"] is True
        assert result["output"]["final_state_success"] is True
        assert result["output"]["warnings"] == []
        assert result["output"]["total_steps"] == 1
        assert result["metadata"]["contract"]["actions"]

    def test_harness_core_monitor_malformed_jsonl_returns_warnings(self, tmp_path):
        audit_log = tmp_path / "audit.jsonl"
        audit_log.write_text(
            '{"agent_id":"alpha","result":"DENIED"}\n{not-json\n', encoding="utf-8"
        )
        r = PluginRegistry("plugins")
        r.discover()

        result = r.get("harness-core").execute(
            "harness.monitor.permission_audit",
            {"audit_log_path": str(audit_log)}, context=_kernel_context(),
        )

        assert result["status"] == "success"
        assert result["output"]["total"] == 1
        assert result["output"]["warnings"][0]["code"] == "malformed_json"

    def test_harness_core_invalid_input_is_structured_plugin_error(self):
        r = PluginRegistry("plugins")
        r.discover()

        result = r.get("harness-core").execute(
            "harness.integration.checkpoint", {"task_id": "task-1"}, context=_kernel_context()
        )

        assert result["status"] == "plugin_error"
        assert result["output"] is None
        assert "Invalid harness-core input" in result["error"]

    def test_required_plugin_every_manifest_provide_is_executable(self, tmp_path):
        checkpoint = tmp_path / "checkpoints" / "task-1" / "step-1"
        checkpoint.mkdir(parents=True)
        (checkpoint / "status.json").write_text(
            '{"state":"completed"}', encoding="utf-8"
        )
        audit_log = tmp_path / "audit.jsonl"
        audit_log.write_text(
            '{"agent_id":"alpha","result":"DENIED"}\n', encoding="utf-8"
        )
        performance_log = tmp_path / "performance.jsonl"
        performance_log.write_text(
            '{"agent_id":"alpha","success":false,"duration_ms":10,"retries":1}\n',
            encoding="utf-8",
        )
        rag_dir = tmp_path / "rag"
        calls = {
            "rag.query": {"query": "cardiovascular", "storage_dir": str(rag_dir)},
            "rag.context.store": {
                "key": "trial",
                "data": {"safe": True},
                "storage_dir": str(rag_dir),
            },
            "rag.context.retrieve": {"key": "trial", "storage_dir": str(rag_dir)},
            "harness.runtime.health": {},
            "harness.integration.checkpoint": {
                "checkpoint_dir": str(tmp_path / "checkpoints"),
                "task_id": "task-1",
            },
            "harness.integration.checkpoint_all": {
                "checkpoint_dir": str(tmp_path / "checkpoints")
            },
            "harness.monitor.permission_audit": {"audit_log_path": str(audit_log)},
            "harness.monitor.denied_actions": {"audit_log_path": str(audit_log)},
            "harness.monitor.anomaly": {"audit_log_path": str(audit_log)},
            "harness.monitor.performance": {
                "performance_log_path": str(performance_log)
            },
            "harness.monitor.failure_patterns": {
                "performance_log_path": str(performance_log)
            },
        }
        registry = PluginRegistry("plugins")
        registry.discover()
        declared: set[str] = set()
        for plugin_name in ("rag-interface", "harness-core"):
            plugin = registry.get(plugin_name)
            meta = registry.get_meta(plugin_name)
            assert plugin is not None and meta is not None
            for provide in meta.provides:
                action = provide["id"]
                declared.add(action)
                result = plugin.execute(action, calls[action], context=_kernel_context())
                assert result["status"] == "success", action

        assert declared == set(calls)

    def test_medical_citation_manifest_actions_execute_with_stable_shape(self):
        r = PluginRegistry("plugins")
        metas = r.discover()
        meta = r.get_meta("medical-citation")
        assert meta is not None
        assert meta.name in [item.name for item in metas]
        assert {item["id"] for item in meta.provides} == {
            "standard.citation.ama",
            "standard.citation.vancouver",
        }

        result = r.get("medical-citation").execute(
            "standard.citation.ama",
            {
                "source_id": "src-1",
                "sources": {
                    "src-1": {
                        "reference_type": "journal",
                        "authors": ["John Smith", "Jane Doe"],
                        "title": "Cardiovascular Risk Factors",
                        "journal": "JAMA",
                        "year": 2024,
                        "volume": "331",
                        "issue": "5",
                        "pages": "401-410",
                        "doi": "10.1001/jama.2024.1234",
                    }
                },
            }, context=_kernel_context(),
        )

        assert result["status"] == "success"
        assert result["plugin"] == "medical-citation"
        assert result["action"] == "standard.citation.ama"
        assert result["output"]["format"] == "AMA"
        assert "Smith J" in result["output"]["citation"]

    def test_medical_citation_invalid_input_is_structured_plugin_error(self):
        r = PluginRegistry("plugins")
        r.discover()

        result = r.get("medical-citation").execute(
            "standard.citation.ama", {"source_id": "missing", "sources": {}}, context=_kernel_context()
        )

        assert result["status"] == "plugin_error"
        assert result["output"] is None
        assert "Invalid medical-citation input" in result["error"]
