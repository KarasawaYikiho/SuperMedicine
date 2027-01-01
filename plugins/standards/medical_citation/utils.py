"""引用格式化工具函数"""

from __future__ import annotations

from dataclasses import dataclass


@dataclass
class JournalArticle:
    """期刊文章共享引用模型。"""

    authors: list[str]
    title: str
    journal: str
    year: int
    volume: str
    issue: str = ""
    pages: str = ""
    doi: str = ""


@dataclass
class Book:
    """书籍共享引用模型。"""

    authors: list[str]
    title: str
    publisher: str
    year: int
    edition: str = ""


@dataclass
class CitationSource:
    """医学事实可引用来源。"""

    source_id: str
    reference: JournalArticle | Book | str
    confidence: float = 1.0
    valid: bool = True
    note: str = ""
    source_type: str = "provided_source"
    location: str = ""
    authority: str = "unspecified"
    verification_status: str = "provided_not_rechecked"


@dataclass
class CitationValidationResult:
    """引用准确性校验结果。"""

    source_id: str | None
    status: str
    message: str
    confidence: float | None = None


LOW_CONFIDENCE_THRESHOLD = 0.7


def valid_confidence(value: object) -> bool:
    """Confidence is a probability, including the two endpoints."""
    return isinstance(value, (int, float)) and not isinstance(value, bool) and 0 <= value <= 1


def validate_source_id(
    source_id: str | None,
    sources: dict[str, CitationSource] | None,
    *,
    confidence_threshold: float = LOW_CONFIDENCE_THRESHOLD,
) -> CitationValidationResult:
    """校验医学事实的来源 ID，避免缺失、无效或低置信来源被伪造成引用。"""
    if not isinstance(source_id, str) or not source_id.strip():
        return CitationValidationResult(
            source_id=None,
            status="error",
            message="Medical fact requires a source_id; citation was not generated.",
        )

    source = (sources or {}).get(source_id)
    if source is None:
        return CitationValidationResult(
            source_id=source_id,
            status="error",
            message=f"Unknown source_id '{source_id}'; citation was not generated.",
        )

    if (
        source.valid is not True
        or source.source_id != source_id
        or not valid_confidence(source.confidence)
        or (isinstance(source.reference, str) and not source.reference.strip())
    ):
        return CitationValidationResult(
            source_id=source_id,
            status="error",
            message=f"Invalid source_id '{source_id}'; citation was not generated.",
            confidence=source.confidence if valid_confidence(source.confidence) else None,
        )

    if source.confidence < confidence_threshold:
        return CitationValidationResult(
            source_id=source_id,
            status="warning",
            message=f"Low-confidence source_id '{source_id}' should be reviewed before citation use.",
            confidence=source.confidence,
        )

    return CitationValidationResult(
        source_id=source_id,
        status="ok",
        message=f"Source_id '{source_id}' is available for citation.",
        confidence=source.confidence,
    )


def citation_state_from_validation(
    result: CitationValidationResult,
) -> dict[str, object]:
    """将引用校验结果转为稳定、可观察的状态字典。"""
    return {
        "source_id": result.source_id,
        "status": result.status,
        "message": result.message,
        "confidence": result.confidence,
    }


def citation_provenance_from_source(source: CitationSource | None) -> dict[str, object]:
    """Return a small, stable provenance record for audit reports.

    The record intentionally describes user-provided source metadata only. It does
    not perform network lookup, source retrieval, DOI resolution, or medical
    evidence grading, so existing citation behavior remains deterministic and
    local to the caller-supplied source map.
    """
    if source is None:
        return {
            "source_id": None,
            "source_type": None,
            "location": None,
            "authority": None,
            "verification_status": "source_not_available",
            "confidence": None,
            "valid": False,
        }
    return {
        "source_id": source.source_id,
        "source_type": source.source_type,
        "location": source.location,
        "authority": source.authority,
        "verification_status": source.verification_status,
        "confidence": source.confidence,
        "valid": source.valid,
    }


def format_authors(authors: list[str], max_authors: int = 6) -> str:
    """
    格式化作者列表

    Args:
        authors: 作者列表，每个元素为 "名 姓" 格式
        max_authors: 最大作者数量，超过则使用 "et al"

    Returns:
        格式化后的作者字符串
    """
    formatted = []
    for author in authors:
        parts = author.split()
        if len(parts) >= 2:
            last = parts[-1]
            initials = "".join(p[0].upper() for p in parts[:-1])
            formatted.append(f"{last} {initials}")
        else:
            formatted.append(author)

    if len(formatted) <= max_authors:
        return ", ".join(formatted)
    else:
        return ", ".join(formatted[:max_authors]) + ", et al"


def format_journal_base(article, include_doi: bool = False) -> str:
    """期刊文章共享格式化逻辑。

    Args:
        article: JournalArticle 对象，需有 authors, title, journal, year,
                 volume, issue, pages, doi 属性。
        include_doi: 是否在末尾附加 DOI（AMA 格式需要）。

    Returns:
        格式化后的引用字符串。
    """
    authors = format_authors(article.authors)
    citation = f"{authors}. {article.title}. {article.journal}. {article.year};{article.volume}"
    if article.issue:
        citation += f"({article.issue})"
    if article.pages:
        citation += f":{article.pages}"
    citation += "."
    if include_doi and article.doi:
        citation += f" doi:{article.doi}"
    return citation


def format_book_base(book) -> str:
    """书籍共享格式化逻辑。

    Args:
        book: Book 对象，需有 authors, title, publisher, year, edition 属性。

    Returns:
        格式化后的引用字符串。
    """
    authors = format_authors(book.authors)
    citation = f"{authors}. {book.title}."
    if book.edition:
        citation += f" {book.edition} ed."
    citation += f" {book.publisher}; {book.year}."
    return citation


class CitationFormatter:
    """Shared formatter skeleton with style differences declared as data."""

    include_doi = False

    def format_journal(self, article: JournalArticle) -> str:
        return format_journal_base(article, include_doi=self.include_doi)

    def format_book(self, book: Book) -> str:
        return format_book_base(book)
