"""Cross-boundary paper ingestion and evidence-context acceptance."""

from __future__ import annotations

import json

from fastapi.testclient import TestClient
from pypdf import PdfWriter
from pypdf.generic import DecodedStreamObject, DictionaryObject, NameObject

from core.llm_client import LLMClient
from core.llm_manager import LLMConfigManager
from core.runtime_paths import RuntimePaths
from core.web.server import create_app


def test_web_import_chat_source_and_workspace_isolation(tmp_path, monkeypatch):
    provider_calls = []

    class EvidenceFixtureClient(LLMClient):
        def chat(self, messages, **kwargs):
            provider_calls.append(messages)
            context = next(
                json.loads(message["content"].split("\n", 1)[1])
                for message in messages
                if message["content"].startswith("Retrieved evidence.")
            )
            if not context["sources"]:
                return {"content": "证据不足"}
            source = context["sources"][0]
            return {
                "content": f"{'完整回答。' * 60}\n\n[{source['title']}，第 {source['page']} 页]"
            }

        def complete(self, prompt, **kwargs):
            raise AssertionError("This workflow must use the chat client")

    monkeypatch.setattr(LLMConfigManager, "create_client", lambda self: EvidenceFixtureClient())
    source_path = tmp_path / "fixture.pdf"
    writer = PdfWriter()
    page = writer.add_blank_page(width=612, height=792)
    page[NameObject("/Resources")] = DictionaryObject(
        {
            NameObject("/Font"): DictionaryObject(
                {
                    NameObject("/F1"): DictionaryObject(
                        {
                            NameObject("/Type"): NameObject("/Font"),
                            NameObject("/Subtype"): NameObject("/Type1"),
                            NameObject("/BaseFont"): NameObject("/Helvetica"),
                        }
                    )
                }
            ),
        }
    )
    content = DecodedStreamObject()
    content.set_data(b"BT /F1 12 Tf 72 720 Td (Unique quasar benchmark evidence) Tj ET")
    page[NameObject("/Contents")] = writer._add_object(content)
    writer.write(source_path)

    paths = RuntimePaths.resolve(project_root=tmp_path)
    with TestClient(create_app(paths=paths)) as client:
        for workspace in ("evidence", "empty"):
            response = client.post("/api/v1/workspaces", json={"id": workspace})
            assert response.status_code == 200, response.text

        imported = client.post(
            "/api/v1/workspaces/evidence/papers",
            json={"source_path": str(source_path), "metadata": {"title": "Paper fixture"}},
        )
        assert imported.status_code == 200, imported.text
        assert imported.json()["index_status"] == "imported"

        def ask(workspace, question="检索 quasar benchmark 并总结，引用原文"):
            response = client.post(
                "/api/v1/chat",
                json={"workspace_id": workspace, "message": question},
            )
            assert response.status_code == 200, response.text
            return response.json()

        result = ask("evidence")
        assert result["status"] == "success", result
        assert result["output"].endswith("[Paper fixture，第 1 页]")
        assert len(result["output"]) > 160
        assert result["metadata"]["sources"][0]["page"] == 1
        assert result["metadata"]["harness"]["finalized"] is True
        control = ask("empty", "仅依据当前工作区证据检索 quasar benchmark，引用原文")
        assert control["status"] == "success", control
        assert "证据不足" in control["output"]
        assert len(provider_calls) == 1
        assert control["metadata"]["sources"] == []
