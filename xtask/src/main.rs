//! Workspace checks and metadata maintenance, including optional online fixtures.
mod browser;
mod diagnostic;
mod docs;
mod features;
mod notices;
mod plot_check;
mod release;
mod repository;
mod version;

use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
};
use tempfile::NamedTempFile;

pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const USAGE: &str = "cargo run --locked -p supermedicine-xtask -- <verify | version [X.Y.Z] | notices [--check] | plot-check | browser [--bin PATH] [--chrome PATH] [--scenario diagnostics|access|notes] | release validate|build|verify|notes|publish>";

fn main() -> ExitCode {
    match env::current_dir()
        .map_err(Into::into)
        .and_then(|root| dispatch(&root, &env::args().skip(1).collect::<Vec<_>>()))
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            diagnostic::error("XTASK_FAILED", err);
            ExitCode::FAILURE
        }
    }
}

fn dispatch(root: &Path, args: &[String]) -> Result<()> {
    match args {
        [cmd] if cmd == "--help" || cmd == "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        [cmd] if cmd == "verify" => {
            let files = repository::files(root)?;
            let checks = [
                version::sync(root, None),
                repository::check(root, &files),
                docs::check(root, &files),
                features::check(root, &files),
            ];
            let errors: Vec<_> = checks
                .into_iter()
                .filter_map(|r| r.err().map(|e| e.to_string()))
                .collect();
            if errors.is_empty() {
                Ok(())
            } else {
                Err(errors.join("\n").into())
            }
        }
        [cmd] if cmd == "version" => version::sync(root, None),
        [cmd] if cmd == "plot-check" => plot_check::run(root),
        [cmd, rest @ ..] if cmd == "browser" => browser::run(root, rest),
        [cmd, rest @ ..] if cmd == "release" => release::run(root, rest),
        [cmd, number] if cmd == "version" => version::sync(root, Some(number)),
        [cmd] if cmd == "notices" => notices::run(root, false),
        [cmd, flag] if cmd == "notices" && flag == "--check" => notices::run(root, true),
        _ => Err(USAGE.into()),
    }
}

/// Refuse to write through links, including parent junctions.
fn local(root: &Path, relative: &str) -> Result<PathBuf> {
    let mut path = root.to_owned();
    for part in relative.split('/') {
        if part.is_empty() || matches!(part, "." | "..") || part.contains(['\\', ':']) {
            return Err(format!("invalid repository path: {relative}").into());
        }
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                let linked = metadata.file_type().is_symlink();
                #[cfg(windows)]
                let linked = linked || {
                    use std::os::windows::fs::MetadataExt;
                    metadata.file_attributes() & 0x400 != 0
                };
                if linked {
                    return Err(format!("linked repository path: {relative}").into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(format!("{relative}: {e}").into()),
        }
    }
    Ok(path)
}

fn read(root: &Path, relative: &str) -> Result<String> {
    fs::read_to_string(local(root, relative)?).map_err(|e| format!("{relative}: {e}").into())
}

fn stage(path: &Path, contents: &str) -> Result<NamedTempFile> {
    let mut temp = NamedTempFile::new_in(path.parent().ok_or("invalid file location")?)?;
    temp.write_all(contents.as_bytes())?;
    temp.as_file().sync_all()?;
    if path.is_file() {
        temp.as_file()
            .set_permissions(path.metadata()?.permissions())?;
    }
    Ok(temp)
}
