//! No model or network activity. Export is JSON on stdout, never a server path.
use super::{Error, Library, Result, Subcommand, parse, print_data, select};
use supermedicine::library::{CollectionInput, LibraryError};

#[derive(Subcommand)]
pub(super) enum Commands {
    /// 列出名称、文献篇数、段落数与已知失效原因
    List,
    /// 提供名称及检索词，或从标准输入接收含 key 和 data 的检索结果
    #[command(visible_alias = "create")]
    Store {
        /// 证据集名称
        #[arg(requires = "query")]
        key: Option<String>,
        /// 用于查找文献片段的检索词
        #[arg(long, requires = "key")]
        query: Option<String>,
        /// 最多保留的片段数，范围 1–20
        #[arg(long, requires = "query", value_parser = clap::value_parser!(u8).range(1..=20))]
        limit: Option<u8>,
    },
    /// 重新校验后显示对应段落，缺失时返回 found=false
    #[command(visible_alias = "show")]
    Retrieve {
        /// 证据集名称
        key: String,
    },
    /// 将经过校验的原文片段、页码、偏移和摘要输出为 JSON
    Export {
        /// 证据集名称
        key: String,
    },
    /// 使用 list 给出的集合 id 确认删除，保留来源文献
    Delete {
        /// 证据集名称
        key: String,
        /// 由 collection list 返回的证据集 ID
        #[arg(long)]
        confirm: String,
    },
}

pub(super) fn execute(library: &Library, ws: Option<&str>, cmd: Commands) -> Result<()> {
    let (library, ws) = select(library, ws)?;
    let result = match cmd {
        Commands::List => library.collections(&ws)?,
        Commands::Store { key, query, limit } => {
            let input = match (key, query) {
                (Some(key), Some(query)) => CollectionInput {
                    key,
                    data: library.search(&ws, &query, usize::from(limit.unwrap_or(10)))?,
                },
                (None, None) => parse()?,
                _ => return Err(Error::Invalid("请同时指定证据集名称和 --query。")),
            };
            library.store_collection(&ws, &input)?
        }
        Commands::Retrieve { key } => library.retrieve_collection(&ws, &key, None)?,
        Commands::Export { key } => {
            let result = library.retrieve_collection(&ws, &key, None)?;
            if result["found"] != true {
                return Err(LibraryError::CollectionMissing.into());
            }
            result
        }
        Commands::Delete { key, confirm } => {
            library.delete_collection(&ws, &key, &confirm)?;
            serde_json::json!({"deleted":true,"key":key})
        }
    };
    print_data(result)
}
