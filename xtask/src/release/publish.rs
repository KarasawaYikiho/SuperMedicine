//! A write-capable client is compiled only for the dedicated publish job.
//! Never edit or remove a pre-existing draft or public release.
use super::Release;
use crate::Result;
use std::path::Path;

#[cfg(not(feature = "publish"))]
pub(super) fn run(_: &Path, _: &Path, _: &Release) -> Result<()> {
    Err("publishing requires the dedicated tag workflow".into())
}
#[cfg(feature = "publish")]
pub(super) use github::run;

#[cfg(any(feature = "publish", test))]
mod checks {
    use super::*;
    use serde_json::Value;
    use std::collections::{BTreeMap, BTreeSet};

    #[derive(Default)]
    pub(super) struct Catalog {
        pub(super) existing: Option<Value>,
        pub(super) published: BTreeSet<String>,
    }
    impl Catalog {
        pub(super) fn include(&mut self, item: &Value, release: &Release) -> Result<()> {
            let tag = item["tag_name"].as_str().ok_or("invalid catalog entry")?;
            if tag == release.tag {
                if self.existing.is_some() {
                    return Err("multiple GitHub releases reference the requested tag".into());
                }
                self.existing = Some(item.clone());
            } else if item["draft"] == false
                && item["prerelease"] == false
                && item["published_at"].is_string()
            {
                self.published.insert(tag.to_owned());
            }
            Ok(())
        }
    }
    pub(super) fn release_id(value: &Value) -> Result<u64> {
        value["id"]
            .as_u64()
            .filter(|&id| id > 0)
            .ok_or_else(|| "GitHub release ID missing".into())
    }
    pub(super) fn validate(
        data: &Value,
        release: &Release,
        id: u64,
        draft: bool,
        expected: &BTreeMap<String, String>,
    ) -> Result<()> {
        let target = data["target_commitish"].as_str().ok_or("missing target")?;
        if release_id(data)? != id
            || data["tag_name"] != release.tag
            || data["name"] != release.title
            || data["draft"] != draft
            || data["prerelease"] != false
            || (super::super::is_sha(&target.to_ascii_lowercase()) && target != release.sha)
        {
            return Err("release identity or state mismatch".into());
        }
        let assets = data["assets"].as_array().ok_or("missing assets")?;
        let mut remaining = expected.clone();
        for asset in assets {
            let name = asset["name"].as_str().ok_or("unnamed asset")?;
            let digest = remaining
                .remove(name)
                .ok_or("unexpected or duplicate asset")?;
            if asset["state"] != "uploaded" || asset["digest"] != digest {
                return Err("uploaded content digest mismatch".into());
            }
        }
        if !remaining.is_empty() {
            return Err("release asset missing".into());
        }
        Ok(())
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        use serde_json::json;
        #[test]
        fn comparisons_use_only_earlier_published_releases_in_this_history() {
            let r = Release::names("0.7.0", "f".repeat(40), true);
            let mut catalog = Catalog::default();
            for tag in ["Beta0.5.9", "Beta0.5.10", "Beta0.6.2", "Beta0.8.0"] {
                catalog
                    .include(
                        &json!({"tag_name":tag,"draft":false,"prerelease":false,
                    "published_at":"2026-01-01T00:00:00Z"}),
                        &r,
                    )
                    .unwrap();
            }
            for tag in ["Beta0.6.0", "Beta0.7.0"] {
                catalog
                    .include(&json!({"tag_name":tag,"draft":true,"prerelease":false}), &r)
                    .unwrap();
            }
            catalog
                .include(
                    &json!({"tag_name":"Beta0.6.3","draft":false,"prerelease":true,
                "published_at":"2026-01-01T00:00:00Z"}),
                    &r,
                )
                .unwrap();
            let merged =
                "Beta0.5.9\nBeta0.5.10\nBeta0.6.0\nBeta0.6.1\nBeta0.6.3\nBeta0.7.0\nBeta0.8.0";
            assert_eq!(r.previous(merged, &catalog.published), Some("Beta0.5.10"));
            assert_eq!(r.previous(merged, &BTreeSet::new()), None);
            assert_eq!(catalog.existing.as_ref().unwrap()["draft"], true);
            let duplicate = json!({"tag_name":"Beta0.7.0","draft":false,"prerelease":false});
            assert!(catalog.include(&duplicate, &r).is_err());
        }
        #[test]
        fn only_matching_releases_with_exact_assets_can_advance() {
            let r = Release::names("0.6.3", "f".repeat(40), true);
            let mut data = json!({"id":7,"name":r.title,"target_commitish":r.sha,"tag_name":r.tag,
                "draft":true,"prerelease":false,"assets":[{"name":"sample","digest":"sha256:123","state":"uploaded"}]});
            let assets = BTreeMap::from([("sample".into(), "sha256:123".into())]);
            validate(&data, &r, 7, true, &assets).unwrap();
            assert!(validate(&data, &r, 7, false, &assets).is_err());
            assert!(validate(&data, &r, 8, true, &assets).is_err());
            assert!(validate(&data, &r, 7, true, &BTreeMap::new()).is_err());
            data["assets"][0]["digest"] = json!("sha256:456");
            assert!(validate(&data, &r, 7, true, &assets).is_err());
            data["assets"] = json!([]);
            assert!(validate(&data, &r, 7, true, &assets).is_err());
            data["target_commitish"] = json!("a".repeat(40));
            assert!(validate(&data, &r, 7, true, &BTreeMap::new()).is_err());
        }
    }
}
#[cfg(feature = "publish")]
mod github {
    use super::{
        checks::{Catalog, release_id, validate},
        *,
    };
    use crate::release::{REPO, archive, git_text, hash_file};
    use reqwest::{
        blocking::{Client, RequestBuilder},
        redirect::Policy,
    };
    use serde_json::{Value, json};
    use std::{collections::BTreeMap, env, fs::File, time::Duration};

