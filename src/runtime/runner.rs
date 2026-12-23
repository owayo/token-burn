use super::{Control, Session, Snapshot, atomic_json, pty::Worker, read_json};
use anyhow::{Context, Result};
use fs2::FileExt;
use std::{
    fs::{self, OpenOptions},
    path::Path,
    time::{Duration, Instant},
};

pub async fn run(path: &Path) -> Result<()> {
    let directory = path.parent().context("Missing session directory")?;
    let session: Session = read_json(path)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("runner.lock"))?;
    lock.try_lock_exclusive()
        .context("This session already has a runner")?;
    let result = supervise(directory, &session).await;
    crate::monitor::process::terminate_all();
    // 片付けは失敗を公開する前に終える。起動元の `launch()` は失敗の公開を見た時点で runner を
    // SIGKILL するので、公開を先にすると片付けの途中で止まり、プロンプト・タスクのスクリプト・
    // env を含む append.json が残っていた（別の実行が動いている設定で run を打つだけで起きる）。
    cleanup_run_files(directory);
    if let Err(error) = &result {
        let mut state = read_json::<Snapshot>(&directory.join("snapshot.json")).unwrap_or_default();
        state.finished = true;
        state.failure = Some(format!("{error:#}"));
        let _ = atomic_json(&directory.join("snapshot.json"), &state);
    }
    result
}

