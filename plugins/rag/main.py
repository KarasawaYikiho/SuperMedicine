"""Executable entrypoint for the rag-interface manifest plugin."""

from __future__ import annotations

import math
from pathlib import Path
from typing import Any

from plugins.base_plugin import plugin_result
from plugins.rag.providers import RAGProviderConfig
from plugins.rag.providers import LocalRAGProvider, MockExternalVectorStoreProvider
from plugins.rag.pubmed_provider import PubmedRAGProvider
from plugins.tools._common import required_str


PLUGIN_NAME = "rag-interface"

ACTION_CONTRACTS: dict[str, dict[str, Any]] = {
    "rag.query": {
        "required_params": {"query": "str"},
        "optional_params": {
            "top_k": "int",
            "min_score": "float",
            "provider": "local|mock_external|pubmed",
            "timeout_seconds": "float",
            "scope": "str",
            "documents": "list[dict|str]",
        },
        "output_fields": [
            "items",
            "results",
            "relevance_scores",
            "source_metadata",
            "errors",
            "metadata",
        ],
    },
    "rag.context.store": {
        "required_params": {"key": "str", "data": "any"},
        "output_fields": ["key", "stored"],
    },
    "rag.context.retrieve": {
        "required_params": {"key": "str"},
        "output_fields": ["key", "data", "found"],
    },
}

