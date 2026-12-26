use chrono::{DateTime, Local, Utc};
use colored::Colorize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::config::RuntimeAgent;
use crate::resume::ResumeDecision;
use crate::scanner::{ResolvedTarget, Visibility};
use crate::usage::ScheduleResolver;

const REDACTED_COMMAND_VALUE: &str = "<redacted>";

/// ログや実行計画へ表示するコマンドから、秘密値になり得る引数を伏せる。
pub fn format_command(command: &[String]) -> String {
    use crate::env_command::{EnvPrefix, parse_env_prefix};

    let prefix = parse_env_prefix(command);
    let mut rendered = Vec::with_capacity(command.len());
    let mut redact_next = false;
    for (index, arg) in command.iter().enumerate() {
        if index == 0 {
            rendered.push(arg.clone());
            continue;
        }
        // `env -S "client --token" VALUE` のように分割文字列の外にも値が続く。
        // 分割後の境界は決められないため、ここから末尾までまとめて伏せる。
        if let EnvPrefix::Split {
            index: split,
            option,
        } = &prefix
            && index == *split
        {
            let space = if arg == option && !option.ends_with('=') {
                " "
            } else {
                ""
            };
            rendered.push(format!("{option}{space}{REDACTED_COMMAND_VALUE}"));
            break;
        }
        if redact_next {
            rendered.push(REDACTED_COMMAND_VALUE.to_string());
            redact_next = false;
            continue;
        }
        // 実行ファイル以降の `-c model=...` などは表示し、認証オプションは位置を問わず伏せる。
        if let Some((key, _)) = arg.split_once('=')
            && (is_sensitive_option(key)
                || matches!(&prefix, EnvPrefix::Assignments(range) if range.contains(&index)))
        {
            rendered.push(format!("{key}={REDACTED_COMMAND_VALUE}"));
            continue;
        }
        rendered.push(arg.clone());
        redact_next = is_sensitive_option(arg);
    }
    rendered.join(" ")
}

fn is_sensitive_option(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().replace('_', "-").as_str(),
        "--api-key"
            | "--apikey"
            | "--token"
            | "--access-token"
            | "--auth-token"
            | "--password"
            | "--secret"
            | "--client-secret"
            | "--credential"
            | "--credentials"
    )
}

pub fn print_status(agents: &[RuntimeAgent], resolver: &ScheduleResolver) -> anyhow::Result<()> {
    println!("{}", "=== Agent Status ===".bold());
    println!();
    if let Some(err) = resolver.failure() {
        println!("  {} {}", "ai-usage error:".red().bold(), err.dimmed());
        println!();
    }
    for agent in agents {
        println!("  {} {}", "Agent:".bold(), agent.name.cyan());
        match resolver.schedule_for(agent)? {
            Some(schedule) => {
                println!(
                    "    Next reset: {}",
                    schedule
                        .next_reset
                        .format("%Y-%m-%d %H:%M %Z")
                        .to_string()
                        .yellow()
                );
                println!(
                    "    Remaining:  {}",
                    format_duration(schedule.time_until_reset).red()
                );
                println!("    Source:     {}", schedule.source.label().dimmed());
            }
            None => {
                println!("    {}", "skipped (ai-usage fallback=skip)".dimmed());
            }
        }
        println!();
    }
    Ok(())
}