async fn supervise(directory: &Path, session: &Session) -> Result<()> {
    let mut session = session.clone();
    let session = &mut session;
    // 実行の途中で token-burn が入れ替わる前に調べておく（`append::add` が使う）。
    let exe = std::env::current_exe()?;
    let active = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(session.state_file.with_file_name("active-run.lock"))?;
    active
        .try_lock_exclusive()
        .context("Another run is already active for this configuration; use token-burn attach")?;
    let mut workers = Vec::new();
    for script in &session.workers {
        workers.push(Worker::spawn(script)?);
    }
    let mut state = Snapshot {
        can_add: directory.join("append.json").try_exists()?,
        pid: std::process::id(),
        ready: true,
        workers: worker_snapshots(&workers, session),
        ..Default::default()
    };
    // 全 PTY の準備が済んでから claim を許可する。起動元の端末が切断されても
    // 実行を始められるよう、この合図は runner が発行する。
    let monitor_path = directory.join("monitor.json");
    session.monitor.write(&monitor_path)?;
    atomic_json(&directory.join("snapshot.json"), &state)?;
    fs::write(directory.join("start"), b"")?;
    let (interrupts, rx) = tokio::sync::mpsc::unbounded_channel();
    let monitor = crate::monitor::run(&monitor_path, rx);
    tokio::pin!(monitor);
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut monitor_finished = false;
    let mut finished_at = None;
    let mut snapshot_pending = false;
    let mut accepting = true;
    loop {
        tokio::select! {
            result = &mut monitor, if !monitor_finished => {
                let force = result?;
                monitor_finished = true;
                if force { for worker in &mut workers { worker.kill(); } }
            }
            _ = tick.tick() => {}
        }
        let mut changed = false;
        process_controls(directory, |action| {
            let result = match action {
                Control::AddLease { until } => {
                    let now = crate::rate_control::now_epoch();
                    atomic_json(&directory.join("add-lease.json"), &until.clamp(0, now + 10))
                }
                Control::AddTarget { id, path } => {
                    if state.addition.as_ref().is_none_or(|reply| reply.id != id) {
                        let result = if monitor_finished || !accepting || !state.can_add {
                            Err(anyhow::anyhow!("This run is stopping or has finished"))
                        } else {
                            crate::executor::append::add(directory, session, &exe, &path)
                        };
                        state.addition = Some(super::Addition {
                            id,
                            error: result.err().map(|error| format!("{error:#}")),
                        });
                    }
                    changed = true;
                    Ok(())
                }
                Control::Interrupt => {
                    accepting = false;
                    let _ = interrupts.send(());
                    Ok(())
                }
                Control::MonitorSize { rows, cols } => {
                    atomic_json(&directory.join("monitor-size.json"), &(rows, cols))
                }
                Control::Resize { worker, rows, cols } => workers
                    .get_mut(worker)
                    .map_or(Ok(()), |worker| worker.resize(rows, cols)),
                Control::Input { worker, bytes } => {
                    if let Some(worker) = workers.get_mut(worker).filter(|worker| !worker.finished)
                    {
                        return worker.write(&bytes);
                    } else {
                        Ok(())
                    }
                }
                Control::Scroll { worker, delta } => {
                    if let Some(worker) = workers.get(worker) {
                        worker.scroll(delta);
                    }
                    Ok(())
                }
            };
            result.map(|()| true)
        })?;
        let can_add = accepting
            && !monitor_finished
            && !session.monitor.stop_file.try_exists()?
            && crate::rate_control::now_epoch() < session.monitor.deadline_epoch
            && directory.join("append.json").try_exists()?;
        changed |= state.can_add != can_add;
        state.can_add = can_add;
        for (index, worker) in workers.iter_mut().enumerate() {
            if let Some(success) = worker.poll()? {
                let marker = session
                    .monitor
                    .marker_dir
                    .join(format!("worker-done-{index}"));
                if !marker.try_exists()? {
                    fs::write(&marker, b"")?;
                    if !success {
                        state.failure = Some(format!(
                            "Worker {} exited unexpectedly; see its log pane",
                            index + 1
                        ));
                    }
                }
                changed = true;
            }
            changed |= worker.changed();
            let idle = directory.join("queue").join(format!("idle-{index}"));
            if worker.finished
                && !monitor_finished
                && idle.try_exists()?
                && !session.monitor.stop_file.try_exists()?
                && crate::rate_control::now_epoch() < session.monitor.deadline_epoch
                && fs::read_dir(directory.join("queue"))?
                    .flatten()
                    .any(|entry| entry.file_name().to_string_lossy().starts_with("pending-"))
            {
                fs::remove_file(
                    session
                        .monitor
                        .marker_dir
                        .join(format!("worker-done-{index}")),
                )?;
                fs::remove_file(idle)?;
                worker.respawn(&session.workers[index])?;
                finished_at = None;
                changed = true;
            }
            changed |=
                state.workers[index].target != current_target(session, index, worker.finished);
        }
        let all_finished = workers.iter().all(|worker| worker.finished);
        if all_finished {
            let since = *finished_at.get_or_insert_with(Instant::now);
            if monitor_finished
                && (workers.iter().all(Worker::drained) || since.elapsed() > Duration::from_secs(2))
            {
                break;
            }
        }
        if changed || snapshot_pending {
            state.workers = worker_snapshots(&workers, session);
            snapshot_pending = match atomic_json(&directory.join("snapshot.json"), &state) {
                Ok(()) => false,
                Err(error) => {
                    // 表示先の障害で PTY を破棄せず、次の周回で最新の画面を公開し直す。
                    if !snapshot_pending {
                        use std::io::Write;
                        let _ = writeln!(std::io::stderr(), "Cannot publish snapshot: {error:#}");
                    }
                    true
                }
            };
        }
    }
    let summary = crate::executor::collect_run_summary(&session.monitor.marker_dir);
    state.summary.push(summary.describe(session.monitor.total));
    let errors_written =
        match crate::executor::write_errors_file(&session.monitor.report_dir, &summary.errors) {
            Ok(written) => written,
            Err(error) => {
                // 補足ファイルの保存失敗で集計や実行資産の片付けを中断しない。
                use std::io::Write;
                let warning = format!("Warning: cannot save error list: {error:#}");
                let _ = writeln!(std::io::stderr(), "{warning}");
                state.summary.push(warning);
                false
            }
        };
    state.summary.extend(summary.error_lines(errors_written));
    if session.save_interrupted {
        let store = crate::resume::ResumeStore::load_or_warn(&crate::resume::resume_path(
            &session.state_file,
        ));
        let count = session
            .targets
            .iter()
            .filter_map(|path| store.get(&session.monitor.agent, path))
            .filter(|entry| entry.interrupted_at >= session.started_at)
            .count();
        if count > 0 {
            state.summary.push(format!(
                "Saved {count} interrupted sessions — run the same command again to continue"
            ));
        }
    }
    state.workers = worker_snapshots(&workers, session);
    state.finished = true;
    crate::executor::finish_logs(&session.monitor.report_dir);
    atomic_json(&directory.join("snapshot.json"), &state)?;
    Ok(())
}

fn current_target(session: &Session, worker: usize, finished: bool) -> Option<std::path::PathBuf> {
    if finished {
        return None;
    }
    let task = fs::read_to_string(
        session
            .monitor
            .marker_dir
            .join(format!("worker-task-{worker}")),
    )
    .ok()?;
    let index = task.parse::<usize>().ok()?.checked_sub(1)?;
    session.targets.get(index).cloned()
}

fn worker_snapshots(workers: &[Worker], session: &Session) -> Vec<super::Panel> {
    workers
        .iter()
        .enumerate()
        .map(|(index, worker)| {
            let mut panel = worker.snapshot();
            panel.target = current_target(session, index, worker.finished);
            panel
        })
        .collect()
}

