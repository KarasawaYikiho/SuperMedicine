//! Clap owns the command tree, usage, wrapping and styles. Its built-in labels
//! have no locale setting, including those for aliases and possible values.
use clap::{ColorChoice, Command, Error, error::ErrorKind};
use std::io::{self, IsTerminal};

fn localized_help(error: &Error) -> Option<Command> {
    // Never render argument errors: their context can contain private input.
    if error.kind() != ErrorKind::DisplayHelp {
        return None;
    }
    let mut text = error.render().ansi().to_string();
    for (label, localized) in [
        ("Usage:", "用法"),
        ("Commands:", "命令"),
        ("Arguments:", "参数"),
        ("Options:", "选项"),
        ("[OPTIONS]", "[选项]"),
        ("[COMMAND]", "[命令]"),
        ("<COMMAND>", "<命令>"),
        ("[alias: ", "[别名 "),
        ("[aliases: ", "[别名 "),
        ("[default: ", "[默认值 "),
        ("[possible values: ", "[可选值 "),
        ("Possible values:", "可选值"),
        (
            "Print this message or the help of the given subcommand(s)",
            "查看当前命令或指定子命令的帮助",
        ),
        (
            "Print help for the subcommand(s)",
            "要查看的子命令，可逐级指定",
        ),
        (
            "Print help (see more with '--help')",
            "显示简要帮助，使用 --help 查看详情",
        ),
        (
            "Print help (see a summary with '-h')",
            "显示详细帮助，使用 -h 查看摘要",
        ),
        ("Print help", "显示帮助"),
        ("Print version", "显示版本"),
    ] {
        text = text.replace(label, localized);
    }
    let color = if !io::stdout().is_terminal()
        || std::env::var_os("NO_COLOR").is_some()
        || std::env::var("TERM").as_deref() == Ok("dumb")
    {
        ColorChoice::Never
    } else {
        ColorChoice::Auto
    };
    Some(Command::new("help").color(color).override_help(text))
}

/// Keep Clap's successful exits, including when a downstream reader closes.
pub(super) fn print_requested(error: &Error) -> bool {
    if let Some(mut help) = localized_help(error) {
        let _ = help.print_help();
    } else if error.kind() == ErrorKind::DisplayVersion {
        let _ = error.print();
    } else {
        return false;
    }
    true
}

#[cfg(test)]
pub(super) fn check_help_tree<T: clap::Parser>() {
    fn render<T: clap::Parser>(args: &[&str]) -> String {
        let error = T::try_parse_from(args).err().unwrap();
        assert_eq!(error.exit_code(), 0, "{args:?}");
        let text = localized_help(&error).unwrap().render_help().to_string();
        assert!(text.contains("用法 "), "{args:?}\n{text}");
        for label in [
            "Usage:",
            "Options:",
            "Arguments:",
            "Commands:",
            "Print help",
            "Print this message",
            "Print version",
            "[OPTIONS]",
            "[COMMAND]",
            "<COMMAND>",
            "[alias:",
            "[aliases:",
            "[default:",
            "[possible values:",
            "Possible values:",
        ] {
            assert!(!text.contains(label), "{args:?}\n{text}");
        }
        text
    }

    fn visit<'a, T: clap::Parser>(cmd: &'a Command, path: &mut Vec<&'a str>) {
        assert!(cmd.get_about().is_some(), "{path:?}");
        for arg in cmd.get_arguments().filter(|a| !a.is_hide_set()) {
            assert!(arg.get_help().is_some(), "{path:?} {}", arg.get_id());
        }
        let mut request = path.clone();
        request.push("--help");
        let long = render::<T>(&request);
        *request.last_mut().unwrap() = "-h";
        assert!(render::<T>(&request).contains("--help"));
        for at in 1..path.len() {
            let mut nested = path.clone();
            nested.insert(at, "help");
            assert_eq!(render::<T>(&nested), long, "{nested:?}");
        }
        if cmd.has_subcommands() {
            let mut group = path.clone();
            group.push("help");
            assert_eq!(render::<T>(&group), long);
            group.push("help");
            assert!(render::<T>(&group).contains("要查看的子命令"));
        }
        for sub in cmd.get_subcommands() {
            path.push(sub.get_name());
            visit::<T>(sub, path);
            path.pop();
        }
    }

    let tree = T::command();
    visit::<T>(&tree, &mut vec![tree.get_name()]);
    for flag in ["--version", "--unknown-private-value"] {
        let error = T::try_parse_from([tree.get_name(), flag]).err().unwrap();
        assert!(localized_help(&error).is_none());
    }
}
