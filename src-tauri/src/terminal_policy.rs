//! Explicit, small query grammar for a user-approved POSIX shell.
//! Never infer safety from a command prefix or a model-provided label.

pub(super) fn query(line: &str) -> bool {
    if !line
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b" /._-".contains(&b))
    {
        return false;
    }
    let mut words = line.split_ascii_whitespace();
    let Some(program) = words.next() else {
        return false;
    };
    let args: Vec<_> = words.collect();
    let flags = |allowed: &str| {
        args.iter().all(|word| {
            word.strip_prefix('-')
                .is_some_and(|s| !s.is_empty() && s.chars().all(|c| allowed.contains(c)))
        })
    };
    match program {
        "pwd" | "whoami" | "hostname" | "uptime" | "date" | "id" | "nproc" => args.is_empty(),
        "uname" => flags("asnrvmpio"),
        "df" => flags("hHTikP"),
        "free" => flags("hmgkt"),
        "ls" => args.iter().all(|word| {
            if let Some(option) = word.strip_prefix('-') {
                !option.is_empty() && option.chars().all(|c| "lahAdtrS1inF".contains(c))
            } else {
                // No globs, hidden path components, parent traversal or option injection.
                word.split('/').all(|s| !s.starts_with('.') || s == ".")
            }
        }),
        _ => false,
    }
}

// This is defense in depth, not an attempt to interpret arbitrary shell syntax.
// A command may be sent for review but still be unsuitable for history.
pub(super) fn history_line(line: &str) -> Option<&str> {
    let lower = line.to_ascii_lowercase();
    if [
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "cookie",
        "auth",
        "api_key",
        "api-key",
        "apikey",
        "bearer",
        "private key",
        "sshpass",
        "otp",
        "credential",
        "://",
        "--user ",
        "--key ",
        "=",
        "sk-",
        "ghp-",
        "-----begin",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        || (!query(line)
            && [" -u ", " -h ", " -p", " -a ", " --data", " --header"]
                .iter()
                .any(|arg| lower.contains(arg)))
        || lower
            .split_ascii_whitespace()
            .any(|s| s.len() >= 48 && !s.contains('/'))
    {
        return None;
    }
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_known_queries_with_exact_arguments() {
        for cmd in [
            "pwd",
            "id",
            "ls -lah /opt",
            "ls ./src",
            "df -h",
            "free -m",
            "uname -a",
            "date",
        ] {
            assert!(query(cmd), "{cmd}");
        }
        for cmd in [
            "",
            "rm -rf /tmp/abc",
            "sudo ls",
            "hostname other",
            "date -s now",
            "cd /opt",
            "ls;pwd",
            "ls /opt && pwd",
            "ls | cat",
            "pwd >file",
            "ls $(pwd)",
            "ls `pwd`",
            "pwd\nls",
            "ls -R",
            "ls --help",
            "ls /root/.ssh",
            "ls -al ../",
            "env",
            "cat /etc/shadow",
            "find . -delete",
            "unknown",
            "echo hi",
            "ls *",
            "ls $HOME",
            "ls -l /tmp &",
        ] {
            assert!(!query(cmd), "{cmd}");
        }
    }

    #[test]
    fn masks_common_credentials() {
        assert_eq!(history_line("cd /opt && pwd"), Some("cd /opt && pwd"));
        assert_eq!(history_line("ls -h /opt"), Some("ls -h /opt"));
        for cmd in [
            "mysql -uroot -pdummy",
            "redis-cli -a dummy",
            "TOKEN=abc",
            "curl -H 'Authorization: a'",
            "sshpass -p hello",
            "export secret=abc",
        ] {
            assert_eq!(history_line(cmd), None);
        }
    }
}
