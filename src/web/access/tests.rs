use super::*;
use axum::http::HeaderValue;
use tempfile::tempdir;

fn authorization(value: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(AUTHORIZATION, HeaderValue::from_str(value).unwrap());
    headers
}

fn reject(path: &Path) {
    let err = AccessToken::load(path)
        .err()
        .expect("invalid token file accepted");
    assert!(matches!(err, Error::Invalid(_)));
    assert_eq!(err.to_string(), INVALID.to_string());
}

#[test]
fn credentials_allow_the_rfc_alphabet_and_one_optional_line_ending() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("token");
    for token in [
        "A".repeat(MIN_TOKEN),
        "z".repeat(MAX_TOKEN),
        format!("{}-._~+/==", "0".repeat(MIN_TOKEN - 6)),
        format!("{}=", "3".repeat(MAX_TOKEN - 1)),
    ] {
        for end in ["", "\n", "\r\n"] {
            fs::write(&path, format!("{token}{end}")).unwrap();
            let access = AccessToken::load(&path).unwrap();
            let cloned = access.clone();
            fs::remove_file(&path).unwrap();
            assert!(cloned.accepts(&authorization(&format!("bEaReR {token}"))));
            assert!(access.accepts(&authorization(&format!("Bearer {token}"))));
        }
    }
}

#[test]
fn invalid_lengths_whitespace_and_non_token_bytes_are_rejected_without_echo() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("sensitive-name");
    let body = "z".repeat(MIN_TOKEN);
    reject(dir.path());
    reject(&path);
    for invalid in [
        String::new(),
        "A".repeat(MIN_TOKEN - 1),
        "B".repeat(MAX_TOKEN + 1),
        format!("{}=", "c".repeat(MIN_TOKEN - 1)),
        "=".repeat(MAX_TOKEN),
        format!("{body}=x"),
        format!("{body}= ="),
        format!("{body}!"),
        format!("\u{feff}{body}"),
        format!("\0{body}"),
        format!("{body}é"),
        format!("{body}\r"),
        format!("{body}\n\n"),
        format!("\n{body}"),
        format!("{body}\r\n{body}"),
        format!("{body}\r\n\n"),
        format!("{body}\t"),
        format!(" {body}"),
        format!("{body} "),
        format!("Bearer {body}"),
        format!("{body},another"),
    ] {
        fs::write(&path, invalid).unwrap();
        reject(&path);
    }
    fs::write(&path, [0xff; 64]).unwrap();
    reject(&path);
    File::create(&path).unwrap().set_len(MAX_FILE + 1).unwrap();
    reject(&path);
}

#[test]
fn authentication_requires_one_bearer_field_and_the_exact_case_sensitive_token() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("token");
    let body = "Xy".repeat(MIN_TOKEN);
    let bearer = format!("Bearer {body}");
    fs::write(&path, &body).unwrap();
    let access = AccessToken::load(&path).unwrap();
    assert!(!access.accepts(&HeaderMap::new()));
    for value in [
        String::new(),
        body.clone(),
        "Bearer".to_owned(),
        format!("Basic {body}"),
        format!("Bearer\t{body}"),
        format!(" Bearer {body}"),
        format!("Bearer  {body}"),
        format!("Bearer {body} "),
        format!("Bearer {body}="),
        format!("Bearer {}", body.to_lowercase()),
        format!("Bearer {}X", &body[..body.len() - 1]),
        format!("Bearer Y{}", &body[1..]),
        format!("{bearer}, {bearer}"),
        format!("Bearer {}", "A".repeat(MAX_TOKEN + 1)),
    ] {
        assert!(!access.accepts(&authorization(&value)));
    }
    let mut duplicate = authorization(&bearer);
    duplicate.append(AUTHORIZATION, HeaderValue::from_str(&bearer).unwrap());
    assert!(!access.accepts(&duplicate));
    let mut malformed = HeaderMap::new();
    malformed.insert(
        AUTHORIZATION,
        HeaderValue::from_bytes(b"Bearer \xff").unwrap(),
    );
    assert!(!access.accepts(&malformed));
    let mut unrelated = HeaderMap::new();
    unrelated.insert("x-access-token", HeaderValue::from_str(&body).unwrap());
    assert!(!access.accepts(&unrelated));
}

#[cfg(any(unix, windows))]
#[test]
fn linked_credentials_are_not_accepted() {
    let dir = tempdir().unwrap();
    let sub = dir.path().join("sub");
    fs::create_dir(&sub).unwrap();
    let path = sub.join("token");
    fs::write(&path, "z".repeat(MIN_TOKEN)).unwrap();
    let alias = dir.path().join("alias");
    fs::hard_link(&path, &alias).unwrap();
    reject(&alias);
    fs::remove_file(&alias).unwrap();
    AccessToken::load(&path).unwrap();
    let folder = dir.path().join("redirect");
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&path, &alias).unwrap();
        symlink(&sub, &folder).unwrap();
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::{symlink_dir, symlink_file};
        if let Err(err) = symlink_file(&path, &alias) {
            if err.raw_os_error() == Some(1314) {
                // Creating symlinks needs developer mode or a Windows privilege.
                eprintln!("[INFO]ACCESS_TEST_SKIPPED: Windows symlink privilege unavailable");
                return;
            }
            panic!("unexpected symlink creation failure");
        }
        symlink_dir(&sub, &folder).unwrap();
    }
    reject(&alias);
    reject(&folder.join("token"));
}

#[cfg(windows)]
#[test]
fn rejects_network_and_device_spellings_before_io() {
    for spelling in [
        r"\\host\share\token",
        r"//host/share/token",
        r"\/host/share/token",
        r"/\host\share\token",
        r"\\?\UNC\host\share\token",
        r"\\.\pipe\token",
        r"C:relative",
        r"C:\dir\token:stream",
        r"\\?\GLOBALROOT\Device\name",
    ] {
        assert!(!local_spelling(Path::new(spelling)));
    }
    assert!(local_spelling(Path::new(r"C:\dir\token")));
    assert!(local_spelling(Path::new(r"dir\token")));
}
