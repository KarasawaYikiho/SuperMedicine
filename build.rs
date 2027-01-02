//! Compile the browser client and generate bindings as part of the same locked build.
//! The nested Cargo uses a private output directory to avoid waiting on the host target lock.
use std::{env, error::Error, fs, path::PathBuf, process::Command};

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
    let target = out.join("browser");
    let wasm = "wasm32-unknown-unknown";
    let status = Command::new(env::var_os("CARGO").ok_or("Cargo is required")?)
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