/// 動作中だけ要るファイル（プロンプト・実行スクリプト・env の値を含むもの）を消す。
///
/// `session.json` は終わった実行への再接続（`attach`）でも読むので残し、env の値を前置きした
/// ai-usage のコマンドだけを外す。
pub(crate) fn cleanup_run_files(directory: &Path) {
    for name in ["tasks", "queue"] {
        let _ = fs::remove_dir_all(directory.join(name));
    }
    let session_path = directory.join("session.json");
    if let Ok(mut session) = read_json::<Session>(&session_path)
        && session.monitor.ai_usage.take().is_some()
    {
        let _ = atomic_json(&session_path, &session);
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("prompt-")
            || name == "resume-prompt.txt"
            || name == "append.json"
            || name == "monitor.json"
            || name == "add-lease.json"
            || name.starts_with("worker-")
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// 保留した入力を残し、適用済みまたは不正な要求だけをキューから取り除く。
fn process_controls(
    directory: &Path,
    mut apply: impl FnMut(Control) -> Result<bool>,
) -> Result<()> {
    let mut controls =
        fs::read_dir(directory.join("controls"))?.collect::<std::io::Result<Vec<_>>>()?;
    controls.sort_by_key(|entry| entry.file_name());
    let mut blocked_inputs = std::collections::HashSet::new();
    let mut attempted = 0;
    for entry in controls
        .into_iter()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
    {
        if attempted >= 128 {
            break;
        }
        let action = (|| -> Result<Control> {
            anyhow::ensure!(
                entry.metadata()?.len() <= 65536,
                "Control request is too large"
            );
            read_json(&entry.path())
        })();
        let action = match action {
            Ok(action) => action,
            Err(error) => {
                let _ = fs::remove_file(entry.path());
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "Ignoring invalid control: {error:#}");
                continue;
            }
        };
        let input_worker = match &action {
            Control::Input { worker, .. } => Some(*worker),
            _ => None,
        };
        // 同じワーカーの入力順は保ち、詰まった入力の後ろにある停止・リサイズや
        // 他ワーカーの入力は処理する。保留した要求は 128 件の上限に数えない。
        if input_worker.is_some_and(|worker| blocked_inputs.contains(&worker)) {
            continue;
        }
        attempted += 1;
        let result = apply(action);
        if matches!(result, Ok(false)) {
            if let Some(worker) = input_worker {
                blocked_inputs.insert(worker);
            }
            continue;
        }
        fs::remove_file(entry.path())?;
        if let Err(error) = result {
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "Control failed: {error:#}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_session(directory: &Path) -> Session {
        Session {
            monitor: crate::monitor::Manifest {
                agent: "test".into(),
                command: "test-agent".into(),
                inference: Default::default(),
                reset: String::new(),
                total: 1,
                worker_count: 1,
                deadline_epoch: chrono::Utc::now().timestamp() + 60,
                marker_dir: directory.join("markers"),
                session: "test".into(),
                stop_file: directory.join("stop"),
                report_dir: directory.to_path_buf(),
                threshold: 95,
                ai_usage: None,
            },
            workers: vec![directory.join("worker-0.sh")],
            state_file: directory.join("state.json"),
            started_at: chrono::Local::now().fixed_offset(),
            targets: Vec::new(),
            save_interrupted: false,
        }
    }

    #[tokio::test]
    async fn startup_preparation_failure_does_not_release_workers() {
        let temporary = tempfile::tempdir().unwrap();
        let directory = temporary.path();
        let session = test_session(directory);
        fs::write(
            &session.workers[0],
            "while [ ! -f \"$(dirname \"$0\")/start\" ]; do sleep 0.01; done\n",
        )
        .unwrap();
        fs::create_dir(directory.join("monitor.json")).unwrap();
        assert!(supervise(directory, &session).await.is_err());
        assert!(!directory.join("start").exists());
    }

    /// 終わった実行に env の値を残さない。`session.json` は再接続で読むので、値を含む
    /// コマンドだけを外して残す。
    #[test]
    fn finished_runs_keep_no_environment_values() {
        let temporary = tempfile::tempdir().unwrap();
        let directory = temporary.path();
        let secret = "secret-value";
        let command = |args: &str| format!("TOKEN='{secret}' 'ai-usage' {args}");
        let mut session = test_session(directory);
        session.targets = vec!["/work/first".into()];
        session.monitor.ai_usage = Some(crate::monitor::AiUsageCommands {
            refresh: command("'--json'"),
            statusline: command("'--statusline'"),
            disk: command("'--disk' '--json'"),
            live: command("'--json' '--refresh'"),
            profile: "Work".into(),
            provider: "claude".into(),
            cache_file: directory.join("ai-usage-cache.json"),
        });
        atomic_json(&directory.join("session.json"), &session).unwrap();
        session
            .monitor
            .write(&directory.join("monitor.json"))
            .unwrap();
        for name in ["tasks", "queue", "markers"] {
            fs::create_dir(directory.join(name)).unwrap();
        }
        for name in [
            "append.json",
            "add-lease.json",
            "prompt-1.txt",
            "resume-prompt.txt",
            "worker-0.sh",
            "tasks/task-0001.sh",
            "queue/pending-0001",
        ] {
            fs::write(directory.join(name), secret).unwrap();
        }
        for name in ["runner.log", "snapshot.json", "markers/done-1"] {
            fs::write(directory.join(name), "{}").unwrap();
        }

        cleanup_run_files(directory);

        let mut left: Vec<String> = fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["markers", "runner.log", "session.json", "snapshot.json"]
        );
        let text = fs::read_to_string(directory.join("session.json")).unwrap();
        assert!(!text.contains(secret), "{text}");
        let kept: Session = read_json(&directory.join("session.json")).unwrap();
        assert_eq!(kept.targets, session.targets);
        assert_eq!(kept.monitor.ai_usage, None);
        assert_eq!(kept.monitor.report_dir, session.monitor.report_dir);
    }

    #[test]
    fn worker_targets_follow_task_numbers_and_clear_on_completion() {
        let temporary = tempfile::tempdir().unwrap();
        let mut session = test_session(temporary.path());
        session.targets = vec!["/work/first".into(), "/work/日本語 project".into()];
        fs::create_dir(&session.monitor.marker_dir).unwrap();
        let marker = session.monitor.marker_dir.join("worker-task-0");
        assert_eq!(current_target(&session, 0, false), None);
        for (task, expected) in [
            ("0001", Some(session.targets[0].clone())),
            ("0002", Some(session.targets[1].clone())),
            ("0", None),
            ("0003", None),
            ("invalid", None),
        ] {
            fs::write(&marker, task).unwrap();
            assert_eq!(current_target(&session, 0, false), expected);
        }
        fs::write(&marker, "0001").unwrap();
        assert_eq!(current_target(&session, 0, true), None);
        assert_eq!(current_target(&session, 1, false), None);
        fs::remove_file(marker).unwrap();
        assert_eq!(current_target(&session, 0, false), None);
    }

    #[test]
    fn full_input_queue_keeps_order_without_blocking_other_controls() {
        let temporary = tempfile::tempdir().unwrap();
        fs::create_dir(temporary.path().join("controls")).unwrap();
        for sequence in 0..256u16 {
            atomic_json(
                &temporary
                    .path()
                    .join(format!("controls/{sequence:04}.json")),
                &Control::Input {
                    worker: 0,
                    bytes: sequence.to_be_bytes().to_vec(),
                },
            )
            .unwrap();
        }
        atomic_json(
            &temporary.path().join("controls/other.json"),
            &Control::Input {
                worker: 1,
                bytes: b"other".to_vec(),
            },
        )
        .unwrap();
        atomic_json(
            &temporary.path().join("controls/resize.json"),
            &Control::Resize {
                worker: 1,
                rows: 17,
                cols: 53,
            },
        )
        .unwrap();
        for index in 0..2 {
            atomic_json(
                &temporary.path().join(format!("controls/stop-{index}.json")),
                &Control::Interrupt,
            )
            .unwrap();
        }
        let (mut attempts, mut other_inputs, mut resizes, mut interrupts) = (0, 0, 0, 0);
        process_controls(temporary.path(), |action| match action {
            Control::Input { worker: 0, .. } => {
                attempts += 1;
                Ok(false)
            }
            Control::Input { worker: 1, bytes } => {
                assert_eq!(bytes, b"other");
                other_inputs += 1;
                Ok(true)
            }
            Control::Resize { .. } => {
                resizes += 1;
                Ok(true)
            }
            Control::Interrupt => {
                interrupts += 1;
                Ok(true)
            }
            _ => panic!("予期しない操作"),
        })
        .unwrap();
        assert_eq!((attempts, other_inputs, resizes, interrupts), (1, 1, 1, 2));
        let mut received = Vec::new();
        for _ in 0..2 {
            process_controls(temporary.path(), |action| {
                let Control::Input { worker: 0, bytes } = action else {
                    panic!("入力だけが残るはず")
                };
                received.push(u16::from_be_bytes(bytes.try_into().unwrap()));
                Ok(true)
            })
            .unwrap();
        }
        assert_eq!(received, (0..256).collect::<Vec<_>>());
        assert_eq!(
            fs::read_dir(temporary.path().join("controls"))
                .unwrap()
                .count(),
            0
        );
    }
}
