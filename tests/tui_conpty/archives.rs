//! Use the public save endpoint. App::open reads model settings from the
//! process environment, so run it in the same cleared sandbox as the TUI.
use super::{Library, Terminal, enter, esc, f4, key, scenario, support};
use serde_json::json;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};

async fn open_archive(term: &mut Terminal, lib: &Library) {
    let instance = lib.workspace("lab").unwrap().instance_id;
    let cmd = support::cli(&term.root, &["web", "--port", "0", "--allow-shutdown"]);
    let mut web = tokio::process::Command::from(cmd)
        .kill_on_drop(true)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(web.stderr.take().unwrap()).lines();
    let port = loop {
        let line = lines.next_line().await.unwrap().expect("server exited");
        if let Some(port) = line
            .split_whitespace()
            .find_map(|part| part.strip_prefix("http://127.0.0.1:")?.parse::<u16>().ok())
        {
            break port;
        }
    };
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let post = |path: &str| {
        http.post(format!("http://127.0.0.1:{port}/api/v1/{path}"))
            .header("x-supermedicine", "1")
    };
    post("workspaces/lab/chat-archives")
        .header("x-workspace-instance", instance)
        .json(&json!({"title":"ArchiveFixture","turns":[
            {"question":"/theme light","answer":"FirstAnswer"},
            {"question":"NextQuestion","answer":"LastAnswer"}
        ]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    post("shutdown")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert!(web.wait().await.unwrap().success());
    term.expect(&format!("5{}/archives{}", enter(), f4()), "ArchiveFixture")
        .await;
    term.expect(&format!("/archive 1{}", f4()), "LastAnswer")
        .await;
}

fn ctrl_r() -> String {
    key(82, 19, 18, 8)
}

#[tokio::test]
async fn cancel_restores_the_draft_and_f4_copies_only_the_numbered_question() {
    scenario(async |mut term, lib| {
        open_archive(&mut term, lib).await;
        term.expect(&format!("MyDraft{}", ctrl_r()), "输入问答编号")
            .await;
        term.expect(&format!("0{}", f4()), "请输入存档中的问答编号")
            .await;
        term.expect(&esc(), "MyDraft").await;
        term.expect(&ctrl_r(), "输入问答编号").await;
        // A normal Enter must not confirm the numeric choice on Windows.
        term.expect(&format!("2{}{}", enter(), esc()), "MyDraft")
            .await;
        term.expect(&ctrl_r(), "输入问答编号").await;
        term.expect(&format!("2{}", f4()), "尚未发送").await;
        // Alt+Left and Alt+Right must restore each editor independently.
        term.expect(&key(37, 75, 0, 258), "MyDraft").await;
        term.expect(&key(39, 77, 0, 258), "NextQuestion").await;
        term.finish(&format!("{}q", esc())).await;
        assert!(lib.history("lab").unwrap().is_empty());
        let lab = lib.for_workspace("lab", &lib.workspace("lab").unwrap().instance_id);
        assert_eq!(lab.chat_archives("lab", "LastAnswer", 0).unwrap().total, 1);
    })
    .await;
}

#[tokio::test]
async fn copied_slash_text_is_not_a_command_even_after_f4() {
    scenario(async |mut term, lib| {
        open_archive(&mut term, lib).await;
        // Disjoint glyphs force a redraw of every cell when switching drafts.
        term.expect(&format!("EARLIER{}", ctrl_r()), "输入问答编号")
            .await;
        term.expect(&format!("1{}", f4()), "已复制，未发送").await;
        term.expect(&key(37, 75, 0, 258), "EARLIER").await;
        term.expect(&key(39, 77, 0, 258), "/theme").await;
        term.expect(&f4(), "未执行命令").await;
        assert!(!term.seen("主题已保存"));
        term.finish(&format!("{}q", esc())).await;
        assert!(lib.history("lab").unwrap().is_empty());
    })
    .await;
}
