"""PubMed Entrez API Provider — 免费医学文献检索"""

from __future__ import annotations

import json
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET
from typing import Any

from .providers import (
    RAGConnectionError,
    RAGProvider,
    RAGQueryTimeoutError,
    make_rag_result,
)


class PubmedRAGProvider(RAGProvider):
    """PubMed Entrez API Provider

    使用 NCBI E-utilities API 进行医学文献检索，免费无需认证。
    API 基础地址: https://eutils.ncbi.nlm.nih.gov/entrez/eutils/
    """

    BASE_URL = "https://eutils.ncbi.nlm.nih.gov/entrez/eutils"
    MAX_RESPONSE_BYTES = 5 * 1024 * 1024
    provider_name = "pubmed"

    def __init__(
        self,
        email: str = "supermedicine@example.com",
        tool: str = "supermedicine",
        timeout_seconds: float = 10.0,
        permission_engine: Any | None = None,
        agent_id: str | None = None,
    ):
        self._email = email
        self._tool = tool
        self._timeout_seconds = float(str(timeout_seconds))
        if not 1.0 <= self._timeout_seconds <= 120.0:
            raise ValueError("timeout_seconds must be between 1 and 120")
        self._permission_engine = permission_engine
        self._agent_id = agent_id

    def connect(self) -> dict[str, Any]:
        return {
            "status": "configured",
            "provider": self.provider_name,
            "metadata": {
                "resource": {
                    "kind": "external_api",
                    "endpoint": self.BASE_URL,
                    "timeout_seconds": self._timeout_seconds,
                },
                "security": {"external_resource": True, "authentication": "none"},
            },
        }

    def query(self, query_text: str, top_k: int = 5) -> dict[str, Any]:
        """检索 PubMed 文献

        Args:
            query_text: 医学查询文本（支持 PubMed 查询语法）
            top_k: 返回结果数量上限

        Returns:
            {"results": [...], "relevance_scores": [...], "source_metadata": [...]}
        """
        denied = self._permission_denied()
        if denied is not None:
            return denied
        if type(top_k) is not int or top_k < 1 or not isinstance(query_text, str) or not query_text.strip():
            raise ValueError("Expected a non-empty query and positive integer top_k")

        try:
            # Step 1: Esearch — 获取匹配的 PubMed IDs
            ids = self._search(query_text, top_k)
            if not ids:
                return make_rag_result(
                    [],
                    provider=self.provider_name,
                    metadata={
                        "query": query_text,
                        "top_k": top_k,
                        **self.connect()["metadata"],
                    },
                )

            # Step 2: Efetch — 获取摘要和元数据
            articles = self._fetch(ids)
            # EFetch may return rows in a different order. Assign scores only
            # after matching each fetched record to its ranked ESearch PMID.
            by_id = {article["pmid"]: article for article in articles}
            if len(by_id) != len(articles) or by_id.keys() != set(ids):
                raise ValueError("PubMed article identifiers did not match the search response")

            items = []
            for i, pmid in enumerate(ids[:top_k]):
                article = by_id[pmid]
                metadata = {
                    "pmid": article.get("pmid", ""),
                    "title": article.get("title", ""),
                    "authors": article.get("authors", ""),
                    "journal": article.get("journal", ""),
                    "year": article.get("year", ""),
                    "doi": article.get("doi", ""),
                }
                items.append(
                    {
                        "id": article.get("pmid", ""),
                        "title": article.get("title", ""),
                        "source": "PubMed",
                        "score": max(0.0, round(1.0 - i * 0.05, 4)),
                        "snippet": article.get("abstract", ""),
                        **metadata,
                        "metadata": metadata,
                    }
                )

            return make_rag_result(
                items,
                provider=self.provider_name,
                metadata={
                    "query": query_text,
                    "top_k": top_k,
                    **self.connect()["metadata"],
                },
            )
        except TimeoutError as exc:
            timeout_error = RAGQueryTimeoutError(
                "PubMed query timed out.", retryable=True, details={"cause": str(exc)}
            )
            return make_rag_result(
                [],
                provider=self.provider_name,
                status="error",
                errors=[timeout_error.to_dict()],
                metadata={
                    "query": query_text,
                    "top_k": top_k,
                    **self.connect()["metadata"],
                },
            )
        except (urllib.error.URLError, OSError) as exc:
            connection_error = RAGConnectionError(
                "PubMed connection failed.", retryable=True, details={"cause": str(exc)}
            )
            return make_rag_result(
                [],
                provider=self.provider_name,
                status="error",
                errors=[connection_error.to_dict()],
                metadata={
                    "query": query_text,
                    "top_k": top_k,
                    **self.connect()["metadata"],
                },
            )
        except Exception as exc:
            provider_error = RAGConnectionError(
                "PubMed provider failed.", retryable=True, details={"cause": str(exc)}
            )
            return make_rag_result(
                [],
                provider=self.provider_name,
                status="error",
                errors=[provider_error.to_dict()],
                metadata={
                    "query": query_text,
                    "top_k": top_k,
                    **self.connect()["metadata"],
                },
            )

    def _search(self, query: str, max_results: int) -> list[str]:
        """Esearch: 检索 PubMed IDs"""
        params = {
            "db": "pubmed",
            "term": query,
            "retmax": str(max_results),
            "retmode": "json",
            "sort": "relevance",
            "email": self._email,
            "tool": self._tool,
        }
        url = f"{self.BASE_URL}/esearch.fcgi?{urllib.parse.urlencode(params)}"
        data = self._get(url, parse_json=True)
        result = data.get("esearchresult") if isinstance(data, dict) else None
        ids = result.get("idlist") if isinstance(result, dict) else None
        if not isinstance(ids, list) or any(
            not isinstance(item, str) or not item.isascii() or not item.isdecimal() for item in ids
        ):
            raise ValueError("Invalid PubMed search response")
        return list(dict.fromkeys(ids))[:max_results]

    def _fetch(self, ids: list[str]) -> list[dict[str, Any]]:
        """Efetch: 获取文献摘要和元数据"""
        params = {
            "db": "pubmed",
            "id": ",".join(ids),
            "retmode": "xml",
            "rettype": "abstract",
            "email": self._email,
            "tool": self._tool,
        }
        url = f"{self.BASE_URL}/efetch.fcgi?{urllib.parse.urlencode(params)}"
        xml_text = self._get(url, parse_json=False)
        return self._parse_articles(xml_text)

    def _parse_articles(self, xml_text: str) -> list[dict[str, Any]]:
        """解析 PubMed XML 响应"""
        articles = []
        root = ET.fromstring(xml_text)
        if root.tag != "PubmedArticleSet" or root.find(".//ERROR") is not None:
            raise ValueError("Invalid PubMed article response")
        for article_elem in root.findall(".//PubmedArticle"):
            article = self._parse_article(article_elem)
            if not article:
                raise ValueError("Invalid PubMed article")
            articles.append(article)
        return articles

    def _parse_article(self, elem) -> dict[str, Any] | None:
        """解析单个 PubmedArticle 元素"""
        try:
            medline = elem.find(".//MedlineCitation")
            if medline is None:
                return None

            pmid = medline.findtext("PMID", "").strip()
            if not pmid.isascii() or not pmid.isdecimal():
                return None

            article_elem = medline.find("Article")
            if article_elem is None:
                return None

            title_node = article_elem.find("ArticleTitle")
            title = "".join(title_node.itertext()) if title_node is not None else ""

            # 作者列表
            authors = []
            author_list = article_elem.find("AuthorList")
            if author_list is not None:
                for author in author_list.findall("Author"):
                    last = author.findtext("LastName", "")
                    fore = author.findtext("ForeName", "")
                    if last:
                        authors.append(f"{last} {fore}" if fore else last)

            # 期刊信息
            journal_elem = article_elem.find("Journal")
            journal_name = ""
            year = ""
            if journal_elem is not None:
                journal_name = journal_elem.findtext("Title", "")
                pub_date = journal_elem.find("JournalIssue/PubDate")
                if pub_date is not None:
                    year = pub_date.findtext("Year", "")

            # 摘要
            abstract_elem = article_elem.find("Abstract")
            abstract = ""
            if abstract_elem is not None:
                parts = []
                for at in abstract_elem.findall("AbstractText"):
                    label = at.get("Label", "")
                    text = "".join(at.itertext())
                    parts.append(f"{label}: {text}" if label else text)
                abstract = " ".join(parts)

            # DOI
            doi = ""
            for eid in article_elem.findall("ELocationID"):
                if eid.get("EIdType") == "doi" and eid.get("ValidYN") != "N":
                    doi = eid.text or ""
            if not doi:
                doi = elem.findtext("PubmedData/ArticleIdList/ArticleId[@IdType='doi']", "")

            return {
                "pmid": pmid,
                "title": title,
                "authors": ", ".join(authors[:5]),
                "journal": journal_name,
                "year": year,
                "doi": doi,
                "abstract": abstract,
            }
        except Exception:
            return None

    def _get(self, url: str, *, parse_json: bool) -> Any:
        """Perform one validated, size-limited PubMed HTTP request."""
        self._validate_pubmed_url(url)
        req = urllib.request.Request(url)
        with urllib.request.urlopen(req, timeout=self._timeout_seconds) as resp:
            raw = self._read_limited_response(resp)
        text = raw.decode("utf-8")
        if not parse_json:
            return text
        parsed = json.loads(text)
        return parsed if isinstance(parsed, dict) else {}

    def _read_limited_response(self, response: Any) -> bytes:
        raw = response.read(self.MAX_RESPONSE_BYTES + 1)
        if len(raw) > self.MAX_RESPONSE_BYTES:
            raise OSError("PubMed response exceeded maximum supported size")
        return raw

    def _validate_pubmed_url(self, url: str) -> None:
        parsed = urllib.parse.urlsplit(url)
        expected = urllib.parse.urlsplit(self.BASE_URL)
        if parsed.scheme != "https" or parsed.netloc != expected.netloc:
            raise OSError("PubMed request URL is outside the configured HTTPS endpoint")
        if any(ord(character) < 32 for character in url):
            raise OSError("PubMed request URL contains unsafe characters")

    def _permission_denied(self) -> dict[str, Any] | None:
        """Check optional policy gate before PubMed external HTTP access."""
        if self._permission_engine is None:
            return make_rag_result(
                [],
                provider=self.provider_name,
                status="denied",
                errors=[
                    {
                        "code": "permission_engine_required",
                        "message": "PubMed external HTTP access requires an explicit permission engine and policy context.",
                        "retryable": False,
                        "details": {
                            "action": "rag.external.query",
                            "resource": "https://eutils.ncbi.nlm.nih.gov/*",
                        },
                    }
                ],
                metadata={
                    "resource": {
                        "kind": "external_api",
                        "endpoint": self.BASE_URL,
                        "timeout_seconds": self._timeout_seconds,
                    },
                    "security": {
                        "external_resource": True,
                        "permission": "denied",
                        "permission_checked": False,
                    },
                },
            )

        if not isinstance(self._agent_id, str) or not self._agent_id.strip():
            return make_rag_result(
                [],
                provider=self.provider_name,
                status="denied",
                errors=[
                    {
                        "code": "agent_identity_required",
                        "message": "PubMed external HTTP access requires an explicit agent identity for permission checks.",
                        "retryable": False,
                        "details": {
                            "action": "rag.external.query",
                            "resource": "https://eutils.ncbi.nlm.nih.gov/*",
                        },
                    }
                ],
                metadata={
                    "resource": {
                        "kind": "external_api",
                        "endpoint": self.BASE_URL,
                        "timeout_seconds": self._timeout_seconds,
                    },
                    "security": {
                        "external_resource": True,
                        "permission": "denied",
                        "permission_checked": False,
                    },
                },
            )

        resource = "https://eutils.ncbi.nlm.nih.gov/*"
        result = self._permission_engine.check(
            self._agent_id.strip(),
            "rag.external.query",
            resource,
            context={
                "action": "rag.external.query",
                "resource": {
                    "kind": "external_api",
                    "provider": self.provider_name,
                    "endpoint": self.BASE_URL,
                },
                "provider": self.provider_name,
                "requires_network": True,
                "requires_external_api": True,
                "timeout_seconds": self._timeout_seconds,
            },
        )
        if result.value == "allowed":
            return None

        return make_rag_result(
            [],
            provider=self.provider_name,
            status="denied",
            errors=[
                {
                    "code": "permission_denied",
                    "message": "PubMed external HTTP access denied by permission policy.",
                    "retryable": False,
                    "details": {"action": "rag.external.query", "resource": resource},
                }
            ],
            metadata={
                "resource": {
                    "kind": "external_api",
                    "endpoint": self.BASE_URL,
                    "timeout_seconds": self._timeout_seconds,
                },
                "security": {
                    "external_resource": True,
                    "permission": "denied",
                    "permission_checked": True,
                },
            },
        )
