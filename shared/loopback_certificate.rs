//! Fresh, throwaway loopback credentials for Rust integration tests only.
//! The application never invokes OpenSSL or reads this module.
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

pub fn openssl() -> Option<&'static Path> {
    let found = [
        Path::new("openssl"),
        #[cfg(windows)]
        Path::new(r"C:\Program Files\Git\usr\bin\openssl.exe"),
    ]
    .into_iter()
    .find(|path| {
        command(path)
            .arg("version")
            .output()
            .is_ok_and(|output| output.status.success())
    });
    if found.is_none() {
        eprintln!("[INFO]TLS_TEST_SKIPPED: OpenSSL unavailable");
    }
    found
}

pub fn issue(exe: &Path, dir: &Path, name: &str) -> io::Result<(PathBuf, PathBuf)> {
    let chain = dir.join(format!("{name}.crt"));
    let key = dir.join(format!("{name}.key"));
    let config = dir.join(format!("{name}.cnf"));
    // An explicit configuration also works with LibreSSL's req command.
    fs::write(
        &config,
        concat!(
            "[req]\nprompt=no\ndistinguished_name=dn\nx509_extensions=server\n",
            "[dn]\nCN=localhost\n[server]\n",
            "subjectAltName=DNS:localhost,IP:127.0.0.1\n",
            "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\n",
            "extendedKeyUsage=serverAuth\n"
        ),
    )?;
    let output = command(exe)
        .args([
            "req", "-new", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-config",
        ])
        .arg(config)
        .arg("-out")
        .arg(&chain)
        .arg("-keyout")
        .arg(&key)
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(
            "Temporary test certificate generation failed",
        ));
    }
    Ok((chain, key))
}