/// ターゲット一覧を表示する。
///
/// `modified` は実行順の根拠になった最終ファイル変更日時。渡された分だけローカル時刻で
/// 併記し、「なぜこの順番になったのか」を目視で確認できるようにする。
///
/// `resumes` は保存済みの中断セッションの判定。再開するものは `↻ resume ...`、記録は
/// あるが使わないものはその理由を出す（新規セッションで始まる理由が見えないと、再開される
/// つもりで実行したのに最初からやり直している、という状況に気付けない）。
pub fn print_targets(
    targets: &[ResolvedTarget],
    modified: &HashMap<PathBuf, DateTime<Utc>>,
    resumes: &HashMap<PathBuf, ResumeDecision>,
) {
    println!("{}", "=== Targets ===".bold());
    println!("  Found {} repositories", targets.len());
    println!();
    for (i, target) in targets.iter().enumerate() {
        let vis = format!("[{}]", target.visibility);
        let vis_colored = match target.visibility {
            Visibility::Public => vis.green(),
            Visibility::Private => vis.yellow(),
            Visibility::Unknown => vis.dimmed(),
        };
        let last_modified = match modified.get(&target.directory) {
            Some(ts) => format!(
                " (modified: {})",
                ts.with_timezone(&Local).format("%Y-%m-%d %H:%M")
            ),
            None => String::new(),
        };
        println!(
            "  {} {} {}{}",
            format!("[{}]", i + 1).yellow(),
            vis_colored,
            target.display_name,
            last_modified.dimmed()
        );
        println!("      {}", target.directory.display().to_string().dimmed());
        match resumes.get(&target.directory) {
            Some(decision @ ResumeDecision::Resume(_)) => {
                println!("      {}", decision.describe().cyan());
            }
            Some(decision @ ResumeDecision::Skip { .. }) => {
                println!("      {}", decision.describe().dimmed());
            }
            None => {}
        }
    }
    println!();
}

