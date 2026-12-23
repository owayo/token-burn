use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use colored::Colorize;
use serde::Deserialize;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::{Config, Scan};
use crate::platform::path_key;

#[derive(Debug, Clone)]
pub struct ResolvedTarget {
    pub directory: std::path::PathBuf,
    pub display_name: String,
    pub prompt: String,
    pub visibility: Visibility,
    pub defer: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Visibility {
    Public,
    Private,
    Unknown,
}

impl std::fmt::Display for Visibility {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Visibility::Public => write!(f, "PUBLIC"),
            Visibility::Private => write!(f, "PRIVATE"),
            Visibility::Unknown => write!(f, "UNKNOWN"),
        }
    }
}

#[derive(Debug, Deserialize)]
struct GhRepo {
    name: String,
    visibility: String,
}

pub async fn resolve_targets(
    config: &Config,
    agent: &crate::config::RuntimeAgent,
) -> Result<Vec<ResolvedTarget>> {
    // 優先順位: ターゲット個別プロンプト > エージェント個別プロンプト > グローバル既定値
    let effective_default = agent.prompt.as_deref().unwrap_or(&config.prompts.default);
    let default_prompt = config.resolve_prompt(effective_default)?;
    let mut targets: Vec<ResolvedTarget> = Vec::new();
    // 同じディレクトリが複数の scan や [[targets]] に、別の綴りで現れても 1 件にまとめる。
    let mut positions: HashMap<String, usize> = HashMap::new();

    for scan in &config.scan {
        let mut scanned = scan_directories(scan).await?;
        for mut target in scanned.drain(..) {
            if target.prompt.is_empty() {
                target.prompt.clone_from(&default_prompt);
            }
            match positions.entry(path_key(&target.directory)) {
                Entry::Occupied(position) => {
                    // 可視性だけは Unknown より具体的な値を優先して更新する。
                    let existing = &mut targets[*position.get()];
                    if existing.visibility == Visibility::Unknown {
                        existing.visibility = target.visibility;
                    }
                }
                Entry::Vacant(position) => {
                    position.insert(targets.len());
                    targets.push(target);
                }
            }
        }
    }

    for target in &config.targets {
        let path = crate::config::resolve_directory(&target.directory)?;
        if !path.exists() {
            eprintln!(
                "{}: {} does not exist, skipping",
                "Warning".yellow(),
                target.directory
            );
            continue;
        }
        if !path.is_dir() {
            eprintln!(
                "{}: {} is not a directory, skipping",
                "Warning".yellow(),
                target.directory
            );
            continue;
        }
        let display_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| target.directory.clone());

        let prompt_value = target.prompt.as_deref().unwrap_or(effective_default);
        let prompt = config.resolve_prompt(prompt_value)?;

        let key = path_key(&path);
        let new_target = ResolvedTarget {
            directory: path,
            display_name,
            prompt,
            visibility: Visibility::Unknown,
            defer: target.defer,
        };

        match positions.entry(key) {
            Entry::Occupied(position) => {
                // スキャンで得た可視性を維持したまま上書きする
                let existing = &mut targets[*position.get()];
                *existing = ResolvedTarget {
                    visibility: existing.visibility.clone(),
                    ..new_target
                };
            }
            Entry::Vacant(position) => {
                position.insert(targets.len());
                targets.push(new_target);
            }
        }
    }

    if targets.is_empty() {
        anyhow::bail!("No targets found");
    }

    // `defer = true` のターゲットを末尾に寄せる。
    // sort_by_key は安定ソートなので、scan の Visibility 順や [[targets]] の追加順は
    // それぞれのグループ (defer=false / defer=true) 内で維持される。
    targets.sort_by_key(|t| t.defer);

    Ok(targets)
}

/// コマンドラインで渡されたパスの可視性を、`[[scan]]` の `username` ごとのリポジトリ一覧と
/// `origin` から決める。どの `username` のリポジトリでもなければ `Unknown` のまま残す。
pub async fn resolve_visibility(config: &Config, targets: &mut [ResolvedTarget]) {
    let mut usernames: Vec<&str> = Vec::new();
    for username in config.scan.iter().filter_map(|s| s.username.as_deref()) {
        if !usernames.iter().any(|u| u.eq_ignore_ascii_case(username)) {
            usernames.push(username);
        }
    }
    for username in usernames {
        let visibility_map = visibility_map_or_warn(username).await;
        for target in targets.iter_mut() {
            if let Some(visibility) = owned_visibility(&target.directory, username, &visibility_map)
            {
                target.visibility = visibility;
            }
        }
    }
}

/// `username` のリポジトリなら、その可視性。
fn owned_visibility(
    path: &Path,
    username: &str,
    visibility_map: &HashMap<String, Visibility>,
) -> Option<Visibility> {
    let remote_url = read_origin_url(path).ok()??;
    if !remote_belongs_to_username(&remote_url, username) {
        return None;
    }
    let repo = extract_remote_repo(&remote_url)?.to_ascii_lowercase();
    visibility_map.get(&repo).cloned()
}

async fn visibility_map_or_warn(username: &str) -> HashMap<String, Visibility> {
    fetch_visibility_map(username).await.unwrap_or_else(|e| {
        eprintln!(
            "{}: Failed to fetch repo visibility: {}",
            "Warning".yellow(),
            e
        );
        HashMap::new()
    })
}

async fn scan_directories(scan: &Scan) -> Result<Vec<ResolvedTarget>> {
    let visibility_map = match &scan.username {
        Some(username) => visibility_map_or_warn(username).await,
        None => HashMap::new(),
    };

    let mut results = Vec::new();

    for base_dir in &scan.base_dirs {
        let base_path = crate::config::resolve_directory(base_dir)?;
        if !base_path.exists() {
            eprintln!(
                "{}: {} does not exist, skipping",
                "Warning".yellow(),
                base_dir
            );
            continue;
        }
        find_repos(&base_path, scan, &visibility_map, &mut results)?;
    }

    if scan.public_first {
        results.sort_by(|a, b| a.visibility.cmp(&b.visibility));
    }

    Ok(results)
}

fn find_repos(
    dir: &Path,
    scan: &Scan,
    visibility_map: &HashMap<String, Visibility>,
    results: &mut Vec<ResolvedTarget>,
) -> Result<()> {
    // 読めないディレクトリはスキップして走査を続ける。存在しない base_dir や
    // 取得に失敗した DirEntry、remote を取れないリポジトリと同じく「警告して継続」で
    // 揃える。ここだけエラーを伝播していたため、権限の無い中間ディレクトリが
    // 1 つあるだけで（そのディレクトリ自体はスキャン対象ですらないのに）
    // run / list がリポジトリを 1 件も処理せず中断していた。
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            eprintln!(
                "{}: failed to read directory {}: {}, skipping",
                "Warning".yellow(),
                dir.display(),
                e
            );
            return Ok(());
        }
    };

    for entry in entries {
        // 走査中の `readdir` 失敗（マウント断・削除・ACL 変更）を黙って捨てない。
        // 握り潰すとそのリポジトリが警告も無く対象から消え、`Found N repositories`
        // の N が静かに減るだけで理由を追えなくなる。他の経路（base_dir 不在・
        // read_dir 自体の失敗・git 不在・remote 取得失敗）と同じく警告して継続する。
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                eprintln!(
                    "{}: failed to read an entry in {}: {}, skipping",
                    "Warning".yellow(),
                    dir.display(),
                    e
                );
                continue;
            }
        };
        let path = entry.path();
        // シンボリックリンクの追跡による無限再帰を防止
        if path.is_symlink() || !path.is_dir() {
            continue;
        }

        let dir_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        if scan.exclude.contains(&dir_name) || dir_name.starts_with('.') {
            continue;
        }

        if path.join(".git").exists() {
            // 処理済みの記録と runner への引き継ぎは JSON なので、UTF-8 で書けないパスは
            // 扱えない。1 件でも混ざると引き継ぎに失敗し、ほかのリポジトリも処理できない。
            if path.to_str().is_none() {
                eprintln!(
                    "{}: {} is not valid UTF-8, skipping",
                    "Warning".yellow(),
                    path.display()
                );
                continue;
            }
            if let Some(target) = check_repo(&path, &dir_name, scan, visibility_map) {
                results.push(target);
            }
        } else if scan.recursive {
            find_repos(&path, scan, visibility_map, results)?;
        }
    }

    Ok(())
}

