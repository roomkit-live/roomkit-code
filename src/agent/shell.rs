//! Scheduling only. Every shell command retains its usual approval, hooks,
//! environment and workspace change tracking.
use roomkit::model::Metadata;

/// Default to a barrier. Keep the grammar narrower than the shell's: one
/// literal invocation, optionally preceded by a literal change of directory.
pub(super) fn barrier(args: &Metadata) -> bool {
    if args
        .get("run_in_background")
        .is_some_and(|flag| flag != false)
    {
        return true;
    }
    args.get("command")
        .and_then(serde_json::Value::as_str)
        .is_none_or(|command| !inspection(command))
}

fn inspection(command: &str) -> bool {
    let command = match command.split_once(" && ") {
        Some((prefix, rest)) => {
            let Some(dir) = prefix.trim().strip_prefix("cd ") else {
                return false;
            };
            if dir.is_empty() || dir.starts_with('-') || !dir.bytes().all(literal) {
                return false;
            }
            rest
        }
        None => command,
    };
    if !command
        .bytes()
        .all(|c| literal(c) || matches!(c, b' ' | b'\'' | b'"'))
    {
        return false;
    }
    let Some(words) = shlex::split(command) else {
        return false;
    };
    let Some((tool, args)) = words.split_first() else {
        return false;
    };
    // No arbitrary options: even a search program can launch another
    // command (rg --pre), and sed accepts scripts that write files.
    match tool.as_str() {
        "pwd" => args.is_empty(),
        "cat" => flags(args, "bnstuvET"),
        "ls" => flags(args, "1aAlhdtrSF"),
        "wc" => flags(args, "clmw"),
        "head" | "tail" => numbered(args),
        "grep" | "rg" => flags(args, "nrilwIFHEsvxc"),
        "sed" => matches!(args, [option, script, files @ ..]
            if option == "-n" && print_lines(script) && !files.is_empty() && flags(files, "")),
        _ => false,
    }
}

fn literal(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"-_./,:@+".contains(&c)
}

fn flags(args: &[String], allowed: &str) -> bool {
    args.iter().all(|arg| match arg.strip_prefix('-') {
        Some("-") | None => true,
        Some(flags) => !flags.is_empty() && flags.chars().all(|f| allowed.contains(f)),
    })
}

fn numbered(args: &[String]) -> bool {
    match args {
        [flag, n, files @ ..] if flag == "-n" => n.parse::<u32>().is_ok() && flags(files, ""),
        [n, files @ ..]
            if n.strip_prefix('-')
                .is_some_and(|n| n.parse::<u32>().is_ok()) =>
        {
            flags(files, "")
        }
        _ => flags(args, ""),
    }
}

fn print_lines(script: &str) -> bool {
    let Some(range) = script.strip_suffix('p') else {
        return false;
    };
    let mut lines = range.split(',');
    let number = |s: &str| s.parse::<u32>().is_ok();
    lines.next().is_some_and(number) && lines.next().is_none_or(number) && lines.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_literal_foreground_inspections_can_overlap() {
        for command in [
            "pwd",
            "ls -la src",
            "wc -l Cargo.toml",
            "head -30 README.md",
            "cd /opt/project && tail -n 20 log",
            "cat 'file with spaces'",
            "grep -n value file",
            "rg -ni thing src",
            "sed -n '10,25p' src/lib.rs",
        ] {
            assert!(inspection(command), "{command}");
        }
        for command in [
            "",
            "echo x > file",
            "cat file 2>/dev/null",
            "cat a; touch b",
            "ls\nrm x",
            "ls | head",
            "cat < input",
            "cat $(touch x)",
            "ls `touch x`",
            "cat $HOME",
            "ls *",
            "ls '",
            "grep a &",
            "cd dir && cd sub && ls",
            "ls && pwd",
            "git status",
            "cargo test",
            "tail -f log",
            "rg --pre file",
            "rg -z archive",
            "sed -i 'd' input",
            "sed -n '1w file' input",
            "find . -delete",
            "./cat file",
        ] {
            assert!(!inspection(command), "{command}");
        }
        assert!(barrier(&Metadata::new()));
        assert!(barrier(
            &[
                ("command".into(), json!("ls")),
                ("run_in_background".into(), json!(true))
            ]
            .into_iter()
            .collect()
        ));
    }
}