def execute(
    action: str,
    params: dict[str, Any] | None = None,
    context: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Execute supported RAG actions using the existing provider contract."""
    params = params or {}
    context = context or {}
    metadata = _base_metadata(context)

    try:
        if action == "rag.query":
            minimum = float(str(params.get("min_score", 0)))
            if not math.isfinite(minimum) or minimum < 0:
                raise ValueError("min_score must be finite and nonnegative")
            output = _execute_query(params, context)
            if minimum and output.get("status") == "success":
                # Filter all parallel result views with one mask. The provider
                # already normalized and redacted these records.
                keep = [i for i, item in enumerate(output["items"]) if item["score"] >= minimum]
                for key in ("items", "results", "source_metadata", "relevance_scores"):
                    output[key] = [output[key][i] for i in keep]
        elif action in {"rag.context.store", "rag.context.retrieve"}:
            output = _execute_context(action, params)
        else:
            return plugin_result(
                status="plugin_error",
                plugin=PLUGIN_NAME,
                action=action,
                error=f"Unsupported rag-interface action: {action}",
                metadata=metadata,
            )
    except (OSError, TypeError, ValueError) as exc:
        return plugin_result(
            status="plugin_error",
            plugin=PLUGIN_NAME,
            action=action,
            error=f"Invalid rag-interface input: {exc}",
            metadata=metadata,
        )

    if isinstance(output, dict) and output.get("status") in {"error", "denied"}:
        return plugin_result(
            status="plugin_error",
            plugin=PLUGIN_NAME,
            action=action,
            output=output,
            error=_first_error_message(output)
            or "RAG provider returned an error status.",
            metadata=metadata,
        )

    return plugin_result(
        status="success",
        plugin=PLUGIN_NAME,
        action=action,
        output=output,
        metadata=metadata,
    )


def _execute_query(
    params: dict[str, Any], context: dict[str, Any] | None = None
) -> dict[str, Any]:
    context = context or {}
    query = required_str(params, "query")
    top_k = _top_k(params.get("top_k", 5))
    provider_name = str(
        params.get("provider") or params.get("provider_type") or "local"
    ).lower()

    if provider_name in {"local", "local-tfidf"}:
        local_provider = LocalRAGProvider(_storage_dir(params), validate_on_open=False)
        documents = params.get("documents")
        _seed_local_documents(local_provider, documents)
        return local_provider.query(
            query, top_k=top_k, scope=str(params.get("scope", "literature"))
        )

    if provider_name in {
        "mock",
        "mock_external",
        "mock-external-vector-store",
        "external_vector",
    }:
        config = _provider_config(params)
        records = _records_from_params(params)
        mock_provider = MockExternalVectorStoreProvider(config, records=records)
        return mock_provider.query(query, top_k=top_k)

    if provider_name == "pubmed":
        timeout = float(str(params.get("timeout_seconds", 10.0)))
        if not 1 <= timeout <= 120:
            raise ValueError("timeout_seconds must be between 1 and 120")
        pubmed_provider = PubmedRAGProvider(
            timeout_seconds=timeout,
            permission_engine=context.get("permission_engine"),
            agent_id=_explicit_agent_id(params, context),
        )
        return pubmed_provider.query(query, top_k=top_k)

    raise ValueError(
        f"provider must be one of local, mock_external, or pubmed; got {provider_name!r}"
    )


def _execute_context(action: str, params: dict[str, Any]) -> dict[str, Any]:
    key = required_str(params, "key")
    provider = LocalRAGProvider(_storage_dir(params))
    if action == "rag.context.store":
        if "data" not in params:
            raise ValueError("data is required")
        provider.store_context(key, params["data"])
        return {"key": key, "stored": True, "provider": "local"}
    data = provider.retrieve_context(key)
    return {"key": key, "data": data, "found": data is not None, "provider": "local"}


def _base_metadata(context: dict[str, Any]) -> dict[str, Any]:
    audit_context_keys = sorted(
        key for key in context.keys() if key != "permission_engine"
    )
    return {
        "resource": {"kind": "rag", "plugin": PLUGIN_NAME},
        "security": {
            "permission_entrypoint": "kernel",
            "permission_checked": bool(context),
        },
        "contract": {"actions": ACTION_CONTRACTS, "provider_contract": "RAGProvider"},
        "audit": {"context_keys": audit_context_keys},
    }


def _storage_dir(params: dict[str, Any]) -> Path:
    workspace = params.get("_workspace")
    if workspace is not None:
        if not isinstance(workspace, dict) or not workspace.get("path"):
            raise ValueError("A selected workspace must include its path")
        root = Path(workspace["path"]).resolve()
        storage = (root / ".supermedicine" / "rag" / "local").resolve()
        if not storage.is_relative_to(root):
            raise ValueError("RAG storage must remain within its workspace")
        return storage
    storage_dir = params.get("storage_dir")
    if storage_dir is None:
        return Path(".supermedicine") / "rag" / "local"
    if not isinstance(storage_dir, (str, Path)):
        raise ValueError("storage_dir must be a path string")
    return Path(storage_dir)


def _seed_local_documents(provider: LocalRAGProvider, documents: Any) -> None:
    if documents is None:
        return
    if not isinstance(documents, list):
        raise ValueError("documents must be a list")
    batch: list[tuple[str, dict[str, Any]]] = []
    for document in documents:
        if isinstance(document, str):
            if not document.strip():
                raise ValueError("document text must be a non-empty string")
            batch.append((document, {}))
            continue
        if not isinstance(document, dict):
            raise ValueError("documents entries must be strings or dictionaries")
        text = document.get("text") or document.get("snippet")
        if not isinstance(text, str) or not text.strip():
            raise ValueError("document text must be a non-empty string")
        metadata = {
            key: value
            for key, value in document.items()
            if key not in {"text", "snippet"}
        }
        batch.append((text, metadata))
    provider.add_documents(batch)


def _provider_config(params: dict[str, Any]) -> RAGProviderConfig:
    provider_metadata = params.get("provider_metadata")
    metadata: dict[str, Any] = (
        provider_metadata if isinstance(provider_metadata, dict) else {}
    )
    return RAGProviderConfig(
        provider_type="external_vector",
        endpoint=str(params.get("endpoint") or "mock://vector-store"),
        index_name=str(params.get("index_name") or "rag-interface-default"),
        namespace=params.get("namespace"),
        api_key_env=params.get("api_key_env"),
        timeout_seconds=float(params.get("timeout_seconds", 10.0)),
        metadata=metadata,
    )


def _records_from_params(params: dict[str, Any]) -> list[dict[str, Any]]:
    records = params.get("records", params.get("documents", []))
    if not isinstance(records, list):
        raise ValueError("records must be a list")
    normalized: list[dict[str, Any]] = []
    for record in records:
        if isinstance(record, str):
            normalized.append({"text": record})
        elif isinstance(record, dict):
            normalized.append(record)
        else:
            raise ValueError("records entries must be strings or dictionaries")
    return normalized


def _top_k(value: Any) -> int:
    top_k = int(str(value))
    if top_k < 1:
        raise ValueError("top_k must be >= 1")
    return top_k


def _explicit_agent_id(params: dict[str, Any], context: dict[str, Any]) -> str | None:
    agent_id = (
        context.get("agent_id") if "agent_id" in context else params.get("agent_id")
    )
    if agent_id is None:
        return None
    return str(agent_id)


def _first_error_message(output: dict[str, Any]) -> str | None:
    errors = output.get("errors")
    if isinstance(errors, list) and errors:
        first = errors[0]
        if isinstance(first, dict):
            return str(first.get("message") or first.get("code") or "")
    return None