/// `git -C <dir> <args...>` を実行して出力を返す。パスは `OsStr` のまま渡す。
///
/// 起動自体に失敗した場合（`git` が PATH に無い、記述子が足りない等）は、1 プロセスにつき
/// 1 回だけ警告を出す。ここを黙って `None` にすると、`[[scan]]` に `username` がある構成では
/// 全リポジトリが対象から外れて「No targets found」だけが表示され、`repo_last_modified_map` も
/// 空になって「最終更新の古い順」が黙って入力順に劣化する。launchd/cron のような PATH の細い
/// 環境から起動したときに原因の手掛かりがゼロになるのを防ぐ。
fn run_git_capture(dir: &Path, args: &[&str]) -> Option<std::process::Output> {
    match std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
    {
        Ok(output) => Some(output),
        Err(e) => {
            warn_git_unavailable_once(&e);
            None
        }
    }
}

/// `git` を起動できない旨の警告を 1 プロセスにつき 1 回だけ出す。
/// リポジトリごとに出すと数百行のノイズになるため抑制する。
fn warn_git_unavailable_once(error: &std::io::Error) {
    use std::sync::Once;
    static WARNED: Once = Once::new();
    WARNED.call_once(|| {
        let message = if error.kind() == std::io::ErrorKind::NotFound {
            "git が PATH に見つかりません。可視性の判定と最終更新日時の取得をスキップします"
                .to_string()
        } else {
            format!(
                "git を起動できず、可視性か最終更新日時を取得できないリポジトリがあります: {error}"
            )
        };
        eprintln!("{}: {message}", "Warning".yellow());
    });
}

fn check_repo(
    path: &Path,
    dir_name: &str,
    scan: &Scan,
    visibility_map: &HashMap<String, Visibility>,
) -> Option<ResolvedTarget> {
    let remote_url = match read_origin_url(path) {
        Ok(url) => url,
        // `username` 指定時は owner を照合できないので対象から外す。ほかの経路（読めない
        // ディレクトリ・DirEntry の取得失敗・git 不在）と同じく、黙って消さずに警告する。
        // `username` 未指定なら origin は可視性の照合にしか使わず（照合表も空）、外さない。
        Err(reason) if scan.username.is_some() => {
            eprintln!("{}: {}, skipping", "Warning".yellow(), reason);
            return None;
        }
        Err(_) => None,
    };

    if let Some(username) = &scan.username {
        let remote_url = remote_url.as_deref()?;
        if !remote_belongs_to_username(remote_url, username) {
            return None;
        }
    }

    // `username` 未指定の通常スキャンでは `origin` がなくても対象に含める。
    let visibility = if let Some(remote_url) = remote_url.as_deref() {
        let visibility_key = extract_remote_repo(remote_url)
            .unwrap_or_else(|| dir_name.to_string())
            .to_ascii_lowercase();
        visibility_map
            .get(&visibility_key)
            .cloned()
            .unwrap_or(Visibility::Unknown)
    } else {
        Visibility::Unknown
    };

    Some(ResolvedTarget {
        directory: path.to_path_buf(),
        display_name: dir_name.to_string(),
        prompt: String::new(),
        visibility,
        defer: false,
    })
}

/// `git remote get-url` が「その名前の remote が無い」ときの終了コード（git 2.30 以降）。
/// それより古い git は 128 で終わるので、origin が無いリポジトリも警告してから外す。
const GIT_NO_SUCH_REMOTE_EXIT: i32 = 2;

/// `origin` remote の URL を読む。
///
/// `origin` が無いだけなら `Ok(None)`。git 自体が失敗した（`.git/config` の破損、
/// `detected dubious ownership` 等。終了コード 128）ときは、パスと git のエラー出力の 1 行目を
/// 添えた理由を `Err` で返す。両者を同じ「origin 無し」に潰すと、`username` 指定時に壊れた
/// リポジトリが警告も無く対象から消え、`Found N repositories` の N が減るだけで原因を追えない。
/// git を起動できない場合は [`run_git_capture`] が警告済みなので `Ok(None)`。
fn read_origin_url(path: &Path) -> Result<Option<String>, String> {
    // パスは `OsStr` のまま渡す。`to_string_lossy()` は不正な UTF-8 バイトを U+FFFD へ
    // 置換するため、非 UTF-8 のディレクトリ名では存在しないパスを git に渡すことになり、
    // `username` 指定時はそのリポジトリが黙って対象から消える。`repo_last_modified` は
    // すでに `.arg(dir)` で正しく渡しており、ここだけ振る舞いが食い違っていた。
    let Some(output) = run_git_capture(path, &["remote", "get-url", "origin"]) else {
        return Ok(None);
    };
    if output.status.success() {
        return Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        ));
    }
    if output.status.code() == Some(GIT_NO_SUCH_REMOTE_EXIT) {
        return Ok(None);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let summary = stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no error output");
    let status = output
        .status
        .code()
        .map_or_else(|| output.status.to_string(), |code| code.to_string());
    Err(format!(
        "failed to read the origin remote of {} (git exited with {status}: {summary})",
        path.display()
    ))
}

fn remote_belongs_to_username(remote_url: &str, username: &str) -> bool {
    extract_remote_owner(remote_url)
        .map(|owner| owner.eq_ignore_ascii_case(username))
        .unwrap_or(false)
}

fn extract_remote_owner(remote_url: &str) -> Option<String> {
    extract_remote_owner_and_repo(remote_url).map(|(owner, _)| owner)
}

fn extract_remote_repo(remote_url: &str) -> Option<String> {
    extract_remote_owner_and_repo(remote_url).map(|(_, repo)| repo)
}

fn extract_remote_owner_and_repo(remote_url: &str) -> Option<(String, String)> {
    let trimmed = remote_url.trim().trim_end_matches('/');
    let trimmed = trimmed.strip_suffix(".git").unwrap_or(trimmed);

    // URL 形式 (scheme://host/path) と scp 形式 ([user@]host:path) を一段に正規化する。
    // 判定は git と同じ順にする。`scheme://` で始まれば URL、そうでなければ「最初の `:` より
    // 前に `/` が無い」ものだけを scp 形式とし、それ以外（`./dir:x` や `/abs/dir:x`）は
    // ローカルのパス。user は省略できる（`~/.ssh/config` の Host 別名を使った
    // `gh-work:owner/repo.git` 等）。
    let path_part: &str = if let Some(after_scheme) = strip_url_scheme(trimmed) {
        let (_, path) = after_scheme.split_once('/')?;
        path
    } else if let Some((host_part, rest)) = trimmed.split_once(':')
        && !host_part.is_empty()
        && !host_part.contains('/')
    {
        rest
    } else {
        return None;
    };

    // GitLab のサブグループ (group/subgroup/repo) にも対応するため、末尾 2 セグメントを
    // owner / repo として採用する。GitHub の owner/repo はそのまま 2 セグメントとして扱う。
    let segments: Vec<&str> = path_part.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() < 2 {
        return None;
    }
    let repo = segments[segments.len() - 1];
    let owner = segments[segments.len() - 2];
    if owner.is_empty() || repo.is_empty() {
        return None;
    }
    Some((owner.to_string(), repo.to_string()))
}

