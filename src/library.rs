//! Local, content-addressed research library. A transaction always owns both
//! the evidence and its index. No workspace slug or paper ID is a storage path.
mod bookmarks;
pub mod chat_archives;
mod collections;
mod import;
mod legacy;
pub(crate) mod note_sources;
mod reading;
mod retrieval;
mod storage;
pub(crate) use legacy::read_log_source;
#[cfg(test)]
mod tests;

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub use bookmarks::{Bookmark, BookmarkInput, Bookmarks, ReaderExcerpt};
pub use collections::CollectionInput;
pub use import::MAX_FILE_BYTES;
pub(crate) use import::MAX_PAGES;
pub(crate) use reading::{PageAction, ReaderPage, ReaderTarget};
pub(crate) use retrieval::verify_sources;
pub use retrieval::{Evidence, PaperMatches, SearchDiagnostics, SearchReport};
#[cfg(test)]
pub(crate) use tests::sample_pdf;

#[derive(Debug, Error)]
pub enum LibraryError {
    #[error("工作区标识须以小写字母或数字开头和结尾，中间可用连字符。")]
    InvalidWorkspace,
    #[error("该工作区不存在，请重新选择。")]
    WorkspaceNotFound,
    #[error("该标识已被使用，请更换工作区标识。")]
    WorkspaceExists,
    #[error("原工作区已变更，请重新打开后再试。")]
    StaleWorkspace,
    #[error("确认值与目标标识不一致，未执行删除。")]
    ConfirmationMismatch,
    #[error("找不到该文献。")]
    PaperNotFound,
    #[error("文献已被修改，请刷新后重新编辑。")]
    StalePaper,
    #[error("文献标识冲突，请核对 DOI 和 PMID。")]
    IdentityConflict,
    #[error("书签已移除，请刷新列表。")]
    BookmarkNotFound,
    #[error("每篇论文最多保存 128 个书签，请先移除不需要的书签。")]
    BookmarkLimit,
    #[error("请为证据集填写 1 至 80 个字的名称，并选择 1 至 20 个不重复的检索段落。")]
    InvalidCollection,
    #[error("此工作区已有同名证据集，请改用其他名称。")]
    CollectionExists,
    #[error("找不到此证据集，请刷新列表。")]
    CollectionMissing,
    #[error("证据集或原始文献已变化，请重新检索并保存。")]
    StaleCollection,
    #[error("请检查对话标题和已完成的问答，单份存档最多 128 轮、2 MiB。")]
    InvalidChatArchive,
    #[error("存档中可能含有凭据、内部内容或本机路径，请移除后再保存。")]
    PrivateChatArchive,
    #[error("当前工作区最多保存 128 份对话存档、合计 32 MiB，请先删除不再需要的存档。")]
    ChatArchiveLimit,
    #[error("该对话存档不存在，请刷新列表。")]
    ChatArchiveMissing,
    #[error("请检查笔记标题、内容和标签。")]
    InvalidNote,
    #[error("找不到该笔记，请刷新列表。")]
    NoteNotFound,
    #[error("笔记已被修改，请刷新后重新编辑。")]
    StaleNote,
    #[error("请检查实验记录的模板、标题和字段。")]
    InvalidRecord,
    #[error("实验记录不存在，请刷新列表。")]
    RecordNotFound,
    #[error("实验记录已修改，请重新打开后再试。")]
    StaleRecord,
    #[error("请检查活动记录的格式和长度。")]
    InvalidLog,
    #[error("请检查名称、文献字段和标识符。")]
    InvalidMetadata,
    #[error("仅接受 PDF、TXT、Markdown、TeX、BibTeX 和 RIS 文件。")]
    InvalidFormat,
    #[error("无法读取原文件，请确认文件可读且未使用链接。")]
    SourceUnavailable,
    #[error("文献为空或超过 64 MiB 限制。")]
    InvalidSize,
    #[error("上传已取消，未写入文献。")]
    ImportCancelled,
    #[error("此页不存在或未能提取文本。")]
    PageNotFound,
    #[error("选文与当前页不符，请重新选择原文。")]
    InvalidSelection,
    #[error("请输入检索词，结果数量须为 1 到 100。")]
    InvalidQuery,
    #[error("旧版工作区的目录、元数据或原文校验失败，未迁入任何数据。")]
    InvalidLegacy,
    #[error("文献库版本不兼容，请核对所选数据目录和程序版本。")]
    Incompatible,
    #[error("文献库数据校验失败，请先核对备份。")]
    Integrity,
    #[error("文献库暂时无法读写，请检查目录权限和磁盘空间，稍后重试。")]
    Storage,
}

