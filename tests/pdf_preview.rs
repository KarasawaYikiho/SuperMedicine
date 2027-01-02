//! Exercise the actual executable entry points, including the Windows GUI
//! subsystem with redirected pipes. No application configuration is needed.
#[path = "../src/app/pdf_preview/fixture.rs"]
mod fixture;
use std::io::Write;
use std::process::{Command, Output, Stdio};

fn run(path: &str, body: &[u8], extra_argument: bool) -> Output {
    let root = tempfile::tempdir().unwrap();
    let mut command = Command::new(path);
    command
        .arg("--internal-pdf-page-v1")
        .current_dir(root.path())
        .env_clear()
        .env("SM_DATA_DIR", root.path().join("unused"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if extra_argument {
        command.arg("unused.pdf");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
        for name in ["SystemRoot", "WINDIR"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
    }
    let mut child = command.spawn().unwrap();
    child.stdin.take().unwrap().write_all(body).unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(root.path().read_dir().unwrap().count(), 0);
    assert!(output.stderr.is_empty());
    output
}

#[test]
fn both_executables_are_pipe_only_and_fail_closed() {
    let pdf = fixture::fixture("Helvetica");
    let mut request = b"SMP1".to_vec();
    for n in [1, 3, 800, pdf.len() as u32] {
        request.extend_from_slice(&n.to_be_bytes());
    }
    request.extend_from_slice(&pdf);
    let mut first = None;
    for binary in [
        env!("CARGO_BIN_EXE_supermedicine"),
        env!("CARGO_BIN_EXE_supermedicine-gui"),
    ] {
        let valid = run(binary, &request, false);
        assert!(valid.status.success());
        assert!(valid.stdout.starts_with(b"SMR1\0\0\0\x01"));
        let len = u32::from_be_bytes(valid.stdout[8..12].try_into().unwrap()) as usize;
        assert_eq!(valid.stdout.len(), 12 + len);
        let mut reader = png::Decoder::new(std::io::Cursor::new(&valid.stdout[12..]))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height), (800, 600));
        assert_eq!(first.get_or_insert_with(|| pixels.clone()), &pixels);
        for rejected in [
            run(binary, &[], true),
            run(binary, &request[..request.len() - 1], false),
        ] {
            assert!(!rejected.status.success());
            assert!(rejected.stdout.is_empty());
        }
    }
}
