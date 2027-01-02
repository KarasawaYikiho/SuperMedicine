use super::{
    Error, Result,
    protocol::{Preview, Request},
};
use process_wrap::std::{CommandWrap, KillOnDrop};
use std::{
    process::{Command, Stdio},
    thread,
    time::Duration,
};

pub(super) fn spawn(
    request: Request,
    pdf: &[u8],
    active: impl Fn() -> Result<()>,
) -> Result<Preview> {
    active()?;
    let mut command = Command::new(std::env::current_exe().map_err(|_| Error::PdfPreview)?);
    command.arg(super::WORKER_ARG);
    command
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    for key in ["SystemRoot", "WINDIR"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let mut group = CommandWrap::from(command);
    #[cfg(windows)]
    group
        .wrap(process_wrap::std::CreationFlags(0x0800_0000))
        .wrap(process_wrap::std::JobObject);
    #[cfg(unix)]
    group.wrap(process_wrap::std::ProcessGroup::leader());
    let mut child = group
        .wrap(KillOnDrop)
        .spawn()
        .map_err(|_| Error::PdfPreview)?;
    thread::scope(|scope| {
        let outcome = (|| {
            let stdin = child.stdin().take().ok_or(Error::PdfPreview)?;
            let stdout = child.stdout().take().ok_or(Error::PdfPreview)?;
            // The worker never emits bytes until it sees EOF on stdin.
            // The supervisor stays responsive while either pipe blocks.
            let pipe = thread::Builder::new()
                .spawn_scoped(scope, move || {
                    request.send(stdin, pdf)?;
                    Preview::read(stdout, request)
                })
                .map_err(|_| Error::PdfPreview)?;
            loop {
                active()?;
                if let Some(status) = child.try_wait().map_err(|_| Error::PdfPreview)? {
                    if !status.success() {
                        return Err(Error::PdfPreview);
                    }
                    let result = pipe
                        .join()
                        .map_err(|_| Error::PdfPreview)?
                        .map_err(|_| Error::PdfPreview)?;
                    active()?;
                    return Ok(result);
                }
                thread::sleep(Duration::from_millis(5));
            }
        })();
        if outcome.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        outcome
    })
}