/// `scheme://` で始まる URL なら、`://` より後ろを返す。
///
/// scheme は git の `is_url` と同じく `[A-Za-z0-9][A-Za-z0-9+.-]*` に限る。`://` を含むだけで
/// URL とみなすと、scp 形式のパスの中の `://`（`git@host:cache://owner/repo`）を URL の
/// 始まりと読み違える。
fn strip_url_scheme(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once("://")?;
    let mut chars = scheme.chars();
    let valid = chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    valid.then_some(rest)
}

async fn fetch_visibility_map(username: &str) -> Result<HashMap<String, Visibility>> {
    let output = tokio::process::Command::new("gh")
        .args([
            "repo",
            "list",
            username,
            "--json",
            "name,visibility",
            "--limit",
            "1000",
        ])
        .output()
        .await
        .context("Failed to run gh CLI (is gh installed and authenticated?)")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("gh repo list failed: {}", stderr.trim());
    }

    let repos: Vec<GhRepo> =
        serde_json::from_slice(&output.stdout).context("Failed to parse gh output")?;

    Ok(repos
        .into_iter()
        .map(|r| {
            let vis = match r.visibility.to_uppercase().as_str() {
                "PUBLIC" => Visibility::Public,
                "PRIVATE" => Visibility::Private,
                _ => Visibility::Unknown,
            };
            (r.name.to_ascii_lowercase(), vis)
        })
        .collect())
}

/// リポジトリの「最終ファイル変更日時」を返す。
///
/// `git ls-files` が列挙する追跡対象ファイルの mtime の最大値を採用する。
/// ディレクトリを素朴に走査すると `target/` や `node_modules/` のビルド成果物が
/// 混ざり、`cargo build` しただけのリポジトリが「たった今変更された」ように
/// 見えてしまう。追跡対象に限定すればビルド成果物と `.gitignore` 対象は自然に
/// 除外され、未コミットの編集は mtime としてそのまま拾える。
///
/// git が使えない・追跡ファイルが無い・全ファイルの stat に失敗した場合は `None`。
pub fn repo_last_modified(dir: &Path) -> Option<DateTime<Utc>> {
    let output = run_git_capture(dir, &["ls-files", "-z"])?;
    if !output.status.success() {
        return None;
    }

    let mut newest: Option<SystemTime> = None;
    for entry in output.stdout.split(|b| *b == 0) {
        if entry.is_empty() {
            continue;
        }
        // 非 UTF-8 のファイル名は稀なので、最大値の候補から外すだけに留める
        let Ok(name) = std::str::from_utf8(entry) else {
            continue;
        };
        // シンボリックリンクはリンク自体の mtime を見る（リンク先を追わない）
        let Ok(meta) = std::fs::symlink_metadata(dir.join(name)) else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if newest.is_none_or(|current| modified > current) {
            newest = Some(modified);
        }
    }

    newest.map(DateTime::<Utc>::from)
}

/// 同時に起動する `git` の数。
///
/// 子プロセス 1 つにつき、出力を受けるパイプなどで数個の記述子を使う。全リポジトリ分を一度に
/// 起動していた頃は、macOS の既定の上限（`ulimit -n` が 256）だと 200 件のうち 60 件ほどしか
/// 起動できず、残りは最終更新日時が分からないリポジトリとして末尾へ回っていた。
const GIT_CONCURRENCY: usize = 16;

/// 各ターゲットの最終ファイル変更日時をまとめて取得する。
///
/// 1 リポジトリあたり `git ls-files` の子プロセス起動が必要で、ターゲットが数十件に
/// なると逐次実行では体感できる待ちになるため、blocking タスクとして並行に走らせる。
/// 取得できなかったリポジトリはマップに載らない。
pub async fn repo_last_modified_map(
    dirs: &[std::path::PathBuf],
) -> HashMap<PathBuf, DateTime<Utc>> {
    map_blocking(dirs.to_vec(), GIT_CONCURRENCY, |dir| {
        let modified = repo_last_modified(&dir)?;
        Some((dir, modified))
    })
    .await
    .into_iter()
    .flatten()
    .collect()
}

