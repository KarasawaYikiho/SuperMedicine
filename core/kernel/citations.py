"""Check generated citation identifiers, never infer scientific entailment."""

from __future__ import annotations

import re
from typing import Any


_NUMBER = re.compile(r"\[([0-9]{1,6})\](?!\()")
_PMID = re.compile(r"(?<![a-z0-9])PMID\s*[:：]?\s*([0-9]+)(?![a-z0-9])", re.IGNORECASE)
_DOI = re.compile(r"(?<![a-z0-9])10\.\d{4,9}/[-._;()/:a-z0-9]+", re.IGNORECASE)
_CITATION_REQUEST = re.compile(r"引用|出处|参考文献|\b(?:cite|citation|references?)\b", re.IGNORECASE)


def review_citations(
    task: str, content: str, context: dict[str, Any] | None
) -> dict[str, Any] | None:
    """Match [n], PMID and DOI against this response's frozen evidence only.

    Even a matching identifier cannot establish that a claim is supported.
    No identifier review is needed for ordinary non-citation conversations.
    """
    sources = (context or {}).get("sources") or []
    numbers = set(_NUMBER.findall(content))
    pmids = set(_PMID.findall(content))
    dois = {value.casefold().rstrip(".,;") for value in _DOI.findall(content)}
    if not (numbers or pmids or dois or _CITATION_REQUEST.search(task)):
        return None
    known_pmids: set[str] = set()
    known_dois: set[str] = set()
    for source in sources:
        if not isinstance(source, dict):
            continue
        for record in (source, source.get("metadata")):
            if not isinstance(record, dict):
                continue
            raw_pmid = str(record.get("pmid") or "").strip()
            normalized_pmid = _PMID.fullmatch(raw_pmid)
            known_pmids.add(normalized_pmid[1] if normalized_pmid else raw_pmid)
            doi = _DOI.search(str(record.get("doi") or ""))
            if doi:
                known_dois.add(doi.group().casefold().rstrip(".,;"))
    unknown = (
        sum(not 1 <= int(number) <= len(sources) for number in numbers)
        + len(pmids - known_pmids)
        + len(dois - known_dois)
    )
    return {
        "scope": "retrieved_identifiers_only",
        "status": "unknown_reference" if unknown else "unverified",
        "identifiers_checked": len(numbers) + len(pmids) + len(dois),
        "unknown_count": unknown,
        "claim_support_checked": False,
        "requires_human_review": True,
    }


# Require both an exclusivity instruction and an evidence location. Ordinary
# requests to "search the workspace" or questions about RAG stay conversational.
_LOCAL_ONLY = re.compile(
    r"(?:仅限|只限|仅|只)(?:可|能|允许)?(?:使用|用|依据|参考|根据|基于|查阅|从|于)?"
    r"(?:当前|所选|这个|该|本|我的)?(?:工作区|本地|已导入|已上传)(?:内|中|里|的|现有|已有|已导入|已上传|提供)*"
    r"(?:证据|论文|文献|资料|知识库|来源|文件|文档|材料|数据|检索结果|内容)"
    r"|(?:仅|只)(?:依据|基于|根据|使用|参考)(?:当前|所选|本|该)?工作区(?=[，。,:：\s]|$)"
    r"|\b(?:(?:use|using|rely on|based on|from|cite) (?:only|solely|exclusively) "
    r"|(?:only|solely|exclusively) (?:use|cite|rely on|based on|from) "
    r"|(?:based|rely) (?:solely|only|exclusively) on )"
    r"(?:(?:the|my|this|current|selected|your) )*"
    r"(?:(?:evidence|papers|documents|sources|files|literature) (?:from|in) (?:the |this |my |current )*)?"
    r"(?:workspace(?: (?:evidence|papers|documents|sources|files|literature))?|local (?:evidence|papers|documents|sources|files|literature)|imported (?:papers|documents|files))\b",
    re.IGNORECASE,
)


def evidence_request(task: str) -> tuple[str | None, str]:
    """Keep scope instructions out of the lexical search, not the model's task."""
    normalized = " ".join(task.split())
    match = _LOCAL_ONLY.search(normalized)
    if not match:
        return None, task
    prefix = normalized[:match.start()].lower().rstrip()
    if prefix.endswith(("不", "不要", "不能", "不必", "不想", "不应", "并非", "not", "never", "don't")):
        return None, task
    phrase = match.group().lower()
    scope = "workspace" if "workspace" in phrase or "工作区" in phrase else "local"
    topic = normalized[:match.start()] + " " + normalized[match.end():]
    topic = re.sub(
        r"\b(?:about|the|on|from|in|of|a|an|please|summarize|summarise|what|is|are)\b"
        r"|请问|是否有|请总结|请检索|请回答|关于|总结|检索|回答",
        " ", topic, flags=re.IGNORECASE,
    )
    return scope, topic.strip()


def local_evidence_scope(task: str) -> str | None:
    """Return a scope only when the task explicitly limits eligible sources."""
    return evidence_request(task)[0]