impl LibraryError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidWorkspace => "invalid_workspace_id",
            Self::WorkspaceNotFound => "workspace_not_found",
            Self::WorkspaceExists => "workspace_exists",
            Self::StaleWorkspace => "workspace_changed",
            Self::ConfirmationMismatch => "confirmation_mismatch",
            Self::PaperNotFound => "paper_not_found",
            Self::StalePaper => "paper_changed",
            Self::IdentityConflict => "paper_identity_conflict",
            Self::BookmarkNotFound => "bookmark_not_found",
            Self::BookmarkLimit => "bookmark_limit",
            Self::InvalidCollection => "invalid_collection",
            Self::CollectionExists => "collection_exists",
            Self::CollectionMissing => "collection_not_found",
            Self::StaleCollection => "collection_changed",
            Self::InvalidChatArchive => "invalid_chat_archive",
            Self::PrivateChatArchive => "private_chat_archive",
            Self::ChatArchiveLimit => "chat_archive_limit",
            Self::ChatArchiveMissing => "chat_archive_not_found",
            Self::InvalidNote => "invalid_note",
            Self::NoteNotFound => "note_not_found",
            Self::StaleNote => "note_changed",
            Self::InvalidRecord => "invalid_record",
            Self::RecordNotFound => "record_not_found",
            Self::StaleRecord => "record_changed",
            Self::InvalidLog => "invalid_log",
            Self::InvalidMetadata => "invalid_metadata",
            Self::InvalidFormat => "unsupported_paper_format",
            Self::SourceUnavailable => "paper_source_unavailable",
            Self::InvalidSize => "invalid_paper_size",
            Self::ImportCancelled => "import_cancelled",
            Self::PageNotFound => "page_not_found",
            Self::InvalidSelection => "invalid_selection",
            Self::InvalidQuery => "invalid_query",
            Self::InvalidLegacy => "invalid_legacy_workspace",
            Self::Incompatible => "library_incompatible",
            Self::Integrity => "library_integrity",
            Self::Storage => "library_unavailable",
        }
    }
}

impl From<rusqlite::Error> for LibraryError {
    fn from(_: rusqlite::Error) -> Self {
        // SQL diagnostics can carry paths, local data and table names.
        Self::Storage
    }
}

type Result<T> = std::result::Result<T, LibraryError>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Workspace {
    pub id: String,
    pub instance_id: String,
    pub display_name: String,
    pub created_at: String,
    pub paper_count: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Paper {
    pub id: String,
    pub title: String,
    pub format: String,
    pub imported_at: String,
    pub updated_at: String,
    pub pages: u32,
    pub status: String,
    pub authors: Vec<String>,
    pub doi: Option<String>,
    pub pmid: Option<String>,
    pub notes: String,
    pub tags: Vec<String>,
}

/// Missing fields are unchanged. An empty string clears a DOI or PMID.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Metadata {
    pub title: Option<String>,
    pub authors: Option<Vec<String>>,
    pub doi: Option<String>,
    pub pmid: Option<String>,
    pub notes: Option<String>,
    pub tags: Option<Vec<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImportResult {
    pub paper: Paper,
    pub duplicate: bool,
    pub warnings: Vec<String>,
}

#[derive(Clone)]
pub struct Library {
    connection: Arc<Mutex<Connection>>,
    binding: Option<(String, String)>,
}

const WORKSPACES: &str = "SELECT id,instance_id,display_name,created_at,
    (SELECT count(*) FROM papers p WHERE p.workspace=w.id) FROM workspaces w";

fn workspace_row(row: &Row<'_>) -> rusqlite::Result<Workspace> {
    Ok(Workspace {
        id: row.get(0)?,
        instance_id: row.get(1)?,
        display_name: row.get(2)?,
        created_at: row.get(3)?,
        paper_count: row.get(4)?,
    })
}

fn validate_workspace(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 128
        || id.starts_with('-')
        || id.ends_with('-')
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(LibraryError::InvalidWorkspace);
    }
    Ok(())
}

