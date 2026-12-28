use super::*;

#[test]
fn strips_only_known_wrappers_and_keeps_side_effects() {
    for (raw, shell, command) in [
        (r#""C:\Program Files\PowerShell\7\pwsh.exe" -NoLogo -NoProfile -Command "Get-ChildItem | Select-Object Name > names""#, "pwsh", "Get-ChildItem | Select-Object Name > names"),
        (r#"powershell -NonInteractive -Command "echo \"a b\"; git status""#, "PowerShell", r#"echo "a b"; git status"#),
        (r#"pwsh -c 'Write-Host ''hello'''"#, "pwsh", "Write-Host 'hello'"),
        ("cmd.EXE /D /S /C echo foo && dir > file", "cmd", "echo foo && dir > file"),
        (r#"cmd /c ""C:\Program Files\git.exe" status""#, "cmd", r#""C:\Program Files\git.exe" status"#),
        (r#"wsl.exe -d Ubuntu -u user --exec /bin/bash -lc 'echo "foo" && git status 2>&1'"#, "WSL Ubuntu → bash", r#"echo "foo" && git status 2>&1"#),
        (r#"pwsh -Command "wsl -- bash -lc 'cd /work && cargo test | tee log'""#, "pwsh → WSL → bash", "cd /work && cargo test | tee log"),
        (r#"/bin/sh -c 'echo '\''two words'\'''"#, "sh", "echo 'two words'"),
        (r#"zsh -lc 'echo '"'"'a b'"'"''"#, "zsh", "echo 'a b'"),
        ("bash -lc 'a\nb'", "bash", "a\nb"),
    ] {
        let display = describe(raw);
        assert_eq!((display.shell.as_str(), display.command.as_ref()), (shell, command), "{raw}");
    }
}

#[test]
fn ambiguous_framing_keeps_the_complete_source() {
    for command in [
        "git status",
        "pwsh -EncodedCommand data",
        "powershell -File run.ps1 -Command ls",
        "bash -c 'open",
        "bash -lc 'true' || echo 'false'",
        "bash -c 'a' args",
        "bash -c echo hi",
        "sudo sh -c 'echo ok'",
        "cmd /c \"echo first\" && \"second\"",
        "wsl --unknown foo",
        "powershell -c \"x\" > out",
        "powershell -c 'a' ; echo 'b'",
        "cmd /c \"echo something",
        "pwsh -c \"one\" && pwsh -c \"two\"",
        "command && bash -lc 'x'",
        "bash -c 'foo' | tee file",
        "wsl --exec ",
        "pwsh -c \"\"",
        "wsl -d --exec bash -c 'echo ok'",
        "wsl --exec bash -lc 'echo test' && rm temporary",
        "pwsh -c \"bash -lc 'echo hello' extra\"",
        "powershell -Command Get-Item \"open",
        "cmd /c echo one\necho two",
    ] {
        let display = describe(command);
        assert!(display.shell.is_empty(), "{command}");
        assert_eq!(display.command, command);
    }
}
