use super::*;

fn settings() -> Settings {
    Settings {
        command: vec!["claude".into()],
        env: BTreeMap::new(),
        output: OutputPipeline::ClaudeStreamJson,
        prompt: Ok("review".into()),
        overrides: BTreeMap::new(),
        resume: true,
        resume_prompt: Ok("continuation".into()),
        peers: vec!["test".into()],
        global: false,
        public_only: false,
    }
}

fn add(directory: &Path, session: &mut Session, path: &Path) -> Result<()> {
    super::add(
        directory,
        session,
        Path::new("/usr/local/bin/token-burn"),
        path,
    )
}

/// 対象がまだ無い、動作中のセッションの資産を作る。
fn running_session(root: &Path, settings: &Settings) -> (PathBuf, Session) {
    let directory = root.join("runtime");
    for name in ["tasks", "queue", "markers"] {
        fs::create_dir_all(directory.join(name)).unwrap();
    }
    let now = chrono::Utc::now();
    let session = Session {
        monitor: serde_json::from_value(serde_json::json!({
            "agent":"test", "command":"claude", "reset":"", "total":0,
            "deadline_epoch":now.timestamp()+3600, "marker_dir":directory.join("markers"),
            "session":"test", "worker_count":1, "stop_file":directory.join("stop"),
            "report_dir":root, "threshold":95, "ai_usage":null
        }))
        .unwrap(),
        workers: vec![],
        state_file: root.join("state.json"),
        started_at: now.fixed_offset(),
        targets: vec![],
        save_interrupted: true,
    };
    crate::runtime::atomic_json(&directory.join("session.json"), &session).unwrap();
    crate::runtime::atomic_json(&directory.join("append.json"), settings).unwrap();
    (directory, session)
}

#[test]
fn appended_tasks_preserve_resume_policy_and_only_hold_for_future_retries() {
    for (resume, future) in [(true, true), (true, false), (false, true)] {
        let temporary = tempfile::tempdir().unwrap();
        let target = temporary.path().join("target");
        fs::create_dir_all(&target).unwrap();
        let target = target.canonicalize().unwrap();
        let now = chrono::Utc::now();
        let (directory, mut session) = running_session(
            temporary.path(),
            &Settings {
                resume,
                ..settings()
            },
        );
        fs::write(directory.join("resume-prompt.txt"), "existing continuation").unwrap();
        let saved = crate::resume::ResumeEntry {
            session_id: "0633fa18-8643-40f7-9106-a35330ed247d".into(),
            interrupted_at: (now - chrono::Duration::hours(1)).fixed_offset(),
            retry_after: Some(
                (now + chrono::Duration::minutes(if future { 10 } else { -10 })).fixed_offset(),
            ),
            retry_basis_percent: Some(95.0),
            prompt_hash: crate::resume::prompt_hash("review"),
            message: None,
            log: None,
            failed_resumes: 0,
        };
        crate::resume::save_atomic(
            &crate::resume::resume_path(&session.state_file),
            "test",
            &target,
            saved,
        )
        .unwrap();
        add(&directory, &mut session, &target).unwrap();
        let script = fs::read_to_string(directory.join("tasks/task-0001.sh")).unwrap();
        assert_eq!(script.contains("--resume"), resume, "{script}");
        // runner が起動時に調べた実行ファイルを呼ぶ（追加のたびに調べ直さない）
        assert!(
            script.contains("'/usr/local/bin/token-burn' mark -- 'test' "),
            "{script}"
        );
        assert_eq!(
            crate::rate_control::pause_path_for(&session.monitor.stop_file).exists(),
            resume && future
        );
        assert_eq!(
            fs::read_to_string(directory.join("resume-prompt.txt")).unwrap(),
            "existing continuation"
        );
        assert!(directory.join("queue/pending-0001").is_file());
        assert_eq!(session.monitor.total, 1);
        assert_eq!(
            crate::runtime::read_json::<Session>(&directory.join("session.json"))
                .unwrap()
                .targets,
            vec![target]
        );
    }
}

