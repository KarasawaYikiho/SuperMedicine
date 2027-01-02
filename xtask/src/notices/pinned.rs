//! Workspace licenses absent from the crates.io member archives.
//! Each text comes from the revision recorded in .cargo_vcs_info.json.
use super::{BTreeSet, Result, normalized, sha};

type Notice = (&'static str, &'static str);

const WASM_LICENSES: &[Notice] = &[
    (
        include_str!("../../notices/wasm-tools-LICENSE-APACHE.txt"),
        "a60eea817514531668d7e00765731449fe14d059d3249e0bc93b36de45f759f2",
    ),
    (
        include_str!("../../notices/wasm-tools-LICENSE-MIT.txt"),
        "23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3",
    ),
    (
        include_str!("../../notices/wasm-tools-LICENSE-Apache-2.0_WITH_LLVM-exception.txt"),
        "268872b9816f90fd8e85db5a28d33f8150ebb8dd016653fb39ef1f94f2686bc5",
    ),
];
const MATH_LICENSES: &[Notice] = &[(
    include_str!("../../notices/math-core-LICENSE.txt"),
    "4522db391501c9fde3553b377a9cec8bdd05eb80dd0bb3df51d9e44c3e4c8f2f",
)];
const ALLOC_LICENSES: &[Notice] = &[(
    include_str!("../../notices/alloc-stdlib-LICENSE.txt"),
    "c0c56f26d9c051cac4d200c34c84e7ae9aaa853e01a982a1df08b09931e518ae",
)];
const WASM_TERMS: &str = "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT";

pub(super) fn include(
    files: &mut BTreeSet<String>,
    name: &str,
    version: &str,
    license: &str,
) -> Result<()> {
    let (expected_version, terms, notices) = match name {
        "wasmparser" | "wasm-encoder" => ("0.245.1", WASM_TERMS, WASM_LICENSES),
        "math-core" | "math-core-renderer-internal" => ("0.9.1", "MIT", MATH_LICENSES),
        "alloc-stdlib" => ("0.2.4", "BSD-3-Clause", ALLOC_LICENSES),
        _ => return Ok(()),
    };
    if version != expected_version || license != terms {
        return Err(format!("review upstream licenses for {name} {version}").into());
    }
    for &(text, digest) in notices {
        if sha(text.as_bytes()) != digest {
            return Err(format!("unexpected notice digest for {name}").into());
        }
        files.insert(normalized(text)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_licenses_are_pinned_to_reviewed_members_and_terms() {
        for (name, version, terms, count) in [
            ("wasmparser", "0.245.1", WASM_TERMS, 3),
            ("wasm-encoder", "0.245.1", WASM_TERMS, 3),
            ("math-core", "0.9.1", "MIT", 1),
            ("math-core-renderer-internal", "0.9.1", "MIT", 1),
            ("alloc-stdlib", "0.2.4", "BSD-3-Clause", 1),
        ] {
            let mut files = BTreeSet::new();
            assert!(include(&mut files, name, "9.9.9", terms).is_err());
            assert!(include(&mut files, name, version, "unknown").is_err());
            assert!(files.is_empty());
            include(&mut files, name, version, terms).unwrap();
            assert_eq!(files.len(), count);
        }
    }
}