pub fn format_duration(d: Duration) -> String {
    let total_secs = d.as_secs();
    let days = total_secs / 86400;
    let hours = (total_secs % 86400) / 3600;
    let minutes = (total_secs % 3600) / 60;
    if days > 0 {
        format!("{}d {}h {}m", days, hours, minutes)
    } else if hours > 0 {
        format!("{}h {}m", hours, minutes)
    } else {
        format!("{}m", minutes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_command_redacts_environment_assignments() {
        let command = vec![
            "env".to_string(),
            "API_TOKEN=top-secret".to_string(),
            "ai-usage".to_string(),
            "--json".to_string(),
        ];

        assert_eq!(
            format_command(&command),
            "env API_TOKEN=<redacted> ai-usage --json"
        );
    }

    #[test]
    fn format_command_redacts_all_env_names_before_the_executable() {
        for program in ["env", "/usr/bin/env", "env.exe"] {
            let command = [
                program,
                "--",
                "EXAMPLE-KEY=private",
                "KEY=sample",
                "client",
                "mode=home",
            ]
            .map(String::from);
            assert_eq!(
                format_command(&command),
                format!("{program} -- EXAMPLE-KEY=<redacted> KEY=<redacted> client mode=home")
            );
        }
    }

    #[test]
    fn format_command_redacts_env_assignments_after_unset_options() {
        for prefix in [
            vec!["env", "-u", "OLD_TOKEN"],
            vec!["/usr/bin/env", "--unset", "OLD_TOKEN"],
            vec!["env", "--unset=OLD_TOKEN"],
            vec!["env", "-uOLD_TOKEN"],
            vec!["env", "-i", "--"],
            vec!["env", "-C", "/tmp"],
            vec!["env", "--chdir", "/tmp"],
            vec!["env", "-P", "/usr/bin"],
        ] {
            let mut command: Vec<String> = prefix.iter().map(|s| s.to_string()).collect();
            command
                .extend(["API_TOKEN=top-secret", "codex", "-c", "model=example"].map(String::from));
            let rendered = format_command(&command);
            assert!(!rendered.contains("top-secret"), "{rendered}");
            assert!(
                rendered.contains("API_TOKEN=<redacted> codex -c model=example"),
                "{rendered}"
            );
        }
    }

    /// 短いオプションの束（getopt と同じく、束の中で最初に現れた値を取るオプションの残りが
    /// その値で、残りが空なら次の引数が値）。値を実行ファイルと取り違えると、後ろの代入が
    /// 前置きの環境変数として伏せられない。
    #[test]
    fn format_command_redacts_env_assignments_after_bundled_short_options() {
        let mut wrong = Vec::new();
        for (prefix, shown) in [
            (vec!["env", "-iu", "OLD_TOKEN"], "env -iu OLD_TOKEN"),
            (vec!["env", "-iuOLD_TOKEN"], "env -iuOLD_TOKEN"),
            (vec!["env", "-vC", "/tmp"], "env -vC /tmp"),
            (vec!["env", "-vC/tmp"], "env -vC/tmp"),
            (vec!["env", "-0iP", "/usr/bin"], "env -0iP /usr/bin"),
            (vec!["env", "-ia", "client"], "env -ia client"),
            (vec!["env", "--argv0", "client"], "env --argv0 client"),
            (vec!["env", "--argv0=client"], "env --argv0=client"),
            (vec!["env", "-iv"], "env -iv"),
        ] {
            let mut command: Vec<String> = prefix.iter().map(|s| s.to_string()).collect();
            command
                .extend(["API_TOKEN=top-secret", "codex", "-c", "model=example"].map(String::from));
            let rendered = format_command(&command);
            if rendered != format!("{shown} API_TOKEN=<redacted> codex -c model=example") {
                wrong.push(rendered);
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// 束の中の -S も、値（束の残り、残りが空なら次の引数）を丸ごと伏せる。
    #[test]
    fn format_command_redacts_split_string_in_bundled_short_options() {
        for (args, shown) in [
            (
                vec!["env", "-iS", "client --api-key=top-secret"],
                "env -iS <redacted>",
            ),
            (
                vec!["env", "-iSclient --api-key=top-secret"],
                "env -iS<redacted>",
            ),
            (
                vec!["env", "-vS", "client --token top-secret", "arg"],
                "env -vS <redacted>",
            ),
        ] {
            let command: Vec<String> = args.into_iter().map(String::from).collect();
            assert_eq!(format_command(&command), shown);
        }
    }

    /// 値を取らないオプションだけの束は、次の引数を値として読み飛ばさない（実行ファイル
    /// 以降の `key=value` はオプション値なので伏せない）。
    #[test]
    fn format_command_keeps_the_executable_after_flag_only_bundles() {
        let command = ["env", "-iv", "codex", "-c", "model=example"].map(String::from);
        assert_eq!(format_command(&command), "env -iv codex -c model=example");
    }

    #[test]
    fn format_command_keeps_key_value_argument_after_the_executable() {
        let command = ["client", "mode=example"].map(String::from);
        assert_eq!(format_command(&command), "client mode=example");
    }

    #[test]
    fn format_command_redacts_env_split_string_without_interpreting_it() {
        for args in [
            vec!["env", "-S", "client --api-key=top-secret"],
            vec!["env", "--split-string", "client --token top-secret"],
            vec!["env", "--split-string=client --password=top-secret"],
            vec!["env", "-Sclient --secret=top-secret"],
        ] {
            let command: Vec<String> = args.into_iter().map(String::from).collect();
            let rendered = format_command(&command);
            assert!(rendered.contains("<redacted>"), "{rendered}");
            assert!(!rendered.contains("top-secret"), "{rendered}");
        }
    }

    #[test]
    fn format_command_hides_arguments_that_complete_a_split_string() {
        for args in [
            vec!["env", "-S", "MODE=home", "TOKEN=sample", "client"],
            vec!["env", "-iSclient --token", "sample"],
            vec!["env", "--split-string", "client --password", "sample"],
            vec!["env", "--split-string=MODE=home", "TOKEN=sample", "client"],
        ] {
            let command: Vec<String> = args.into_iter().map(String::from).collect();
            let rendered = format_command(&command);
            assert!(!rendered.contains("sample"), "{rendered}");
            assert!(rendered.ends_with("<redacted>"), "{rendered}");
        }
    }

    #[test]
    fn format_command_redacts_credentials_even_in_invalid_env_options() {
        let command = ["env", "--token=top-secret"].map(String::from);
        assert_eq!(format_command(&command), "env --token=<redacted>");
    }

    /// 実行ファイル以降の `key=value` はサブコマンドのオプション値なので伏せない。
    /// 既定 config の codex エージェントと、自動注入される `-c approval_policy=never`
    /// がこの形。伏せるとドライランでモデルも承認方針も確認できなくなる。
    #[test]
    fn format_command_keeps_subcommand_key_value_options() {
        let command = vec![
            "codex".to_string(),
            "-c".to_string(),
            "approval_policy=never".to_string(),
            "exec".to_string(),
            "--full-auto".to_string(),
            "-c".to_string(),
            "model='gpt-5.3-codex'".to_string(),
            "-c".to_string(),
            "model_reasoning_effort='xhigh'".to_string(),
        ];

        assert_eq!(
            format_command(&command),
            "codex -c approval_policy=never exec --full-auto -c model='gpt-5.3-codex' -c model_reasoning_effort='xhigh'"
        );
    }

    /// 前置きの環境変数代入は伏せたまま、実行ファイル以降のオプション値は残す。
    #[test]
    fn format_command_redacts_env_prefix_but_keeps_later_options() {
        let command = vec![
            "env".to_string(),
            "CLAUDE_CONFIG_DIR=/home/me/.claude".to_string(),
            "codex".to_string(),
            "-c".to_string(),
            "model='gpt-5.3-codex'".to_string(),
        ];

        assert_eq!(
            format_command(&command),
            "env CLAUDE_CONFIG_DIR=<redacted> codex -c model='gpt-5.3-codex'"
        );
    }

    /// 認証系オプションの `--key=value` は実行ファイルより後ろでも伏せる。
    #[test]
    fn format_command_redacts_sensitive_option_after_executable() {
        let command = vec![
            "codex".to_string(),
            "exec".to_string(),
            "--api-key=top-secret".to_string(),
        ];

        assert_eq!(format_command(&command), "codex exec --api-key=<redacted>");
    }

    #[test]
    fn format_command_redacts_sensitive_option_values() {
        let command = vec![
            "client".to_string(),
            "--api-key".to_string(),
            "top-secret".to_string(),
            "--auth_token=another-secret".to_string(),
            "--verbose".to_string(),
        ];

        assert_eq!(
            format_command(&command),
            "client --api-key <redacted> --auth_token=<redacted> --verbose"
        );
    }

    #[test]
    fn format_command_keeps_non_sensitive_arguments() {
        let command = vec![
            "codex".to_string(),
            "exec".to_string(),
            "--sandbox".to_string(),
            "workspace-write".to_string(),
        ];

        assert_eq!(
            format_command(&command),
            "codex exec --sandbox workspace-write"
        );
        assert_eq!(format_command(&[]), "");
    }

    #[test]
    fn format_duration_days() {
        let d = Duration::from_secs(90061); // 1日1時間1分1秒
        assert_eq!(format_duration(d), "1d 1h 1m");
    }

    #[test]
    fn format_duration_hours() {
        let d = Duration::from_secs(7260); // 2時間1分
        assert_eq!(format_duration(d), "2h 1m");
    }

    #[test]
    fn format_duration_minutes_only() {
        let d = Duration::from_secs(300); // 5分
        assert_eq!(format_duration(d), "5m");
    }

    #[test]
    fn format_duration_zero() {
        let d = Duration::from_secs(0);
        assert_eq!(format_duration(d), "0m");
    }

    #[test]
    fn format_duration_under_one_minute() {
        // 1分未満は "0m" として表示される
        let d = Duration::from_secs(59);
        assert_eq!(format_duration(d), "0m");
    }

    #[test]
    fn format_duration_exact_one_day() {
        let d = Duration::from_secs(86400);
        assert_eq!(format_duration(d), "1d 0h 0m");
    }

    #[test]
    fn format_duration_large_value() {
        // 30日以上の長期間
        let d = Duration::from_secs(30 * 86400 + 5 * 3600 + 30 * 60);
        assert_eq!(format_duration(d), "30d 5h 30m");
    }

    #[test]
    // ちょうど1時間（3600秒）は "1h 0m" を返す
    fn format_duration_exact_one_hour() {
        let d = Duration::from_secs(3600);
        assert_eq!(format_duration(d), "1h 0m");
    }

    #[test]
    // ちょうど1分（60秒）は "1m" を返す
    fn format_duration_exact_one_minute() {
        let d = Duration::from_secs(60);
        assert_eq!(format_duration(d), "1m");
    }
}
