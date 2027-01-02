//! Access exactly one workspace. The archive is independent of live sessions.
use super::{Library, Result, Subcommand, output, print_data, save_export, select};
use std::{io::Write, path::PathBuf};

#[derive(Subcommand)]
pub(super) enum Commands {
    /// 按保存时间倒序列出，每次最多 20 份
    List {
        /// 匹配标题、问题或回答
        #[arg(long, default_value = "")]
        query: String,
        /// 跳过指定数量的匹配项
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    /// 读取指定存档的 JSON
    Show {
        /// 对话存档 ID
        id: String,
    },
    /// 输出 Markdown，或写入新的文件
    Export {
        /// 对话存档 ID
        id: String,
        /// 要写入的新文件路径，省略时输出到标准输出
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// 删除一份存档，--confirm 需与 ID 一致
    Delete {
        /// 对话存档 ID
        id: String,
        /// 重复存档 ID 以确认删除
        #[arg(long)]
        confirm: String,
    },
}

pub(super) fn execute(library: &Library, ws: Option<&str>, cmd: Commands) -> Result<()> {
    let (library, ws) = select(library, ws)?;
    match cmd {
        Commands::List { query, offset } => print_data(library.chat_archives(&ws, &query, offset)?),
        Commands::Show { id } => print_data(library.chat_archive(&ws, &id)?),
        Commands::Export { id, output } => {
            let md = library.chat_archive(&ws, &id)?.markdown();
            if let Some(file) = output {
                save_export(&file, md.as_bytes())?;
                print_data(serde_json::json!({"exported":true,"id":id}))
            } else {
                output::stdout()
                    .write_all(md.as_bytes())
                    .map_err(|_| super::Error::Internal)
            }
        }
        Commands::Delete { id, confirm } => {
            library.delete_chat_archive(&ws, &id, &confirm)?;
            print_data(serde_json::json!({"deleted":true,"id":id}))
        }
    }
}
