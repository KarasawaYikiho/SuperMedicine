//! The Beta tag, ZIP name and archive contents are derived from the checked
//! out commit. Building and verifying never require a GitHub write token.
mod archive;
mod publish;
#[cfg(test)]
mod tests;

use crate::{Result, local, read, version};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    env,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    process::Command,
};

const OUT: &str = "release-artifacts";
const REPO: &str = "KarasawaYikiho/SuperMedicine";

struct Release {
    version: String,
    tag: String,
    title: String,
    archive: String,
    folder: String,
    sha: String,
    tagged: bool,
}
impl Release {
    fn names(number: &str, sha: String, tagged: bool) -> Self {
        let tag = format!("Beta{number}");
        Self {
            version: format!("{number}-beta.0"),
            title: format!("Beta {number}"),
            archive: format!("SuperMedicine.{tag}.zip"),
            folder: format!("SuperMedicine v{number}b0"),
            sha,
            tagged,
            tag,
        }
    }
    fn checksum(&self) -> String {
        format!("{}.sha256", self.archive)
    }
    fn init(root: &Path) -> Result<Self> {
        version::sync(root, None)?;
        let number = version::current(root)?;
        let sha = git_text(root, &["rev-parse", "--verify", "HEAD"])?;
        let expected = env::var("GITHUB_SHA").unwrap_or_else(|_| sha.clone());
        if !is_sha(&sha) || sha != expected {
            return Err("checked-out commit differs from the requested source".into());
        }
        let tagged = env::var("GITHUB_REF_TYPE").as_deref() == Ok("tag");
        let release = Self::names(&number, sha, tagged);
        if tagged {
            if env::var("GITHUB_REF_NAME")? != release.tag {
                return Err("tag does not match the current Beta version".into());
            }
            let reference = format!("refs/tags/{}^{{commit}}", release.tag);
            if git_text(root, &["rev-parse", "--verify", &reference])? != release.sha {
                return Err("tag and checked-out commit differ".into());
            }
        }
        if !git(root, &["status", "--porcelain=v1", "--untracked-files=no"])?.is_empty() {
            return Err("commit all tracked changes before checking distribution metadata".into());
        }
        Ok(release)
    }
    fn outputs(&self) -> Result<()> {
        if let Some(path) = env::var_os("GITHUB_OUTPUT") {
            let mut file = OpenOptions::new().append(true).open(path)?;
            for (key, value) in [
                ("release_label", &self.tag),
                ("release_title", &self.title),
                ("source_sha", &self.sha),
                ("archive_name", &self.archive),
                ("archive_root", &self.folder),
            ] {
                writeln!(file, "{key}={value}")?;
            }
        }
        println!(
            "[INFO]RELEASE_SOURCE_VERIFIED: {} {} ({})",
            self.tag,
            self.sha,
            if self.tagged { "tag" } else { "preview" }
        );
        Ok(())
    }
    fn previous<'a>(&self, tags: &'a str, published: &BTreeSet<String>) -> Option<&'a str> {
        let order = tag_order(&self.tag)?;
        tags.lines()
            .filter(|tag| published.contains(*tag))
            .filter_map(|tag| Some((tag_order(tag)?, tag)))
            .filter(|(n, _)| *n < order)
            .max()
            .map(|(_, tag)| tag)
    }

    fn notes(&self, root: &Path, published: &BTreeSet<String>) -> Result<String> {
        let section = section(&read(root, "CHANGELOG.md")?, &self.tag)?;
        let site = format!("https://github.com/{REPO}");
        let mut body = release_links(&section, &format!("{site}/blob/{}", self.tag))?;
        // A merged tag alone does not mean users received a release.
        let tags = git_text(root, &["tag", "--merged", "HEAD", "--list", "Beta*"])?;
        if let Some(tag) = self.previous(&tags, published) {
            body.push_str(&format!(
                "\n\n[完整变更 · {tag} → {}]({site}/compare/{tag}...{})",
                self.tag, self.tag
            ));
        }
        body.push('\n');
        Ok(body)
    }
}
fn release_links(section: &str, base: &str) -> Result<String> {
    // GitHub heading fragments retain Unicode letters, including Chinese.
    let link = Regex::new(r"\]\(([A-Za-z0-9_./-]+(?:#[\w-]+)?)\)")?;
    Ok(link
        .replace_all(section, format!("]({base}/$1)"))
        .into_owned())
}
fn section(text: &str, label: &str) -> Result<String> {
    let prefix = format!("## [{label}]");
    let mut found = false;
    let mut inside = false;
    let mut lines = Vec::new();
    for line in text.lines() {
        if line.starts_with("## ") {
            inside = line == prefix
                || line
                    .strip_prefix(&prefix)
                    .is_some_and(|s| s.starts_with(' '));
            if inside && found {
                return Err("duplicate release notes".into());
            }
            found |= inside;
        } else if inside {
            lines.push(line);
        }
    }
    let body = lines.join("\n");
    if body.trim().is_empty() {
        return Err(format!("missing changelog section for {label}").into());
    }
    Ok(body.trim().to_owned())
}
fn tag_order(tag: &str) -> Option<[u64; 3]> {
    let mut n = tag.strip_prefix("Beta")?.split('.');
    let mut triple = [0; 3];
    for part in &mut triple {
        let value = n.next()?;
        *part = value.parse().ok()?;
        if part.to_string() != value {
            return None;
        }
    }
    n.next().is_none().then_some(triple)
}
fn is_sha(sha: &str) -> bool {
    sha.len() == 40
        && sha
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut cmd = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd
        .current_dir(root)
        .args(args)
        .env_remove("GH_TOKEN")
        .output()?;
    if !output.status.success() {
        return Err("cannot read the release source from Git".into());
    }
    Ok(output.stdout)
}
fn git_text(root: &Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8(git(root, args)?)?.trim().to_owned())
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").expect("write to string");
    }
    out
}
fn hash(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}
fn hash_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut digest = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
    }
    Ok(hex(&digest.finalize()))
}
fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let [cmd] = args else {
        return Err("expected release validate|build|verify|notes|publish".into());
    };
    let release = Release::init(root)?;
    let out = local(root, OUT)?;
    match cmd.as_str() {
        "validate" => {
            release.notes(root, &BTreeSet::new())?;
            release.outputs()?;
        }
        "notes" => {
            write_new(
                &local(root, "release-notes.md")?,
                release.notes(root, &BTreeSet::new())?.as_bytes(),
            )?;
        }
        "build" => {
            fs::create_dir(&out)?;
            archive::build(root, &out, &release)?;
            archive::verify(root, &out, &release, true)?;
            release.outputs()?;
        }
        "verify" => {
            archive::verify(root, &out, &release, false)?;
            release.outputs()?;
        }
        "publish" => publish::run(root, &out, &release)?,
        _ => return Err("expected release validate|build|verify|notes|publish".into()),
    }
    Ok(())
}
