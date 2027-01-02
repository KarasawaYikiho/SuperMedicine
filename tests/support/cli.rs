use std::{
    path::{Path, PathBuf},
    process::Command,
};

pub fn sandbox() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new()
        .prefix("private-model-cli-")
        .tempdir()
        .unwrap();
    // The system temp path on macOS can begin with the /var symlink.
    let root = dir.path().canonicalize().unwrap();
    (dir, root)
}

pub fn cli(root: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_supermedicine"));
    cmd.current_dir(root).args(args).env_clear();
    for key in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_CONFIG_HOME",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        cmd.env(key, root);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
        for key in ["SystemRoot", "WINDIR"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
    }
    cmd.env("SM_DATA_DIR", root.join("data"));
    cmd
}
