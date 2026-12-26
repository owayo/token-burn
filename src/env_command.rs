//! 表示の伏せ字と実行時のフラグ挿入で、env の引数の境界を共有する。

use std::ops::Range;

pub(crate) enum EnvPrefix<'a> {
    /// 代入の範囲。直後が実行ファイルの位置で、env を使わない場合は 0..0。
    Assignments(Range<usize>),
    /// 分割文字列の中に実行ファイルや認証オプションが入り得る。
    Split { index: usize, option: &'a str },
}

pub(crate) fn parse_env_prefix(command: &[String]) -> EnvPrefix<'_> {
    if crate::config::command_basename(command) != "env" {
        return EnvPrefix::Assignments(0..0);
    }

    let mut index = 1;
    while let Some(arg) = command.get(index) {
        if !arg.starts_with('-') {
            break;
        }
        if arg == "--" || arg == "-" {
            index += 1;
            break;
        }
        if arg == "--split-string" || arg.starts_with("--split-string=") {
            return EnvPrefix::Split {
                index,
                option: if arg == "--split-string" {
                    arg
                } else {
                    "--split-string="
                },
            };
        }
        if arg.starts_with("--") {
            if matches!(arg.as_str(), "--unset" | "--chdir" | "--argv0") {
                index += 1;
            }
        } else {
            // 束ねた短いオプションは、最初に値を取るものから後ろが値になる。
            // 例として -iu NAME は次の引数を、-vC/tmp は同じ引数の /tmp を使う。
            let cluster = &arg[1..];
            if let Some(at) = cluster.find(['u', 'C', 'P', 'S', 'a']) {
                if cluster[at..].starts_with('S') {
                    return EnvPrefix::Split {
                        index,
                        option: &arg[..at + 2],
                    };
                }
                if at + 1 == cluster.len() {
                    index += 1;
                }
            }
        }
        index += 1;
    }
    // env はシェルの変数名に限らず、ハイフンやピリオドを含む名前も受け取る。
    let first = index.min(command.len());
    let count = command[first..]
        .iter()
        .take_while(|arg| arg.contains('='))
        .count();
    EnvPrefix::Assignments(first..first + count)
}
