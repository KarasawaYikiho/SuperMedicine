//! An explicit inventory request is read-only. Selection pins the provider
//! revision and the exact model name, never an index from a previous listing.
use super::{Error, Result, print_data};
use supermedicine::research::{OllamaModels, Research, ResearchError};

#[derive(clap::Args)]
pub(super) struct Options {
    /// 已保存的本机 Ollama 提供商名。省略时仅读取 127.0.0.1:11434，不能选用
    provider: Option<String>,
    /// 重新核对本机列表，保存并选用该完整模型名
    #[arg(long, requires_all = ["provider", "revision", "confirm"])]
    select: Option<String>,
    /// 上次列表返回的 revision
    #[arg(long, requires = "select")]
    revision: Option<String>,
    /// 重复提供商名称，确认保存并选用
    #[arg(long, requires = "select")]
    confirm: Option<String>,
}

impl Options {
    fn selection(&self) -> Result<Option<(&str, &str)>> {
        match (&self.select, &self.revision, &self.confirm) {
            (None, None, None) => Ok(None),
            (Some(model), Some(revision), Some(confirm))
                if self.provider.as_ref() == Some(confirm)
                    && !revision.is_empty()
                    && !model.trim().is_empty() =>
            {
                Ok(Some((model, revision)))
            }
            _ => Err(Error::Invalid(
                "请指定模型全名和列表修订号，并在 --confirm 中重复提供商名称。",
            )),
        }
    }
}

fn validate(list: &OllamaModels, model: &str, revision: &str) -> Result<()> {
    if list.revision != revision {
        return Err(ResearchError::ModelChanged.into());
    }
    if !list.models.iter().any(|entry| entry.name == model) {
        return Err(Error::Invalid(
            "本机列表中没有该模型，请重新运行 llm models 核对完整名称。",
        ));
    }
    Ok(())
}

pub(super) async fn run(research: &Research, options: Options) -> Result<()> {
    let selection = options.selection()?;
    let Some(provider) = &options.provider else {
        let models = research.default_ollama_models().await?;
        return print_data(serde_json::json!({ "models": models }));
    };
    if let Some((model, revision)) = selection {
        let current = research.ollama_models(provider, revision).await?;
        validate(&current, model, revision)?;
        print_data(research.select_ollama_model(provider, model, revision)?)
    } else {
        let saved = research.ollama_provider(provider)?;
        print_data(research.ollama_models(provider, &saved.revision).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Command, Models, Parser};
    use supermedicine::research::OllamaModel;

    #[test]
    fn listing_and_selection_are_distinct_and_require_complete_confirmation() {
        let defaults = Cli::try_parse_from(["sm", "llm", "models"]).unwrap();
        assert!(matches!(
            defaults.command,
            Some(Command::Llm(Models::Installed(Options {
                provider: None,
                ..
            })))
        ));
        assert!(
            Cli::try_parse_from([
                "sm",
                "llm",
                "models",
                "--select",
                "local",
                "--revision",
                "v",
                "--confirm",
                "desk"
            ])
            .is_err()
        );
        let parse = |args: &[&str]| {
            let cli = Cli::try_parse_from(
                ["sm", "llm", "models", "desk"]
                    .into_iter()
                    .chain(args.iter().copied()),
            )
            .ok()?;
            let Some(Command::Llm(Models::Installed(options))) = cli.command else {
                return None;
            };
            Some(options)
        };
        assert!(parse(&[]).unwrap().selection().unwrap().is_none());
        for args in [
            &["--select", "local:1"][..],
            &["--select", "local:1", "--revision", "abc"],
            &["--select", "local:1", "--confirm", "desk"],
            &["--confirm", "desk"],
            &["--revision", "abc"],
        ] {
            assert!(parse(args).is_none());
        }
        let mut complete = parse(&[
            "--select",
            "local:1",
            "--revision",
            "abc",
            "--confirm",
            "desk",
        ])
        .unwrap();
        assert_eq!(complete.selection().unwrap(), Some(("local:1", "abc")));
        complete.confirm = Some("different".into());
        assert!(complete.selection().is_err());
    }

    #[test]
    fn selection_requires_the_exact_name_in_the_current_inventory() {
        let current = OllamaModels {
            revision: "latest".into(),
            models: vec![OllamaModel {
                name: "local:7b".into(),
                size: None,
            }],
        };
        assert!(validate(&current, "local:7b", "latest").is_ok());
        assert!(validate(&current, "local:7b", "prior").is_err());
        for model in ["local", "local:7B", "1", "local:cloud"] {
            assert!(validate(&current, model, "latest").is_err());
        }
    }
}
