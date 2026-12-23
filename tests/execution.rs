#![cfg(unix)]

use std::process::Command;

#[test]
fn interactive_opens_the_picker_when_every_project_is_processed() {
    let tmp = tempfile::TempDir::new().unwrap();
    let repo = tmp.path().join("processed-project");
    std::fs::create_dir(&repo).unwrap();
    let config = tmp.path().join("config.toml");
    std::fs::write(
        &config,
        format!(
            r#"
[settings]
parallelism = 1
[prompts]
default = "Review the project."
[[agents]]
name = "test"
command = ["echo"]
reset_weekday = "monday"
reset_time = "09:00"
timezone = "UTC"
[[targets]]
directory = {}
"#,
            serde_json::to_string(&repo.to_string_lossy()).unwrap()
        ),
    )
    .unwrap();
    let history = serde_json::json!({
        "test": {repo.to_string_lossy().as_ref(): chrono::Utc::now().to_rfc3339()}
    });
    std::fs::write(tmp.path().join("state.json"), history.to_string()).unwrap();

    let run = |interactive: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_token-burn"));
        cmd.arg("--config").arg(&config).args(["run", "--dry-run"]);
        if interactive {
            cmd.arg("-i");
        }
        cmd.output().unwrap()
    };

    let plain = run(false);
    assert!(
        plain.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&plain.stdout),
        String::from_utf8_lossy(&plain.stderr)
    );
    assert!(String::from_utf8_lossy(&plain.stdout).contains("All targets already processed"));

    // リダイレクト下では TUI の TTY 検査で止まるはず。履歴で候補が消えると、
    // この検査に達せず「全件処理済み」として成功終了してしまう。
    let interactive = run(true);
    assert!(!interactive.status.success());
    assert!(
        String::from_utf8_lossy(&interactive.stderr).contains("requires a terminal"),
        "{}",
        String::from_utf8_lossy(&interactive.stderr)
    );
}

/// `--dry-run` は全コマンド共通のオプションなので、`clean` と `init` でも何も変えない。
#[test]
fn dry_run_neither_removes_reports_nor_overwrites_the_configuration() {
    let tmp = tempfile::tempdir().unwrap();
    let report = tmp.path().join("reports/20200101_000000_test");
    std::fs::create_dir_all(&report).unwrap();
    let config = tmp.path().join("config.toml");
    let content = format!(
        r#"
[settings]
parallelism = 1
report_dir = {}
[prompts]
default = "Review the project."
[[agents]]
name = "test"
command = ["echo"]
reset_weekday = "monday"
reset_time = "09:00"
timezone = "UTC"
[[targets]]
directory = "."
"#,
        serde_json::to_string(&tmp.path().join("reports").to_string_lossy()).unwrap()
    );
    std::fs::write(&config, &content).unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_token-burn"))
            .arg("--config")
            .arg(&config)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    };

    let clean = run(&["clean", "--dry-run"]);
    assert!(clean.contains("Would remove: 20200101_000000_test"));
    assert!(report.exists());
    let init = run(&["init", "--force", "-n"]);
    assert!(init.contains("Would overwrite:"));
    assert!(init.contains("Would create:"));
    assert_eq!(std::fs::read_to_string(&config).unwrap(), content);
    assert!(!tmp.path().join("prompts").exists());

    assert!(run(&["clean"]).contains("Removed: 20200101_000000_test"));
    assert!(!report.exists());
}

/// パスを直接渡したときも、`[[scan]]` の `username` のリポジトリ一覧から可視性を決めて絞る。
#[test]
fn public_only_keeps_public_repositories_given_as_paths() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir(tmp.path().join("empty")).unwrap();
    std::fs::write(
        bin.join("gh"),
        r#"#!/bin/sh
echo '[{"name":"open-repo","visibility":"PUBLIC"},{"name":"closed-repo","visibility":"PRIVATE"}]'
"#,
    )
    .unwrap();
    std::fs::set_permissions(bin.join("gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let repos = ["open-repo", "closed-repo"].map(|name| {
        let path = tmp.path().join(name);
        std::fs::create_dir(&path).unwrap();
        let origin = format!("https://github.com/some-user/{name}.git");
        for args in [
            &["init", "--quiet"][..],
            &["remote", "add", "origin", &origin],
        ] {
            assert!(
                Command::new("git")
                    .arg("-C")
                    .arg(&path)
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        path
    });
    let config = tmp.path().join("config.toml");
    std::fs::write(
        &config,
        format!(
            r#"
[settings]
parallelism = 1
[prompts]
default = "Review the project."
[[agents]]
name = "test"
command = ["echo"]
reset_weekday = "monday"
reset_time = "09:00"
timezone = "UTC"
[[scan]]
base_dirs = [{}]
username = "some-user"
"#,
            serde_json::to_string(&tmp.path().join("empty").to_string_lossy()).unwrap()
        ),
    )
    .unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin.clone())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    for command in [&["list"][..], &["run", "--dry-run"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_token-burn"))
            .env("PATH", &path)
            .arg("--config")
            .arg(&config)
            .args(command)
            .arg("--public-only")
            .args(&repos)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(stdout.contains("open-repo"), "{command:?}: {stdout}");
        assert!(!stdout.contains("closed-repo"), "{command:?}: {stdout}");
    }
}

/// ワーカースクリプトが呼ぶ記録のコマンドは、`-` で始まるエージェント名も受け取る。
///
/// 実行の途中で新しい版を入れると、古いスクリプトが新しいバイナリを呼ぶ。`--` の無い以前の
/// 引数の並びも受け付け続ける。
#[test]
fn worker_commands_accept_any_agent_name_and_the_previous_argument_order() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let repo = repo.canonicalize().unwrap();
    let state = tmp.path().join("state.json");
    let [repo, state] = [&repo, &state].map(|path| path.to_str().unwrap());
    let id = "0633fa18-8643-40f7-9106-a35330ed247d";
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_token-burn"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    for args in [
        ["mark", "--", "-work", repo, state],
        ["mark", "--", "--help", repo, state],
    ] {
        run(&args);
    }
    run(&["mark", "work", repo, state]);
    let history: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state).unwrap()).unwrap();
    for agent in ["-work", "--help", "work"] {
        assert!(history[agent][repo].is_string(), "{agent}: {history}");
    }

    for action in ["fail", "forget"] {
        run(&[
            "resume-entry",
            action,
            "--session",
            id,
            "--",
            "-work",
            repo,
            state,
        ]);
        run(&["resume-entry", action, "work", repo, state, "--session", id]);
    }
}
