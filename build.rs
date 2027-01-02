//! Compile the browser client and generate bindings as part of the same locked build.
//! The nested Cargo must never contend for the host's target lock.
use std::{
    env,
    error::Error,
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    process::Command,
};

/// Cargo can reuse an OUT_DIR across same-version checkouts. Keep the nested
/// fingerprints separate even when the host's target directory is shared.
fn browser_target(out: &Path) -> Result<(PathBuf, File), Box<dyn Error>> {
    println!("cargo::rerun-if-env-changed=SM_WASM_BUILD_DIR");
    println!("cargo::rerun-if-env-changed=CARGO_TARGET_DIR");
    println!("cargo::rerun-if-env-changed=SM_BUILD_CHECKOUT");
    let directory = match env::var_os("SM_WASM_BUILD_DIR") {
        Some(dir) => PathBuf::from(dir),
        // Keep an explicitly shared host cache shallow enough for the
        // Windows linker. A command-line override may point to another root.
        None => env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute() && out.starts_with(dir))
            .map(|dir| dir.join("sm-wasm"))
            .unwrap_or_else(|| out.to_owned()),
    };
    if !directory.is_absolute() {
        return Err("SM_WASM_BUILD_DIR must be an absolute scratch directory".into());
    }
    let mut checkout = DefaultHasher::new();
    // A shared target may reuse the compiled build script from another
    // checkout. Read the package path when that script actually runs.
    env::var_os("CARGO_MANIFEST_DIR")
        .ok_or("missing workspace path")?
        .hash(&mut checkout);
    // Cargo already fingerprints package versions and toolchains. Keep the
    // dependencies warm across patch releases in this same checkout.
    let target = directory.join(format!("web-{:016x}", checkout.finish()));
    fs::create_dir_all(&target)?;
    // A second host build must not replace the module between the nested
    // Cargo exiting and wasm-bindgen reading it.
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(target.join(".bindings.lock"))?;
    lock.lock()?;
    Ok((target, lock))
}

fn main() -> Result<(), Box<dyn Error>> {
    // Shared Rust modules imported via #[path] must also invalidate the
    // browser binary embedded by this build script.
    for path in [
        "web-ui",
        "shared",
        "src/figure/table.rs",
        "Cargo.toml",
        "Cargo.lock",
    ] {
        println!("cargo::rerun-if-changed={path}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("missing build output directory")?);
    let (target, _lock) = browser_target(&out)?;
    let wasm = "wasm32-unknown-unknown";
    let mut cargo = Command::new(env::var_os("CARGO").ok_or("Cargo is required")?);
    // Lint WebAssembly in its own CI step. Inheriting the host Clippy driver
    // here would produce a second, differently fingerprinted browser module.
    if env::var_os("RUSTC_WORKSPACE_WRAPPER").is_some_and(|wrapper| {
        Path::new(&wrapper)
            .file_stem()
            .is_some_and(|name| name == "clippy-driver")
    }) {
        cargo.env_remove("RUSTC_WORKSPACE_WRAPPER");
    }
    let status = cargo
        .args([
            "build",
            "--locked",
            "-p",
            "supermedicine-ui",
            "--target",
            wasm,
            "--profile",
            "web",
        ])
        .arg("--target-dir")
        .arg(&target)
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTFLAGS")
        .status()?;
    if !status.success() {
        return Err("Rust Web build failed. Install the target with rustup target add wasm32-unknown-unknown and check the diagnostic above.".into());
    }
    let module = target.join(wasm).join("web/supermedicine_ui.wasm");
    wasm_bindgen_cli_support::Bindgen::new()
        .input_path(module)
        .web(true)?
        .omit_default_module_path(false)
        .typescript(false)
        .remove_name_section(true)
        .remove_producers_section(true)
        .generate(&out)?;
    // This bootstrap is the only browser glue beyond wasm-bindgen's generated bindings.
    // WebView2 and browsers without source-phase imports also support this entry point.
    fs::write(
        out.join("start.mjs"),
        "import init from './supermedicine_ui.js'; await init();\n",
    )?;
    Ok(())
}