    struct Api {
        client: Client,
        token: String,
    }
    impl Api {
        fn url(path: &str) -> String {
            format!("https://api.github.com/repos/{REPO}/{path}")
        }
        fn send(&self, builder: RequestBuilder) -> Result<Value> {
            Ok(builder
                .bearer_auth(&self.token)
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .send()?
                .error_for_status()?
                .json()?)
        }
        fn get(&self, path: &str) -> Result<Value> {
            self.send(self.client.get(Self::url(path)))
        }
        fn check_tag(&self, root: &Path, release: &Release) -> Result<()> {
            let name = &release.tag;
            let reference = format!("refs/tags/{name}");
            let object = git_text(root, &["rev-parse", "--verify", &reference])?;
            let remote = self.get(&format!("git/ref/tags/{name}"))?;
            if remote["ref"] != reference || remote["object"]["sha"] != object {
                return Err("remote tag moved or disappeared".into());
            }
            Ok(())
        }
        fn catalog(&self, release: &Release) -> Result<Catalog> {
            let mut catalog = Catalog::default();
            for page in 1..=1000 {
                let list = self.get(&format!("releases?per_page=100&page={page}"))?;
                let entries = list.as_array().ok_or("unexpected release catalog")?;
                for item in entries {
                    catalog.include(item, release)?;
                }
                if entries.len() < 100 {
                    return Ok(catalog);
                }
            }
            Err("incomplete release catalog".into())
        }
    }

    pub(crate) fn run(root: &Path, out: &Path, release: &Release) -> Result<()> {
        if !release.tagged
            || env::var("GITHUB_REPOSITORY")? != REPO
            || env::var("GITHUB_EVENT_NAME")? != "push"
            || env::var("GITHUB_ACTIONS")? != "true"
            || env::var("PUBLISH_APPROVED_TAG")? != release.tag
        {
            return Err("expected a newly created release tag in the upstream repository".into());
        }
        let event: Value = serde_json::from_slice(&std::fs::read(
            env::var_os("GITHUB_EVENT_PATH").ok_or("missing event")?,
        )?)?;
        if event["created"] != true
            || event["deleted"] != false
            || event["forced"] != false
            || event["ref"] != format!("refs/tags/{}", release.tag)
        {
            return Err("expected a non-forced tag creation".into());
        }
        archive::verify(root, out, release, false)?;
        let names = [
            release.archive.clone(),
            release.checksum(),
            "verification.json".into(),
        ];
        let mut digests = BTreeMap::new();
        for name in &names {
            digests.insert(
                name.clone(),
                format!("sha256:{}", hash_file(&out.join(name))?),
            );
        }
        let api = Api {
            client: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .user_agent("SuperMedicine release automation")
                .timeout(Duration::from_secs(300))
                .build()?,
            token: env::var("GH_TOKEN")?,
        };
        api.check_tag(root, release)?;
        let catalog = api.catalog(release)?;
        if let Some(existing) = catalog.existing {
            validate(&existing, release, release_id(&existing)?, false, &digests)?;
            api.check_tag(root, release)?;
            println!("[INFO]RELEASE_ALREADY_VERIFIED: {}", release.tag);
            return Ok(());
        }
        let body = release.notes(root, &catalog.published)?;
        api.check_tag(root, release)?;
        let draft = api.send(api.client.post(Api::url("releases")).json(&json!({
            "tag_name":release.tag,"name":release.title,"target_commitish":release.sha,
            "draft":true,"prerelease":false,"body":body
        })))?;
        let id = release_id(&draft)?;
        validate(&draft, release, id, true, &BTreeMap::new())?;
        let endpoint = format!("releases/{id}");
        let uploads = format!("https://uploads.github.com/repos/{REPO}/{endpoint}/assets");
        for name in &names {
            let mut target = reqwest::Url::parse(&uploads)?;
            target.query_pairs_mut().append_pair("name", name);
            api.send(
                api.client
                    .post(target)
                    .header("Content-Type", "application/octet-stream")
                    .body(File::open(out.join(name))?),
            )?;
        }
        validate(&api.get(&endpoint)?, release, id, true, &digests)?;
        api.check_tag(root, release)?;
        api.send(
            api.client
                .patch(Api::url(&endpoint))
                .json(&json!({"draft":false})),
        )?;
        validate(&api.get(&endpoint)?, release, id, false, &digests)?;
        api.check_tag(root, release)?;
        println!("[INFO]RELEASE_PUBLISHED: {}", release.tag);
        Ok(())
    }
}