/// `items` のそれぞれに `work` を、同時に `limit` 件までの blocking タスクで適用する。
/// 結果は終わった順に並ぶ。
async fn map_blocking<T: Send + 'static, R: Send + 'static>(
    items: Vec<T>,
    limit: usize,
    work: impl Fn(T) -> R + Clone + Send + 'static,
) -> Vec<R> {
    let mut items = items.into_iter();
    let mut running = tokio::task::JoinSet::new();
    let mut results = Vec::new();
    loop {
        while running.len() < limit
            && let Some(item) = items.next()
        {
            let work = work.clone();
            running.spawn_blocking(move || work(item));
        }
        match running.join_next().await {
            Some(Ok(result)) => results.push(result),
            Some(Err(_)) => {}
            None => return results,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Agent, Config, Prompts, Settings, Target};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn extract_remote_owner_parses_https_url() {
        let owner = extract_remote_owner("https://github.com/owayo/token-burn.git");
        assert_eq!(owner.as_deref(), Some("owayo"));
    }

    #[test]
    fn extract_remote_owner_parses_scp_style_ssh_url() {
        let owner = extract_remote_owner("git@github.com:owayo/token-burn.git");
        assert_eq!(owner.as_deref(), Some("owayo"));
    }

    #[test]
    fn extract_remote_repo_parses_remote_url() {
        let repo = extract_remote_repo("https://github.com/owayo/token-burn.git");
        assert_eq!(repo.as_deref(), Some("token-burn"));
    }

    #[test]
    fn remote_belongs_to_username_requires_exact_owner_match() {
        let remote = "https://github.com/some-user/token-burn.git";
        assert!(remote_belongs_to_username(remote, "some-user"));
        assert!(remote_belongs_to_username(remote, "Some-User"));
        assert!(!remote_belongs_to_username(remote, "user"));
    }

    #[test]
    fn remote_belongs_to_username_returns_false_for_unparseable_remote() {
        assert!(!remote_belongs_to_username(
            "/home/user/projects/my-repo",
            "some-user",
        ));
    }

    #[test]
    fn extract_remote_owner_without_git_suffix() {
        // .git サフィックスなしでも正しくパースされる
        let owner = extract_remote_owner("https://github.com/owayo/token-burn");
        assert_eq!(owner.as_deref(), Some("owayo"));
    }

    #[test]
    fn extract_remote_repo_without_git_suffix() {
        let repo = extract_remote_repo("https://github.com/owayo/token-burn");
        assert_eq!(repo.as_deref(), Some("token-burn"));
    }

    #[test]
    fn extract_remote_owner_with_trailing_slash() {
        let owner = extract_remote_owner("https://github.com/owayo/token-burn/");
        assert_eq!(owner.as_deref(), Some("owayo"));
    }

    #[test]
    fn extract_remote_owner_scp_style_without_git_suffix() {
        let owner = extract_remote_owner("git@github.com:owayo/token-burn");
        assert_eq!(owner.as_deref(), Some("owayo"));
    }

    #[test]
    fn extract_remote_returns_none_for_scp_missing_repo() {
        // owner のみでリポジトリ部分がない場合は None
        assert!(extract_remote_owner_and_repo("git@github.com:owner").is_none());
    }

    #[test]
    fn extract_remote_returns_none_for_empty_owner() {
        assert!(extract_remote_owner_and_repo("https://github.com//repo.git").is_none());
    }

    #[test]
    fn extract_remote_owner_and_repo_handles_gitlab_subgroup_ssh() {
        // GitLab のサブグループを含む SSH URL では末尾 2 セグメント (subgroup/repo) を返す。
        // 直近の親 (subgroup) を owner として扱うことで visibility マップの照合が成立する。
        let parsed =
            extract_remote_owner_and_repo("git@gitlab.example.com:group/subgroup/repo.git");
        assert_eq!(parsed, Some(("subgroup".to_string(), "repo".to_string())));
    }

    #[test]
    fn extract_remote_owner_and_repo_handles_gitlab_subgroup_https() {
        // GitLab のサブグループを含む HTTPS URL でも末尾 2 セグメントを返す。
        let parsed =
            extract_remote_owner_and_repo("https://gitlab.example.com/group/sub/project.git");
        assert_eq!(parsed, Some(("sub".to_string(), "project".to_string())));
    }

    #[test]
    fn extract_remote_owner_and_repo_handles_deeply_nested_subgroup() {
        // 3 段以上のサブグループでも、末尾 2 セグメントが採用される。
        let parsed = extract_remote_owner_and_repo("git@gitlab.example.com:a/b/c/d/repo.git");
        assert_eq!(parsed, Some(("d".to_string(), "repo".to_string())));
    }

    #[test]
    fn extract_remote_owner_and_repo_accepts_scp_style_without_user() {
        // git の scp 形式は `[<user>@]<host>:<path>` で user を省略できる。`~/.ssh/config` の
        // Host 別名（`gh-work:owner/repo.git`）でよく使う。`@` を必須にしていた頃は解析できず、
        // `username` 指定時にそのリポジトリが警告なしで対象から消えていた。
        let owner_repo = Some(("owner".to_string(), "repo".to_string()));
        assert_eq!(
            extract_remote_owner_and_repo("github.com:owner/repo.git"),
            owner_repo
        );
        assert_eq!(
            extract_remote_owner_and_repo("gh-work:owner/repo.git"),
            owner_repo
        );
        assert_eq!(
            extract_remote_owner_and_repo("gitlab.example.com:group/subgroup/repo.git"),
            Some(("subgroup".to_string(), "repo".to_string()))
        );
        // URL 形式の中の `:`（ポート）は scp 形式と取り違えない。
        assert_eq!(
            extract_remote_owner_and_repo("ssh://git@github.com:22/owner/repo.git"),
            owner_repo
        );
        // 逆に scp 形式のパスの中の `://` は URL の始まりではない（`://` の前が scheme の
        // 形をしていない）。
        assert_eq!(
            extract_remote_owner_and_repo("git@example.com:cache://owner/repo.git"),
            owner_repo
        );
    }

    #[test]
    fn extract_remote_owner_and_repo_does_not_read_local_paths_as_scp_style() {
        // 最初の `:` より前に `/` があればローカルのパス（git と同じ判定）。
        assert_eq!(extract_remote_owner_and_repo("./dir:x/repo"), None);
        assert_eq!(extract_remote_owner_and_repo("/abs/dir:x/repo"), None);
        assert_eq!(extract_remote_owner_and_repo("../owner:x/repo.git"), None);
        assert_eq!(extract_remote_owner_and_repo(":owner/repo.git"), None);
    }

    #[test]
    fn repo_last_modified_ignores_untracked_build_artifacts() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let repo_dir = std::env::temp_dir().join(format!("token-burn-mtime-test-{unique}"));
        std::fs::create_dir_all(&repo_dir).expect("test temp dir should be created");

        let status = std::process::Command::new("git")
            .args(["-C", &repo_dir.to_string_lossy(), "init", "--quiet"])
            .status()
            .expect("git init should run");
        assert!(status.success(), "git init should succeed");

        // 追跡対象のソースは十分に古い mtime にする
        let source = repo_dir.join("src.txt");
        std::fs::write(&source, "hello").expect("source file should be written");
        let status = std::process::Command::new("git")
            .args(["-C", &repo_dir.to_string_lossy(), "add", "src.txt"])
            .status()
            .expect("git add should run");
        assert!(status.success(), "git add should succeed");

        let old = SystemTime::now() - std::time::Duration::from_secs(60 * 60 * 24 * 30);
        let old_file = std::fs::File::options()
            .write(true)
            .open(&source)
            .expect("source file should reopen");
        old_file
            .set_modified(old)
            .expect("source mtime should be adjustable");
        drop(old_file);

        // 未追跡のビルド成果物は「たった今」変更されたことにする
        let artifacts = repo_dir.join("target");
        std::fs::create_dir_all(&artifacts).expect("artifact dir should be created");
        std::fs::write(artifacts.join("binary"), "built").expect("artifact should be written");

        let detected = repo_last_modified(&repo_dir).expect("mtime should be detected");
        let old_utc: DateTime<Utc> = old.into();
        assert_eq!(
            detected.timestamp(),
            old_utc.timestamp(),
            "追跡対象のソースだけが最終変更日時に反映されるべき（ビルド成果物は無視）"
        );

        let _ = std::fs::remove_dir_all(&repo_dir);
    }

    #[test]
    fn repo_last_modified_returns_none_outside_git_repo() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let plain_dir = std::env::temp_dir().join(format!("token-burn-mtime-nogit-{unique}"));
        std::fs::create_dir_all(&plain_dir).expect("test temp dir should be created");
        std::fs::write(plain_dir.join("file.txt"), "x").expect("file should be written");

        assert!(
            repo_last_modified(&plain_dir).is_none(),
            "git 管理外のディレクトリは None を返すべき"
        );

        let _ = std::fs::remove_dir_all(&plain_dir);
    }

    #[test]
    fn check_repo_uses_remote_repo_name_for_visibility_lookup() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let temp_dir = std::env::temp_dir().join(format!("token-burn-check-repo-test-{unique}"));
        std::fs::create_dir_all(&temp_dir).expect("test temp dir should be created");
        let repo_dir = temp_dir.join("local-dir-name");
        std::fs::create_dir_all(&repo_dir).expect("repo dir should be created");

        let status = std::process::Command::new("git")
            .args(["-C", &repo_dir.to_string_lossy(), "init", "--quiet"])
            .status()
            .expect("git init should run");
        assert!(status.success(), "git init should succeed");

        let status = std::process::Command::new("git")
            .args([
                "-C",
                &repo_dir.to_string_lossy(),
                "remote",
                "add",
                "origin",
                "https://github.com/owayo/Token-Burn.git",
            ])
            .status()
            .expect("git remote add should run");
        assert!(status.success(), "git remote add should succeed");

        let scan = Scan {
            base_dirs: vec![],
            recursive: false,
            username: Some("owayo".to_string()),
            public_first: true,
            exclude: vec![],
        };
        let visibility_map = HashMap::from([(String::from("token-burn"), Visibility::Public)]);

        let target = check_repo(&repo_dir, "local-dir-name", &scan, &visibility_map)
            .expect("repository should be detected");
        assert_eq!(target.visibility, Visibility::Public);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn check_repo_without_origin_is_included_when_username_is_not_set() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let temp_dir =
            std::env::temp_dir().join(format!("token-burn-check-no-origin-test-{unique}"));
        std::fs::create_dir_all(&temp_dir).expect("test temp dir should be created");
        let repo_dir = temp_dir.join("local-only-repo");
        std::fs::create_dir_all(&repo_dir).expect("repo dir should be created");

        let status = std::process::Command::new("git")
            .args(["-C", &repo_dir.to_string_lossy(), "init", "--quiet"])
            .status()
            .expect("git init should run");
        assert!(status.success(), "git init should succeed");

        let scan = Scan {
            base_dirs: vec![],
            recursive: false,
            username: None,
            public_first: true,
            exclude: vec![],
        };

        let target = check_repo(&repo_dir, "local-only-repo", &scan, &HashMap::new())
            .expect("repository without origin should still be detected");
        assert_eq!(target.directory, repo_dir);
        assert_eq!(target.display_name, "local-only-repo");
        assert_eq!(target.visibility, Visibility::Unknown);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn resolve_targets_skips_file_targets() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let temp_dir = std::env::temp_dir().join(format!("token-burn-scanner-test-{unique}"));
        std::fs::create_dir_all(&temp_dir).expect("test temp dir should be created");

        let repo_dir = temp_dir.join("repo");
        std::fs::create_dir_all(&repo_dir).expect("repo dir should be created");
        let file_target = temp_dir.join("not-a-dir.txt");
        std::fs::write(&file_target, "dummy").expect("file target should be created");

        let config = Config {
            config_dir: temp_dir.clone(),
            settings: Settings {
                parallelism: 1,
                skip_within: None,
                report_dir: None,
                cleanup_after: None,
                limit: 10,
                rate_limit_threshold: 95,
                dedup_scope: crate::config::DedupScope::Agent,
                resume_interrupted: true,
            },
            prompts: Prompts {
                default: "review".to_string(),
                resume: None,
            },
            agents: vec![Agent {
                name: "agent".to_string(),
                command: vec!["echo".to_string()],
                prompt: None,
                ..Default::default()
            }],
            scan: vec![],
            targets: vec![
                Target {
                    directory: file_target.to_string_lossy().to_string(),
                    prompt: None,
                    defer: false,
                },
                Target {
                    directory: repo_dir.to_string_lossy().to_string(),
                    prompt: Some("target prompt".to_string()),
                    defer: false,
                },
            ],
            ai_usage: None,
        };

        let runtime = config
            .expand_runtime_agents()
            .expect("expand runtime agents");
        let resolved = resolve_targets(&config, &runtime[0])
            .await
            .expect("one valid directory target should remain");
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].directory, repo_dir);
        assert_eq!(resolved[0].display_name, "repo");
        assert_eq!(resolved[0].prompt, "target prompt");

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn resolve_targets_preserves_scan_order_when_target_overrides() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let temp_dir = std::env::temp_dir().join(format!("token-burn-scanner-order-test-{unique}"));
        std::fs::create_dir_all(&temp_dir).expect("test temp dir should be created");

        // スキャン結果を模擬するための3ディレクトリを作成
        let dir_a = temp_dir.join("aaa");
        let dir_b = temp_dir.join("bbb");
        let dir_c = temp_dir.join("ccc");
        std::fs::create_dir_all(&dir_a).expect("dir_a should be created");
        std::fs::create_dir_all(&dir_b).expect("dir_b should be created");
        std::fs::create_dir_all(&dir_c).expect("dir_c should be created");

        // scan 由来の順序（a, b, c）を明示ターゲットで再現して検証する
        let config = Config {
            config_dir: temp_dir.clone(),
            settings: Settings {
                parallelism: 1,
                skip_within: None,
                report_dir: None,
                cleanup_after: None,
                limit: 10,
                rate_limit_threshold: 95,
                dedup_scope: crate::config::DedupScope::Agent,
                resume_interrupted: true,
            },
            prompts: Prompts {
                default: "default prompt".to_string(),
                resume: None,
            },
            agents: vec![Agent {
                name: "agent".to_string(),
                command: vec!["echo".to_string()],
                prompt: Some("agent prompt".to_string()),
                ..Default::default()
            }],
            scan: vec![],
            targets: vec![
                Target {
                    directory: dir_a.to_string_lossy().to_string(),
                    prompt: None,
                    defer: false,
                },
                Target {
                    directory: dir_b.to_string_lossy().to_string(),
                    prompt: Some("override prompt".to_string()),
                    defer: false,
                },
                Target {
                    directory: dir_c.to_string_lossy().to_string(),
                    prompt: None,
                    defer: false,
                },
            ],
            ai_usage: None,
        };

        let runtime = config
            .expand_runtime_agents()
            .expect("expand runtime agents");
        let resolved = resolve_targets(&config, &runtime[0])
            .await
            .expect("three targets should resolve");

        assert_eq!(resolved.len(), 3);
        // 順序は a, b, c のまま維持される
        assert_eq!(resolved[0].directory, dir_a);
        assert_eq!(resolved[1].directory, dir_b);
        assert_eq!(resolved[2].directory, dir_c);
        // bbb は上書きプロンプト、他は agent prompt を使う
        assert_eq!(resolved[0].prompt, "agent prompt");
        assert_eq!(resolved[1].prompt, "override prompt");
        assert_eq!(resolved[2].prompt, "agent prompt");

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn resolve_targets_inplace_override_preserves_visibility() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let temp_dir = std::env::temp_dir().join(format!("token-burn-scanner-vis-test-{unique}"));
        std::fs::create_dir_all(&temp_dir).expect("test temp dir should be created");

        let dir_a = temp_dir.join("aaa");
        let dir_b = temp_dir.join("bbb");
        std::fs::create_dir_all(&dir_a).expect("dir_a should be created");
        std::fs::create_dir_all(&dir_b).expect("dir_b should be created");

        let config = Config {
            config_dir: temp_dir.clone(),
            settings: Settings {
                parallelism: 1,
                skip_within: None,
                report_dir: None,
                cleanup_after: None,
                limit: 10,
                rate_limit_threshold: 95,
                dedup_scope: crate::config::DedupScope::Agent,
                resume_interrupted: true,
            },
            prompts: Prompts {
                default: "default".to_string(),
                resume: None,
            },
            agents: vec![Agent {
                name: "agent".to_string(),
                command: vec!["echo".to_string()],
                prompt: None,
                ..Default::default()
            }],
            scan: vec![],
            // bbb を2回追加し、2回目でプロンプトを上書きする
            targets: vec![
                Target {
                    directory: dir_a.to_string_lossy().to_string(),
                    prompt: None,
                    defer: false,
                },
                Target {
                    directory: dir_b.to_string_lossy().to_string(),
                    prompt: None,
                    defer: false,
                },
                Target {
                    directory: dir_b.to_string_lossy().to_string(),
                    prompt: Some("overridden".to_string()),
                    defer: false,
                },
            ],
            ai_usage: None,
        };

        let runtime = config
            .expand_runtime_agents()
            .expect("expand runtime agents");
        let resolved = resolve_targets(&config, &runtime[0])
            .await
            .expect("targets should resolve");

        // bbb は重複排除されて1件になり、上書きプロンプトが反映される
        assert_eq!(resolved.len(), 2);
        assert_eq!(resolved[0].directory, dir_a);
        assert_eq!(resolved[1].directory, dir_b);
        assert_eq!(resolved[1].prompt, "overridden");

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn resolve_targets_deduplicates_overlapping_scan_results() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let temp_dir = std::env::temp_dir().join(format!("token-burn-scanner-dedup-test-{unique}"));
        std::fs::create_dir_all(&temp_dir).expect("test temp dir should be created");

        let repo_dir = temp_dir.join("dup-repo");
        std::fs::create_dir_all(&repo_dir).expect("repo dir should be created");

        let status = std::process::Command::new("git")
            .args(["-C", &repo_dir.to_string_lossy(), "init", "--quiet"])
            .status()
            .expect("git init should run");
        assert!(status.success(), "git init should succeed");

        let status = std::process::Command::new("git")
            .args([
                "-C",
                &repo_dir.to_string_lossy(),
                "remote",
                "add",
                "origin",
                "https://github.com/owayo/dup-repo.git",
            ])
            .status()
            .expect("git remote add should run");
        assert!(status.success(), "git remote add should succeed");

        let config = Config {
            config_dir: temp_dir.clone(),
            settings: Settings {
                parallelism: 1,
                skip_within: None,
                report_dir: None,
                cleanup_after: None,
                limit: 10,
                rate_limit_threshold: 95,
                dedup_scope: crate::config::DedupScope::Agent,
                resume_interrupted: true,
            },
            prompts: Prompts {
                default: "default prompt".to_string(),
                resume: None,
            },
            agents: vec![Agent {
                name: "agent".to_string(),
                command: vec!["echo".to_string()],
                prompt: None,
                ..Default::default()
            }],
            scan: vec![
                Scan {
                    base_dirs: vec![temp_dir.to_string_lossy().to_string()],
                    recursive: false,
                    username: None,
                    public_first: true,
                    exclude: vec![],
                },
                Scan {
                    base_dirs: vec![temp_dir.to_string_lossy().to_string()],
                    recursive: false,
                    username: None,
                    public_first: true,
                    exclude: vec![],
                },
            ],
            targets: vec![],
            ai_usage: None,
        };

        let runtime = config
            .expand_runtime_agents()
            .expect("expand runtime agents");
        let resolved = resolve_targets(&config, &runtime[0])
            .await
            .expect("targets should resolve");

        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].directory, repo_dir);
        assert_eq!(resolved[0].display_name, "dup-repo");

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    /// 同じリポジトリが、実体のパスとリンク経由のパスの両方から見つかっても 1 件にまとめる。
    /// 別の対象にすると、2 つのワーカーが同じリポジトリを同時に編集する。
    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn resolve_targets_deduplicates_linked_directories() {
        let repo = crate::test_support::LinkedRepo::new();
        let quoted = |path: &Path| serde_json::to_string(&path.to_string_lossy()).unwrap();
        let content = format!(
            r#"
[settings]
parallelism = 1
[prompts]
default = "default prompt"
[[agents]]
name = "agent"
command = ["echo"]
reset_weekday = "monday"
reset_time = "09:00"
timezone = "UTC"
[[scan]]
base_dirs = [{real}]
[[scan]]
base_dirs = [{link}]
[[targets]]
directory = {target}
prompt = "target prompt"
"#,
            real = quoted(repo.real.parent().unwrap()),
            link = quoted(repo.link.parent().unwrap()),
            target = quoted(&repo.link),
        );
        let config = Config::parse(&content, &repo.temporary.path().join("config.toml")).unwrap();
        let runtime = config.expand_runtime_agents().unwrap();

        let resolved = resolve_targets(&config, &runtime[0]).await.unwrap();
        assert_eq!(resolved.len(), 1, "{resolved:?}");
        assert_eq!(resolved[0].prompt, "target prompt");
    }

    /// 明示的なパスの可視性は、`username` のリポジトリのときだけ一覧から決める。
    #[cfg(unix)]
    #[test]
    fn owned_visibility_needs_a_matching_owner_and_repository() {
        let repo = crate::test_support::LinkedRepo::new();
        let map = HashMap::from([("repo".to_string(), Visibility::Public)]);
        assert_eq!(
            owned_visibility(&repo.real, "Some-User", &map),
            Some(Visibility::Public)
        );
        assert_eq!(owned_visibility(&repo.real, "another-user", &map), None);
        assert_eq!(
            owned_visibility(&repo.real, "some-user", &HashMap::new()),
            None
        );
        assert_eq!(
            owned_visibility(repo.temporary.path(), "some-user", &map),
            None
        );
    }

    /// 全リポジトリ分の git を一度に起動すると、記述子の上限で起動に失敗する。
    #[tokio::test(flavor = "current_thread")]
    async fn blocking_work_stays_within_the_limit() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        static PEAK: AtomicUsize = AtomicUsize::new(0);
        let mut results = map_blocking((0..60).collect(), 4, |n: usize| {
            PEAK.fetch_max(RUNNING.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(1));
            RUNNING.fetch_sub(1, Ordering::SeqCst);
            n * 2
        })
        .await;
        results.sort_unstable();
        assert_eq!(results, (0..60).map(|n| n * 2).collect::<Vec<_>>());
        assert!(PEAK.load(Ordering::SeqCst) <= 4);
        assert!(map_blocking(Vec::<usize>::new(), 4, |n| n).await.is_empty());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn resolve_targets_deduplicates_relative_target_and_scan_path() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let temp_dir =
            std::env::temp_dir().join(format!("token-burn-scanner-relative-test-{unique}"));
        std::fs::create_dir_all(&temp_dir).expect("test temp dir should be created");

        let repo_dir = temp_dir.join("repo");
        std::fs::create_dir_all(&repo_dir).expect("repo dir should be created");

        let status = std::process::Command::new("git")
            .args(["-C", &repo_dir.to_string_lossy(), "init", "--quiet"])
            .status()
            .expect("git init should run");
        assert!(status.success(), "git init should succeed");

        let (expected_repo_dir, resolved) = {
            let _cwd_guard = crate::test_support::CwdGuard::switch_to(&temp_dir);
            let expected_repo_dir = std::env::current_dir()
                .expect("cwd should be available")
                .join("repo");

            let config = Config {
                config_dir: temp_dir.clone(),
                settings: Settings {
                    parallelism: 1,
                    skip_within: None,
                    report_dir: None,
                    cleanup_after: None,
                    limit: 10,
                    rate_limit_threshold: 95,
                    dedup_scope: crate::config::DedupScope::Agent,
                    resume_interrupted: true,
                },
                prompts: Prompts {
                    default: "default prompt".to_string(),
                    resume: None,
                },
                agents: vec![Agent {
                    name: "agent".to_string(),
                    command: vec!["echo".to_string()],
                    prompt: None,
                    ..Default::default()
                }],
                scan: vec![Scan {
                    base_dirs: vec![".".to_string()],
                    recursive: false,
                    username: None,
                    public_first: true,
                    exclude: vec![],
                }],
                targets: vec![Target {
                    directory: "repo".to_string(),
                    prompt: Some("target prompt".to_string()),
                    defer: false,
                }],
                ai_usage: None,
            };

            let runtime = config
                .expand_runtime_agents()
                .expect("expand runtime agents");
            let resolved = resolve_targets(&config, &runtime[0]).await;
            (expected_repo_dir, resolved)
        };
        let resolved = resolved.expect("same directory should be deduplicated");

        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].directory, expected_repo_dir);
        assert_eq!(resolved[0].display_name, "repo");
        assert_eq!(resolved[0].prompt, "target prompt");

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn find_repos_skips_symlinks() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let temp_dir =
            std::env::temp_dir().join(format!("token-burn-scanner-symlink-test-{unique}"));
        std::fs::create_dir_all(&temp_dir).expect("test temp dir should be created");

        // 実際のgitリポジトリを作成
        let real_repo = temp_dir.join("real-repo");
        std::fs::create_dir_all(&real_repo).expect("real-repo dir should be created");
        let status = std::process::Command::new("git")
            .args(["-C", &real_repo.to_string_lossy(), "init", "--quiet"])
            .status()
            .expect("git init should run");
        assert!(status.success(), "git init should succeed");

        // シンボリックリンクで同じリポジトリを指す
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&real_repo, temp_dir.join("link-repo"))
                .expect("symlink should be created");
        }

        let scan = Scan {
            base_dirs: vec![temp_dir.to_string_lossy().to_string()],
            recursive: false,
            username: None,
            public_first: true,
            exclude: vec![],
        };

        let config = Config {
            config_dir: temp_dir.clone(),
            settings: Settings {
                parallelism: 1,
                skip_within: None,
                report_dir: None,
                cleanup_after: None,
                limit: 10,
                rate_limit_threshold: 95,
                dedup_scope: crate::config::DedupScope::Agent,
                resume_interrupted: true,
            },
            prompts: Prompts {
                default: "test".to_string(),
                resume: None,
            },
            agents: vec![Agent {
                name: "agent".to_string(),
                command: vec!["echo".to_string()],
                prompt: None,
                ..Default::default()
            }],
            scan: vec![scan],
            targets: vec![],
            ai_usage: None,
        };

        let runtime = config
            .expand_runtime_agents()
            .expect("expand runtime agents");
        let resolved = resolve_targets(&config, &runtime[0]).await;
        let resolved = resolved.expect("resolve should succeed");

        // シンボリックリンクはスキップされ、実ディレクトリのみ検出される
        assert_eq!(
            resolved.len(),
            1,
            "シンボリックリンクはスキップされるべき: {:?}",
            resolved.iter().map(|r| &r.display_name).collect::<Vec<_>>()
        );
        assert_eq!(resolved[0].display_name, "real-repo");

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn resolve_targets_defers_marked_targets_to_end() {
        // defer=true のターゲットは末尾に集まり、defer=false 同士の順序は維持される。
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let temp_dir = std::env::temp_dir().join(format!("token-burn-scanner-defer-test-{unique}"));
        std::fs::create_dir_all(&temp_dir).expect("test temp dir should be created");

        let dir_a = temp_dir.join("aaa");
        let dir_b = temp_dir.join("bbb");
        let dir_c = temp_dir.join("ccc");
        let dir_d = temp_dir.join("ddd");
        for d in [&dir_a, &dir_b, &dir_c, &dir_d] {
            std::fs::create_dir_all(d).expect("dir should be created");
        }

        let config = Config {
            config_dir: temp_dir.clone(),
            settings: Settings {
                parallelism: 1,
                skip_within: None,
                report_dir: None,
                cleanup_after: None,
                limit: 10,
                rate_limit_threshold: 95,
                dedup_scope: crate::config::DedupScope::Agent,
                resume_interrupted: true,
            },
            prompts: Prompts {
                default: "default".to_string(),
                resume: None,
            },
            agents: vec![Agent {
                name: "agent".to_string(),
                command: vec!["echo".to_string()],
                prompt: None,
                ..Default::default()
            }],
            scan: vec![],
            // a (defer), b, c (defer), d の順で定義 → 結果は b, d, a, c
            targets: vec![
                Target {
                    directory: dir_a.to_string_lossy().to_string(),
                    prompt: None,
                    defer: true,
                },
                Target {
                    directory: dir_b.to_string_lossy().to_string(),
                    prompt: None,
                    defer: false,
                },
                Target {
                    directory: dir_c.to_string_lossy().to_string(),
                    prompt: None,
                    defer: true,
                },
                Target {
                    directory: dir_d.to_string_lossy().to_string(),
                    prompt: None,
                    defer: false,
                },
            ],
            ai_usage: None,
        };

        let runtime = config
            .expand_runtime_agents()
            .expect("expand runtime agents");
        let resolved = resolve_targets(&config, &runtime[0])
            .await
            .expect("targets should resolve");

        assert_eq!(resolved.len(), 4);
        // 非 defer グループ (b, d) → defer グループ (a, c) の順で、各グループ内の順序は維持
        assert_eq!(resolved[0].directory, dir_b);
        assert_eq!(resolved[1].directory, dir_d);
        assert_eq!(resolved[2].directory, dir_a);
        assert_eq!(resolved[3].directory, dir_c);
        assert!(!resolved[0].defer);
        assert!(!resolved[1].defer);
        assert!(resolved[2].defer);
        assert!(resolved[3].defer);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn resolve_targets_defers_after_scan_visibility_sort() {
        // scan 由来の ResolvedTarget は常に defer=false。
        // [[targets]] の defer=true は最終リストの末尾に来るため、
        // scan の Visibility 順より後ろになる。
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let temp_dir =
            std::env::temp_dir().join(format!("token-burn-scanner-defer-after-scan-{unique}"));
        std::fs::create_dir_all(&temp_dir).expect("test temp dir should be created");

        // scan で見つかる git リポジトリ
        let scan_repo = temp_dir.join("scanned-repo");
        std::fs::create_dir_all(&scan_repo).expect("scanned repo dir should be created");
        let status = std::process::Command::new("git")
            .args(["-C", &scan_repo.to_string_lossy(), "init", "--quiet"])
            .status()
            .expect("git init should run");
        assert!(status.success(), "git init should succeed");

        // [[targets]] で defer=true なディレクトリ (git でなくてもよい)
        let deferred = temp_dir.join("deferred-dir");
        std::fs::create_dir_all(&deferred).expect("deferred dir should be created");

        let config = Config {
            config_dir: temp_dir.clone(),
            settings: Settings {
                parallelism: 1,
                skip_within: None,
                report_dir: None,
                cleanup_after: None,
                limit: 10,
                rate_limit_threshold: 95,
                dedup_scope: crate::config::DedupScope::Agent,
                resume_interrupted: true,
            },
            prompts: Prompts {
                default: "default".to_string(),
                resume: None,
            },
            agents: vec![Agent {
                name: "agent".to_string(),
                command: vec!["echo".to_string()],
                prompt: None,
                ..Default::default()
            }],
            scan: vec![Scan {
                base_dirs: vec![temp_dir.to_string_lossy().to_string()],
                recursive: false,
                username: None,
                public_first: true,
                exclude: vec!["deferred-dir".to_string()],
            }],
            targets: vec![Target {
                directory: deferred.to_string_lossy().to_string(),
                prompt: None,
                defer: true,
            }],
            ai_usage: None,
        };

        let runtime = config
            .expand_runtime_agents()
            .expect("expand runtime agents");
        let resolved = resolve_targets(&config, &runtime[0])
            .await
            .expect("targets should resolve");

        assert_eq!(resolved.len(), 2);
        // scan 由来 (defer=false) が先、[[targets]] の defer=true が末尾
        assert_eq!(resolved[0].directory, scan_repo);
        assert!(!resolved[0].defer);
        assert_eq!(resolved[1].directory, deferred);
        assert!(resolved[1].defer);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn resolve_targets_defer_overrides_when_target_matches_scan() {
        // scan 結果と [[targets]] が同じディレクトリを指す場合、
        // [[targets]] の defer=true が反映され、Visibility は scan の値が維持される。
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let temp_dir =
            std::env::temp_dir().join(format!("token-burn-scanner-defer-override-{unique}"));
        std::fs::create_dir_all(&temp_dir).expect("test temp dir should be created");

        let repo_dir = temp_dir.join("shared-repo");
        std::fs::create_dir_all(&repo_dir).expect("repo dir should be created");
        let status = std::process::Command::new("git")
            .args(["-C", &repo_dir.to_string_lossy(), "init", "--quiet"])
            .status()
            .expect("git init should run");
        assert!(status.success(), "git init should succeed");

        // 同列に [[targets]] でない普通のディレクトリも置いて、defer の挙動を比較する
        let normal_repo = temp_dir.join("normal-repo");
        std::fs::create_dir_all(&normal_repo).expect("normal repo dir should be created");
        let status = std::process::Command::new("git")
            .args(["-C", &normal_repo.to_string_lossy(), "init", "--quiet"])
            .status()
            .expect("git init should run");
        assert!(status.success(), "git init should succeed");

        let config = Config {
            config_dir: temp_dir.clone(),
            settings: Settings {
                parallelism: 1,
                skip_within: None,
                report_dir: None,
                cleanup_after: None,
                limit: 10,
                rate_limit_threshold: 95,
                dedup_scope: crate::config::DedupScope::Agent,
                resume_interrupted: true,
            },
            prompts: Prompts {
                default: "default".to_string(),
                resume: None,
            },
            agents: vec![Agent {
                name: "agent".to_string(),
                command: vec!["echo".to_string()],
                prompt: None,
                ..Default::default()
            }],
            scan: vec![Scan {
                base_dirs: vec![temp_dir.to_string_lossy().to_string()],
                recursive: false,
                username: None,
                public_first: true,
                exclude: vec![],
            }],
            // shared-repo は scan で見つかるが、[[targets]] でも defer=true 指定する
            targets: vec![Target {
                directory: repo_dir.to_string_lossy().to_string(),
                prompt: Some("override".to_string()),
                defer: true,
            }],
            ai_usage: None,
        };

        let runtime = config
            .expand_runtime_agents()
            .expect("expand runtime agents");
        let resolved = resolve_targets(&config, &runtime[0])
            .await
            .expect("targets should resolve");

        assert_eq!(resolved.len(), 2);
        // normal-repo は defer=false なので先頭
        let normal = resolved
            .iter()
            .find(|t| t.directory == normal_repo)
            .expect("normal-repo should be resolved");
        assert!(!normal.defer);
        // shared-repo は [[targets]] の defer=true が反映されて末尾
        assert_eq!(resolved.last().unwrap().directory, repo_dir);
        assert!(resolved.last().unwrap().defer);
        assert_eq!(resolved.last().unwrap().prompt, "override");

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    /// テスト用に空の git リポジトリを作る。
    fn init_test_repo(path: &Path) {
        std::fs::create_dir_all(path).expect("repo dir should be created");
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(path)
            .args(["init", "--quiet"])
            .status()
            .expect("git init should run");
        assert!(status.success(), "git init should succeed");
    }

    fn add_origin(repo: &Path, url: &str) {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["remote", "add", "origin", url])
            .status()
            .expect("git remote add should run");
        assert!(status.success(), "git remote add should succeed");
    }

    #[test]
    fn read_origin_url_reports_git_errors_but_not_a_missing_origin() {
        // origin が無いだけ（git remote get-url の終了コード 2）と、git 自体のエラー
        // （設定ファイルの破損・dubious ownership 等）を分ける。どちらも「origin 無し」に
        // 潰していた頃は、`username` 指定時に壊れたリポジトリが警告も無く対象から消えた。
        let tmp = tempfile::TempDir::new().unwrap();

        let no_origin = tmp.path().join("no-origin");
        init_test_repo(&no_origin);
        assert_eq!(read_origin_url(&no_origin), Ok(None), "origin が無いだけ");

        let with_origin = tmp.path().join("with-origin");
        init_test_repo(&with_origin);
        add_origin(&with_origin, "git@github.com:owner/repo.git");
        // `remote get-url` は利用者の `url.<base>.insteadOf` で書き換えた URL を返すので、
        // 書き換わらない末尾で確かめる。
        let url = read_origin_url(&with_origin);
        assert!(
            matches!(&url, Ok(Some(url)) if url.ends_with("owner/repo.git")),
            "{url:?}"
        );

        let broken = tmp.path().join("broken");
        init_test_repo(&broken);
        add_origin(&broken, "git@github.com:owner/repo.git");
        let config = broken.join(".git").join("config");
        let mut text = std::fs::read_to_string(&config).unwrap();
        text.push_str("\n[broken\n");
        std::fs::write(&config, text).unwrap();

        let reason = read_origin_url(&broken).expect_err("git のエラーは origin 無しと区別する");
        // 警告にはパスと git のエラー出力の要約（1 行目）を添える。git の文言はロケールで
        // 変わり得るので、ファイル名と終了コードで確かめる。
        assert!(reason.contains(&broken.display().to_string()), "{reason}");
        assert!(reason.contains(".git/config"), "{reason}");
        assert!(reason.contains("128"), "{reason}");
        assert!(!reason.contains('\n'), "1 行に収める: {reason}");

        // 壊れたリポジトリは `username` 指定時に対象から外す（警告は find_repos の手前で出す）。
        let scan = Scan {
            base_dirs: vec![],
            recursive: false,
            username: Some("owner".to_string()),
            public_first: true,
            exclude: vec![],
        };
        assert!(check_repo(&broken, "broken", &scan, &HashMap::new()).is_none());
        assert!(check_repo(&no_origin, "no-origin", &scan, &HashMap::new()).is_none());
        assert!(check_repo(&with_origin, "with-origin", &scan, &HashMap::new()).is_some());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn scan_directories_skips_unreadable_subdirectory() {
        // 読み取り権限の無いサブディレクトリが 1 つあるだけで、以前は read_dir のエラーを
        // `?` で伝播し、run / list がリポジトリを 1 件も処理せず異常終了していた。
        // 同ファイルの他のエラー処理（存在しない base_dir、DirEntry 取得失敗、
        // git remote get-url 失敗）と同じく「警告して継続」に揃える回帰テスト。
        use std::os::unix::fs::PermissionsExt;

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let temp_dir =
            std::env::temp_dir().join(format!("token-burn-scanner-unreadable-test-{unique}"));
        std::fs::create_dir_all(&temp_dir).expect("test temp dir should be created");

        // 直下のリポジトリと、再帰の先にあるリポジトリ（走査が継続することの確認用）
        init_test_repo(&temp_dir.join("top-repo"));
        init_test_repo(&temp_dir.join("sub").join("nested-repo"));

        // 読めないディレクトリ。.git を持たないので再帰対象になり read_dir が失敗する
        let locked = temp_dir.join("locked");
        std::fs::create_dir_all(locked.join("inner")).expect("locked dir should be created");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000))
            .expect("chmod 000 should succeed");

        // root では権限チェックが効かず read_dir が成功してしまうため、テストをスキップする
        if std::fs::read_dir(&locked).is_ok() {
            let _ = std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755));
            let _ = std::fs::remove_dir_all(&temp_dir);
            return;
        }

        let scan = Scan {
            base_dirs: vec![temp_dir.to_string_lossy().to_string()],
            recursive: true,
            username: None,
            public_first: true,
            exclude: vec![],
        };
        let result = scan_directories(&scan).await;

        // 後始末で必ず権限を戻す（assert より先に実行しないと temp_dir が消せなくなる）
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755))
            .expect("permissions should be restored");

        let resolved = result.expect("読めないディレクトリがあってもスキャンは成功すべき");
        let mut names: Vec<String> = resolved.iter().map(|t| t.display_name.clone()).collect();
        names.sort();
        assert_eq!(
            names,
            vec!["nested-repo".to_string(), "top-repo".to_string()],
            "他のリポジトリは検出され続けるべき"
        );

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    /// パスは文字列として state.json・プロンプト・ワーカーの引数に渡るので、UTF-8 でない名前の
    /// リポジトリは指せない。1 つあっても、ほかのリポジトリの検出は続ける。
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn repositories_with_a_non_utf8_name_are_skipped() {
        use std::os::unix::ffi::OsStrExt;

        let root = tempfile::TempDir::new().unwrap();
        init_test_repo(&root.path().join("valid"));
        init_test_repo(
            &root
                .path()
                .join(std::ffi::OsStr::from_bytes(b"invalid-\xff")),
        );
        let scan = Scan {
            base_dirs: vec![root.path().to_string_lossy().to_string()],
            recursive: true,
            username: None,
            public_first: true,
            exclude: vec![],
        };

        let resolved = scan_directories(&scan).await.unwrap();

        let names: Vec<&str> = resolved.iter().map(|t| t.display_name.as_str()).collect();
        assert_eq!(names, ["valid"]);
    }

    #[tokio::test]
    async fn scan_directories_continues_after_missing_base_dir() {
        // 存在しない base_dir も「警告して継続」。後続の base_dir が走査されること。
        // read_dir 失敗のスキップと同じ方針であることを固定する。
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock must be monotonic")
            .as_nanos();
        let temp_dir =
            std::env::temp_dir().join(format!("token-burn-scanner-missing-base-test-{unique}"));
        std::fs::create_dir_all(&temp_dir).expect("test temp dir should be created");
        init_test_repo(&temp_dir.join("only-repo"));

        let missing = temp_dir.join("does-not-exist");
        let scan = Scan {
            base_dirs: vec![
                missing.to_string_lossy().to_string(),
                temp_dir.to_string_lossy().to_string(),
            ],
            recursive: true,
            username: None,
            public_first: true,
            exclude: vec![],
        };

        let resolved = scan_directories(&scan)
            .await
            .expect("存在しない base_dir があってもスキャンは成功すべき");
        let names: Vec<&str> = resolved.iter().map(|t| t.display_name.as_str()).collect();
        assert_eq!(names, vec!["only-repo"]);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
