//! Local CLI aggregation. The Web catalog stays Rust-only and path-free.
use super::{Error, Library, PathBuf, Result, Value, json, native};
use clap::{Args, ValueEnum};
use supermedicine::external;

#[derive(Clone, Copy, ValueEnum, Eq, PartialEq)]
enum Language {
    Rust,
    Python,
    R,
}

impl Language {
    fn name(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Python => "python",
            Self::R => "r",
        }
    }
}

#[derive(Args)]
pub(super) struct Scan {
    /// 选择本机目录，只核对 tool.yaml 和同目录 runner.py 或 runner.R，最多向下四层
    #[arg(long, visible_alias = "directory")]
    folder: Option<PathBuf>,
    /// 查找 Python 或 R 工具时须同时指定 --folder
    #[arg(long, value_enum, ignore_case = true)]
    language: Option<Language>,
}

impl Scan {
    pub(super) fn scan(self) -> Result<Value> {
        if self.language == Some(Language::Rust)
            || (self.folder.is_none() && self.language.is_none())
        {
            return native::scan(None);
        }
        let folder = self
            .folder
            .ok_or(Error::Invalid("请用 --folder 选择包含工具清单的本机目录。"))?;
        let mut result = external::discover(&folder, self.language.map(Language::name))?;
        if self.language.is_none() {
            result["rust"] = native::scan(None)?["rust"].take();
        }
        Ok(result)
    }
}

#[derive(Args)]
pub(super) struct List {
    /// 同时列出 Rust、Python 和 R 工具
    #[arg(long, conflicts_with = "language")]
    all: bool,
    /// 只列出指定语言的工具
    #[arg(long, value_enum, ignore_case = true)]
    language: Option<Language>,
}

impl List {
    pub(super) fn list(self, lib: &Library, ws: &str) -> Result<Value> {
        let mut groups = if self.all || self.language.is_none_or(|l| l == Language::Rust) {
            native::list(lib, ws, None)?
        } else {
            json!({})
        };
        if self.all || self.language.is_some_and(|l| l != Language::Rust) {
            let mut external = external::list(lib, ws)?;
            for lang in [Language::Python, Language::R] {
                if self.all || self.language == Some(lang) {
                    groups[lang.name()] = json!([]);
                }
            }
            for row in external["tools"].as_array_mut().ok_or(Error::Internal)? {
                let name = row["language"].as_str().ok_or(Error::Internal)?;
                if let Some(group) = groups.get_mut(name) {
                    group
                        .as_array_mut()
                        .ok_or(Error::Internal)?
                        .push(row.take());
                }
            }
        }
        Ok(groups)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Cli, Command, Tools};
    use super::*;
    use clap::Parser;

    fn command(args: &[&str]) -> Tools {
        let cli =
            Cli::try_parse_from(["sm", "tool"].into_iter().chain(args.iter().copied())).unwrap();
        let Some(Command::Tool(cmd)) = cli.command else {
            panic!()
        };
        cmd
    }

    #[test]
    fn native_configuration_requires_both_switches_and_a_revision() {
        let base = ["sm", "tool", "configure", "stats.descriptive"];
        let args = [
            "--expected-revision",
            "rev",
            "--enabled",
            "true",
            "--preview-only",
            "false",
        ];
        assert!(Cli::try_parse_from(base.into_iter().chain(args)).is_ok());
        for i in [0, 2, 4] {
            let mut missing = args.to_vec();
            missing.drain(i..i + 2);
            assert!(Cli::try_parse_from(base.into_iter().chain(missing)).is_err());
        }
        assert!(Cli::try_parse_from(["sm", "tool", "history", "--limit", "513"]).is_err());
        assert!(matches!(command(&["state"]), Tools::State { id: None }));
    }

    #[test]
    fn scans_keep_the_native_default_and_only_search_a_selected_folder() {
        let run = |args: &[&str]| {
            let Tools::Scan(opts) = command(args) else {
                panic!()
            };
            opts.scan()
        };
        let native = native::scan(None).unwrap();
        assert_eq!(run(&["scan"]).unwrap(), native);
        assert_eq!(run(&["scan", "--language", "rust"]).unwrap(), native);
        assert!(run(&["scan", "--language", "python"]).is_err());
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/external-tools");
        let all = run(&["scan", "--folder", root]).unwrap();
        assert_eq!(all["rust"], native["rust"]);
        for lang in ["python", "r"] {
            let selected = run(&["scan", "--directory", root, "--language", lang]).unwrap();
            assert_eq!(selected[lang], all[lang]);
            assert!(selected.get("rust").is_none());
        }
        assert!(Cli::try_parse_from(["sm", "tool", "scan", "--language", "shell"]).is_err());
        assert!(Cli::try_parse_from(["sm", "tool", "list", "--language", "r", "--all"]).is_err());
        assert!(Cli::try_parse_from(["sm", "external", "list", "--language", "R"]).is_ok());
        assert!(Cli::try_parse_from(["sm", "external", "list", "--language", "rust"]).is_err());
    }

    #[test]
    fn merged_workspace_lists_leave_native_defaults_and_other_projects_intact() {
        let temp = tempfile::tempdir().unwrap();
        let lib = Library::open(temp.path()).unwrap();
        let ws = lib.create_workspace("one", None).unwrap();
        let other = lib.create_workspace("two", None).unwrap();
        let scoped = lib.for_workspace(&ws.id, &ws.instance_id);
        native::enable(&scoped, &ws.id, &["stats.descriptive".into()]).unwrap();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("external-tools");
        for dir in ["heatmap", "r_template"] {
            let path = root.join(dir);
            let info = external::inspect(&path).unwrap();
            external::import(&scoped, &ws.id, &path, info["digest"].as_str().unwrap()).unwrap();
        }
        let run = |args: &[&str]| {
            let Tools::List(opts) = command(args) else {
                panic!()
            };
            opts.list(&scoped, &ws.id)
        };
        let native = native::list(&scoped, &ws.id, None).unwrap();
        assert_eq!(run(&["list"]).unwrap(), native);
        assert_eq!(run(&["list", "--language", "rust"]).unwrap(), native);
        let all = run(&["list", "--all"]).unwrap();
        assert_eq!(all["rust"], native["rust"]);
        for (lang, id) in [("python", "heatmap"), ("r", "r-template")] {
            let filtered = run(&["list", "--language", lang]).unwrap();
            assert_eq!(filtered.as_object().unwrap().len(), 1);
            assert_eq!(filtered[lang], all[lang]);
            assert_eq!(filtered[lang][0]["id"], id);
        }
        let Tools::List(opts) = command(&["list", "--all"]) else {
            panic!()
        };
        assert_eq!(
            opts.list(&lib, &other.id).unwrap(),
            json!({"rust":[],"python":[],"r":[]})
        );
        lib.delete_workspace(&ws.id, &ws.id).unwrap();
        lib.create_workspace(&ws.id, None).unwrap();
        assert!(run(&["list", "--language", "r"]).is_err());
    }
}