fn get_workspace(db: &Connection, id: &str) -> Result<Workspace> {
    db.query_row(&format!("{WORKSPACES} WHERE id=?1"), [id], workspace_row)
        .optional()?
        .ok_or(LibraryError::WorkspaceNotFound)
}

fn insert_workspace(db: &Connection, id: &str, name: Option<&str>) -> Result<Workspace> {
    validate_workspace(id)?;
    let name = name.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(id);
    if name.chars().count() > 256 || name.chars().any(char::is_control) {
        return Err(LibraryError::InvalidMetadata);
    }
    if db.execute(
        "INSERT INTO workspaces(id,instance_id,display_name) VALUES (?1,?2,?3)
         ON CONFLICT(id) DO NOTHING",
        params![id, Uuid::new_v4().to_string(), name],
    )? != 1
    {
        return Err(LibraryError::WorkspaceExists);
    }
    get_workspace(db, id)
}

impl Library {
    /// Lightweight schema and connection check. Individual page and archive
    /// digests are verified on read, not during this readiness probe.
    pub fn health(&self) -> Result<()> {
        self.transaction(
            self.binding.as_ref().map(|(id, _)| id.as_str()),
            false,
            |db| storage::health(db),
        )
    }

    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        Ok(Self {
            connection: Arc::new(Mutex::new(storage::open(root.as_ref())?)),
            binding: None,
        })
    }

    /// Bind an operation to the instance observed at selection time. The
    /// comparison happens *inside* every transaction, including post-parse
    /// writes. Deleting and recreating the same slug never inherits a session.
    pub fn for_workspace(&self, ws: &str, instance_id: &str) -> Self {
        Self {
            connection: Arc::clone(&self.connection),
            binding: match &self.binding {
                Some((bound, token)) if bound != ws || token != instance_id => {
                    // A scoped handle cannot be rebound to another instance.
                    Some((String::new(), String::new()))
                }
                _ => Some((ws.into(), instance_id.into())),
            },
        }
    }

    pub(crate) fn transaction<T>(
        &self,
        ws: Option<&str>,
        write: bool,
        action: impl FnOnce(&Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        let mut connection = self.connection.lock().map_err(|_| LibraryError::Storage)?;
        self.transaction_on(&mut connection, ws, write, action)
    }

    fn transaction_on<T>(
        &self,
        connection: &mut Connection,
        ws: Option<&str>,
        write: bool,
        action: impl FnOnce(&Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        let behavior = if write {
            TransactionBehavior::Immediate
        } else {
            TransactionBehavior::Deferred
        };
        let tx = connection.transaction_with_behavior(behavior)?;
        if let Some(id) = ws {
            validate_workspace(id)?;
            let found: Option<String> = tx
                .query_row(
                    "SELECT instance_id FROM workspaces WHERE id=?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some((expected, instance)) = &self.binding {
                if id != expected || found.as_ref() != Some(instance) {
                    return Err(LibraryError::StaleWorkspace);
                }
            } else if found.is_none() {
                return Err(LibraryError::WorkspaceNotFound);
            }
        } else if self.binding.is_some() {
            return Err(LibraryError::StaleWorkspace);
        }
        let value = action(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    pub fn workspaces(&self) -> Result<Vec<Workspace>> {
        if let Some((ws, _)) = &self.binding {
            return Ok(vec![self.workspace(ws)?]);
        }
        self.transaction(None, false, |db| {
            let mut statement = db.prepare(&format!("{WORKSPACES} ORDER BY id"))?;
            let rows = statement.query_map([], workspace_row)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn workspace(&self, id: &str) -> Result<Workspace> {
        self.transaction(Some(id), false, |db| get_workspace(db, id))
    }

    pub fn create_workspace(&self, id: &str, name: Option<&str>) -> Result<Workspace> {
        self.transaction(None, true, |db| insert_workspace(db, id, name))
    }

    pub fn delete_workspace(&self, id: &str, confirm: &str) -> Result<()> {
        if confirm != id {
            return Err(LibraryError::ConfirmationMismatch);
        }
        self.transaction(Some(id), true, |db| {
            db.execute("DELETE FROM workspaces WHERE id=?1", [id])?;
            Ok(())
        })
    }
}
