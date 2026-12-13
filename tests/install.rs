//! install.sh's choice of the profile file that puts rak on PATH: the one a
//! new terminal of the user's shell reads.

#[cfg(unix)]
mod unix {
    use std::path::Path;
    use std::process::Command;

    /// `profile_file` from install.sh, run with this SHELL, HOME, OS name and
    /// login shell (what `getent passwd` reports; None: no getent).
    fn profile_for(shell: Option<&str>, os: &str, login_shell: Option<&str>, home: &Path) -> String {
        let script = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/install.sh")).unwrap();
        let start = script.find("profile_file() {").expect("profile_file in install.sh");
        let body = &script[start..];
        let end = body.find("\n}\n").expect("end of profile_file") + 3;
        let bin = home.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let fake = |name: &str, text: &str| {
            let path = bin.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
            std::process::Command::new("chmod").arg("+x").arg(&path).status().unwrap();
        };
        fake("uname", &format!("echo {os}"));
        fake("id", "echo tester");
        match login_shell {
            Some(sh) => fake("getent", &format!("echo 'tester:x:1000:1000::/home/tester:{sh}'")),
            None => {
                let _ = std::fs::remove_file(bin.join("getent"));
            }
        }
        let program = format!("say() {{ printf '%s\\n' \"$1\"; }}\n{}profile_file", &body[..end]);
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c").arg(program).env_clear().env("HOME", home).env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
        // Empty rather than absent: macOS's /bin/sh (bash) fills in an absent
        // SHELL from the user's account; install.sh treats empty as unset.
        cmd.env("SHELL", shell.unwrap_or(""));
        let out = cmd.output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().replace(&home.display().to_string(), "~")
    }

    fn home(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rak-install-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn with_shell_set_the_profile_is_that_shell_s() {
        let h = home("set");
        assert_eq!(profile_for(Some("/bin/zsh"), "Darwin", None, &h), "~/.zshrc");
        assert_eq!(profile_for(Some("/bin/bash"), "Linux", None, &h), "~/.bashrc");
        assert_eq!(profile_for(Some("/bin/bash"), "Darwin", None, &h), "~/.bash_profile");
        assert_eq!(profile_for(Some("/usr/bin/fish"), "Linux", None, &h), "fish");
    }

    #[test]
    fn without_shell_the_login_shell_decides() {
        // Docker and minimal Linux: SHELL isn't set, the login shell is bash,
        // and a new bash reads ~/.bashrc, not ~/.profile.
        let h = home("unset");
        assert_eq!(profile_for(None, "Linux", Some("/bin/bash"), &h), "~/.bashrc");
        assert_eq!(profile_for(None, "Linux", Some("/usr/bin/zsh"), &h), "~/.zshrc");
        // Nothing to go by: ~/.profile, as before.
        assert_eq!(profile_for(None, "Linux", Some("/bin/sh"), &h), "~/.profile");
        assert_eq!(profile_for(None, "Linux", None, &h), "~/.profile");
    }
}