/// 受け付けない追加は、理由を返すだけで、対象の一覧・総数・キュー・実行資産を変えない。
/// 途中まで作ったタスクが残ると、ワーカーが拒否したはずの対象を処理してしまう。
#[test]
fn rejected_additions_say_why_and_leave_the_session_untouched() {
    type Prepare = fn(&Path, &mut Session);
    let cases: [(&str, &str, Prepare); 5] = [
        ("target", "deadline has passed", |_, session| {
            session.monitor.deadline_epoch = crate::rate_control::now_epoch();
        }),
        ("target", "run is stopping", |_, session| {
            fs::write(&session.monitor.stop_file, "limit").unwrap();
        }),
        ("target", "does not support adding", |directory, _| {
            fs::remove_file(directory.join("append.json")).unwrap();
        }),
        ("missing", "Cannot open directory", |_, _| {}),
        ("notes.txt", "Not a directory", |_, _| {}),
    ];
    for (name, expected, prepare) in cases {
        let temporary = tempfile::tempdir().unwrap();
        fs::create_dir(temporary.path().join("target")).unwrap();
        fs::write(temporary.path().join("notes.txt"), "").unwrap();
        let (directory, mut session) = running_session(temporary.path(), &settings());
        prepare(&directory, &mut session);
        let error = add(&directory, &mut session, &temporary.path().join(name)).unwrap_err();
        assert!(format!("{error:#}").contains(expected), "{error:#}");
        assert_untouched(&directory, &session, 0);
    }

    // `--public-only` の実行には、公開か確かめていない対象を入れない。
    let temporary = tempfile::tempdir().unwrap();
    let (directory, mut session) = running_session(
        temporary.path(),
        &Settings {
            public_only: true,
            ..settings()
        },
    );
    let error = add(&directory, &mut session, temporary.path()).unwrap_err();
    assert!(error.to_string().contains("--public-only"), "{error:#}");
    assert_untouched(&directory, &session, 0);
}

fn assert_untouched(directory: &Path, session: &Session, total: usize) {
    assert_eq!(session.targets.len(), total);
    assert_eq!(session.monitor.total, total);
    for name in ["tasks", "queue"] {
        assert_eq!(
            fs::read_dir(directory.join(name)).unwrap().count(),
            total,
            "{name}"
        );
    }
    let prompts = fs::read_dir(directory)
        .unwrap()
        .filter(|entry| {
            let name = entry.as_ref().unwrap().file_name();
            name.to_string_lossy().starts_with("prompt-")
        })
        .count();
    assert_eq!(prompts, total);
}

/// 同じディレクトリは、別の書き方やシンボリックリンクで指しても 2 回は入れない。
#[cfg(unix)]
#[test]
fn the_same_directory_is_not_added_twice_through_another_path() {
    let temporary = tempfile::tempdir().unwrap();
    let target = temporary.path().join("target");
    let link = temporary.path().join("link");
    fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let (directory, mut session) = running_session(temporary.path(), &settings());
    add(&directory, &mut session, &target).unwrap();
    for same in [link, target.join("..").join("target")] {
        let error = add(&directory, &mut session, &same).unwrap_err();
        assert!(error.to_string().contains("already in the run"), "{error}");
        assert_untouched(&directory, &session, 1);
    }
}

/// 同じディレクトリを指す `[[targets]]` が複数あれば、最後の項目に従う。最後の項目に prompt が
/// 無ければ、前の項目の prompt ではなく共通のプロンプトを使う。
#[test]
fn the_last_target_entry_decides_the_prompt_override() {
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().canonicalize().unwrap();
    let entry = |prompt: &str| {
        let directory = serde_json::to_string(&directory.to_string_lossy()).unwrap();
        format!("[[targets]]\ndirectory = {directory}\n{prompt}\n")
    };
    for (first, last, expected) in [
        ("prompt = \"first\"", "prompt = \"last\"", Some("last")),
        ("prompt = \"first\"", "", None),
        ("", "prompt = \"last\"", Some("last")),
    ] {
        let config: Config = toml::from_str(&format!(
            "{}{}{}",
            "agents = []\n[settings]\nparallelism = 1\n[prompts]\ndefault = \"shared\"\n",
            entry(first),
            entry(last)
        ))
        .unwrap();
        assert_eq!(
            target_prompts(&config),
            BTreeMap::from([(directory.clone(), expected)]),
            "{first:?} / {last:?}"
        );
    }
}

/// 個別対象の専用プロンプトは、共通のプロンプトを読めなかった実行でも使える。読めなかった
/// 理由は、そのプロンプトが要る対象を追加したときに初めて伝える。
#[test]
fn a_target_prompt_override_does_not_depend_on_the_shared_prompt() {
    let temporary = tempfile::tempdir().unwrap();
    for name in ["special", "plain"] {
        fs::create_dir(temporary.path().join(name)).unwrap();
    }
    let special = temporary.path().join("special").canonicalize().unwrap();
    let (directory, mut session) = running_session(
        temporary.path(),
        &Settings {
            prompt: Err("Failed to read prompt file: prompt.md".into()),
            overrides: BTreeMap::from([(special.clone(), Ok("only here".into()))]),
            ..settings()
        },
    );
    let error = add(&directory, &mut session, &temporary.path().join("plain")).unwrap_err();
    assert!(error.to_string().contains("prompt.md"), "{error}");
    assert_untouched(&directory, &session, 0);
    add(&directory, &mut session, &special).unwrap();
    assert_eq!(
        fs::read_to_string(directory.join("prompt-1.txt")).unwrap(),
        "only here"
    );
    assert_untouched(&directory, &session, 1);
}
