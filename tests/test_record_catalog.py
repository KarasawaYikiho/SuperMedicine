"""Public schema and HTTP delivery of the archive record form catalog."""

from __future__ import annotations

import json
import re
import unicodedata
from pathlib import Path

import pytest

FRONTEND = Path(__file__).resolve().parents[1] / "core" / "web" / "frontend"
CATALOG = FRONTEND / "record-templates.json"


def _unique_object(pairs):
    result = {}
    for key, value in pairs:
        assert key not in result, f"Duplicate JSON key {key!r}"
        result[key] = value
    return result


@pytest.fixture(scope="module")
def catalog():
    return json.loads(CATALOG.read_text("utf-8"), object_pairs_hook=_unique_object)


def _label(text: str) -> str:
    assert isinstance(text, str) and text and text == text.strip()
    assert text.isprintable() and "\ufffd" not in text
    return " ".join(unicodedata.normalize("NFKC", text).casefold().split())


def test_record_catalog_schema_and_common_fields(catalog):
    assert set(catalog) == {"format", "fields", "templates"}
    assert catalog["format"] == "supermedicine.record/1"
    assert isinstance(catalog["fields"], list) and catalog["fields"]
    ids, labels = set(), set()
    for field in catalog["fields"]:
        assert set(field) == {"id", "label", "limit"}
        key = field["id"]
        assert re.fullmatch(r"[a-z][a-z0-9_-]*", key) and key not in ids
        assert key not in {"detail1", "detail2", "detail3"}
        label = _label(field["label"])
        assert label not in labels
        assert type(field["limit"]) is int and field["limit"] > 0
        ids.add(key)
        labels.add(label)
    assert {"date", "files", "results", "review"} <= ids


def test_templates_have_unique_names_ids_and_distinct_field_labels(catalog):
    assert isinstance(catalog["templates"], list) and catalog["templates"]
    ids, names, groups = set(), set(), {}
    for template in catalog["templates"]:
        assert set(template) == {"id", "name", "group", "fields"}
        key = template["id"]
        assert re.fullmatch(r"[a-z0-9]+(?:-[a-z0-9]+)*", key) and key not in ids
        name = _label(template["name"])
        assert name not in names, key
        ids.add(key)
        names.add(name)
        # Several forms share a category. Reject alternate spellings that
        # would create duplicate categories in a case-insensitive search.
        group = template["group"]
        assert groups.setdefault(_label(group), group) == group, key
        fields = template["fields"]
        assert isinstance(fields, list) and len(fields) == 3, key
        assert len({_label(field) for field in fields}) == 3, key


@pytest.mark.parametrize(
    ("category", "query"),
    [
        ("影像", "mri"),
        ("队列", "随访"),
        ("病理", "wsi"),
        ("免疫表型", "fcm"),
        ("空间组学", "rna-seq"),
        ("数据分析", "预测模型"),
        ("数据分析", "公共数据库"),
    ],
)
def test_category_and_display_name_support_search(catalog, category, query):
    assert any(
        category in template["group"] and query in _label(template["name"])
        for template in catalog["templates"]
    ), (category, query)


def test_compatibility_web_serves_the_catalog_outside_the_checkout(
    catalog, tmp_path, monkeypatch
):
    from fastapi.testclient import TestClient

    from core.runtime_paths import RuntimePaths
    from core.web.server import create_app

    monkeypatch.chdir(tmp_path)
    paths = RuntimePaths.resolve(
        project_root=tmp_path, config_path=tmp_path / ".supermedicine" / "config.yaml"
    )
    with TestClient(create_app(paths=paths)) as client:
        home = client.get("/")
        assert home.status_code == 200
        response = client.get("/static/record-templates.json")
        assert response.status_code == 200
        assert response.headers["content-type"].split(";")[0] == "application/json"
        assert response.json() == catalog
        for asset in ("records.js", "records.css"):
            assert f"/static/{asset}" in home.text
            response = client.get(f"/static/{asset}")
            assert response.status_code == 200
            assert response.content and response.content == (FRONTEND / asset).read_bytes()
