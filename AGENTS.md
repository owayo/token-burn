# token-burn

## 現行の実行方式

実行画面は `src/runtime/` の ratatui TUI に移行した。tmux は使わない。
Windows x64 では ConPTY と Git for Windows の Bash を使う。`platform` が Bash の探索・パス変換・終了通知を扱い、Job Object に属した後で開始ゲートを開いて子孫プロセスを管理する。`TOKEN_BURN_BASH` で Git Bash の場所を上書きできる。
`executor::execute_plan` が実行ごとの private な `.runtime/` を作り、隠し `runner` を独立セッションで起動する。
`runtime::runner` は portable-pty のワーカーを管理し、`monitor::run` が停止・回復確認・計測を続ける。
`runtime::ui` は原子的なスナップショットを読み、操作をファイルのキューへ送る。UI の終了・切断は実行を止めない。
公開コマンド `attach [SESSION]` で再接続し、Tab で選択、z で拡大、PageUp/Down で履歴、d でデタッチする。
入力は i で有効化し、Ctrl-G で通常操作へ戻る。通常操作で Ctrl-C は穏当な停止、再度押すと強制終了。
通常操作の a で対象ディレクトリの入力欄を開く。追加は runner が検証し、session.json の対象と総数を更新してから pending を公開する。
入力中は短い期限付きの待機を更新し、既存タスクが完了しても追加できる。切断時は期限が切れて自動終了し、停止・デッドラインは待機より優先する。
ワーカースクリプトは worker-exit と空キュー時の queue/idle を残し、runner が子プロセスの終了を確認して worker-done を発行する。追加された pending があれば idle ワーカーだけを再起動する。
既存の gate-claim、rate_control、resume、task/worker スクリプトの意味を維持する。
エラーの最終行はタスク自身のログから取り、再開不能時の fresh 試行では fresh のログを使う。
全 PTY の準備と起動の確認が済むまでワーカーは claim しない。レポートの削除は動作中の runner のロックを尊重する。
入力キューの適用は `runtime::runner::process_controls` にまとめる。入力チャネルが満杯でも
停止・リサイズ・他ワーカーの入力を遮断しない。同じワーカーの保留入力は追い越さず、
保留した後続入力を 1 回の処理件数上限に数えない（128 件以上残っても停止要求へ到達するため）。
`errors.txt` の保存失敗は警告として記録し、最終集計の公開と実行資産の削除は続ける。
動作中の画面スナップショットの保存失敗は警告して再試行し、PTY を終了させない。
開始ファイルは monitor.json と初期画面の保存後に発行し、実行資産は異常終了時も片付ける。
片付けは `runtime::runner::cleanup_run_files` にまとめる。プロンプト・スクリプト・キューと、env の値を含む append.json / monitor.json を消す。
session.json は終わった実行への再接続でも読むので残し、env の値を前置きした ai-usage のコマンド（`monitor.ai_usage`）だけを外す。
既定の再接続先は `state::state_path` と同じ位置から解決し、設定の symlink を独自に辿らない。
runner のロックが解放されていたら最終画面を読み直して完了を確認する。
設定 TUI は 60 列 × 18 行未満では終了・取り消しだけを受け付け、保存を保留する。
結果フッターのモデル名、停止理由、使用量の属性、ツール名などは照合・集計後、表示時に `truncate_inline` を通す。
Bash が正常終了しても `tool_use_result.hiddenRunFailure` に空でない文字列があれば、整形した完了行だけを警告にする。既知の種別以外は値を出さず、明示的な `is_error` を優先する。分類・再開には使わない。
`result.tool_calls` は `refused` と `not_refused` の内訳を別々に足す。拒否されなかった件数には失敗もあり得るため成功件数と呼ばない。
ツール結果のメタデータも外部入力なので、識別子・種別・状態・コマンド名・ファイルのパスを含めて
`truncate_inline` で制御文字を除去し、1 行に収める。`gitOperation.commit.branch` は
コミットの反映先として表示する。
`Config::parse` のエラーには TOML の値を引用せず、ファイル名と行・列だけを添える。
`toml::de::Error::message()` も型不一致や未知の列挙値を引用するため、そのまま表示しない。
スナップショット・モニター画面・操作キューの JSON は `runtime::atomic_json` が先にメモリ上で組み立て、1 回の `write_all` で一時ファイルへ書いてから rename する。
`serde_json::to_writer` をバッファの無いファイルへ直接使っていた頃は、1 回の保存がトークンごとの `write(2)`（snapshot.json で約 700 回）に分かれ、
最短 100ms ごとに保存する runner の CPU の大半を占めていた（4 ワーカーの計測で 9〜12% → 2〜3%）。
`runtime::ansi_lines` は 1 文字列 = 1 行を保証し、中身の改行・制御文字を空白にする（改行を含む command でモニターの最下行の進捗が押し出されていた）。
装飾は行（`Line::styled`）と span の両方を重ねる。span だけを見ていた頃は、分割画面のモニターで警告とエラーの色が落ちていた。
runner は失敗を公開する前に実行資産を片付ける。起動元の `launch()` は失敗の公開を見た時点で runner を SIGKILL するため、
順序が逆だとプロンプト・タスクのスクリプト・env を含む append.json が残る（別の実行が動いている設定で run を打つだけで起きる）。
runner へ引き継ぐ前の失敗（ディスクの不足、runner を起動できないなど）では runner が片付けられないので、`execute_plan` の `RunFiles` が Drop で同じ片付けをする。
runner のプロセスで stderr へ書くときは `eprintln!` ではなく `let _ = writeln!(std::io::stderr(), ...)` を使う。
stderr の先は同じディスクの runner.log で、`eprintln!` は書けないと panic する。画面を保存できないほどディスクが一杯のときに、実行ごと落ちていた。
UI のフッターは、入力モードの間は通知より案内（INPUT → worker）を優先し、通知は次のキー操作で消す。
`monitor::inference` は Claude Code 自身が書く応答（`message.model` が `<synthetic>`）をモデルとして採らず、
人向け出力の codex（`OutputPipeline::CodexRaw`）では推定を起動しない（`.log` しか書かずセッション ID を追えないため、明示指定の値と `not reported` を出す）。
Windows では AltGr の文字が Ctrl+Alt として届くため、`platform::is_alt_gr_char` で文字として扱う（英字は本物の Ctrl+Alt として残す）。
`bash -c` でスクリプトを渡す 3 か所（モニターの外部コマンド、実行開始時の ai-usage、再開前の再検証）は、`platform::msys2_arg` で msys2 の規則に引用して `raw_arg` で渡す
（MSVC の規則のままだと、引用符の中の `\\` が msys2 で半分になり UNC パスが壊れる）。Git Bash の候補は PATH の絶対パスの要素からだけ作る。
設定 TUI は、値を値で置き換えるときは `insert` を使わず値だけを差し替える（`insert` はキーの上のコメント行を消す）。
toml_edit は、キーや見出しの上にあるコメントと空行を、そのキー・見出しの前置きとして持つ。
行を消すときは `layout::hand_over_comments` で次の行（無ければ文書の末尾）へ渡し、表を足したときは `layout::place_after_comments` で、直前の表の下に書かれたコメントの後ろへ置き直す。
編集画面で足した表は位置を持たず、1 つ前の表に続けて書き出される。1 つ前の表を消すと、足した表がコメントごと別の場所へ動くので、消す前に `layout::pin_order` で今の並びの位置を持たせる。
環境変数の表と引数の配列は作り直さず、変わった要素だけを書き換える（`Draft::update_variables`、`values::update_array`）。作り直すと、1 つ変えただけで要素ごとのコメントと並びが消える。
欄に出す値は CRLF を LF にそろえ、改行を含む配列・環境変数の値は 1 行の表記で書く（`values::string`）。CRLF の設定では複数行文字列の改行も CRLF で保存するので、そろえないと保存のたびに `\r` が増える。
文字列でない要素は書かれた表記のまま欄に出す。値も読み込み側の既定値も無い必須項目は「未設定（必須）」と出す（仮の値を出すと、設定済みに見える）。
入力欄のカーソルと横スクロールは、描く文字列（`TextInput::shown`。タブは空白 1 つにし、ほかの制御文字は落とす）の上で、ratatui と同じ数え方で数える。全角の途中から描き始めると、ratatui はその文字を丸ごと描き、行全体が 1 桁右へずれる。そのため文字の境目まで送る。
インラインの親の中には InlineTable / インラインの配列を作り、プロファイルの改名では無いキーを作らずに辿る。
TOML の構文エラーには `config::toml_error_location` でファイル名と行・列を添え、値は引用しない。
以下に残る tmux のペイン・セッション固有の説明は旧実装の履歴として読む。

週次リセット前にAIコーディングアシスタントのトークンを消費するCLIツール。

## プロジェクト構成

```
token-burn/
├── Cargo.toml              # 依存クレート定義
├── src/
│   ├── main.rs             # エントリポイント、clap CLI定義
│   ├── init.rs             # config/prompt 雛形の初期化
│   ├── config.rs           # TOML設定ファイルの読み込み・バリデーション
│   ├── config_editor/      # 設定 TUI（文書編集・コメントと並びの保持・値の表記・入力・項目定義・描画）
│   ├── env_command.rs      # env のオプションと代入の範囲（表示とフラグ挿入で共有）
│   ├── platform.rs         # runner とモニターが共有するシェル（Bash の探索）・パス変換・終了通知、同じディレクトリかを見分けるキー（path_key）
│   ├── platform/windows.rs # Windows の Job Object・開始ゲート・Git for Windows の探索
│   ├── runtime/            # 独立 runner と再接続可能な分割 TUI
│   │   ├── mod.rs          # セッション・スナップショット（atomic_json）・操作キュー・起動
│   │   ├── runner.rs       # PTY ワーカーの監督・操作適用・最終集計
│   │   ├── pty.rs          # portable-pty と vt100 による入出力・端末画面
│   │   ├── ui.rs           # 接続・デタッチ・ペイン操作・キー入力
│   │   ├── ui/add.rs       # 実行中に対象ディレクトリを追加する入力欄（a キー）
│   │   └── tests.rs        # runtime のテスト
│   ├── scanner.rs          # ディレクトリスキャン・リポジトリ探索・gh CLI連携
│   ├── schedule.rs         # 固定リセット計算（曜日ベース）・AgentSchedule/ScheduleSource
│   ├── usage.rs            # ai-usage --json 連携・ScheduleResolver（スケジュール解決・最寄り選択）
│   ├── executor/           # プロセス起動・並列実行管理（tokio、モジュール分割）
│   │   ├── mod.rs          # ExecutionPlan / build_plan / print_plan / execute_plan / ai-usage 同期起動 / 実行後の最終集計（RunSummary・errors.txt）
│   │   ├── flags.rs        # claude/codex 判定と必須フラグ・env（CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS 等）の自動注入
│   │   ├── scripts.rs      # ワーカー用シェルスクリプト生成（task/worker、ai-usage の statusline/refresh/disk コマンド、shell_escape/env 前置き）
│   │   ├── append.rs       # 実行開始時の条件を固定し、TUI から追加された対象を検証して pending を公開する
│   │   ├── inference.rs    # モニターに出すモデル・effort の初期値（明示指定だけから取る）
│   │   └── util.rs         # sanitize_filename / task_log_base / strip_ansi / truncate
│   ├── monitor/            # runner 内で動く監視処理とモニターペインの描画
│   │   ├── mod.rs          # pub run（監視ループ。画面の公開に失敗しても停止判定を続ける）
│   │   ├── manifest.rs     # Manifest（runner が書く起動情報 monitor.json）
│   │   ├── controller.rs   # マーカー・stop/pause file・デッドラインから停止の発行と終了を決める（error-* の読み取り read_errors は最終集計と共有）
│   │   ├── recovery.rs     # 一時停止中の回復の確認と早期解除（手動リセットの検知）
│   │   ├── inference.rs    # 実行中セッションの記録から、ヘッダーに出すモデル・effort の実効値を読む
│   │   ├── system.rs       # CPU・メモリ・スワップ・ロードアベレージの計測（差分と換算。どの OS でもテストする）
│   │   ├── system/         # OS 固有の読み取り: macos.rs（Mach・sysctl）/ linux.rs / procfs.rs（/proc の解析。どの OS でもテスト）/ unix.rs（getloadavg 等）/ windows.rs（CPU・物理メモリ）
│   │   ├── clock.rs        # スリープ中も進む時計（負荷の履歴とディスク容量の経過時間の基準）
│   │   ├── history.rs      # 時間窓つきの時系列と、描画幅への集約
│   │   ├── load.rs         # 負荷の履歴（直近 5 分）
│   │   ├── usage.rs        # ai-usage --json のキャッシュ更新と statusline（10 秒ごと）
│   │   ├── disk.rs         # ディスク容量（ai-usage --disk --json、使えなければ statvfs）
│   │   ├── process.rs      # 外部コマンドの期限つき起動（プロセスグループごと終了）
│   │   ├── ansi.rs         # SGR 付き文字列 → ratatui の行
│   │   └── ui.rs           # 描画（sparkline・ディスクのバー・進捗）
│   ├── format_stream/      # claude stream-json出力のフォーマッター（モジュール分割）
│   │   ├── mod.rs          # pub run / process（JSON行のトップレベル dispatch）
│   │   ├── output.rs       # 出力障害を保持し、入力を最後まで処理する DrainWriter
│   │   ├── assistant.rs    # assistant メッセージのモデル切替・キャッシュミス診断
│   │   ├── state.rs        # StreamState / StreamSummary / UsageSummary / RunModelUsage（この実行のモデル別使用量）
│   │   ├── blocks.rs       # ContentBlockState・思考の進捗とナレーション（ThinkingProgress / NarrationText）・ブロック確定（finalize_block 等）
│   │   ├── stream.rs       # handle_stream_event（content_block_* ハンドラ）
│   │   ├── system.rs       # handle_system_event（task通知 / hook / api_retry / model_refusal_fallback）
│   │   ├── result.rs       # handle_result（コスト・トークン・モデル別使用量等の各行生成。この実行とセッション累計の範囲は FooterUsage）
│   │   ├── tool_result.rs  # handle_tool_result_event（user イベントのツール完了行）
│   │   ├── rate_limit.rs   # handle_rate_limit_event（reset時刻 / stop_file）
│   │   ├── diff.rs         # format_tool_diff / format_diff_lines
│   │   ├── util.rs         # truncate_str / format_number / first_string 等の小ヘルパー
│   │   ├── tools/          # ツール詳細・結果メタデータ表示
│   │   │   ├── mod.rs
│   │   │   ├── detail.rs   # tool_specific_detail / extract_tool_detail / detail_* 系
│   │   │   ├── metadata.rs # tool_result_metadata
│   │   │   └── progress.rs # tool_progress の経過時間表示
│   │   └── tests/          # 機能別に分割した #[cfg(test)] テスト群
│   ├── format_codex/       # codex exec --json 出力のフォーマッター（累積 diff を出さない・沈黙のハートビート）
│   │   ├── mod.rs          # pub run（読み取りスレッドが生バイトを保存 → 表示側が整形。入力は EOF まで読み切る）
│   │   ├── formatter.rs    # CodexFormatter（on_line / on_idle、turn 系イベント、ハートビート）
│   │   ├── items.rs        # item 種別ごとの表示（command_execution / file_change / agent_message 等）
│   │   ├── text.rs         # 制御文字の除去・1 行化・コマンドの表示形・経過時間・色
│   │   └── tests/          # events / text / heartbeat / pipeline
│   ├── classify.rs         # 完了 jsonl の分類（success / failed / rate-limited / retryable / resume-unavailable）
│   ├── rate_control.rs     # 枠の周期に応じた停止判定（一時停止 pause / 恒久停止 stop）・pause file・gate-wait
│   ├── cleanup.rs          # レポートディレクトリの自動クリーンアップ
│   ├── state.rs            # 処理済みターゲット状態の永続化
│   ├── resume.rs           # 中断セッション（レート制限で終了）の session_id 保存・再開判定（resume.json）
│   ├── tui.rs              # --interactive の対象選択 TUI（ratatui。選択・並べ替え）
│   └── display.rs          # ステータス表示・プログレス出力
├── tests/                  # 結合テスト（execution / native_runtime / windows_runtime / config_editor）
├── Makefile                # 開発コマンド (make help で一覧)
├── mise.toml               # ツールチェーンの版 (rust)。ローカルと CI の正
├── docs/                   # README から分けた詳細 (x.md と x.ja.md の対)
└── .github/workflows/      # CI (ci.yml) とリリース (release.yml)
```

## 技術スタック

- **Rust** (edition 2024)
- clap (CLI), serde + toml (設定), chrono + chrono-tz (日時), tokio (非同期), colored (出力), ratatui (対象選択 TUI・モニターペイン)

## 開発コマンド

開発コマンドは `make help` (引数なしの `make`) で一覧できます。ツールの版は `mise.toml` が正で、Makefile は cargo を `mise exec` 経由で呼びます。clone した直後は `make setup` を先に実行します。

```bash
make setup    # ツールチェーン (mise) と依存を取得
make build    # デバッグビルド
make test     # テスト
make check    # fmt-check と clippy (書き換えない)
make ci       # CI の quality ジョブと同じ検査 (check + test)
make release  # リリースビルド
```

CI (`.github/workflows/ci.yml`) の quality ジョブは Linux と macOS で `make setup` と `make ci` だけを実行します。検査を足すときは Makefile の `ci` に足します。Windows は build ジョブで MSVC バイナリをビルドし、clippy と `cargo test --no-fail-fast` を実行します。

## 設定ファイル

デフォルトパス: `~/.config/token-burn/config.toml`

主要セクション:
- `[settings]` - 並列実行数、スキップ期間、レポート設定、ターゲット上限、処理済み履歴の共有範囲、中断セッションの保存・再開（`resume_interrupted`）
- `[prompts]` - デフォルトプロンプト（`default`）、中断セッションを再開するときの継続プロンプト（`resume`、任意）
- `[ai_usage]` - ai-usage --json 連携設定（任意。enabled / window / fallback / state_window / `[[ai_usage.profiles]]`）
- `[[agents]]` - エージェント定義（command, provider, env, リセットスケジュール, prompt, ai_usage 連携, codex の出力の扱い `codex_output`）
- `[[scan]]` - ディレクトリ自動スキャン設定
- `[[targets]]` - 個別ターゲット（任意）

`[[agents]]` の `name` は空文字不可、`command` は1要素以上必須（先頭要素は実行ファイル名）です。`reset_weekday` / `reset_time` / `timezone` は ai-usage 連携かつ fallback が `fixed` 以外のときは省略可、それ以外（ai-usage 非連携、または fallback=fixed）では必須です。`env`（環境変数マップ）のキーは `[A-Za-z_][A-Za-z0-9_]*` に制限され、値は読み込み時に `~` 展開されます。

展開後の `RuntimeAgent` 名は全体で一意でなければならず、重複すると設定読み込み時にエラーになります。`[[agents]]` の `name` 重複だけでなく、profile 展開名が別 agent の名前と衝突する場合（agent `claude` が profiles `["work", "home"]` を参照して `claude-home` へ展開され、かつ agent `claude-home` も定義されている場合）も同様です。展開名は `state.json` のキー・レポートディレクトリ名・`--agent` の指定子を兼ねるため、重複すると `--agent <name>` が常に先頭の 1 件しか選べず 2 件目が起動不能になり、別々のエージェントが同じ `state.json` キーへ書いて既定の `dedup_scope = "agent"`（エージェントごとに完全分離）が黙って破れます。

実行ファイルが `claude` の場合、`-p`、`--verbose`、`--output-format stream-json`、`--include-partial-messages`、`--disallowedTools=AskUserQuestion` は自動付与されます。`--output-format` が既存でも値は `stream-json` に正規化されます。既存の `--disallowedTools` / `--disallowed-tools` がある場合は、必要に応じて equals 形式へ正規化して `AskUserQuestion` を追記します。足すフラグ（再開時の `--resume <id>` を含む）は、command に `--` があればその手前に入れ、付いているかどうかも `--` の手前（`executor::flags::claude_option_range`。env の前置きは読み飛ばす）だけで判定します。末尾へ足していた頃は、`["claude", "--model=opus", "--"]` のような command で必須フラグがすべて `--` の後ろの位置引数になり、print モードにも stream-json にもなりませんでした。さらに env に `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS=0` をデフォルト注入します。`claude -p` はメインターン終了後にバックグラウンドタスク（background 起動のサブエージェント / Workflow）を既定 600 秒しか待たず強制終了し、未完のまま `is_error:false` で成功終了してしまうため、無期限待機に切り替えて完走させます。agent / profile の `env` に同キーが明示されていれば尊重します（空文字なら unset）。この注入はタスク実行コマンドだけに効かせ、usage-gate / monitor statusline に渡す env スナップショットには含めません。

実行ファイルが `codex` の場合、無人実行で承認待ちにより停止しないよう `-c approval_policy=never` を実行ファイル直後に自動付与します（`codex -c approval_policy=never exec ...`）。`codex exec` には `--ask-for-approval` フラグが無い（0.136.0）ため、サブコマンドのオプション表面に依存しない top-level の config override として挿入します。`--sandbox`（サンドボックス）とは独立した軸のため、サンドボックス指定の有無に関わらず付与します。ユーザーが承認方針を明示済みの場合（`-a` / `--ask-for-approval` / `-c approval_policy=...` / `--dangerously-bypass-approvals-and-sandbox`）は上書きしません。

`provider = "codex"` のコマンドに通常の `env` 前置きがある場合は、オプションと代入を保ち、内側の実行ファイルの直後へ承認方針を挿入します。`env --` の区切りも Codex の `--` と混同せず、内側で指定済みの承認方針を尊重します。実行ファイルの位置（`executor::flags::env_command_index`）は、表示と共通の `env_command::parse_env_prefix` で求めます。`env` と `env.exe` の前置き代入には、ハイフンやピリオドを含む名前も使えます。設定の `env` 表のキー制限は変わりません。単独の `-u` / `-C` / `-P` しか値を取るものとして扱っていなかった頃は、`env -iu NAME codex exec` や `env --argv0 NAME codex exec` の `NAME` を実行ファイルとみなし、承認方針を env のオプションの位置へ挿していました（env が `illegal option -- c` で起動に失敗し、codex のタスクがすべて失敗する）。`env -S '<codex ...>'` / `--split-string` は実行ファイルとその引数を 1 つの文字列に収めるので、承認方針を挿せる独立した位置が無く、何も足しません（この形では文字列の中に自分で書く）。env の直後へ挿していた頃は `env -c approval_policy=never -S ...` になり、env がオプションの誤りで起動に失敗していました（macOS: `env: illegal option -- c`）。

codex エージェントは既定で `codex exec --json` として起動し、イベントを `token-burn format-codex` で整形します（後述「codex の出力（format-codex）」）。`--json` は `exec`（別名 `e`）の直後に挿入します。`exec` の位置は、env の前置きと付与済みの承認方針を読み飛ばし、値を取る top-level オプション（`-c` / `-m` / `-p` / `-s` / `-a` / `-C` / `-i` / `--enable` / `--disable` / `--local-provider` / `--add-dir` / `--remote` / `--remote-auth-token-env` と各長形式）を値ごと飛ばして、最初の位置引数として探します。`--` 以降は探しません。`--json`（旧名 `--experimental-json`）が既にあれば足しません。`exec resume ...` でも `exec` の直後に置いた `--json` が効くことと、`e` が `exec` の別名であることは codex-cli 0.161.0 で確認済みです。`[[agents]]` の `codex_output`（`auto` | `json` | `human`、省略時 `auto`）で扱いを変えられます。`auto` は `exec` が見つかったときだけ整形し、見つからない構成（`exec` をラッパー自身が足す等）は従来どおり素通しします。JSONL でない出力を整形器へ流すと読めなくなるためです。`json` は `exec` が見つからなくても整形し（JSONL を出すというユーザーの申告に従う）、`human` は何も足さず素通しします。codex 以外のエージェントに `codex_output` を書くと設定読み込み時にエラーにします。効かない設定が黙って残ると、効いていると誤解したまま運用されるためです。codex かどうかの判定は、実行時のフラグ付与と同じ `config::agent_runs_cli` を使います（両者が食い違うと、検証を通った設定が実行時に無視される）。

付与したフラグと出力の処理は必ず対応させます。`ensure_required_flags` が `OutputPipeline`（`ClaudeStreamJson` / `CodexJson` / `CodexRaw` / `Raw`）を返し、`build_plan` が `ExecutionPlan.output` に保存して `TaskCtx.output` へ渡します（`--json` を付けたのに素通しする、付けていないのに整形する、を起こさないため）。ドライランの実行計画には codex のときだけ `Output:` 行（`codex JSON events → format-codex` / `raw (...)`）を出します。command だけでは整形されるかどうかが読み取れないためです。

codex の stdin は `/dev/null` にします（`CodexJson` と `CodexRaw` の両方。claude とその他のエージェントは従来どおりペインの TTY）。無人実行なので、codex が stdin を読む経路に入ってもペインのキー入力を待って止まったり、ペインで打たれたキーを読んだりせず、即座に EOF を受け取るようにします。codex exec は stdin が TTY でないと stdin を読んでプロンプトへ `<stdin>` ブロックとして足しますが、`/dev/null` なら何も足されず、stderr に `Reading additional input from stdin...` と出るだけです（codex-cli 0.161.0 で、rollout に記録されたユーザーメッセージがプロンプトと一致することを確認済み）。

### ai-usage 連携

`[ai_usage]` を設定すると、各エージェントのリセット時刻を `ai-usage --json` の実データ（`weekly.resets_at` 等）から自動取得します。`[ai_usage]` が無い、または `enabled = false` の場合は従来どおり `reset_weekday` / `reset_time` / `timezone` による曜日ベースの固定計算のみで動作します（後方互換）。

- `[ai_usage]`: `enabled`（連携の有効化）、`command`（デフォルト `["ai-usage", "--json"]`）、`window`（deadline 算出枠。`weekly` | `five_hour` | `nearest`、デフォルト `weekly`）、`fallback`（解決失敗時の方針。`fixed` | `skip` | `error`、デフォルト `fixed`）、`state_window`（処理済みカットオフの枠。`weekly` | `selected`、デフォルト `weekly`）。
- `[[ai_usage.profiles]]`: `name`（内部参照名）、`profile`（`ai-usage --json` の `profile` と大文字小文字を区別して照合）、`env`（そのアカウントで起動する際に付与する環境変数。例: `CLAUDE_CONFIG_DIR`）。
- `[[agents]]` 側: `provider`（`claude` | `codex` | `antigravity`。ai-usage の `(profile, provider)` 照合に使うため連携時は必須。読み込み時に前後の空白を除いて小文字にそろえ、空なら未設定として扱う（`normalize_providers`）。正規化していなかった頃は、`provider = "claude "` が検証を通るのに実行時は claude と判定されず必須フラグが付かない（対話モードの claude が起動して止まる）、`provider = "Claude"` は ai-usage の照合と `--only` に失敗する、という食い違いがあった）、`[agents.ai_usage]` の `profiles`（参照する profile 名のリスト。同一 agent 内で同じ profile 名を重複参照すると同名の `RuntimeAgent` が二重生成されるため、設定読み込み時にエラーになります）、任意の `window` / `fallback` 上書き。

実行時は agent × profile を `RuntimeAgent` に展開します。例えば agent `claude` が profiles `["work", "home"]` を参照する場合、`claude-work` / `claude-home` の 2 エージェントに展開され、それぞれ profile の `env`（agent の `env` を上書きマージ）を付与して起動します。**profile を 1 つだけ参照する agent は展開名が agent 名のまま**になります（例: agent `codex` が profiles `["home"]` のみ参照 → `codex`）。サフィックス `<agent>-<profile>` が付くのは 2 つ以上参照したときだけで、これにより各アカウントを個別の agent として定義（`claude` / `claude-home` のように起動コマンドが異なるラッパーを使う構成）しても展開名が冗長にならず、`state.json` のキー互換も保たれます。展開名は `state.json` のキーにも使われるため、アカウントごとに処理済み状態が分離されます。スケジュール解決の `ai-usage --json` は `ScheduleResolver` が 1 回だけ実行し、全エージェントで使い回します（エージェントごとには起動しません）。このとき `--refresh` を付けて ai-usage の共有キャッシュ（既定 120 秒）を通さずに取り直します（手動リセットの直後でも、リセット前のリセット時刻を使わないため）。

停止の判定に使う ai-usage の取得のうち、usage-gate と一時停止中のモニターの回復確認は、実行中のアカウントだけを `usage::live_command` で取り直します（`--refresh --profile=<profile> --only=<provider>`。`command` に既にあるフラグは足さない。二重指定は ai-usage の CLI が拒否する）。値は `--<名前>=<値>` の 1 引数で渡します。2 引数にすると、`-` で始まる profile 名を ai-usage の clap が別のフラグと読んで終了コード 2（古い ai-usage と取り違えて `--refresh` 無しで判定する）になり、`--profile` は `value_delimiter = ','` なので `,` を含む名前は 2 つの profile に割れていました。`,` を含む名前には `--profile` を付けず、`--only` だけで絞って結果からアカウントを選びます。ワーカーが起動する `token-burn usage-gate --profile=<p> --provider=<p>` と statusline の `--active-profile=<p>` / `--active-provider=<p>` も同じ形です。実行開始時の判定は、statusline 用キャッシュの初期化を兼ねるので、全アカウント分を `--refresh` で取り直します（`usage::refresh_command`。後述「実行開始時の判定」）。`--refresh` を知らない古い ai-usage（clap の使い方エラーで終了コード 2）では、設定どおりの `command` で取り直します。その場合は取得元のキャッシュを通った可能性があるので、早期解除の証拠には使いません（前述「手動リセットでの早期再開」）。モニターが 10 秒ごとに更新する `ai-usage-cache.json` は statusline の表示専用で、全アカウント分を持ちます。1 アカウントに絞った取得結果でこれを置き換えてはいけません（ほかのアカウントの表示が消える）。

解決に失敗した場合（ai-usage コマンドが無い/失敗、該当 `(profile, provider)` が無い、`ok:false`、該当枠が `null`）は `fallback` に従います: `fixed` は曜日ベースの固定計算に戻り（`status` / `run` の source 表示は `fixed fallback: <理由>`）、`skip` はそのエージェントを選択候補から除外し、`error` は即エラーで停止します。`window = "nearest"` で `five_hour` が選ばれても、`state_window = "weekly"` のときは処理済みカットオフは weekly（`resets_at - 7d`）を基準にします（weekly が無い場合のみ選択枠の period に落ちます）。

リセット時刻は `DateTime<FixedOffset>` で保持します。ai-usage の `resets_at`（RFC3339、オフセット付き）は瞬間を保ったまま実行環境のローカル固定オフセットへ変換し、固定計算（タイムゾーンのオフセット）と同じ型で統一します。UTC で返る ai-usage 出力も `status` / `run` ではユーザーのローカル時刻として表示されます。`status` と `run` は各エージェントのスケジュールの導出元（`ai-usage (weekly)` / `fixed` / `fixed fallback: <理由>`）を表示し、ai-usage が静かに固定計算へ戻ることはありません。

ドライランの実行計画、tmux モニター、および ai-usage コマンドの起動失敗・タイムアウトエラーにコマンド列を表示するときは、環境変数代入と一般的な認証オプションの値を `<redacted>` に置き換えます。実際の子プロセスには元の引数を渡し、表示のために実行内容を変更しません。

環境変数代入として伏せるのは、**実行ファイルより前に並ぶ `KEY=VALUE`**（`env FOO=1 cmd` の前置き）だけです。実行ファイル以降の `key=value` はサブコマンドのオプション値で、既定 config の `codex -c model='gpt-5.3-codex' -c model_reasoning_effort='xhigh'` や自動注入の `-c approval_policy=never` が該当します。位置を見ずに伏せると、ドライランの目的（何がどう起動されるかの確認）そのものが果たせません（モデル・reasoning effort・承認方針が丸ごと `<redacted>` になっていました）。`--api-key=...` のような認証系オプションの `KEY=VALUE` 形式は、位置に関わらず伏せます。

`env -u KEY` / `--unset` / `-C` / `--chdir` / `-P` / `-a` / `--argv0` などのオプションとその値は実行ファイルではありません。その後の `KEY=VALUE` も前置きの環境変数として伏せます。短いオプションの束は getopt と同じ規則で読みます（`-iu NAME` / `-vC/tmp` / `-iS STRING` の `u` / `C` / `P` / `S` / `a` は値を取り、束の残りか次の引数がその値）。束を値を取らないオプションとして扱っていた頃は、次の値（NAME）を実行ファイルとみなし、後ろの `KEY=VALUE` や `-S` の値を伏せていませんでした。`env -S "client --token" VALUE` では認証値だけが分割文字列の外にあります。`-S` / `--split-string` の値から最後の引数までをまとめて伏せ、分割文字列を再解釈しません。通常の実行ファイル直後の `mode=value` のような引数は環境変数扱いしません。

### 停止の 2 種類（一時停止 pause / 恒久停止 stop）

停止シグナルは**枠の周期で 2 種類に分かれます**（`src/rate_control.rs`）。判定は `stream-json` の `rate_limit_event` 経路と `usage-gate` 経路で共通の `rate_control::evaluate` が行い、単位（前者は 0.0〜1.0 の `utilization`、後者は 0〜100 の `used_percent`）と枠名の違いは呼び出し側で `WindowObservation` へ正規化してから渡します。

| 閾値に触れた枠 | 判定 | シグナル |
|---|---|---|
| 週次枠（`seven_day` / `weekly`、および周期が 7 日以上の枠） | 恒久停止 | stop file |
| 短周期の枠（`five_hour`、`kind:"daily"` の 24 時間枠など） | その枠のリセットまで一時停止 | pause file（`<stop file>-pause.json`） |
| 短周期だがリセット時刻が読めない / 枠 1 周期ぶんより先を指す | 恒久停止（fail-closed） | stop file |

**枠の周期はスロット名ではなく `kind` から導きます。** 実データでは antigravity が `five_hour` スロットに `kind:"daily"`（24 時間枠）を、pixellab が `weekly` スロットに `kind:"monthly"` を返すため、名前で決め打ちすると「待てば回復するか」の判断を取り違えます。

**なぜ分けるか。** 停止シグナルが stop file 1 個（作られたら二度と再開しない）だった頃は、5 時間枠が閾値に触れただけで週次デッドラインまでの実行余力を丸ごと捨てていました。実ログでは 5 時間枠が 90%（閾値ちょうど）に達して停止した数分後にその枠がリセットされ、以降 30 分以上リクエストが通り続けたにもかかわらず、残り 2 タスクが 1 件も実行されないまま終了しています（週次枠は 43%、デッドラインまで 4 時間 52 分残っていた）。

pause file は 1 行 1 キーの平文です。平文にしたのは、以前は tmux モニターのシェルスクリプトもこれを読んでいたため（`sed -n 's/^resume_at=//p'` で確実に取り出せる）です。今はワーカーもモニターも Rust の `rate_control::read_pause` で読みますが、書式は変えていません。

| キー | 内容 |
|---|---|
| `resume_at` | 再開してよいと**見積もった**時刻（猶予込み）。確定値ではない（後述「手動リセットでの早期再開」） |
| `window` / `reason` | 停止理由になった枠名と、表示用の理由 |
| `revision` | 書き込みのたびに増える世代（直前の世代 + 1 と現在時刻のミリ秒の大きい方。ファイルを消して作り直しても以前の値と重ならない） |
| `since` | この一時停止（途切れずに続いている保留）が始まった時刻 |
| `source` / `cause` | 根拠の観測の取得元（`api` = stream-json の `rate_limit_event` / `ai-usage` / `saved` = resume.json の `retry_after`）と理由の種類（`threshold` / `rejected`） |
| `observed_at` | 根拠の観測時刻の上限。早期解除の証拠は、これより後に取得したデータに限る |
| `used_percent` / `window_reset_at` | 根拠にした枠の使用率と、その枠自身のリセット時刻（猶予を含まない） |
| `relapse` | 早期解除の直後に始まった一時停止か |
| `lifted_at` / `lift_reason` | 早期解除した時刻と理由。解除した状態も削除せずに残す |

追加のキーが無い旧形式も読めます（世代 0・取得元不明として扱い、根拠の使用率が無いので早期解除はしない）。書き込み（`rate_control::write_pause`）は sidecar ロック（`.<pause file>.lock`）の下での read-modify-write ＋ atomic rename です。ロック対象を本体にしない理由は `state.json` と同じで、rename 後にロック対象の inode が古くなって排他が破れるためです。

- 同じ一時停止が続いているあいだは**再開時刻の遅い方を残します**（早い時刻での上書きは待つべき時間を縮めてしまう）。再開時刻が変わらなくても、より新しい観測時刻（`observed_at`）を記録して世代を進めます（`Noted`）。こうすると、その観測より前のデータで判定していた早期解除が世代の照合で失敗します。
- 同じ一時停止に重なった観測は、**早期解除の条件をどの観測の条件より緩くしないように**まとめます（`rate_control::merge_pauses`）。根拠の使用率は低い方（回復とみなすのに大きな下がり幅が要る。どちらかが不明なら不明）、取得元はどれも ai-usage のときだけ ai-usage（API や保存した記録が混じれば ai-usage 以外）、再発の印はどちらかに付いていれば残します。再開時刻の遅い方の観測で根拠を置き換えていた頃は、ai-usage の 100% で止まった後に API が 42% で拒否しても比較の元が 100% のまま残り、42% のままでも「100% から下がった」と誤って解除し得ました。API が拒否した再発の後に ai-usage の観測が重なっただけで、再発ガードが外れることもありました。
- 早期解除済みの状態に届いた観測は、解除と同じ秒かそれより前のもの（`observed_at <= lifted_at`）なら書きません（`Ignored`。解除を古いデータで取り消さない）。usage-gate はこのとき「早期解除より前に取得した値なので記録しない（解除済みのまま続行）」と stderr に出します（以前は記録しないのに「リセットされるまで待機」と出し、ワーカーはすぐ claim していた）。時刻は秒単位なので、同じ秒の観測は前後を決められません。解除より前に作った API の観測を再発として書くと以後の早期解除ができなくなる一方、解除の直後の本物の拒否を 1 回読み落としても、続くリクエストの拒否が次の秒に書かれます（解除の後に始まるタスクは再開前の再検証を経るので、同じ秒には届かない）。そこで同じ秒は解除より前として扱います。解除より後なら新しい一時停止として書き、元の見積もり時刻の前・解除から `RELAPSE_SECS`（15 分）以内なら `relapse=1` を付けます。再開時刻の大小は問いません（解除済みの状態は何も止めていない）。
- 期限切れ（`resume_at` を過ぎた）か、一時停止が無いところへの書き込みは新しい一時停止です。

**stop file の作成（`rate_control::write_stop`）も同じ sidecar ロックの下で行います。** これが無いと、`gate-claim` がロック内で「停止が無い」ことを確認してから `rename` で claim するまでの隙間に停止が発行され、停止後にタスクが 1 件開始され得ます。ロックを取れなかった場合でも停止シグナル自体は書きます（直列化の取りこぼしより、停止を伝えられないまま走り続ける方が危険なため）。`usage-gate` 側の stop file 作成もこの関数へ寄せており、複製を持つと「停止発行を claim と直列化する」ような変更が片方だけに入って再発します。

### 手動リセットでの早期再開（一時停止の早期解除）

2026-09 以降、Claude（claude.ai の Settings > Usage の "Reset for free"）と Codex（banked reset）には、利用者が任意のタイミングで使用量の枠を回復させる手動リセットがあります。Claude の 5 時間枠のリセットでは使用率が 0 に戻り、次のメッセージで新しい 5 時間枠が始まります。full リセットは週次枠の使用率も 0 に戻します（週次のリセット時刻は変わらない）。

pause file の `resume_at` と `resume.json` の `retry_after` は、停止した時点の観測から見積もった回復時刻にすぎません。これを確定値として待つと、手動リセットで枠が戻っても気付かずに待ち続けます。実例では、23:52 に 5 時間枠が 100% で止まり 23:5x に full リセットしたのに、実行中のワーカーは 01:30 まで待ち続け、23:58 と 00:01 の再実行も `retry_after`（01:30:30）による保留で 1 件も始まりませんでした。そこで ai-usage 連携がある構成では、**リセット時刻を実データから都度調べ**、保存した時刻は見積もりとしてだけ使います。連携が無い構成は使用率を調べる手段が無いので、従来どおり見積もり時刻まで待ちます。

- **一時停止中はモニターが実データを取り直す。** 効いている一時停止があるあいだだけ、モニターが実行中のアカウントを ai-usage の共有キャッシュを通さずに取り直し（`ai-usage --json --refresh --profile=<profile> --only=<provider>`。ai-usage は既定で取得結果を 120 秒共有するため、`--refresh` が無いとリセット前の値が返り得る）、回復を確かめたら一時停止を早期解除します（`rate_control::lift_pause`）。取得はワーカーごとではなくモニター 1 プロセスに任せます（並列数ぶん重複させず、claude.ai への問い合わせを 1 本にまとめる）。モニターが死んでも、ワーカーは見積もり時刻まで待つだけです（安全側）。取得の失敗は待ち続けるだけで止めません（fail-soft。止める判断は再開前の再検証が fail-closed で行う）。
- **回復の判定（`rate_control::check_recovery`）は大きな低下だけを認めます。** 次をすべて満たすときだけ回復とみなします: 一時停止がまだ効いている / `--refresh` で取り直したデータで、データの取得時刻の下限（取得開始 − `LIVE_FRESHNESS_MARGIN_SECS` = 35 秒。`--refresh` は他プロセスが先に始めた取得に合流し得る）が一時停止の `observed_at` 以降 / 一時停止に根拠の使用率が記録され、同じ枠の値が取れている / 取ったデータのどの枠も閾値未満 / 根拠の枠の使用率が記録時の**半分以下、かつ 10 ポイント（`RECOVERY_DROP_POINTS`）以上**下がった。閾値を下回っただけでは回復と言えないためです。拒否は使用率と別の理由でも起き（実データでは 5 時間枠が 42% でも拒否された）、取得元の違う値（API ヘッダと claude.ai の `/usage`）は丸めや反映の遅れでずれます。リセットされた枠は 0% 近くまで下がるので、半分以下という改善は反映の遅れでは説明できません。アカウントが無い・`ok:false`・根拠の枠が欠けている、は判定できない（`Undecidable`）として待ち続けます（欠損を「余裕あり」へ潰さない）。
- **解除は世代を照合してから書きます。** モニターは取得後に pause file を読み直し、その状態で判定して、その世代のままのときだけ解除を書きます（control ロックは 2 秒までしか待たず、取れなければ解除しない）。取得中に届いた新しい拒否は世代と `observed_at` を進めるので、古いデータの判定で消されません。
- **再発ガード。** 早期解除の直後（15 分以内、元の見積もり時刻の前）に API がまた拒否した一時停止（`relapse=1`）では、取得元の違う証拠（API の根拠と ai-usage の値の比較）で解除しません。ai-usage が実際に `claude` を動かしているのと別のアカウントを見ている構成では、ai-usage は 0% のまま API が拒否し続け、解除と拒否を繰り返してキューを失敗で使い切るためです。ai-usage 自身が書いた一時停止（`source=ai-usage`）は同じ取得元どうしの比較なので、再発でも判定します。誤った解除の被害は、拒否されるまでに始まった（並列数ぶんの）タスクに限られます（レート制限で中断したタスクとして保存され、次の実行で再開される）。
- **解除した状態は削除しません。** 削除すると、まだ解除を読んでいないワーカーが「消えても元の時刻まで待つ」で取り残され、直後の再発も判定できなくなります。元の見積もり時刻を過ぎたら、期限切れの一時停止と同じく片付けます。

1 件だけ試しに始めて API の応答で回復を確かめる方式（probe）は採っていません。大きな低下の条件と再発ガードで、誤解除の被害は一度に並列数ぶんまでに抑えられるためです。

### ワーカーのゲートと claim（gate-claim）

ワーカーは自分で stop file を見たりキューを `mv` したりせず、内部サブコマンド `token-burn gate-claim` に「停止判定 + claim」をまとめて任せます。claim できた番号を stdout に出し、終了コードで **0 = claim 成功 / 10 = 恒久停止 / 20 = 処理できる pending 無し** を返します（待機中の進捗や警告は stderr へ出すので stdout は番号だけ）。

`pending-*` の先頭は実行番号を `usize` として比較して決めます。ゼロ埋めは最小 4 桁なので、辞書順だと `pending-10000` が `pending-9999` より先になり、TUI で確定した実行順が崩れます。claim 後も元の番号文字列（`0001` など）は保持します。空・非数字・ゼロ・`usize` の範囲外の番号はエラーとして返し、pending は移動しません。

**stdout が claim 番号専用であることは、`gate-claim` から起動する子プロセスにも及びます。** ワーカーは `CLAIMED=$(token-burn gate-claim ...)` で受けるため、`--revalidate` に渡した `usage-gate` が 1 行でも stdout へ書くと、その内容が claim 番号に連結されます。タスクは既に `claimed-*` へ rename 済みなので、壊れた名前でスクリプトを探して見つからず、`done` / `failed` / `retry` のどのマーカーも残さないまま 1 件（最悪は再検証が走るたびに 1 件ずつ）失われます。そのため (1) `usage-gate` と `gate-wait` の通知はすべて stderr へ書き、(2) `run_revalidation` は子の stdout を `/dev/null` へ捨て、(3) ワーカー側でも claim 出力が数字以外なら `Invalid claim output` を出してワーカーごと止める、の 3 段で守ります。

**判定と claim を同じロックの下で行うのが要点です。** 以前はシェル側で「stop file を見る → `mv` で claim」と 2 段に分かれており、その隙間に別ワーカーが停止を発行すると、停止後にタスクが 1 件（最悪、並列数ぶん）開始されていました。停止の発行（stop file の作成と pause の更新）も同じ sidecar ロック（`.<pause file>.lock`）を取るため、「停止を発行してから claim される」か「claim してから停止が発行される」のどちらかに必ず並びます。

- stop file があれば即停止。`Path::exists()` ではなく `symlink_metadata` で判定し、I/O エラーは「存在する」側（＝停止）へ倒します。`exists()` は metadata 取得エラーを「無い」に潰すため、権限異常で停止シグナルを見落とします。
- **デッドラインの検査はあらゆる「続行」より先**に行います。モニターも到達時に stop file を作りますが、その書き込みが失敗した場合や claim と競合した場合に期限後のタスクが始まってしまいます。ゲート自身が期限を持っているので自分で確かめます。期限は相対秒ではなく**絶対 Unix epoch** で渡します（ワーカーは別プロセスで、しかも待機を挟むため、相対値だと基準時刻がプロセスごとにずれる）。
- pause file の `resume_at` を**過ぎていればそのまま再開**します。これが上記の事故を防ぐ核心で、リセット済みの枠を理由に走らないままになることがなくなりました。
- `resume_at` がまだ先なら、その時刻まで待ってから再開します。待機中も毎秒 stop file と pause file を読み、**世代（`revision`）が変わっていたら状態全体を読み直します**。他のワーカーが恒久停止を書けばすぐ止まり、延長されればそちらまで待ち、早期解除されれば（前述「手動リセットでの早期再開」）見積もり時刻を待たずに再開します。遅い再開時刻だけを採る読み方では、解除しても元の時刻まで待ち続けます。延長後の枠名と理由も保持し、待機中の破損も同じ毎秒の読み直しで検出します。消えた場合は元の時刻まで待ちます。
- 早期解除済みの一時停止は何も止めていません。解除の後に来たワーカーは待たず、再検証もせずに claim します（解除はモニターが実データで確かめた結果）。claim の直前の再確認も `blocks(now)`（解除済みでなく `resume_at` が未来）で判定します。
- 待つと実行全体のデッドラインを越える場合は、待たずに恒久停止へ倒します。ただし ai-usage 連携があり（`--revalidate` がある）、モニターが回復を確かめる構成では、手動リセットで戻ればまだ進められるので、デッドラインまで待ちます（到達したら上のデッドラインの検査で止まる）。
- pause file が壊れて読めない場合は恒久停止（fail-closed）。読めないまま走り続けると、止めるべき場面で走ってしまいます。`resume_at` は正の epoch であることも検証します（負値を「期限切れ」と読むと即座に続行してしまう）。
- 待つのは**残 pending がある場合だけ**です。取るものが無いワーカーを待たせると、空のペインがリセット時刻まで居座ります。
- キュー列挙中の I/O エラーや claim の rename 失敗（対象が消えた競合を除く）はエラーとして伝搬します。空キューや一時的な競合と見なして正常終了・無期限再試行すると、pending が残ったままワーカーが止まるか、デッドラインまで同じ失敗を繰り返します。ゲートが 10/20 以外の非ゼロ終了を返したときは失敗を表示し、「全タスク完了」とは表示しません。

**一時停止から再開する直前だけ、実データで使用率を確かめ直します**（`--revalidate` に渡す `usage-gate`。ai-usage 連携が無ければ省略）。待機の根拠は停止時点の観測なので、これが無いと状況が変わっていても 1 件は開始してしまいます。逆に毎 claim で ai-usage を叩くのは無駄なので、一時停止を抜けた場合（見積もり時刻を過ぎた・早期解除された）に限ります。再検証が新しい pause を書けばそれに従って待ち直し、その一時停止を抜けた際にも再検証します（どの一時停止を再検証したかは世代と見積もり時刻の組で覚える。世代を持たない旧形式の書き込みが続いても見分けるため）。起動に失敗したり非ゼロ終了した場合は恒久停止へ倒し、stop file を書けなくてもそのワーカー自身は止めます（使用率を確認できないまま走らせない）。**再開が確定したら、期限切れの pause file は削除します。** claim はタスクごとに別プロセスなので、`resume_at` を過ぎた pause file を残すと以後の claim が毎回「一時停止から再開した」と判定し、タスクごとに再検証（ai-usage 起動）が走り続けます。削除は control ロックの下で読み直してから行い、まだ未来を指す pause は消しません（待機中の別ワーカーが延長を読む根拠のため）。早期解除済みの pause も、元の見積もり時刻までは消しません（前述「手動リセットでの早期再開」）。

一時停止中のワーカーは生存しており `worker-done-*` を作りません。モニターの早期停止判定（終了したワーカー数 ≥ ワーカー数）は待機中のワーカーを終了と数えないため、待機がそのまま「停止」と誤報告されることはありません。

### 停止シグナルを書けなかった場合

閾値を超えたのに stop / pause file を作れない（ENOSPC・権限不足等）と、後続を止める手段が無いまま走り続けます。`format-stream` はこれを検出したら**専用の終了コード 11** で終了し、タスクスクリプトはそれを見てワーカーごと止めます（通常のログパイプライン失敗は `failed-N` を記録して次のタスクへ進みますが、この場合だけは `WORKER_ABORT=1` を立ててループを抜けます）。

終了は入力を最後まで処理してから行います。検出した時点で打ち切ると、パイプが閉じて実行中の `claude` が SIGPIPE で落ち、表示整形の都合で数時間の実行を巻き添えにします。

### 使用率ゲート（usage-gate）

ai-usage 連携が有効なとき、`rate_limit_threshold`（%）は 2 経路で後続タスクを止めます。1 つは既存の `claude` stream-json `rate_limit_event` によるリアルタイム監視（タスク実行中の `utilization` が閾値超過で stop / pause 作成）。もう 1 つが **usage-gate** で、各タスク完了後（ワーカーが次の pending を claim する前）に内部サブコマンド `token-burn usage-gate` が `ai-usage --json` を実行し、その agent の `(profile, provider)` の weekly / five_hour `used_percent` を**枠ごとに**上記の判定へかけます。`claude` / `codex` 両方に効きます（codex は従来リアルタイム監視が無かったため特に有効）。

使用率を最大値へ潰してはいけません。潰すと「どの枠が閾値に触れたか」と「その枠のリセット時刻」が失われ、5 時間枠のように待てば回復する枠でも恒久停止になります。

- ai-usage は毎回 `--refresh` で取り直します（前述「ai-usage 連携」）。判定に使うデータが古いと、手動リセットの直後に枯れたままと判断したり、閾値を越えた後にタスクを始めたりするためです。実行中のアカウントに絞った取得（`--profile` / `--only`）が終了コード 2 以外で失敗したときは、全アカウント分を `--refresh` で取り直します。ai-usage は絞った対象に Chrome のセッションが無いと `No signed-in…` で終了コード 1 を返すため、そのまま失敗にすると、従来の「該当エントリ無しなら続行」が fail-closed の停止に変わってしまいます。起動できない・タイムアウトは取り直さず、従来どおり fail-closed です。並列ワーカーが同時に取り直した場合は ai-usage 側が 1 回の取得にまとめるので、token-burn 側で重複を抑える仕組みは持ちません。以前は TTL 20 秒の独自キャッシュ（`ai-usage-cache.json`）を通していましたが、その中身は ai-usage の共有キャッシュ（120 秒）を通した値で、判定のデータが 2 分以上古くなり得ました。`--cache-file` 引数は受け付けたまま使いません。ワーカースクリプトは実行開始時のバイナリが生成し、タスクごとに絶対パスで呼び直すため、長い実行の途中で `make install` すると古いスクリプトが新しいバイナリを呼びます。未知の引数として拒否すると usage-gate が失敗し、fail-closed で実行全体が止まります。
- 取得失敗時、および該当アカウントが `ok:false`（認証切れ等で ai-usage がエラーを報告）のときは fail-closed（使用率を確認できない以上、安全側で停止）。`ok:false` は取得成功でも「使用率を確認できない」状態であり、スケジュール解決（`ScheduleResolver`）が `ok:false` を失敗として fallback するのと一貫します（この検査が無いと `ok:false` かつ `used_percent` 欠損で走り続ける fail-open になります）。該当エントリ無し・`used_percent` 欠損（`ok:true`）時は過剰停止を避けて続行します。`stop_file` の作成にも失敗した場合（ディスクフル等）は黙って継続せず、エラーを伝搬してワーカーを止めます。pause file を書けない場合も同様に恒久停止へ倒します（待機の根拠を共有できない以上、走り続けるより止める側が安全）。
- stop file 作成は `create_new` で冪等（並列ワーカーから同時に呼ばれても安全）。既に走行中のタスクは止められませんが、次のタスク開始前チェックで停止・待機します。これは usage-gate と `claude` stream-json の rate_limit_event 経路の両方で共通の挙動です。

### 中断セッションの再開（resume）

`claude` エージェントのタスクがレート制限で終わった場合（`classify-result` の rate-limited。例: `You've hit your session limit · resets 2:30pm (Asia/Tokyo)`）、token-burn はその Claude Code セッションの `session_id` を `resume.json` に保存します（`src/resume.rs`）。次の `token-burn run` が同じターゲットを同じエージェント（展開後の `RuntimeAgent` 名）で選ぶと、元のプロンプトから新しいセッションを始めるのではなく、`claude --resume <session_id> "<継続プロンプト>"` でそのセッションを続きから再開します。レート制限で失敗した後は、同じコマンドをもう一度打つだけで作業が続きます。

**なぜ再開するか。** レート制限で終わったタスクは `state.json` に記録されないため、次の実行で同じターゲットがもう一度選ばれます。以前はそこで元のプロンプトから新しいセッションを始めていたため、中断までに積み上げた調査・判断の文脈（実ログでは 95 分・327 ターン）が丸ごと失われ、同じ調査をやり直すところからトークンを使っていました。transcript はアカウントの config dir に残っており、`--resume` すれば同じ session ID のまま会話を引き継げます（fork しない）。再開後のストリームでは過去の `task_notification` と `result` が再送された実例もある。整形器は複数 `result` を処理し、`classify-result` は最後の `result`（末尾に続く何もしなかった通知のターンは読み飛ばす。後述「`classify-result`」）を分類する。

**`state.json` に同居させない理由。** `State` は `#[serde(flatten)]` した `HashMap<エージェント名, HashMap<ディレクトリ, 処理時刻>>` で、top-level のキーはすべてエージェント名として読まれます。型の違う top-level キーを足すと、それを知らない旧バージョンのバイナリは `state.json` の解析に失敗して空状態へ落ち（`State::load` は JSON 破損時に警告して空状態で続行する）、全ターゲットを未処理と判断して再処理します（クォータの二重消費）。`resume.json` は `state.json` と同じディレクトリに置き（デフォルト `~/.config/token-burn/resume.json`）、同じく sidecar ロック（`.resume.json.lock`）の下で、同一ディレクトリのテンポラリファイル → `rename` の atomic 更新で書きます。

読み込みの方針は `state.json` と意図的に変えています。計画時に `resume.json` が読めない・壊れている場合は警告を出して空として扱い、その実行では再開しないだけで走らせます。再開は中断した文脈を引き継ぐための最適化で、読めなくても新しいセッションで始まるだけで処理済み判定は狂わないため、実行を止める理由になりません。一方、更新（保存・削除・失敗の記録）のときに既存ファイルが読めない・壊れている場合は、書き戻さずにエラーにします。空として上書きすると、他のターゲットの中断記録を黙って消してしまいます。

**エントリ。** エージェント名 → 絶対パスのディレクトリの 2 段で持ちます（ディレクトリのキーは `state.json` と同じ形）。

| フィールド | 内容 |
|---|---|
| `session_id` | 再開するセッション（UUID）。`classify-result` が分類に使うのと同じ `result` イベント（`classify::ResultEvents`）から取り、無ければ `system` / `init` へ落ちる |
| `interrupted_at` | 中断を記録した時刻 |
| `retry_after` | 任意。これより前に再開しても同じ 5 時間枠で拒否されると見積もった時刻（後述「リセット前の保留」） |
| `retry_basis_percent` | 任意。拒否されたときの 5 時間枠の使用率（%、API の値）。`retry_after` と一緒に記録し、次の実行の開始時に実データと比べて回復を確かめる。以前の版の記録には無い |
| `prompt_hash` | そのターゲットの**元の**実効プロンプトのハッシュ（`fnv1a64:<16 桁の 16 進>`） |
| `message` | 任意。上限到達メッセージ（表示用） |
| `log` | 任意。中断した実行の jsonl のパス |
| `failed_resumes` | 再開してレート制限以外の理由で失敗した回数 |

- `session_id` は保存時と再開時の両方で UUID 形式かを確かめます。`claude --resume` は値が UUID でなければ検索語として扱い、対話的なピッカーを開こうとするため、無人実行でそれを踏むと止まります。保存時に取り出せなければ保存せず（再開できない記録を残さない）、保存済みの値が壊れていれば再開しません。
- `prompt_hash` に std の `DefaultHasher` は使えません。アルゴリズムが Rust のリリース間で保証されないため、ツールチェーンを上げただけで全エントリが「プロンプトが変わった」と判定されます。暗号学的な強度は要らない（同一性の確認だけ）ので、依存を増やさず FNV-1a（64bit）を使い、将来アルゴリズムを変えても取り違えないよう名前を前置します。
- ハッシュは継続プロンプトではなく元のプロンプトから取ります。再開したセッションが再びレート制限で切られて保存し直すときも同じです。継続プロンプトから取ると、次の実行で「プロンプトが変わった」と判定されて再開されなくなります。再開時に元のプロンプトを送らないのは、元の指示が会話履歴に残っているためです。

**保存するのはレート制限だけ。** リトライ可能エラー（408/429/5xx、`Connection closed mid-response` 等）、`result` を出さないままのクラッシュ、キャンセル（Ctrl-C）、ログパイプラインの失敗は保存せず、従来どおり次の実行で最初から処理します。リトライ可能エラーは原因が多岐にわたり、会話がどこまで永続化されたかもまちまちなので、初版では意図的に外しています。対象は `claude` エージェントだけです（`codex` には stream-json の分類パイプラインが無く、中断を判定できない）。エントリをエージェント単位で持つのは、transcript がそのアカウントの `CLAUDE_CONFIG_DIR` の下にあり、別アカウントからは再開できないためです。`dedup_scope` で処理済み履歴を共有していても、再開するのは中断したエージェント自身だけです。

**再開する条件。** 保存済みエントリを使うのは次をすべて満たすときだけで、1 つでも欠ければ従来どおり新しいセッションで始めます。

- 再開が有効: `--no-resume` / `--fresh` が無く、`[settings] resume_interrupted` が `false` でない（デフォルト `true`）。`--no-resume` / `--fresh` は「今回は再開しない」だけで、実行中の新しい中断は保存します。`resume_interrupted = false` は保存もしません
- エージェントの `command` が自分でセッション系フラグを渡していない: `--resume` / `-r`、`--continue` / `-c`、`--session-id`、`--fork-session`、`--no-session-persistence`、`--from-pr`。渡していればそのエージェントでは中断の保存も再開もしません（以前に保存したエントリがあれば、一覧に使わない理由を出す）。token-burn が足す `--resume <id>` と衝突するためです（`--continue` は直近の別セッションを、`--session-id` は固定 ID を選び、`--no-session-persistence` はそもそも再開できるセッションを残さない）。判定はシェル文字列の部分一致ではなく argv の要素単位で、`--flag=value` 形式も拾い、`--` 以降の位置引数は見ません。部分一致だと `--model=resume-model` のような別オプションの値で誤検知します
- 現在の実効プロンプトが `prompt_hash` と一致する: プロンプトを編集した後で古い指示の続きをさせても意味が無いので、新しいセッションで始めます
- 処理済み判定と同じ範囲（`dedup_scope`）に、`interrupted_at` より新しい処理済み記録が無い: たとえば `dedup_scope = "global"` で中断の後に別のエージェントがそのターゲットを完了していれば、中断したセッションはもう古くなっています

使わない場合は、`list` / `run` のターゲット一覧に理由（再開無効 / プロンプト変更 / より新しい処理済み記録 / 保存された ID の破損）を添えます。黙って新しいセッションで始めると、「再開されるはずだったのに最初からやり直した」理由をログから追えないためです（処理済みスキップの内訳を `SkipSummary` で出すのと同じ理由）。

使わなかったエントリは、そのターゲットで新しいセッションを起動する直前に破棄します（`ResumePlan::discard` → タスクスクリプトの `resume-entry forget --session <古い ID>`）。新しいセッションが作業を始めた時点で、古いセッションの文脈はリポジトリの実態より古くなります。残しておくと、`--no-resume` / `--fresh` で始めた新しいセッションがリトライ可能エラーで終わった（＝保存されない）場合に、次の実行がより古い中断セッションを再開して、新しいセッションの作業と食い違う計画のまま続けてしまいます。ID が一致するときだけ消すので、同じ実行の中で後から保存された記録（新しいセッションが再びレート制限で切られた等）は消しません。計画から外れたターゲット（`limit` / TUI）の記録には触れません。

固定の有効期限は設けません。transcript が残っているかどうかは Claude Code 自身の保持設定で決まり、token-burn からは試すまで分かりません。期限で切れば、残っているセッションを捨てるか、消えたセッションを試すかを必ずどこかで取り違えます。消えていた場合も同じタスクの中で新しいセッションへ切り替えるため（下記）、試すコストは起動 1 回ぶんで済みます。

**継続プロンプト。** 再開時に送るプロンプトは `[prompts] resume` で変えられます（リテラル文字列、または `.md` で終わるパス。`[prompts].default` と同じ規則で解決）。解決するのは、limit と TUI の後の実行する対象に再開するタスクがあるときだけです（`planned_resumes` で対象に絞ってから `resume_options` へ渡す）。再開の判定は再開できるターゲットを先頭へ寄せるため limit より前の全候補で行うので、絞らずに渡していた頃は、外れたターゲットの記録のために `.md` を読み、読めないことを理由に実行全体が止まっていました。既定は組み込みの英語の文で、次をモデルに伝えます。

- 前のセッションはレート制限で切られ、このセッションはその続きであること（元の指示と進捗は履歴にある）
- まずリポジトリの状態を確かめること（`git status`、現在のブランチ、`git worktree list`、未コミットの変更）
- 実行中だったサブエージェント・バックグラウンドタスクは止まっているので、完了したと仮定せず結果を確かめること
- 完了済みの操作（コミット・push・リリース）を盲目的に繰り返さないこと
- そのうえで元の指示の残りを仕上げること

中断はターンの途中で起きるため、履歴にあるモデルの認識と実際のリポジトリの状態はずれ得ます。背景で動いていたサブエージェントや Bash はセッションと一緒に止まっていますが、履歴には完了の通知が届いていません。中断前に済んでいたコミットや push、リリースを繰り返せば二重の副作用になります。

**再開したタスクの結末。**

| 結末 | `classify-result` | エントリの扱い |
|---|---|---|
| 成功 | 0 | 従来どおり `token-burn mark` が `state.json` へ記録し、続けてエントリを削除する |
| 再びレート制限 | 2 | 上書きする（同じ `session_id`、新しい `interrupted_at` / `retry_after`、`failed_resumes` は 0） |
| セッションが既に無い | 4 | 削除し、同じタスクの中で元のプロンプトから新しいセッションを始め直す |
| 起動前の一時的な失敗（コマンドが result を残さず 75 で終了） | 0（result 無し） | 変更しない（失敗として数えない）。マーカーは `retry-N` で、次の実行で同じセッションを再開し直す |
| その他の失敗（キャンセル以外） | 1、または result 無しの非ゼロ終了（75 を除く） | `failed_resumes` を 1 増やし、3 回に達したら削除する |
| リトライ可能エラー / キャンセル | 3 / — | 変更しない |

- `mark` は `state.json` を先に書き、エントリはその後で消します。逆順だと、エントリを消した直後に落ちたときに処理済み記録も再開情報も残らず、完了済みのターゲットを次の実行でまた最初から処理します。`state.json` を先に書いておけば、消し損ねたエントリは「`interrupted_at` より新しい処理済み記録がある」条件で使われなくなるだけなので、削除の失敗は警告にとどめます。`mark` は session ID を問わずそのエージェント・ディレクトリのエントリを消し、`resume.json` が無ければ何もしません（ロックファイルも作らない。`codex` など再開と無関係なエージェントの `mark` でも呼ばれるため）。
- 再開情報の保存と失敗回数の更新は `failed-N` を作る前に完了させます。モニターは全タスクのマーカーを確認するとセッションを閉じるため、先にマーカーを作ると保存中のワーカーが終了し、中断セッションを失います。
- 再びレート制限なら `failed_resumes` を 0 へ戻します。上限まで走れたこと自体が、そのセッションを続けられる証拠だからです。
- 3 回で捨てるのは、壊れた transcript のように二度と続けられないセッションを、実行のたびに再開しては失敗し続けるのを防ぐためです。1 回で捨てないのは、認証切れのようにセッションと無関係な原因でも失敗するためです。リトライ可能エラーとキャンセルは、そのセッションを続けられるかどうかについて何も示さないので数えません。
- `result` を出さずに非ゼロ終了した再開（`classify-result` は 0 のまま `CMD_EXIT` だけが非ゼロ。タスクスクリプトの `0)` 分岐）も失敗として数えます。transcript の読み込みで落ち続けるセッションは `result` を残さないため、分類 1 だけを数えていると上限に届かず、エントリが永久に残って実行のたびに再開しては落ちます。
- ただし終了コード **75**（sysexits.h の `EX_TEMPFAIL`。`executor::scripts::LAUNCH_TEMPFAIL_EXIT`）だけは数えません。これは「エージェントを起動する前に一時的な理由で諦めた」ことを知らせる、エージェントのコマンドとの約束です。`claude` を起動する前に設定を同期するラッパースクリプトのように、起動の前段で失敗し得るコマンドが、同期の衝突やロック待ちのタイムアウトで 75 を返す想定です。エージェントは 1 ターンも動いていないので、タスクは `failed-N` ではなく `retry-N` とし（`error-N` には他の失敗と同じくペインの最終行を残す）、`resume-entry fail` も呼ばず、エントリはそのまま次の実行で再開し直します。数えていた頃は、2 つのワーカーが同じ秒に起動してラッパーの同期が衝突し、`claude` が起動する前に落ちただけで、2 件のセッションが `failed_resumes` 2 に達していました（もう 1 回で捨てられる）。Claude Code 自身は 75 で終わらないため、上の transcript で落ちるクラッシュと取り違えることはありません。それ以外の result 無しの非ゼロ終了は従来どおり数えます。
- 75 で終わったコマンドが何も出力していなければ jsonl は空になりますが、この場合はログ・分類パイプラインの故障（後述「完了時の自動終了」の節にある、空の jsonl を `failed-N` にする検査）として扱いません。整形器と `tee` は成功しており、空なのはエージェントが起動しなかったためなので、分類（result 無しは 0）へ進めて `0)` 分岐で同じく `retry-N` にします。検査を外すのは 75 のときだけで、それ以外の終了コードの空の jsonl は従来どおり `failed-N` です。
- 同じ約束は再開しないタスク、再開できずに新しいセッションへ切り替えた 2 回目の試行、`claude` 以外のエージェント（終了コードで判定する分岐）にも同じく効きます。いずれも 75 なら `retry-N`、それ以外の非ゼロ終了は `failed-N` です。キャンセル（Ctrl-C）は終了コードより先に見て、従来どおり `failed-N` にします。
- セッションが消えていると、Claude Code は `No conversation found with session ID: <id>` を出し、exit 1 と共に `subtype:"error_during_execution"`・`num_turns:0`・`errors:[...]` の `result`（`result` 文字列は無い）を出します（Claude Code 2.1.280 と 2.1.357 で実測）。2.1.357 では、構造化された理由 `startup_failure_reason:"resume_target_not_found"` も付きます。`classify-result` はこの形（`subtype` が `error_during_execution`、`num_turns` が 0 で、かつ `startup_failure_reason` が `resume_target_not_found` か、`errors[]` のいずれかが `No conversation found with session ID` を含む）に限って **4 = 再開不能（resume unavailable）** を返し、レート制限の判定より先に見ます。通常の失敗（1）に落とすと `failed_resumes` を数えるだけになり、エントリが捨てられるまで何も起きない再開を 3 回繰り返します。形で絞るのは、任意のエラー文で判定すると、本当に失敗したタスクを「まだ始まっていない」と見なして新しいセッションで二重に実行してしまうためです（`result` 本文に同じ文言があるだけのものや、起動時の別のエラーは 1 のまま）。
- 新しいセッションは次の実行を待たずに同じタスクの中で始めます。次の実行がすることはまさに新しいセッションでの開始なので、今やれば実行 1 回ぶん早く済みます。失敗した再開は 1 ターンも進んでいない（`num_turns:0`）ので二重実行にもなりません。この 2 回目の試行は元の `<NNNN>_<name>.jsonl` / `.log` の隣の `<NNNN>_<name>.fresh.jsonl` / `<NNNN>_<name>.fresh.log` に書き、その結末は通常のタスクと同じに扱います（マーカーも 2 回目の結果で決まり、レート制限なら新しいセッションを保存する）。ログを試行ごとに分けるのは、分類も `session_id` の抽出も jsonl の最後の `result`（末尾の何もしなかった通知のターンを除く）を読むためです。同じ jsonl へ追記すると、新しいセッションが `result` を出さずに終わったとき（クラッシュ等）に再開失敗側の `result` を読んでしまい、上書きすれば再開に失敗した記録が消えます。キャンセルで 2 回目へ切り替えなかった場合と、再開しないタスクで万一 4 が返った場合は失敗として扱います。

**リセット前の保留（`retry_after`）。** 保存時には jsonl の最後の `status:"rejected"` の `rate_limit_event` を見て、それが 5 時間枠（`rateLimitType:"five_hour"`）の拒否なら、その枠の構造化された `resetsAt` に一時停止と同じ 30 秒の反映猶予を足した時刻を `retry_after` に記録します。本文の `resets 2:30pm (Asia/Tokyo)` は解析しません（日付を持たない時刻表記で、タイムゾーン名の解決と「今日か明日か」の推測が要る）。次の場合は記録しません: overage を使っている拒否（月次の追加課金枠まで使い切った状態で、5 時間枠のリセットを待っても解けない。後述「レート制限の自動停止判定」と同じ理由）、5 時間枠 1 周期より先を指す値（枠の取り違えか壊れた値。一時停止の妥当性検査と同じ許容幅）、既に過ぎている時刻（待つ必要が無い）。

次の実行の計画に `retry_after` がまだ未来のセッションが含まれていれば、その実行全体をその時刻まで一時停止した状態で始めます。時刻は計画に残ったタスク（`limit` や TUI で外れたターゲットは待機の根拠にしない）の `retry_after` の最大値です。5 時間枠はアカウント単位なので、再開以外のタスクもそれまでは通りません。仕組みは実行中に 5 時間枠へ触れたときと同じで、tmux を起動する前にその実行の pause file（`<stop file>-pause.json`）を書いておきます。そのため待機、待つとデッドラインを越える場合の停止、ai-usage 連携時の再開直前の再検証は、すべて既存の `gate-claim` がそのまま扱います。この pause file を書けなければ実行を始めません。実行計画にも保留（`Hold:`）を表示します。保留が無いと、リセット前に同じコマンドを打ち直したとき、再開したセッションが即座にまた同じ枠で弾かれ、そのたびに継続プロンプトだけが transcript へ積み上がります。

ただし `retry_after` は見積もりにすぎず、利用者は手動リセットで枠を早く戻せます（前述「手動リセットでの早期再開」）。ai-usage 連携がある構成では、TUI で対象を確定した後・tmux を作る前に、実行中のアカウントを `--refresh` で取り直して開始の仕方を決めます（後述「実行開始時の判定」）。`retry_after` で保留するのは、実データで回復を確かめられなかったときだけです。`retry_basis_percent` が無い旧記録は根拠が不明のまま扱い、回復を確かめられないので `retry_after` まで保留します（100% と補うと、42% で拒否された記録を 42% のまま回復とみなしてしまう。複数の記録をまとめるときも、不明な記録を既知の使用率で補わない）。保留した場合も、根拠が分かっていれば、実行中はモニターが回復を確かめ続けるので、手動リセットで戻れば早めに解除されます。ai-usage 連携が無い構成では、`retry_after` まで保留します。

**実行開始時の判定。** ai-usage 連携がある構成では、取り直した実データを `rate_control::evaluate` にかけ、次のように始めます。

| 実データ | 開始の仕方 |
|---|---|
| 週次枠など、デッドラインと同じ周期の枠が閾値以上（`Stop`） | タスクを 1 件も始めない。理由を表示し、tmux も実行用のファイルも作らずに戻る |
| 5 時間枠などが閾値以上（`Pause`） | 実データの再開時刻まで一時停止した状態で始める（`source=ai-usage`）。再開セッションの有無を問わない（枠はアカウント単位）。`retry_after` が未来の記録があれば、その条件も `merge_pauses` で残す（再開時刻は遅い方、解除の条件は厳しい方。実データの枠の方が早く空いても、記録の拒否の条件を満たすまで解除しない） |
| どの枠も閾値未満（`Proceed`） | `retry_after` が未来の再開セッションを、拒否時の使用率と実データで `check_recovery` にかける。回復していれば待たずに始め、確かめられなければ最も遅い `retry_after` まで保留する（`source=saved`）。待たずに始めるとき（`StartGate::Recovered`）は、記録をまとめた一時停止を「解除した状態」で pause file に残す（実行中のモニターの早期解除と同じ）。直後に API がまた拒否したら再発の印（`relapse=1`）が付き、取得元の違う ai-usage の値では解除しない。何も書かずに始めていた頃は、ai-usage が別のアカウントを見ている構成で、同じ誤った値での解除と拒否を 1 巡余分に繰り返していた |
| 使用率を確認できない（取得・解釈の失敗、`ok:false`） | タスクを 1 件も始めない（usage-gate と同じ fail-closed。始めると使用率の分からないまま並列数ぶんのタスクが走り、codex にはタスク中の停止の経路も無い） |

始めないときは `Not started: <理由>` を出します（理由は実行計画の `Stop:` 行と同じ）。固定の「閾値以上」の文言にしていた頃は、ai-usage の取得に失敗したときも閾値超過のように読めていました。
| 出力に該当アカウントが無い | `retry_after` による保留（usage-gate と同じく、過剰停止を避けて続行する扱い） |

取り直した全アカウント分の JSON は statusline 用キャッシュの初期化にも使い、起動時の取得を 1 回で済ませます。ドライランの実行計画も同じ判定を表示します。

**実行順。** 再開できるターゲットは各グループの先頭へ寄せます。ソートキーは `defer` → 可視性（いずれかの `[[scan]]` が `public_first = true` のときだけ）→ 再開の有無 → 最終ファイル変更日時（古い順）です。中断したリポジトリは中断の直前まで変更されていたので、古い順だけで並べると末尾へ回り、`limit` で切られて再開されないまま終わります。一方で `defer` / `public_first` はユーザーが明示した優先度なので、その上には置きません。`token-burn run PATH...` は従来どおり CLI の指定順を保ったまま再開も行います（「同じコマンドをもう一度打つ」の典型例）。

**表示。** `list` / `run` の `=== Targets ===` では、再開するターゲットの下に `↻ resume <短縮 session id> (rate limited <時刻>)` の行を、保存済みセッションを使わないターゲットの下にその理由の行を出します。実行計画はそのタスクの `Resume: <session id>` を出し、`Prompt:` 行には元のプロンプトではなく継続プロンプトを表示します（実際に送る方を見せないと、再開時に何が送られるかをドライランで確かめられない）。`-i` の TUI は再開する行に `↻` を付け、ヘッダーに `↻` の意味と件数を出します。ワーカーペインは `claude` を起動する前にセッションを再開する旨を、2 回目の試行へ切り替えるときはその旨を出します。tmux から戻った後の最終集計には、この実行で保存した中断セッションの件数と「同じコマンドをもう一度打てば続きから再開する」旨を（リセット時刻が分かればそれも）添えます（`saved_sessions_notice`。この実行の開始より後に保存された記録だけを数える）。失敗の集計だけでは、次の実行が最初からやり直しになるように読めるためです。

**CLI。** `--no-resume` はその実行に限り保存済みセッションを無視します。処理済みのスキップは効いたままで、使わなかったエントリは上記のとおり新しいセッションの起動直前に破棄します。`--fresh` は「最初からやり直す」指定なので、処理済み履歴と保存済みセッションの両方を無視します。どちらも実行中の新しい中断は保存します。

**内部サブコマンド（`resume-entry`）。** ワーカースクリプト専用の隠しサブコマンドです。

- `token-burn resume-entry save --jsonl <jsonl> --prompt-file <file> -- <agent> <dir> <state_file>`: jsonl から `session_id` / 上限メッセージ / `retry_after` を取り出して保存する（同じエージェント・ディレクトリの既存エントリは置き換える）。`--prompt-file` は `prompt_hash` を取る元のプロンプトで、再開したタスクでも元のプロンプトを渡す
- `token-burn resume-entry forget --session <id> -- <agent> <dir> <state_file>`: 保存中の `session_id` が一致するときだけ削除する（再開不能だったとき、および使わなかったエントリを新しいセッションの起動直前に破棄するとき）
- `token-burn resume-entry fail --session <id> -- <agent> <dir> <state_file>`: `session_id` が一致すれば `failed_resumes` を 1 増やし、3 回に達したら削除する

どのエージェントのどのディレクトリかは、`mark` と同じ並びの位置引数で渡します。`--` の後ろに置くのは、`-` で始まるエージェント名を token-burn 自身のオプションと読ませないためです（`mark` も `mark -- <agent> <dir> <state_file>` で呼ぶ）。`--` の無い以前の並びも受け付けます。長い実行の途中で token-burn を入れ替えると、古いワーカースクリプトが新しいバイナリを呼ぶためです。隠しサブコマンドの引数を変えるときは、以前の並びも通るようにしてください。`resume.json` のパスは `state_file` の隣として導出します（ワーカーへ新しいパスを配らずに済む）。`forget` / `fail` が `--session` の一致を条件にするのは、遅れて終わった試行が、その後に保存された別セッションのエントリを消したり数えたりしないためです。

これらのコマンドの失敗はワーカーを止めず、警告を出すだけです。再開情報は最適化であり、失っても次の実行が最初からやり直すか再開を 1 回余分に試すだけで、停止シグナル（stop / pause file）のように書けないと安全を損なう性質のものではありません（前述「停止シグナルを書けなかった場合」とは逆の判断）。タスクマーカーも変えません（レート制限で中断したタスクは従来どおり `failed-N`）。

**スコープ外。** 一時停止が明けた後に中断したタスクを同じ実行の中でキューへ戻して再開すること、`codex` セッションの再開、リトライ可能エラーで終わったセッションの再開は扱いません。

### モニターペイン（`token-burn monitor`）

tmux の左ペインは、隠しサブコマンド `token-burn monitor --manifest <monitor.json>` が動く常駐プロセスです（`src/monitor/`、ratatui）。`execute_plan_tmux` は起動情報を実行用の一時ディレクトリ（0700）の `monitor.json` に書き、tmux の `new-session` にはこの起動コマンドだけを渡します。起動情報には、エージェント名・表示用コマンド・リセット・タスク数・デッドライン・マーカーと stop file のパス・セッション名・ai-usage のコマンドが入ります。ai-usage のコマンドは env の前置きとクォートを済ませたシェル文字列なので、tmux の shell-command へもう一段埋め込むとクォートが二重になって壊れやすいためです。

以前のモニターは Rust が生成する bash スクリプトでした。負荷のグラフには計測の履歴を持ち続けるプロセスが要るため、Rust へ移しました。ratatui は前回の画面との差分だけを書き換えるので、毎秒描き直してもちらつきません（bash 版は `\033[H\033[J` で全体を消してから描いていたため、10 秒ごとの再描画に限っていた）。

画面は上から、見出し（エージェント・コマンド・リセット・タスク数・ワーカー数・ログ）、ai-usage の使用量、マシン負荷（CPU・メモリ・スワップ・ディスク）、エラー、通知、最下行の進捗です。

- **ai-usage の使用量**: ai-usage 連携が有効なときだけ出します。**10 秒ごと**にモニター自身が `ai-usage --json` を実行してキャッシュ（`ai-usage-cache.json`）を置き換え、その直後に `--input <cache>` 付きの statusline で描きます。キャッシュは表示専用で、中身は ai-usage の共有キャッシュ（既定 120 秒）を通った値です。停止の判定（usage-gate）と一時停止中の回復の確認は、実行中のアカウントを `--refresh` で取り直すので、このキャッシュを読みません（前述「ai-usage 連携」）。置き換えは同じディレクトリの一時ファイルから rename で行い、JSON として読めない出力では置き換えません（壊れたキャッシュを statusline が読むと表示を失うため）。間隔は取得の開始ではなく完了から数えます（取得が間隔より長くかかったときに休みなく取得し続けないため）。取得に失敗したら直前の表示を残します（fail-soft）。statusline の色（SGR）は ratatui のスタイルへ変換し、それ以外のエスケープシーケンスと制御文字は捨てます（ペインのタイトルを書き換える OSC などを素通しさせない）。ペインより長い行は折り返さずに切ります。
- **CPU とメモリのグラフ**: 1 秒ごとに計測し、直近 5 分を 1 行の sparkline（`▁`〜`█`）で描きます。グラフの列はサンプル 1 個ではなく時間の区間で、5 分をペインの幅で割った区間ごとに平均します（1 列 1 サンプルにすると、幅によって表示する時間が変わる）。縦軸は 0〜100% に固定します（自動で拡大すると 5% の揺れが大きな山に見える）。CPU とメモリのグラフは同じ幅・同じ開始列にそろえ、同じ列が同じ時刻を指すようにします。記録開始前と欠測の区間は空白で、0% は最下段の `▁` なので見分けられます。数値は直近 5 秒の平均です（1 秒ごとの値は振れが大きい）。CPU のグラフは 1 色に固定し、メモリのグラフは逼迫した区間だけ状態の色（warning は黄、critical は赤）にします。逼迫度は色だけで伝えず、`pressure normal` / `WARNING` / `CRITICAL` の文字でも出します。
- **計測**（`src/monitor/system.rs`。依存は増やさない）: macOS は `libc` の `host_statistics`（CPU の累積 tick）、`host_statistics64`（メモリ・圧縮・スワップアウトの累積ページ数）、`sysctl`（`hw.memsize`、`vm.swapusage`、`kern.memorystatus_vm_pressure_level`）、Linux は `/proc/stat`・`/proc/meminfo`・`/proc/vmstat` を読みます。CPU 使用率は前回の計測との差分で、u32 の tick は巻き戻りを `wrapping_sub` で扱います。メモリ使用量は macOS ではアクティビティモニタの「使用済みメモリ」（internal − purgeable + wired + compressor）、Linux では `MemTotal − MemAvailable` で、ファイルキャッシュを含めません（キャッシュを含めると、余裕がある状態でも 100% 近くに見える）。ページサイズは 4096 に決め打ちしません（Apple Silicon は 16384）。`mach_host_self()` は呼ぶたびに送信権が増えるので、1 回だけ取って `Drop` で解放します。libc 0.2.191 で非推奨か宣言の無い Mach の関数（`mach_host_self` / `mach_port_deallocate` / `host_page_size` など）は、依存を増やさず `system/macos.rs` で宣言します。
- **計測の間隔は 1 秒より短くしない**: macOS の `host_statistics` / `host_statistics64` は、OS に付属しないプロセスからの呼び出しを、統計の種類ごとに 1 秒の窓あたり数回（実測で 7〜9 回）までしか計算し直さず、それを超えると直前の結果を成功（KERN_SUCCESS）として返します。窓と回数はシステム全体で共有です。1 秒より短い間隔で読むと、エラーにならないまま値が止まり、CPU の差分が 0 になります。モニターは `tokio::time::interval(1s)` に `MissedTickBehavior::Delay` を付けて計測します（既定の Burst は遅れた分を立て続けに呼び直し、この制限に当たる）。
- **スワップ**: 使用量/総量、直近のスワップアウトの速さ（累積ページ数の差分 × ページサイズ / 経過秒）、macOS では圧縮メモリの量を出します。スワップの使用量が残っているだけでは重さを表さないので、速さを併記します。
- **ディスク**: ai-usage 連携が有効なら、使用量とは別に **30 秒ごと**に `ai-usage --disk --json` を実行します（`build_disk_cmd` が `[ai_usage].command` の `--json` の前に `--disk` を挿す）。Finder と同じ基準の available / purgeable / free と、ai-usage の設定の `[tui].disk_mounts` のボリュームが出ます。ディスク容量を使用量の JSON とキャッシュに混ぜないのは ai-usage 側の方針です。ai-usage が `--disk` を知らない古い版（clap の使い方の誤りで終了コード 2）か、`schema_version` が 1 でない出力のときは、その実行の残りを OS の `statvfs("/")` に切り替えます。何度試しても変わらないためです。ai-usage 連携が無い構成でも `statvfs` で起動ディスクを出します。`statvfs` ではパージ可能な領域が分からないので内訳に出しません（Finder の「利用可能」と同じ値だと誤解させない）。取得の失敗・応答なしでは直前の値を経過時間付き（`· 3m ago`）で残し、取り外したボリュームとネットワークボリュームの古い値は出しません。バーの配色と内訳の段階は ai-usage の TUI と同じです（使用中は 80/90/95% で黄・橙・赤、パージ可能は灰、空きは暗い灰）。
- **外部コマンド**（`src/monitor/process.rs`）: ai-usage は `bash -c` で、新しいプロセスグループの先頭として起動します。期限（使用量は 30 秒、ディスクは 10 秒）を過ぎたらグループへ SIGTERM、1 秒後に SIGKILL を送ります。bash の子（ai-usage）やその子まで止めるためで、直接の子だけを殺すと孫が stdout を握ったまま残り、EOF を待つ読み取りが終わりません。SIGKILL の後も終わらない（戻らない I/O で止まっている）プロセスは裏で回収を待ち、その間は次を起動しません（止まったプロセスを増やさない）。取得は別のタスクで行うので、待っている間も停止判定・負荷の計測・描画は止まりません。stderr はペインに出しません（描画を壊すため）。 別のプロセスグループにしたぶん、tmux がペインを閉じたときの SIGHUP はこれらの子に届きません（bash 版では子が同じグループにいたので、ペインと一緒に止まっていた）。そのため起動中のグループを記録し、モニターが終わるとき（全タスク完了・停止・2 回目の Ctrl-C でのセッション終了、外から `kill-session` されたときの SIGHUP）に `process::terminate_all` で TERM、200ms 後に KILL を送ります。終了処理は `std::process::exit` なので、Drop も `kill_on_drop` も動かないためです。
- **文字幅**: ratatui が数える文字幅（unicode-width）と端末が実際に使うマス数が食い違うと、差分の書き込み位置がずれて表示が崩れます。`⏱ ⏸ ⚠ ⏹` のように East Asian Width が N の絵文字は端末によって 1 マスにも 2 マスにもなるので使わず、常に 2 マスの絵文字（`⏰ 💤 ⏳ ⌛ ⛔ ✅ ❗ 🛑 ❌ 📁`）だけを使います。
- **経過時間の時計**（`src/monitor/clock.rs`）: 負荷の履歴とディスク容量の経過時間は、スリープ中も進む `clock::now` で測ります。`Instant` は macOS でも Linux でもスリープ中に止まるので、そのまま使うと、復帰の直後に何時間も前の計測を「直近 5 分」の続きとして描きます。
- **狭い・低いペイン**: 進捗の行は件数と失敗の数を先に確保し、バーは余った幅に 10〜20 マスで置きます。10 マスも置けなければバーを省き、さらに狭ければ時刻を短い形（`⏰ 3d01h01m`）にし、最後に件数の括弧を省きます。通知と警告は単語の区切りで折り返し、1 行目の字下げを保ちます（切り捨てると Ctrl-C の案内が読めなくなる）。高さが足りないときは、最下行の進捗 → モニター自身の警告（stop file を書けなかった等）→ 通知 → エラー（少なくとも 1 件と `+N more errors`）→ 本文（見出し・使用量・負荷）の順に行を割り当て、本文は末尾から削ります。進捗の前の空行は、ほかの行をすべて割り当てて余りがあるときだけ置きます（先に確保していた頃は、残り 1 行の低いペインでエラーの行が 1 行も出なかった）。エラーの前の空行も同じで、エラーを 1 件も削らずに置けるときだけ置きます。
- **一時停止の通知**: `Paused: <pause file の reason を 1 行に畳んだもの> — resuming at HH:MM` の形で、pause file に書いた「成立している条件」をそのまま出します（例: `Paused: request rejected (five_hour); five_hour at 42% — resuming at 13:10`）。原因によらず `window over threshold` と出していた頃は、42% で拒否された一時停止や前回の記録から保留した一時停止でも閾値超過に見えていました。理由が空の旧形式は `Paused: <枠名> window — resuming at HH:MM` です。再開時刻がデッドライン以降なら、その時刻に再開することは無いので、`Paused: <理由> — the window resets at HH:MM, after the deadline` と出し、最下行はデッドラインまでの残り時間のままにします（回復を確かめる構成では `; resuming only if the window is reset before then` を添える）。一時停止の有無に加え、再開時刻・枠名・理由の変更でも通知を描き直します。一時停止のまま延長された場合も、通知の再開時刻と最下行の残り時間を同じ観測にそろえるためです。早期解除済みの pause は一時停止として扱いません（通知と最下行の進捗がデッドラインまでの残り時間に戻る）。
- **回復の確認（`src/monitor/recovery.rs`）**: ai-usage 連携があるとき、効いている一時停止があるあいだだけ、起動情報の `ai_usage.live`（`--refresh --profile=<p> --only=<p>` 付き）で実行中のアカウントを取り直し、`rate_control::check_recovery` で回復を判定します（前述「手動リセットでの早期再開」）。最初の確認は、根拠の観測（`observed_at`）から `LIVE_FRESHNESS_MARGIN_SECS`（35 秒）が過ぎてからです。それより前に取ると、取得時刻の下限が観測より前になり、判定は必ず `Undecidable` になります（見つけてすぐ取っていた頃は、一時停止のたびに claude.ai への問い合わせが 1〜2 回無駄になり、早期再開も約 63 秒後まで遅れた）。見送った確認は取得の間隔の数え始めにしないので、条件を満たした次の毎秒の確認ですぐ取ります。前回の実行の記録から保留した一時停止（`source=saved`）は根拠が古いので、見つけたらすぐ確かめます。以後は取得の完了から 30 秒後です。取得の開始時刻から `LIVE_FRESHNESS_MARGIN_SECS` を引いた値をデータの取得時刻の下限にします。取得後に pause file を読み直し、その状態で判定して、その世代のまま `lift_pause` で解除します（`spawn_blocking`。ロックは 2 秒まで）。解除したら `✅ Resumed early: five_hour window recovered (five_hour dropped from 100% to 0%, HH:MM)` を通知します（元の見積もり時刻まで）。一時停止中の通知には、回復を確かめている構成でだけ `, or earlier if the window is reset` を添え、その下に直近の確認の結果（`last checked HH:MM: ...`）を出します。根拠の使用率が無い・低すぎる（`RECOVERY_DROP_POINTS` の 10% 未満。0% まで下がっても回復と認める下がり幅に届かない）・API 由来の再発のように、取り直しても解除できない一時停止では問い合わせず、`early resume unavailable: <理由>` を出します（判定は `check_recovery` と同じ `rate_control::is_recovery_drop` で行う。低い根拠を解除できる扱いにしていた頃は、一時停止の間ずっと 30 秒ごとに問い合わせ続けていた）。実行計画の `Hold:` 行も同じ `not_liftable` で判定し、解除できない一時停止では「早めに再開し得る」と添えずに理由を出します。取得の失敗・判定できない・まだ回復していないときは何もしません（fail-soft）。1 アカウント分の取得結果で表示用キャッシュ（`ai-usage-cache.json`、全アカウント分）を置き換えません。ai-usage が `--refresh` / `--profile` / `--only` を知らない古い版（終了コード 2）なら、その実行の残りで確認をやめて警告を一度だけ出します（何度試しても変わらない）。取得は別のタスクで行い、停止判定・Ctrl-C・描画を止めません。

statusline コマンドは usage-gate / 実行開始時の取得と同様に `[ai_usage].command` 全体から組み立てます（出力モードの `--json` を `--statusline --logos --compact --input <cache>` に差し替え、無ければ末尾に追加）。`--compact` はモニターペインの横幅が狭いためゲージ幅を半分にする指定です。さらに末尾へ `--active-profile=<profile>` / `--active-provider=<provider>` を付け、実行中アカウントの行を強調します（`ai-usage` の既定の active 判定は `.claude.json` の email に依存し、email を持たないアカウントでは効かないため、profile / provider で明示します）。先頭要素だけを使う実装ではないため、`["env", "FOO=1", "ai-usage", "--json"]` のようなラッパー前置き構成でも壊れません。

端末は raw mode（`ratatui::try_init`）で使います。Ctrl-C は SIGINT ではなくキー入力として届くので、入力を読むスレッドが中断として扱います。SIGINT / SIGTERM も同じ扱いです。1 回目の中断は stop file を書いて走行中のタスクを待ちます。停止済みの状態（2 回目、デッドライン後、使用量による停止後）での中断は、待たずにセッションを閉じます。stop file は `rate_control::write_stop_within` で書きます。gate-claim と同じ sidecar ロックを取りますが、待つのは 2 秒までで、過ぎたらロック無しで書きます（ロックを取れなかった場合と同じ扱い）。書き込みは別スレッド（`spawn_blocking`）で行い、ロックを握ったプロセスが止まっていても、描画と 2 回目の Ctrl-C の受け付けを止めません。raw mode では XON/XOFF も無効になるので、^S で出力が止まることもありません。stop file を書けなかった（ENOSPC など）ときは、ワーカーが次のタスクへ進んでしまうため、画面に警告を出し続けます。端末を初期化できない・入力を読むスレッドを起動できない・描画に失敗したときは描画だけをやめ、停止判定とセッションの終了処理は続けます（描画の失敗を理由に実行を止めない）。初期化が raw mode に入った後で失敗した場合と、入力を読めなくなった場合は raw mode を解除します。raw mode のままだと Ctrl-C が SIGINT にならず、キーとしても読まれないためです。

### 完了時の自動終了

モニターは全タスク完了（処理済み ≥ タスク数）と早期停止（終了したワーカー数 ≥ ワーカー数）のいずれでも集計とログパスを描いた後、`close_session`（端末状態を復元 → `tmux kill-session -t =<session>` → `exit(0)`）でセッションごと閉じて token-burn を終了します。Ctrl-C 待ちはしません。`kill-session` はモニター自身のペインも道連れに終了させるため後続の `exit(0)` には基本到達しませんが、セッション名の解決に失敗して空振りした場合に取り残されないよう明示的に置いています。早期停止の判定は「停止済みかどうか」に依存させません。usage-gate が stop file を作れずに止まった場合にも、デッドラインまでモニターが残らないためです。`sleep infinity` / `sleep 3600` の待機ループはワーカーに残しません（回帰防止のためテストで検査しています）。

ワーカーも claim できる pending が尽きたら `worker-done-<w>` を作り、キャンセル trap を外して `exit 0` します。tmux はペインのプロセス終了でペインを閉じるため、完了したワーカーのペインは順次消え、残りのワーカーだけが画面に出ます。ユーザーの `~/.tmux.conf` が `remain-on-exit on` にしていると終了済みペインが "Pane is dead" のまま残ってしまうため、`new-session` 直後（ワーカー用のペイン分割より前、= 最初のタスクが終わる前）にこのセッションに限って `remain-on-exit off` を明示します。

自動終了するとモニターが最後に描いた集計は tmux ごと画面から消えるため、`execute_plan_tmux` は `attach-session` から戻った後（一時ディレクトリの削除より前）に `marker_dir` の `done-*` / `failed-*` / `retry-*` を `collect_run_summary` で数え直し、同じ文言（`✅ All N/N tasks completed` / `❗ Completed: ...` / `🛑 Stopped: ...`。どちらも `monitor::summary_text`）を呼び出し元の端末へ出します。`worker-done-*` は `done-` 始まりではないためタスク件数には混ざりません。集計に失敗しても 0 件として続行します（実行結果の記録自体は `state.json` が持つため）。デタッチ（`tmux has-session` が成功）時はタスクが走行中なので集計は出しません。

集計行の直後（`Logs:` の行の前）には、失敗・リトライしたタスクの理由（`error-*` の中身）を `  ❌ <理由>` として赤で出します。読み方はモニターのペインと同じ `monitor::read_errors`（タスク番号の数値順で、error-10 は error-3 の後。改行を畳み、エスケープシーケンスと制御文字を除き、空のものは除く）で、`collect_run_summary` が `RunSummary.errors` に入れます。ペインのエラー一覧はセッションと一緒に消え、`error-*` も一時ディレクトリと一緒に消えます。そのため以前は `❗ Completed: 0 succeeded / 2 failed / 0 retry` と `Logs:` しか残らず、ログを開かなければ失敗の理由が分かりませんでした（実例: 起動前のラッパーの失敗で 2 件が落ちたとき）。端末に出すのは 20 件（`SHOWN_ERRORS_LIMIT`）までで、超えた分は `  ❌ +N more errors (see errors.txt in the logs directory)` にまとめます。多すぎると集計行とログの場所が流れて読めなくなるためです。行の組み立ては `RunSummary::error_lines` に切り出してあり、端末を用意せずにテストできます。

エラーが 1 件以上あれば、全件を 1 行 1 件でレポートディレクトリの `errors.txt`（`<run_dir>/errors.txt`、`write_errors_file`）にも書きます。端末に出し切れなかった分と、端末を閉じた後にも読めるようにするためです。各行は `read_errors` が 1 行に畳んで制御文字を除いたもので、`strip_ansi_from_dir` は `*.log` しか書き換えないため `errors.txt` には触れません。書けなかった場合（ENOSPC など）は stderr に警告して続け、`+N more errors` の行も `errors.txt` を案内しません（書けなかったファイルを指さない）。集計と同じく表示のための記録で、実行の成否には関わらないためです。

`claude` エージェントは出力を `.jsonl` + `format-stream`、`codex` エージェント（`--json` で起動したもの）は `.jsonl` + `format-codex` のパイプラインで処理します。それ以外（`codex_output = "human"` の codex や、`exec` が見つからず素通しにした codex を含む）は `.log` に直接出力します。

`claude` エージェントでは、`format-stream` / `tee` / raw jsonl 保存のいずれかが失敗した場合、または jsonl が空の場合、そのタスクは `failed-N` として扱い、`state.json` には記録しません。ログ・分類パイプラインが壊れたタスクを成功扱いしないためです。ただしコマンドが 75（起動前の一時的な失敗。前述「再開したタスクの結末」）で終わったときの空の jsonl は除きます。整形器と `tee` は成功しており、空なのはエージェントが起動しなかったためなので、分類へ進めて `retry-N` にします。codex の `--json` 実行でも、`format-codex`（生 jsonl の保存か表示の書き込みに失敗すると 1 で終わる）か `tee` が失敗したら `failed-N` にします。codex には結果の分類が無いので、空の jsonl は検査せず、その後は終了コードで判定します（75 なら `retry-N`、それ以外の非ゼロなら `failed-N`）。素通しのエージェントでも `tee` が失敗した場合は `failed-N` として扱います。

### codex の出力（format-codex）

codex の人間向けの出力は、ファイルを変更するコマンドやパッチのたびに、ターン開始からの累積 unified diff（`diff --git a//abs/path ...`）を丸ごと出し直します。実ログ（codex-cli 0.160.1、9 時間 15 分の 1 タスク）では 141MB のログのうち 126MB（89%）がこの diff で、1 回あたり中央値 117KB・最大 520KB、1,009 回出ていました。1 ターンが何時間も続くと累積 diff は単調に肥大し、79 桁 × 40 行のペインには常に diff の末尾しか映らないため、コマンドが進んでいても止まって見えます。`codex exec --json` の JSONL には累積 diff が含まれず（`file_change` はパスと種別だけ）、hook の行も出ないため、これを token-burn 側で整形します。人間向けの出力の体裁（直前の hook 行や `a//` の絶対パス）を頼りに diff ブロックだけを畳む案は、`git diff` を実行したコマンド出力と区別できず codex の版で壊れるので採りませんでした。

- **表示**: コマンドは開始時に `🔧 $ <コマンド>`、終了時に `✓ $ <コマンド> (12.3s) → <出力の最終行>`。失敗時は `✗ exit <code> $ <コマンド> (<経過>)` と出力の末尾 3 行。`item.updated` は途中までの `aggregated_output` を丸ごと載せて何度も届くので表示しません（人間向け出力の累積 diff と同じ問題になる）。経過時間は item id ごとに開始を受け取った時刻から測ります（JSON に所要時間が無いため）。開始を見ていなければ経過時間は出しません。`/bin/zsh -lc '...'` のようなシェルの包みとクォートは表示でだけ外します（シェルが sh / bash / zsh、フラグが `-c` / `-lc` のときだけ。shlex 形式の断片の連結 `'echo '"'"'hi'"'"''` も外す）。ファイル変更は完了時に 1 件 1 行（`📝 update src/engine.rs`）で、カレントディレクトリ（＝対象リポジトリ）の中は相対、外は絶対パスです。その他に `agent_message`（`💬`、全文）、`reasoning`（1 行に畳む）、`mcp_tool_call`、`web_search`（`action` の種類と対象を `🔎 search: <検索語> (20 listed)` / `🔎 open: <URL>` / `🔎 find: <パターン>` の形で出す。トップレベルの `query` には open_page なら URL、find_in_page なら `'pattern'` が入るため、種類が無いと Web 検索と開いたページの中の検索を区別できない。検索の `results` は検索全体のヒット数ではなく返された項目の数なので `listed` と書く。`action` を持たない版と `other` は従来どおり検索語だけ）、`todo_list`（進捗か次の項目が変わったときだけ）、`collab_tool_call`、`error`、`turn.completed` の使用量（`📊 in:<n> (cached:<n>) out:<n> (reasoning:<n>) [HH:MM:SS]`）、`turn.failed`（`❌`）を出します。知らないイベントや item は種別だけ出します（黙って捨てると、版で増えたことに気付けない）。
- **ハートビート**: codex は文脈の圧縮中や xhigh の推論中に何も出力しません。実ログの rollout では 9 時間で 3〜6.5 分の空白が 10 回（計 41 分）あり、中身は ContextCompaction と推論でした。イベントが 2 分届かないと `⏳ No codex events for 2m 00s [HH:MM:SS]` を出し、以後 2 分ごとに繰り返します。実行中のコマンドがあれば最も長く走っているものを ` — running: $ <コマンド> (<経過>)` と添えます。原因は推測で書きません（ネットワーク待ちなど別の停滞もあり得る）。ターンが終わったら実行中の扱いを捨てます。完了イベントを伴わず中断されたコマンドを、以後のハートビートが「実行中」と出し続けないためです。読み取りと表示を 2 スレッドに分け、表示側が `recv_timeout(1s)` で起きて判定します。表示の書き込みはすべて表示側で行うので、行が混ざりません。
- **生ログ**: 受け取ったバイト列をそのまま（不正な UTF-8 も置換せず）`<NNNN>_<name>.jsonl` へ書き、1 行ごとに flush します（キャンセルで打ち切られても失わない）。表示だけ U+FFFD に置換します。`2>&1` で合流した stderr の行も含む混在ログです。
- **入力は EOF まで読み切る**: 生ログやペインへ書けなくなっても、壊れた側への書き込みだけを止めて読み続け、最後に 1 で終わります。途中で抜けるとパイプが閉じ、上流の codex が SIGPIPE で落ちて数時間の作業を巻き添えにします。警告は `eprintln!` を使わず stderr へ書き、書けなくても panic しません。
- **制御文字**: コマンド出力やエージェントの文章のエスケープシーケンス（CSI / OSC など）と C0・C1 制御文字は表示から除きます。素通しするとペインの表示が崩れたり、OSC でタイトルを書き換えられたりします。JSON として読めない行（stderr）は 2,000 文字で切ります。巨大な JSON 行を書いている途中に stderr が割り込むと、壊れた行が数百 KB のまま流れ、累積 diff と同じ問題が戻るためです。CR で同じ行へ上書きを繰り返す進捗表示は、端末で最後に見える内容だけを出します（上書きの 1 回ごとに上限を掛けていた頃は、61 万バイトの 1 行がそのまま流れました）。

ユーザーが「10:30 少し前は動いていなかった、Enter を連打したら進んだ」と報告した時間帯、rollout ではエージェントに 45 秒を超える空白が無く、止まっていたのは表示の経路でした。ペインの TTY は macOS 既定の `ixon ixany` で、XOFF（^S）が入ると tee の書き込みが止まり、任意のキーで再開します。原因は断定できませんが同じ症状を起こすため、ワーカーとモニターのペインでは XON/XOFF を切ります（後述「並列実行モデル」）。

`claude` エージェントのタスク完了後は `token-burn classify-result <jsonl>` により jsonl 最終 `result` イベントの `is_error` / `api_error_status` を解析して分類し、終了コード（**0 = 成功 / 1 = 失敗 / 2 = レート制限 / 3 = リトライ可能 / 4 = 再開不能**）で返します。

ただし末尾に続く「何もしなかった通知のターン」の result（`origin.kind:"task-notification"` かつ `num_turns:0` かつ `is_error` が true でない）は読み飛ばし、その前の result で分類します（`classify::ResultEvents`。`resume::read_interruption` が取り出す `session_id` と上限到達のメッセージも同じ規則で選ぶ）。メインのターンが 429 で終わっても、バックグラウンドのサブエージェントの終了通知を受けたターンがモデルを呼ばずに `is_error:false`・`result:""` で終わり、それが最後の result になります（実ログ 3 件。1 件は 3 つ続いた）。これで分類すると「成功」になり、中断したタスクを `state.json` に処理済みとして記録し、中断したセッションを保存しないため、手動リセットの後も次の実行でも再開されません。正常な実行でも通知のターンの result が最後に来ることはありますが、そのときはモデルが通知に応答している（`num_turns` が 1 以上）ので、読み飛ばしません。

`classify::read_events` は JSONL を 1 行ずつ読み、分類や中断記録に必要な種類だけを展開します。`ResultEvents` が保持する result は 1 件です。読み込みに必要なメモリは、最長行と保持するイベントの大きさに応じます。読み込みや UTF-8 の検証に失敗したときは、そのログを使った完了・中断記録を作りません。

- 成功 (`is_error:false`) → `state.json` に記録
- レート制限（下記の判定に合致） → `failed-N` マーカー。`state.json` には記録しない。そのセッションの `session_id` を `resume.json` へ保存し、次の実行で続きから再開する（前述「中断セッションの再開（resume）」）
- プロバイダ側リトライ可能エラー (`api_error_status` が 408/429/5xx) → `retry-N` マーカー。`state.json` には記録しないため次回実行で再処理される。ワーカーは継続
- トランスポート層の一時障害（`api_error_status` が `null` かつ `terminal_reason` が `api_error`）→ `retry-N` マーカー。ワーカーは継続
- 再開不能（`subtype` が `error_during_execution`、`num_turns` が 0 で、かつ `startup_failure_reason` が `resume_target_not_found` か、`errors[]` のいずれかが `No conversation found with session ID` を含む）→ 終了コード 4。`--resume` で指定したセッションが既に消えていたことを表し、レート制限の判定より先に見る。タスクはエントリを消し、同じタスクの中で元のプロンプトから新しいセッションを始め直す（マーカーはその結果で決まる。前述「中断セッションの再開（resume）」）
- その他のプロバイダエラー → `failed-N` マーカーとエラーメッセージ（`result` フィールド）を `error-N` へ記録し、`━━━ Error - continuing ━━━` を表示してワーカーは次のタスクへ進む。1 リポジトリ固有の失敗（認証エラー・不正リクエスト等）で残りのターゲットを丸ごと捨てないため。ワーカー自体を止めるのは停止シグナル（stop / pause file）を書けなかったとき（`format-stream` の終了コード 11）だけで、これは後続を止める手段が無いまま走り続けるのを防ぐ唯一の例外（前述「停止シグナルを書けなかった場合」）
- `result` 無し（分類は 0）のままコマンドが非ゼロ終了 → `failed-N` マーカーと、ペインの最終行（`tmux capture-pane`）を `error-N` へ記録し、再開したセッションなら `failed_resumes` を数える。ただしコマンドの終了コードが 75（`EX_TEMPFAIL`。エージェントを起動する前の一時的な失敗）なら、`error-N` は同じく残したうえで `retry-N` マーカーにし、`━━━ Temporary launch failure (will retry next run): exit 75 ━━━` を表示して、失敗回数は数えない（前述「再開したタスクの結末」）。claude 以外のエージェントは分類を持たず終了コードだけで判定するが、75 の扱いは同じ

`api_error_status` が `null` のまま `terminal_reason` が `api_error` で終わったケースは、HTTP 応答そのものが返っていない = 接続断や名前解決失敗といったトランスポート層の一時障害です。実ログでは `API Error: Connection closed mid-response. The response above may be incomplete.` / `API Error: Unable to connect to API (ENOTFOUND)` が該当し、13 セッション中 5 セッションで発生していました。恒久エラー（`Failed`）に落とすとワーカーごと停止して以降のターゲットが 1 件も処理されないため、再試行可能として扱います。認証エラーや不正リクエストは HTTP ステータスを伴うため、この分岐には入らず従来どおり `Failed` のままです。

レート制限の判定 (`is_rate_limit_message`) は次のいずれかに合致した場合です。上限到達は `api_error_status` が 429 で返るため、この判定を漏らすとリトライ可能エラーへ落ち、回復しないまま残りのターゲット全件にエラー行が出続けます。

- `usage limit reached` を含む
- `hit your` 以降に `limit` を含む（実ログの `You've hit your session limit ...` / `You've hit your org's monthly spend limit ...`）
- `resets ` の直後が時刻表記（`3am` / `12pm` に加え、分を含む `2:30am` 形式にも対応）

`resets` の時刻判定は「時 → 任意の `:<分>` → `am`/`pm`」を明示的に読み進めます。`:` を単なる非数字として打ち切ると `:30am` が残って判定に失敗し、実ログの `resets 2:30am (Asia/Tokyo)` を取りこぼしていました。一方で `resets 5 times max. Please retry tomorrow at 8am` のように数字と `am`/`pm` が離れたメッセージは従来どおり誤検知しません。

jsonl ファイルが存在しない場合は result イベント無しと等価で Success として扱いますが、ファイルは存在するのに権限エラーや I/O エラーで読めない場合は `Failed` として返します（読み込み失敗を Success と誤分類して `state.json` に誤記録するのを防ぐため）。

`result` イベントに `result` 文字列（エラー本文）が無い場合は、`errors[]` の空でない要素を `; ` で連結してメッセージにします（`result` があればそちらを優先）。起動直後に失敗した `result`（`error_during_execution`）は `result` を持たず `errors[]` だけを持つため、`result` だけを見ていた頃はエラー記録が空文字になって原因を追えませんでした。

`format-stream` は `tool_result` の `is_error:true` を検出した場合、エラー内容の先頭の有意な 1 行をサマリーとして表示します（単一行/複数行の `<tool_use_error>...</tool_use_error>` ラッパーは除去）。配列形式の `content` にも対応し、120 文字を超える場合は末尾を `...` で省略します。

`result.subagent_stats` がある場合は、サブエージェントの起動・完了・失敗・強制終了・起動拒否の件数、バックグラウンド/入れ子起動数、最大深度を集計表示します。top-level の `result` が `success` でも配下のサブエージェントが全件失敗した実データがあるため、`failed` / `killed` / `refused` のいずれかが非ゼロなら警告色にします。理由別の `killed` / `refused` は飽和加算し、壊れた巨大値でも debug build でオーバーフローさせません。全カウンタがゼロならノイズを避けて表示しません。

`subagent_stats.by_type` があれば、種別ごとの件数を `[Explore:5 general-purpose:4 codex:2 security-engineer:1]` の形で多い順（同数は名前順）に併記します。実データでは 14 result 中 12 件が非空で、`codex` が 2 体なのか `Explore` が 5 体なのかでコストの意味が全く違うため、件数だけの `spawned:12` では読み取れません。

`result.is_error` が true の場合は、`api_error_status` と `result`（エラー本文）を `error (HTTP 429): <本文>` として表示します。実データでは 47 ドル・30 分を消費したセッションが `subtype:"success"` のまま `is_error:true` / 429 / `You've hit your individual spend limit ...` で終わっていたのに、フッターへ出ていたのは `terminal api_error` の 1 行だけでした。その 1 行を読み落とすと正常完了したように見えます。`rate_limit_event` 由来の `🚫 Rate limited` 行は「five_hour が rejected」としか言わず、真因（個人の支出上限）は伝えないため重複しません。`api_error_status` は `classify-result` が 408/429/5xx で再試行を判断する値そのもので、ログと分類結果を突き合わせられるようになります。成功時の `result` は最終テキストとして既にストリーム済みなので表示しません。

`tool_use_result` の top-level メタデータに `truncated`、`appliedLimit`、`staleReadFileStateHint`、`userModified`（Edit/Write 等で書き込み前にユーザがファイルを変更していた場合。`user-modified` 形式）、`staleRecovered`（Edit が古い読み取り状態から自動回復した場合。`stale-recovered` 形式）、`success:false` / `error` / `message`、`stdout` / `stderr`（Bash 等の標準出力・標準エラー要約。`stdout:<summary>` / `stderr:<summary>` 形式）、Edit/Write 結果の `filePath` / `structuredPatch` / `replaceAll` / `memdirStamped`（`file:<path>`、`patch:<hunks> ... +追加/-削除`、`replace_all`、`memdir-stamped` 形式。`originalFile` / `oldString` / `newString` は巨大化するため表示しない）、`bashEditDiff`（Bash 経由のファイル書き換え。`bash-edits:<path> +追加/-削除` / `bash-edits:<件数> files +追加/-削除 (+<N> more)` 形式）、`assistantAutoBackgrounded`、`backgroundTaskId`、`wasClamped` / `clampedDelaySeconds`、`persistedOutputPath` / `persistedOutputSize`、`returnCodeInterpretation`、`totalDurationMs` / `durationMs` / `totalTokens` / `totalToolUseCount`、`listing`（`ListAgents` の一覧から 2 空白で始まるエージェント行を数え、`agents:<n>` 形式）、`agentType`（Agent のサブエージェント種別。`agent:<type>` 形式）、`agentId`（非同期 Agent の識別子。`agent-id:<id>` 形式）、`resumedAgentId`（`SendMessage` で再開した Agent の識別子。`resumed-agent:<id>` 形式）、`resolvedModel`（Skill / Agent が解決したモデル名。`model:<...>` 形式。末尾の壊れた SGR 断片は除去）、`toolStats`（サブエージェントの編集行数。加除いずれか非ゼロのとき `edits:+<追加>/-<削除>` 形式）、`numFiles` / `numLines`、`file.startLine` / `file.numLines` / `file.totalLines`（Read の部分読み取り。先頭からなら `lines:<n>/<total>`、途中からなら `lines:<start>-<end>/<total>` 形式）、`file.truncatedByTokenCap`（Read の token cap 切り詰め。`truncated:token-cap` 形式）、`matches`（ToolSearch）/ `numMatches`（Grep の count モード）/ `mode` / `total_deferred_tools`、`results` / `searchCount` / `durationSeconds`（WebSearch の結果件数・検索回数・所要時間。`results` には検索 1 回ごとの結果と要約の文章が並ぶので、要素ではなく、各回の `content` を数えて合計する）、`code` / `codeText` / `bytes`（WebFetch の HTTP ステータス・応答サイズ。`http:<code> <text>` 形式）、`gitOperation`（git commit の sha / kind。`commit:<sha> <kind>` 形式）、`structuredContent.content`（Codex MCP 等の構造化応答。`structured:<summary>` 形式）、`tasks` / `task` / `taskId` / `task_id` / `task_type`、`retrieval_status`、`outputFile` / `canReadOutputFile`、`timeoutMs` / `persistent`、`statusChange`、`updatedFields`（TaskUpdate の変更フィールド一覧。`status` のみのときは `statusChange` と重複するため非表示、それ以外は `updated:<field1>,<field2>` 形式）、`isAsync`（Agent を `run_in_background=true` で起動した async-launched 応答。`async` として表示）、`scheduledFor`、`commandName`、`workflowName`（Workflow 起動結果。どのワークフローが走ったかを `workflow:<name>` 形式で表示。`runId` は内部識別子のため非表示）、`allowedTools`（Skill が許可するツール一覧。非空配列のときに件数を `allowed-tools:<n>` 形式で表示） が含まれる場合は、ツール完了行に短い補足として表示します。`matches` 配列は ToolSearch 専用で Grep の結果には存在しないため、Grep の count モードでは `numMatches` 整数から件数を表示します。

サブエージェント由来のツール完了行には、ツール名の直後へ帰属（` @<タスク名>`）を添えます。サブエージェント内で走ったツールの結果はメインループの出力と同じストリームへ user イベントとしてインラインに混ざり、実ログではツール完了行の 69%（2,309 / 3,350 件）がサブエージェント由来でした。帰属が無いと画面が `✓ Bash` の羅列になり、22 個が並列で動いているときにどの完了行が誰の作業か追えません。user イベント top-level の `task_description`（Agent 起動時の description。実ログの「PHP 版比較のバグ修正」等）は並列タスクを一意に識別できる唯一の手掛かりなので優先し、無ければ `subagent_type` へ落とします。どちらも持たないメインループの結果では従来どおり何も添えません。Read の行数は実データでは `file` オブジェクトに入れ子で入り、部分読み取り（`numLines < totalLines`）のときのみ表示します。`startLine` が 1 または欠損なら `lines:<n>/<total>`、2 以上なら `lines:<start>-<end>/<total>` を使い、全行読み取り時はノイズ回避のため省略します。`file.truncatedByTokenCap` が true の場合は、行数比率とは独立して `truncated:token-cap` を表示します。WebSearch の `searchCount` は通常 1 のため 2 以上のときのみ表示します。

`tool_use_result.type` は実データ（94MB / 7 セッション）で `text`（通常の読み取り、69 件）/ `create`（新規作成、7 件）/ `file_unchanged`（3 件）が現れます。このうち `file_unchanged` を `file-unchanged`、`create` を `created` として表示します。`file_unchanged` は前回読み取りから内容が変わらず本文が返らなかったケースで、パス情報も `file.filePath` に入れ子で入るため top-level メタデータには何も出ず、表示しないと通常の Read 成功と区別できません（サブエージェント出力ファイルをポーリングしている最中の Read が実は何も取得していない、という判断材料を失う）。`create` は Write が既存ファイルの上書きではなく新規作成だったケースで、`file:<path>` はどちらでも出るため、これが無いと既存ファイルを潰したのかどうかが区別できません。

`tool_use_result.bashEditDiff` がある場合は、Bash 経由で書き換わったファイルの規模を `bash-edits:<path> +追加/-削除`（1 ファイル）または `bash-edits:<件数> files +追加/-削除 (+<N> more)`（複数）として表示します。`sed -i` / `cargo fmt` / `depup` / スクリプト経由の書き換えは Edit/Write を通らないため `filePath` も `structuredPatch` も出ず、完了行に痕跡が 1 つも残りませんでした（実データでは Bash 結果 102 件が `bashEditDiff` を持ち、うち 36 件が実際にファイルを変更していた）。無人実行で「いつの間にかファイルが変わっている」理由を追う手掛かりが消えるため、`vcs_state_changed` を表示するのと同じ理由で出します。件数は `changedFiles`（変更された全ファイル）を正とし、加除行数は hunk を持つ `files` から数えます。`moreFiles` が非ゼロなら詳細が間引かれていて加除が一部しか数えられていないため、`(+N more)` で明示します。`files` が空の応答（102 件中 66 件）では何も出しません。ただし `files` が空でも `changedFiles` に載った変更（ファイルの移動・削除など、差分の詳細が省かれたもの）は `bash-edits:<path> (diff omitted)` / `bash-edits:<件数> files (diff omitted)` として出します。実データでは `mv src/highlight_legacy.rs /tmp/…` が `{"files":[],"moreFiles":1,"changedFiles":["…/highlight_legacy.rs"]}` を返し、追跡中のファイルが消えたのに完了行に痕跡が残っていませんでした。

`isImage` / `interrupted` は実データで `false` が常設されるため、`true` の場合だけ `image` / `interrupted` を表示します。`noOutputExpected` も同様に常設ですが、true でも「出力が無いのが正常」という意味しかなく表示価値が無いため出しません。`structuredPatch[].lines` は hunk 内の行だけを保持しファイルヘッダーを含まないため、`+` / `-` で始まる全行を加除として数えます。これにより、内容自体が `++` / `--` で始まる行が diff 上で `+++` / `---` になっても過少計上しません。

`tool_use_result` が object でなく文字列、または Context7 等で見られる `[{"type":"text","text":"..."}]` 配列の応答（実データで確認）は、成功時のみ先頭の有意な 1 行を `result:<要約>` として補足表示します。エラー時は content 側のサマリー表示と同文になるため補足しません。

実データで確認した `timedOutAfterMs` は、コマンド失敗ではなくバックグラウンド移行までの待機期限なので `wait-timeout:<期間>` と表示します。`backgroundCwdHint` は `cwd-hint:<要約>`、top-level `tool_result_meta[].non_execution_kind` は対象の tool use id と照合し、`not-executed:<理由>` として表示します。

モニターペインの進捗は `fail:<n> retry:<n>` を併記し、完了時も `%d succeeded / %d failed / %d retry` の形で表示します。

## 並列実行モデル

`format-stream` は `task_started` / `task_progress` からタスクの説明を保持し、`task_updated` の完了・失敗・強制終了・バックグラウンド移行に併記します。対応表はセッション ID とタスク ID の組をキーにし、開始時の説明を優先します。進捗は未登録時だけ補完し、空・非文字列の ID や説明は登録しません。説明は 1 行・60 文字以内で保持し、開始・進捗を含まない抜粋ログではタスク ID を表示します。完了通知の後にも更新が届くため、対応表は入力の EOF まで保持します。

`execute_plan_tmux` はタスクキュー方式で並列実行します。

- 各タスクは `queue_dir/pending-<idx>` と `tasks/task-<idx>.sh` として事前に書き出される
- ワーカーは `token-burn gate-claim` に停止判定と claim をまとめて任せ、返ってきた番号の `task-<idx>.sh` を `source` で実行する。claim は同ロック下で `pending-<idx>` → `claimed-<idx>` の rename として行われる。停止判定と claim をシェル側で 2 段に分けていた頃は、その隙間に停止が発行されるとタスクが余計に開始されていた（前述「ワーカーのゲートと claim」）
- 各タスクを `source` する前にワーカーループ先頭で `CANCELLED` フラグを 0 にリセットする。直前タスクの実行中に SIGINT/SIGTERM を受けて `CANCELLED=1` が立ったまま成功・早期 return しても、後続タスクの通常エラーを誤って `Cancelled` 判定しエラー記録を欠落させるのを防ぐ
- キャンセルの trap（`handle_cancel`）は `CANCELLED=1` を立てるだけで、マーカーを作らない。タスクスクリプトはパイプラインの直後、`PIPESTATUS` で分岐する前に `CANCELLED` を見て、キャンセルなら終了コードによらず `failed-N` にして終える（`cancel_check`。中断セッションの保存も失敗回数の更新もしない）。bash は前面のパイプラインが終わってから trap を実行し、macOS の `/bin/bash`（3.2.57）では trap の中のコマンドが `PIPESTATUS` を上書きする。終了コードで分岐していた頃は、ペインで Ctrl-C を押して止めたタスクの `CMD_EXIT` が 0 に化けて `mark` され（state.json に処理済みと記録され、次の実行で処理し直されない）、`FORMAT_EXIT` / `TEE_EXIT` が空になって `[: : integer expression expected` を出していた。trap がその場で `failed-N` を作っていた頃は、続く分岐が `done-N` も作り、モニターがマーカーを接頭辞で数えるため 1 タスクを 2 件と数えて早くセッションを閉じていた（ワーカーの bash だけにシグナルが届いた場合）。テスト（`cancelled_task_is_failed_and_not_marked_processed` ほか）は実際に `/bin/bash` でワーカーを動かし、独立したプロセスグループでエージェント役から `kill -INT 0` を送る
- `classify-result` が 0〜4 以外で終了した場合は、AI コマンドが正常終了していても分類失敗として記録し、`mark` を呼びません。結果を確認できないタスクを成功扱いするのを防ぎます。
- タスクがエラー終了してもワーカーは `exec sleep infinity` せず、即座に次の `pending-*` を取りに行く
- ワーカーは claim できる pending が尽きるまで処理を続ける。空キューは「全タスク完了」、停止・ゲート失敗は「停止」と表示し、いずれも `worker-done-<w>` を作成して終了する。終了するとそのペインは閉じるため、画面には走行中のワーカーだけが残る
- 全タスクの処理が済むか全ワーカーが終了すると、モニターは集計とログパスを表示してからセッションを閉じ、token-burn を終了する（Ctrl-C 待ちはしない）
- ユーザーが tmux をデタッチした場合、tmux セッションが生存していれば `/tmp/token-burn` は削除しない。ワーカーのキュー・タスクスクリプト・プロンプトファイルを保持し、バックグラウンド実行を継続できるようにする
- tmux セッション作成後のペイン構築に失敗した場合は、作成途中のセッションを kill して一時実行ディレクトリも削除する
- セッションは呼び出し元の端末の大きさ（`ratatui::crossterm::terminal::size()`）で作り（`new-session -d -x <列> -y <行>`）、ワーカーのペインを足すたびに `select-layout main-vertical` で右側を均等に並べ直す（`balance_worker_panes`）。detached の `new-session` は `-x` / `-y` が無いと tmux の `default-size`（既定 80x24）で作られ、`.right` は右列の縦中央のペインを指すので、並べ直さないと同じ位置のペインだけが半分に割られ続ける。80x24 では 5 つ目のワーカーの分割が `no space for a new pane` で失敗し、実行が始まらなかった（並べ直すと 80x24 で 8、200x50 で 15 ワーカーまで入る）。それでも入り切らないときは、何番目のワーカーで足りなくなったかと `--workers` を減らす案内をエラーに添える
- ワーカーは開始ファイル（`<tmp_dir>/start`）が現れるまでタスクを取りに行かない（最長 60 秒。過ぎたら `worker-done-<w>` を作って終わる）。`start_tmux_session` はペインをすべて作り終えてから開始ファイルを書く。ペインは 1 つずつ作るので、待たないと、途中の分割が失敗してセッションを閉じるまでの間に先に起動したワーカーがタスクを claim し、`resume-entry forget` やエージェントの起動まで進んでから kill されていた
- レポートディレクトリ名に使うエージェント名は `sanitize_filename` でパス成分を無害化する
- ワーカーのスクリプトは冒頭で `stty -ixon 2>/dev/null || true` を実行し、端末の XON/XOFF フロー制御を切る。有効なままだと、誤って押された ^S（XOFF）でペインへの出力が止まり、`tee` の書き込みが詰まってエージェントの出力まで止まる。macOS 既定の `ixany` では任意のキーで再開するため、ハングと見分けがつかない。遡って読むには tmux のコピーモードがある。stdin が端末でない場合は stty が失敗するだけなので無視する。モニター（tmux が既定でフォーカスするペイン）は raw mode で動くため、XON/XOFF は端末の初期化で無効になる

結果として、`parallelism` で指定した並列数はタスクが尽きるまで維持されます（一部タスクが失敗しても他ワーカーは止まらない）。エラーは `marker_dir/error-<idx>` にタスク単位で記録されるため、同一ワーカーで複数エラーが起きてもモニターに全て表示されます。セッションを閉じた後も、同じ一覧を呼び出し元の端末と `<run_dir>/errors.txt` に残します（前述「完了時の自動終了」）。

並列数は CLI の `--workers` / `-w`（1 以上。0 は clap の `value_parser` で拒否）で実行ごとに上書きでき、未指定なら `[settings].parallelism` を使います。実際に起動するワーカー数は `worker_count`（= `parallelism.min(タスク数)`）で頭打ちになり、`print_plan` が同じ関数で算出した実効値を実行計画に `Workers:` として表示します（頭打ちのときは要求値も併記）。表示と `execute_plan_tmux` の起動数が食い違わないよう、両者は必ずこの関数を経由します。

`format-stream` は以下の stream-json イベントを処理します:
- テキスト応答のストリーミング表示
- `command_lifecycle` の `state:"cancelled"` を `⚠ Command cancelled` として独立行に表示する。実データでは result の後にも届くため、本文やフッターだけではキャンセルを確認できない。開始・完了は既存表示と重複するため非表示にし、結果分類は `classify-result` が選ぶ `result` に従う
- セッション開始（`system` / `init`）のモデル・CLI バージョン・権限モードを 1 行表示（`ℹ Session <model> (v<version>, <permissionMode>)`）。これらは他のどのイベントにも現れず、`result.modelUsage` からは実際に課金されたモデルしか分からないため、CLI バージョンと `bypassPermissions` で走ったかどうかが完全に失われていた。セッションにつき 1 行のみ。Claude Code は同じセッションの `init` をターンごとに出す（バックグラウンドのサブエージェントの完了通知で走るターンを含み、実データで 1 プロセス最大 8 回）ので、セッション ID・モデル・CLI バージョン・権限モードが直前の `init` と同じなら出さない（`system::is_repeated_init`）。どれかが変われば出す。実ログの `init.model` 等に混入する `claude-opus-5[1m]` のような壊れた末尾 SGR 断片はモデル表示の全経路で除去する
- 文脈圧縮（`system` / `compact_boundary`）の発生時に、`compact_metadata.pre_tokens` / `post_tokens` と `duration_ms` を 1 行で表示する。実際の JSONL には圧縮前約 96 万トークンから数万トークンへ減ったイベントがあり、表示しないと長時間実行中に文脈が変わった時点を追えない。`cumulative_dropped_tokens` は累積値なので今回の削減量としては表示しない。圧縮に失敗したとき（`status` の `compact_result:"failed"`）は `⚠ Context compaction failed: <理由>` を出す。圧縮できないまま文脈が上限に達すると実行はそこで進めなくなるのに、失敗だけが何も残らなかった
- 思考ブロック（`thinking`）の表示。Claude Code（`thinking_display: "updates"`）は利用者に見せない思考の本文を伏せ、`thinking_delta` の `thinking` を空文字にして、進捗を `estimated_tokens`（累積ではなく**増分**。実データは 50 / 100 / 150 単位で、1 ブロック合計 100〜500 程度）にだけ入れる。伏せられたブロックは 50 トークンごとにドットを 1 つ出す（本文のバイト長だけを見ていた頃は実データ 7,516 件すべてでドットが 0 個になり、中身のない `💭 ` 行だけが並んでいた）。1 デルタで出すドットは 64 個まで（`MAX_DOTS_PER_DELTA`。壊れた巨大値をそのままドット数にすると、何京個ものドットを書こうとして整形器が止まらなくなる）
- 本文が届く思考ブロック（**ナレーション**。「リモート同期は完了済みで、次はライブラリを更新します」のような進捗の要約）は、ドットではなく本文そのものを `💭 <本文>`（dim）として書く。実データでは思考ブロックの約 35%（メイン 389・サブエージェント 55 個）が本文を持ち、同じメッセージの `assistant` の `narration_block_indexes` がそれを指す（本文入りで対象外のブロックは 0 件）。本文を 100 バイトごとのドットに数えていた頃は、ナレーションが整形済みログに 1 件も残っていなかった。伏せるかどうかは送る側が決めているので、`narration_block_indexes` の確認を待たずに、本文が届いた時点で書く（確認まで溜めると表示が遅れ、`assistant` が届かなければナレーションを失う）。デルタに分かれて届く本文は `NarrationText` が 1 行に畳む: 改行・タブを含む空白の連なりは空白 1 つにし、先頭と末尾（全件が持つ `\n\n`）の空白は書かない。ESC などの制御文字は 1 文字ずつ捨てる（ESC を落とせばエスケープシーケンスは成立しないので、シーケンスがデルタをまたいでも状態を持たずに済む）。上限はメイン 500 文字（実データの最大 376、中央値 107）で、上限を超える文字が届いたときだけ `…` を 1 回書き、以後は何も書かない。割り込みの通知で行が閉じられた後の続きは `💭 ↳ <続き>` から書く。情報源（推定トークン / 本文）はブロック単位で最初に観測できた方に固定し（両方を出すと同じ進捗を二重に示す）、同じデルタに両方あれば本文を優先する。ブロック終端に届く `estimated_tokens: null` かつ本文なしのデルタ（実データで 1,284 件）は進捗を報せないので、思考行を開かない
- サブエージェントのナレーションは `stream_event` に現れず `assistant` イベントにしか届かないので、そこから `  💭 @<タスク名> <本文を 1 行に畳んだもの>`（200 文字まで）として書く。`--include-partial-messages` の再送は message id と本文で重複排除する。ストリームを伴わないメインの応答（API リトライ後）も、本文・ツールと同じく `assistant` から `💭 <本文>` を補う
- `system` / `permission_denied` のツール名、Agent ID、判定種別と拒否理由を独立した警告行へ表示。拒否理由は `decision_reason` を優先し、空なら `message` を使う。改行を除去し、長い文字列は Unicode を壊さず省略する
- `tool_use_result.contentNotInModelContext` が boolean の `true` のときだけ完了行に `not-in-context` を表示する。実ログでは 57 件あり、ツールの成功とモデルへの結果の取り込みを区別するために必要
- 長時間ツールの `tool_progress` を経過時間と説明付き（例: `⏱ Bash running (1m 30s) — Run the full test suite`）で表示する。`description`（実データの 70 件中 69 件にある）は 60 文字まで。サブエージェントが並列に動くと `Bash running` だけの行が何本も並び、どの処理が続いているのか分からなかった。`subagent_retry` があれば `(45s, API retry 3/10: overloaded 529)` のように書き、警告色にする。どのサブエージェントが API のリトライで待たされているかは、ここにしか現れない
- ツール使用（`Read`/`Edit`/`Write`/`Bash`（小文字 `bash` を含む）/`BashOutput`/`Agent`/`Task`/`TaskCreate`/`TaskGet`/`TaskList`/`TaskUpdate`/`TaskStop`/`TaskOutput`/`Workflow`/`TeamCreate`/`Skill`/`SlashCommand`/`TodoWrite`/`Monitor`/`Grep`/`Glob`/`ScheduleWakeup`/`WebFetch`/`WebSearch`/`ToolSearch`/`SendMessage`/`AskUserQuestion`/Context7・Tavily・Codex MCP 等）の詳細表示と差分出力
- サブエージェント内部のツール使用（`🔧 <ツール名> @<タスク名> <詳細>`）とテキスト出力（`💬 @<タスク名> <先頭 1 行>`）。`stream_event` はメインループ専用で、実データ 98,061 件すべてが `parent_tool_use_id: null` だった。サブエージェントのツール使用とテキストは `assistant` イベントにしか現れないため、ここを素通りしていた頃はツール完了行の 44%（1,178 / 2,695 件）が `✓ Bash @<タスク名>` だけになり、何のコマンドを打ったのかがログから完全に消えていた（`tool_id_map` への登録はしていたのでツール名だけは解決できていたが、`input` は `finalize_block` → `extract_tool_detail` を通るストリーム経路にしか繋がっていなかった）。サブエージェントの最終レポート（実データで 179 ブロック / 363KB）も同様に失われる（`task_notification.summary` は 60 文字に切られ、`✓ Agent` の完了行はメタデータを持つため `tool_result_string_summary` のフォールバックにも乗らない）。メインループの assistant イベントは通常 `stream_event` の再送なので重複表示しない。ただし API リトライ後に `message_start` と content block を伴わない応答が実在するため、ストリームで見た message ID が無い通常応答は本文・ツール行・Edit 差分を `assistant` から補う。判定は「帰属（`task_description` / `subagent_type`）があり、かつ `parent_tool_use_id` が非 null」で行う。`--include-partial-messages` は同一 message id の assistant を複数回送るため、ツール使用 id とテキスト内容で重複排除する。Edit の差分はメインループと同じく出す（実データのサブエージェント Edit は 7 セッションで 3 件しかなく出力量は増えない一方、変更内容は他のどの行にも現れない）
- assistant メッセージの `fallback` コンテンツによるモデル切り替え（`from.model` → `to.model`）と、`message.diagnostics.cache_miss_reason` によるキャッシュミス理由・対象 input token 数の表示。`--include-partial-messages` が同一 message id の assistant メッセージを繰り返し出力しても、同じ診断は 1 回だけ表示する。これらの通知は出力がある場合だけ `break_open_line` で開きっぱなしの思考/テキスト行を閉じてから書く（`handle_assistant_event` が通知をいったんバッファへ書き、非空のときだけ行を閉じる）。思考ブロックは `\x1b[2m💭 ` を改行なしで書き進めるため、そのまま通知を書くと同じ行に連結され、通知末尾の `\x1b[0m` が dim を打ち消して以降の進捗ドットが崩れる。毎回無条件に閉じると assistant イベント（1 セッションで数千件）ごとに改行が入って進捗ドット表示自体が壊れるため、出力有無で分岐する
- `is_api_error_message:true` の `assistant` は、通常の本文ストリームを伴わなくても `⚠ API error: <本文>` として表示する。実ログにはトップレベル 4 件、サブエージェント 8 件あり、前者の本文は従来の整形結果から消えていた
- `model_refusal_fallback` は切り替え元・切り替え先モデルとカテゴリを表示する。別のモデルで再試行せずに終わった拒否（`model_refusal_no_fallback`）は `⚠ Model refused without a fallback: <モデル> (category:<カテゴリ>)` と出す。どちらも拒否対象の内容や explanation はモニターへ出さない
- `Read` の `file_path` と `offset` / `limit` / `view_range`、malformed 入力時の `__unparsedToolInput.len`、`Bash` の `timeout`（1000ms 以上は `timeout=<秒>s`、未満は `timeout=<n>ms` でミリ秒切り捨てによる "0s" 誤表示を回避。同じ整形を `Monitor` / `TaskOutput` の `timeout` でも使用）/ `run_in_background` / `dangerouslyDisableSandbox`、`BashOutput` の `bash_id`（出力取得対象の background bash。`bash:<id>` 形式）と任意の `filter`、`Agent` の `run_in_background` を表示
- `Agent` / `Task` は `name` と `description` の両方があれば `<name> — <description>` として併記し、`subagent_type` などの属性を末尾へ付ける。`name` は `SendMessage` で参照する識別子、`description` は役割であり、どちらか一方を落とすと複数サブエージェント実行時の追跡に必要な情報が欠ける。任意の `model` / `isolation` は指定時だけ `model:<...>` / `isolation:<...>` として表示する
- `Edit` は `new_string` に加えて実データで確認された `new_str` 入力も差分表示に使用し、`replace_all` が true の場合は一括置換として表示する。詳細行の `(+追加/-削除)` は行数差分（new − old）ではなく、共通プレフィックス/サフィックス除去後の実変更行数（表示 diff の `+` / `-` 行数と常に一致）。行数差分だと同一行数の in-place 置換が `(+0/-0)` になり「変更なし」に見える（実ログで確認）。行分割 (`split_lines`) は末尾の改行を「空の最終行」として保持する。`str::lines()` は末尾改行を落とすため、これが無いと `"foo"` と `"foo\n"` が同じ行集合になり、EOF 改行を足すだけの Edit が `(+0/-0)` かつ差分表示なしで「変更なし」に見えてしまう
- `Grep` / `Glob` の検索パターン、対象パス、`output_mode`、`type`、`glob`、`head_limit`、`context`、`offset`、`-A` / `-B` / `-C` / `-n` / `-i` / `-o`、`multiline` を表示
- `ScheduleWakeup` の待機時間と理由を表示
- `WebFetch` の URL とプロンプト要約、`WebSearch` のクエリと include/exclude ドメイン件数、既定（`standard`）以外の `mode`（`mode:extended`。網羅的な代わりに standard の数倍のコストがかかる）、`ToolSearch` のクエリと `max_results` を表示
- `Monitor` の説明・タイムアウト・condition・persistent、`TaskStop` の task id / task ids / reason、`TaskList`、`TaskGet` の task id、`TaskOutput` の task id / `block` / `timeout`、`TaskCreate` の `subject` / `description` / `activeForm`、`TaskUpdate` の `taskId` / `status` / `owner` / `subject` / `description`、`SendMessage` の送信先/要約、`AskUserQuestion` の質問数・選択肢数、`SlashCommand` の実行コマンド文字列（`/<command> ...`）、Tavily search の query/max/time range/search depth/topic/days/start_date/end_date/include_domains/exclude_domains（`topic=news` はニュース索引への切り替え、`days` はその遡及日数で、いずれも検索対象そのものを変える。実データの `topic:news days:8` は `time_range` を伴わないため、落とすと通常の Web 検索と区別できない。`start_date` / `end_date` も同じ期間フィルタで、実データでは `time_range`(2 件)より `start_date`(13 件)の方が主流。ドメイン絞り込みは検索対象そのものを置き換える強いフィルタで、1 件ならドメイン名を `site=<domain>` / `-site=<domain>`、複数なら件数を `site=<n> domains` として出す。`WebSearch` では allowed/blocked の件数を既に出しているのに Tavily 側だけ落ちていた）と Tavily extract の先頭 URL/件数(+N more)/extract_depth（`mcp__tavily__tavily-search` / `mcp__tavily__tavily_search` のハイフン版・アンダースコア版いずれも対応）、Codex MCP の prompt/cwd/model/sandbox/approval-policy、Context7 MCP ツールの library/query を表示
- `Workflow`（マルチエージェント・オーケストレーション）の起動対象を表示。名前指定（保存済みワークフロー）は `name`、インライン `script` は `export const meta = { name: ... }` から抽出したワークフロー名とスクリプト文字数（`<名前> (script:<n> chars)`。抽出できなければ `script:<n> chars`）、`scriptPath` 指定（再実行・resume）はファイル名を表示する
- ツール入力（`input_json_delta` で蓄積した JSON）がパースできない場合は、詳細を空にせず生入力の文字数を `unparsed:<n> chars` として表示し、malformed / truncated を可視化する。これはモデルが不正な JSON をツール入力として出力したケース（`InputValidationError: ... could not be parsed as JSON`）や、レート制限・セッション切断でツール呼び出しがストリーム途中で打ち切られたケースで発生する。`format-stream` はストリーミング経路（`content_block_start` で空入力 → `input_json_delta` で生 JSON 蓄積 → `content_block_stop` で確定）で処理するため、assistant メッセージ最終形の `__unparsedToolInput.len`（`Read` 等の専用ハンドラが別途処理）はストリーミングには現れない。引数なしツールの空入力（`TaskList` 等）は従来どおり空表示を維持する
- サブエージェントの開始・進捗・状態更新・完了通知（`task_started` / `task_progress` / `task_updated` / `task_notification`）。`task_started` は `task_type=local_agent` のような実行方式より、存在する場合は `subagent_type`（`general-purpose` / `Explore` 等）を優先表示し、`spawn_depth` が 2 以上なら `depth:<n>` を添える（入れ子起動は実行時間とトークン消費が指数的に膨らむ一方、`result.subagent_stats.max_depth` は最終集計しか持たないため、どのタスクが深いのかを追えない。深さ 1 は通常のトップレベル起動でノイズになるので出さない）。`owned_by_subagent:true` なら `nested` を添える。`spawn_depth` が付くのは `local_agent` だけ（実データ 30 件）で、サブエージェントが起動した background Bash は `owned_by_subagent:true` の `local_bash`（84 件）として届き深さの手掛かりを一切持たないため、`depth:` と同じ目的でこちらにも印を付ける。`task_progress` は `usage.total_tokens` を `tokens:<n>` として併記する（実データ 1,254 件すべてに入り 10 万トークン級が常態。token-burn はトークン消費の可視化そのものが目的である一方 `result.usage` はメインループ分しか持たないため、これが無いとどのサブエージェントが枠を食っているかを実行中に読み取れない。`tool_uses` / `duration_ms` は完了行の `duration:` / `tokens:` と重複するので出さない）。`is_backgrounded` は表示しない（Claude Code はサブエージェントを常に背景で起動するため実データの `local_agent` では全件 true で情報量が無く、長時間 Bash の自動バックグラウンド移行は完了行の `assistantAutoBackgrounded`、明示的な背景起動は `Agent` ツール行の `run_in_background` で既に見えている）。`task_notification` は `completed` / `failed` / `stopped` を表示し、`failed` の `summary` を失敗原因として併記する。`summary_is_report: true` の通知（Claude Code 2.1.32x 以降。実データ 10 件）では `summary` がタスクの説明ではなくサブエージェントの最終報告の本文（複数行・数百〜数千文字）になるため、`task_started` / `task_progress` で覚えたタスクの説明を見出しにする（`report_task_description`）。報告の書き出し（`Task done: I checked ...` や `[harness: ...]` の注記）を 60 文字で切って出していた頃は、どのタスクが終わったのかを読み取れなかった。報告の本文はサブエージェントの最終メッセージとして `💬 @<タスク名>` の行に出ている。`failed` のときは `Task failed (<説明>): <本文の先頭>` として理由も残し、説明を覚えていない抜粋ログでは従来どおり本文の先頭を出す。完了・失敗・停止通知の所要時間には `usage.duration_ms` を使い、有効な非負整数が無ければ通知本体の `duration_ms` を使う。トークン数は `usage.total_tokens` から取り、未報告の値は省略する。通知に `reason`（`unfinished_at_resume` / `worker_restart`）があれば同じ括弧に添える。再開したプロセスが、前のプロセスで終わりを記録できなかったタスクを閉じた印で、書かないとこの実行の中で止めたか失敗したように見える。`task_updated` の `killed` は `failed` / `cancelled` と同じ失敗状態として強調表示し、`patch.error`（例: `Agent terminated early due to an API error: ...`）があれば失敗理由として併記する。これを落とすと `Task failed` だけが残り、無人実行でサブエージェントが死んだ理由を後から追えない。`status` を伴わず `patch.is_backgrounded:true` だけの更新は `Task backgrounded` として表示する（以降そのタスクの出力がインラインに出なくなる理由そのもののため）
- `background_tasks_changed` は実行中バックグラウンドタスク一覧の高頻度スナップショットで、個々の開始・進捗・完了は上記タスクイベントにより表示済みのため、重複ノイズとして明示的に無視する
- `commands_changed` は利用可能なスキル/コマンド一覧のスナップショット通知で、1 件で数百 KB（実データで 414KB）に達する。一覧の中身はセッションの実行内容と無関係なため明示的に無視する
- 次のものは、調べたうえで表示しないと決めている。実データでの現れ方が変わったら見直す
  - `rate_limit_event` の `usageScopes`（実データ 51 件）。中身は `{"others":{"<ハッシュ値>":{"utilization":1,"resets_at":…,"at_limit":true}}}` で、どの枠かを示す名前が無い。同じイベントの `status` は `allowed` のままなので、表示すると実行が止まる枠のように読めてしまう
  - Agent SDK の型定義にはあるが、実データに 1 件も無いもの。`plugin_install`、`auth_status`、`conversation_reset`、`local_command_output`、`memory_recall`、`files_persisted`、`elicitation_complete`、`worker_shutting_down`、`mirror_error`
- `vcs_state_changed` は git hook（`git-sc` 等）による自動 commit / push の通知で、`⎇ VCS <kind> (<branch>)` として表示する。無人実行中にコミットや push が作られた事実はセッション後の変更追跡の起点であり、落とすと「いつの間にかコミットが増えている」理由をログから追えない。`branch` は実データの `push` に付随し、`main` へ push したのか作業ブランチへ push したのかで影響範囲が全く違うため kind と併記する（`cwd` は対象リポジトリと重複するので表示しない）
- 合成 user メッセージ（`isSynthetic: true`）のうち、フックの差し戻し（第 1 行が `<Event> hook feedback:`）を `⚠ Hook feedback (<Event>): <内容>` として表示する。Stop フックが exit 2 / タイムアウトで終わると Claude Code はその内容を合成 user メッセージとしてモデルへ差し戻すが、これは `system` の `hook_response` にも `notification` にも現れない（実データの `"Stop hook feedback:\n⏱ Stop hook timed out after 120s: cargo"`）。無人実行では Stop フックが自動コミット / push を担うため、落とすと「仕事は終わったのにコミットされていない」理由をログから追えない。同じ `isSynthetic` でもスキル本文の注入（`"Base directory for this skill: ..."`）は SKILL.md 全文を含んで巨大になり `Skill` ツール行と重複するため表示しない
- プラグインが画面へ出すログ（`system` / `ui_log`）を `  ℹ <プラグイン名>: <本文>`（dim、本文は 1 行に畳んで 160 文字まで）として表示する。実データでは「its session.append hook was skipped. "<別のプラグイン>" runs first and sent the event on past it.」のように、プラグインのフックが実行されなかった事実を伝える。対話実行なら画面に出る内容だが、`-p` の無人実行ではこのイベントにしか残らず、未知の subtype として捨てていた頃はフックが動かなかった理由を追えなかった。利用者に対応を求める内容ではないので、警告色（`⚠ Notification`）にはしない
- `system/informational` の `content` は `Notice:` を付けて独立した 1 行に表示する。空の案内は表示せず、ツール名やタスク状態と同様に端末制御シーケンスと改行を除去する。`prevent_continuation:true`（この案内の後に実行が止まる。止まった理由はここにしか無い）なら `⚠ Notice (execution stops): <本文>`、`level:"warning"` なら `⚠ Notice: <本文>` として警告色にする
- `session_writes_lost`（ディスクの空きや割り当ての不足で、会話の記録か設定を保存できなかった通知）を `⚠ Session writes lost (ENOSPC): transcript, global_config — resuming this session may miss part of the conversation`（赤）として表示する。最後の `result` の後に 1 度だけ届き、終了コードは 0 のままなので、出さないと正常に終わったようにしか見えない。再開への影響は、会話の記録（`transcript`）が含まれるときだけ書く
- Claude Code のシステム通知（`notification`。例: stop hook エラー）と、出力を伴う hook 診断（`hook_progress` / `hook_response` の output / stderr / stdout）。候補キーの走査には `first_string` ではなく `first_non_empty_string` を使う。実データの `hook_response` は `output` / `stdout` / `stderr` を常に持ち、失敗時は stderr にだけ内容が入るため、値が文字列でありさえすれば空文字でも確定する `first_string` だと `output:""` が採用されてフォールバックが到達不能になり、診断が最も欲しい場面で "no output" にしかならなかった。成功したフックが中身の無い JSON（`{}` / `[]`。フックの「指示なし」）だけを出したときは出力が無いのと同じに扱う（`is_empty_hook_json`）。実データでは SessionStart フックの応答 28 件中 7 件が `{}\n` で、成功しているのにどの実行でも冒頭に `⚠ Hook SessionStart:startup (outcome:success, exit:0): {}` が出ていた。失敗したフックでは出力をそのまま残す。成功したフックの出力が利用者への案内（`systemMessage` を持つ JSON）なら、本文だけを `ℹ Hook <名前>: <本文>`（dim、160 文字まで）として出す（`hook_system_message`）。実データでは、SessionStart フックの案内が生の JSON の先頭 100 文字として警告色で出ていた。`continue:false` か `decision:"block"` を伴う出力は、案内ではなく実行を止めた事実が要点なので、従来どおり警告として見せる
- JSON として解釈できない行（`codex` 等のプレーンテキスト出力、claude ラッパーのバナー、`2>&1` で合流した stderr）は内容をそのまま独立行へ出す（エスケープシーケンスと制御文字だけは除く。後述「制御文字の除去」）。JSON として読めても `type` を持つオブジェクトでない行（数値・文字列・配列・`null`・`type` の無いオブジェクト）はイベントではないので、同じく素通しで出す。イベントの分岐へ流していた頃は黙って捨てられ、stderr に合流したラッパーやフックの出力がペインにも `.log` にも残らなかった。このとき system / `rate_limit_event` / `user` / `tool_progress` と同じく、開きっぱなしの思考・テキスト行を閉じてから書く。タスクスクリプトは `claude ... 2>&1 | format-stream` で stderr を同じパイプへ合流させるため、`API Error: Connection closed mid-response.` のような stderr 行が思考ブロックの途中に到着し得る。直接書くと `💭 ..API Error: ...` の形で連結され、行末のリセットが dim を打ち消して以降の進捗ドット表示まで崩れる
- 表示対象の system / `rate_limit_event` / `user`（ツール完了行） / `tool_progress` は先にバッファへ描画し、出力がある場合だけ開いている本文・思考行を閉じてから独立行へ書く。バックグラウンド/非同期ツールの完了とハートビートは次ターンのテキスト・思考 delta の途中にも到着するため、直接書くと開きっぱなしの行へ連結される（実ログの整形結果に `💭   ✓ WebFetch` の形が 38 件あった）。実ログでは text delta の `I` と `'ll` の間に rate-limit 通知が到着し、単語中へ通知が連結されていた。`thinking_tokens` / 詳細のない `allowed` など無視対象イベントではバッファが空なので、本文へ不要な改行を増やさない
- `result.subagent_stats` の起動・完了・失敗・強制終了・起動拒否件数と、バックグラウンド/入れ子起動数、最大深度の集計表示。top-level success でも配下に失敗があれば警告色にする
- `tool_use_result` の出力切り詰め、適用 limit、stale read ヒント、ユーザ変更検出（`user-modified`）、古い読み取り状態からの自動回復（`stale-recovered`）、メモリ用ディレクトリへの印付け（`memdir-stamped`）、失敗理由（`error:`）や結果メッセージ（`message:`）、Bash 等の標準出力/標準エラー要約（`stdout:` / `stderr:`）、構造化応答の要約（`structured:`）、文字列/text ブロック配列で返る成功結果の要約（`result:`）、`tool_use_result` の無い成功した Bash の結果の要約（同じく `result:`。次項）、Edit 結果のファイルパスと structured patch 規模（`file:<path>` / `patch:<hunks> ... +追加/-削除` / `replace_all`）、自動バックグラウンド化、clamp、永続化出力サイズ、戻りコード解釈、Agent の duration/token/tool 数・`ListAgents` の一覧件数（`agents:<n>`）・サブエージェント種別（`agent:`）・識別子（`agent-id:`）・再開した識別子（`resumed-agent:`）・解決モデル（`model:`）・編集行数（`edits:+追加/-削除`）、Grep/ToolSearch の結果件数と mode、WebSearch の結果件数/検索回数/所要時間、WebFetch の HTTP ステータス/応答サイズ、Read の部分読み取り行数（`lines:<n>/<total>`）またはオフセット付き範囲（`lines:<start>-<end>/<total>`）と token cap 切り詰め（`truncated:token-cap`）、タスク件数/task id/task type、TaskOutput の取得状態、Agent 出力ファイル、Monitor の timeout/persistent、TaskUpdate の状態遷移、ScheduleWakeup の予定時刻、Skill のコマンド名、Workflow のワークフロー名（`workflow:<name>`）の補足表示
- サブエージェントの中で成功したツールの結果には `tool_use_result` が付かない（実データの Bash で 634 件中 633 件）。メインループの完了行には `[stdout:...]` が出るのに、サブエージェントの完了行は `✓ Bash @<タスク名>` だけで、テストやビルドが何を返したのかを追えなかった。Bash に限り、`message.content` の先頭を 1 行に畳んで `[result:<70 文字まで>]` として補う（`plain_output_summary`）。背景で起動したときの案内のように標準出力ではない文も入るため、`stdout:` とは書かない。`(Bash completed with no output)` は補わない。ほかのツールでも補わない（Read はファイルの中身、Edit / Write / Skill は決まった文で、どれも開始行の繰り返しになる）
- トークン使用量、コスト、キャッシュ内訳、Web検索/フェッチ回数の集計表示
- モデル別使用量（`modelUsage`）の内訳表示（キャッシュ読み取り/書き込みトークン、Web検索回数、`contextWindow` / `maxOutputTokens` を `ctx:1M` / `max_out:64K` のような単位付きで表示）。モデル ID の末尾に数字とセミコロンだけの壊れた SGR 断片がある場合は除去し、通常の角括弧を含む名前は保持する
- フッターの `model` 行（`message_start.model` / `result.model` 由来）も同じ `normalize_model_name` を通す。実データでは `init.model`（44 件）と `modelUsage` のキー（30 件）が `claude-opus-5[1m]` の形で断片を持つため、ここだけ素通しすると同じセッションの中でモデル表記が食い違う
- API応答時間（`duration_api_ms`）と初回トークン到達時間（`ttft_ms`）、初回ストリームトークン到達時間（`ttft_stream_ms`。キュー/リトライ待ちを含む `ttft_ms` より小さい純粋なストリーム遅延。`stream:` 形式）、リクエスト送信までの所要時間（`time_to_request_ms`。通常数十〜数百 ms のためミリ秒表記 `req:<n>ms`）の表示
- fast mode 状態（`fast_mode_state` が `off` 以外の場合）と、利用できない理由（空でない `fast_mode_disabled_reason`）の表示
- 異常終了時の `terminal_reason`（`completed` 以外の場合）と `permission_denials` の件数・ツール名表示
- result の `usage.service_tier`、`usage.speed`、空でない `usage.inference_geo`、`usage.iterations` 件数、`origin.kind` の表示
- レート制限警告（`rate_limit_event`）の使用率表示、リクエスト拒否通知、および overage（超過枠）の補足情報表示（`overageStatus` / `overageDisabledReason` / `overageResetsAt` / `isUsingOverage`・`overageInUse`）。補足は `allowed` だけでなく `allowed_warning` と `rejected` にも付ける。自動停止の判定は top-level の `utilization` ではなく `unifiedWindows` の `five_hour` / `seven_day`（＝実際にリクエストを止める枠）の最大使用率で行う（後述「レート制限の自動停止判定」）。実データの `rejected` は `overageStatus` / `overageResetsAt` / `isUsingOverage` を伴い、これらを落とすと「5 時間枠の resets 時刻」だけが残って、実際は超過枠まで使い切って復旧が数週間先でも「その時刻まで待てば再開できる」と誤読される。`isUsingOverage` と `overageInUse` は実データで同義の別キーとして両方現れるため、どちらか一方でも true なら `using_overage` を表示する。`limitScope` は `scope:<値>` として出す（`group_pool` はチームで共有する予算を使い切った状態で、書かないと本人の月次の上限に達したように見える）。`allowed_warning` 時に `surpassedThreshold` が含まれている場合は通過済み警告閾値（例: `warning at 90%`）を併記する
- リセット時刻（`resetsAt` / `overageResetsAt`）は当日中なら `HH:MM`、翌日以降なら `MM/DD HH:MM` で表示する。時刻だけだと `seven_day` 枠（最大 7 日先）や overage 枠（実データで 28 日先）のリセットが「今日のその時刻」に見え、待てば再開できると誤読される（実ログでは復旧が 1 か月先でも `resets 09:00` としか出ていなかった）
- overage の補足は 120 文字まで出し（`OVERAGE_DETAILS_MAX_CHARS`）、枠名（`rateLimitType`）は切り詰めの予算に含めない。公式の型定義にある値の組み合わせは最長 116 文字で、上限が 80 文字だった頃は、長い理由や `scope:` が付くと末尾の復旧日時が欠け得た。その 80 文字の頃は `allowed` 行だけが枠名まで同じ予算へ入れており、実データの `five_hour overage:rejected reason:org_level_disabled_until overage_resets:10/01 09:00`（85 文字）が超過して末尾が `overage_resets:10/...` の形で切れていた（実ログの整形結果で 41 件 = overage 付き `allowed` 行の全件）。切り落とされるのは上項で「誤読を防ぐために足した」と決めたリセット日時そのもので、残る `10/` は日付とも時刻とも読める断片になり誤読をむしろ増やす。他の経路（`wrap_overage_details`）は枠名を予算の外へ置いているので、そちらへ揃える
- レート制限使用率が `rate_limit_threshold`（デフォルト: 95%）を超えた場合、stop file を作成して後続タスクを自動停止。stop file の作成は usage-gate と同じく `create_new` で冪等（並列ワーカーから同時に呼ばれても既存内容は上書きしない）。`AlreadyExists`（別ワーカーが作成済み）は正常系として無視するが、ENOSPC・権限不足等で作成に失敗した場合は黙って握り潰さず、停止シグナル（stop file）が生成されない旨を出力に明示する（`format-stream` はパイプ中段のため exit code が観測されない）
- APIリトライ（`api_retry`）の試行回数とエラー情報の表示。実データには `error` フィールドの無い api_retry があり、その場合は "unknown" を補わず試行回数（と `error_status` があればそれ）だけを表示する。使用量の上限に達したときは、Claude Code 自身がリセットまで待つことがある（公式の型定義によれば 1 回の待ちは最長 6 時間）。その間は何も届かず、止まっているのと見分けがつかないので、何をいつまで待つのかを ` — ` の後に添える: 応答の無かった時間（`no response for 1m 30s`）、待っている枠とリセット時刻（`waiting for the five_hour limit (resets 02:30)`）、次の試行までの時間（`next attempt in 2h 5m 0s`。10 秒以上のときだけ）
- `status`（リクエスト状態通知。前述の圧縮の失敗を除く）と `thinking_tokens`（思考トークンの推定累積値 `estimated_tokens` / `estimated_tokens_delta`）は高頻度（1 セッションで数千件）に出力されるノイズイベントのため、明示的に無視します。思考中の進捗は `thinking_delta` のドット表示、トークン総数は `result.usage` の集計表示で代替するため、これらを表示すると重複・冗長になります

なお `usage` フィールドは各 `message_start` / `message_delta` でその API 呼び出し単独の値を返します。`result.usage` はその `result` のターン分を表し、1 ファイルに複数の `result` があれば各結果を足す必要があります。一方、`modelUsage` はそれまでの累計です。整形器はフッターの今回分に `result.usage` を使い、サブエージェント込みの判定では過去の `result.usage` も累積して比較します。

ただし `result.usage` は**メインループの消費だけ**で、サブエージェントの消費も、文脈の圧縮のような Claude Code 内部の呼び出しの消費も含みません。実ログには cache_read で `2,110,690` → `220,321,325` の 100 倍超の乖離があります。トークン消費量そのものを目的とするツールで見出しの `in/out` が実消費の 1/100 になり得るため、`modelUsage` の合計が累積したメインループ分を上回るときだけ `📊 total in:<n> out:<n> (incl. subagents)` を併記します。サブエージェント未使用で複数の `result` がある実例では、今回の `result.usage` と累計 `modelUsage` を比べると偽の総計行が出るため、両方を累計に揃えます。

メインループ分は、`result.usage` の累計と、ストリーム（`message_start` / `message_delta`）で届いた使用量を応答ごとに足した値のうち、大きい方を使います（`StreamSummary::main_loop_tokens`）。Claude Code は背景のタスクが走っている間 `result` を保留し、後でまとめて書きます（実データでは 5 件が 3 ミリ秒のうちに続いた）。まとめて書かれると、最初の `result` が持つモデル別の値には後続のターンの消費も入っているのに、`result.usage` の累計にはまだ入っていません。応答ごとの使用量は `result` より先に届くので、こちらと比べれば後続のターンをサブエージェントの消費と取り違えません。逆に、API リトライ後のようにストリームを伴わない応答があると、ストリームの合計の方が少なくなります。

サブエージェントを 1 つも起動していないとき（`result.subagent_stats.spawned` が 0）の乖離は内部の呼び出しの分なので、`(incl. internal calls)` と書きます。実データでは、メインにもサブエージェントにも応答の無い Haiku の入力 38,315 トークンが `modelUsage` に計上されていて、`(incl. subagents)` だけだった頃は、起動していないサブエージェントの消費に見えていました。

この総計行には `modelUsage[].thinkingTokens` の合計も併記します（`📊 total in:<n> out:<n> (thinking:<n>, incl. subagents)`）。`usage.output_tokens_details.thinking_tokens` はメインループ分しか含まず、実ログではメインループ 89,291 に対しサブエージェント込みが 1,219,128（総出力 1,843,731 の 66%）でした。これを落とすと、サブエージェントへ消えたトークンの最大の内訳が丸ごと見えなくなります。`thinkingTokens` を持たない形式では従来どおり `(incl. subagents)` だけを出します。

`usage.output_tokens_details.thinking_tokens` は `output_tokens` の内訳で、実ログでは出力トークンの 10〜52% を占めます。これを表示しないと「何にトークンを使ったのか」の最大の内訳が失われるため、非ゼロのときだけ `📊 in:<n> out:<n> (thinking:<n>)` として括弧で添えます（出力トークンへの二重加算はしません）。

**フッターの値は「この実行」の分を主に出します。** `result.total_cost_usd` / `modelUsage` / `duration_api_ms` はセッションの累計で、`--resume` で再開したセッション（前述「中断セッションの再開（resume）」）では中断前のプロセスの消費まで含みます。一方 `model_usage_since_last_result` は前の `result` 以降（最初の `result` ではプロセスの開始以降）の分で、サブエージェントの消費も含みます。実データの再開した実行（14 ターン・サブエージェント無し）は、`total_cost_usd` 40.26（中断前 33.65）、`modelUsage` の出力 459,323（= 中断前 448,091 + 11,232）、`duration_api_ms` 74m38s（壁時計 2m11s）でした。そのまま出すと、中断前の 448,091 トークンが `📊 total ... (incl. subagents)` としてサブエージェントの消費に見えていました。

- `StreamSummary.run_models`（`RunModelUsage`）が `model_usage_since_last_result` を `result` ごとに足し、モデル別の行と `📊 total` 行はそれで出す（セッションの値は足さない）。このフィールドを持たない旧形式では `None` のままで、従来どおり `modelUsage` を出す（範囲の分からない値を「この実行」とは呼ばない）
- セッションの報告値（`modelUsage`）がこの実行の集計を上回るとき（再開したセッション）は、`💰 $6.6085 (session $40.2602)` のようにこの実行のコストを主に、累計を補足に出し、API 時間を `session-api:74m 38s` と書く（この実行の API 時間は報告に無く、求められない）。判定はモデル別のトークン数で行う（コストは浮動小数の足し算で末尾の桁がずれるため、同じ値どうしでも大小が付き得る）。上回らなければ（再開していない実行）表示は従来と同じ
- `usage` が消費を報告しているのに `model_usage_since_last_result` が `{}` というだけでは、報告が欠けたとは言えない。保留された `result` がまとめて書かれると（前述）、全ターンの消費が最初の 1 件の `model_usage_since_last_result` に入り、続く `result` は `{}` になる（`modelUsage` と `total_cost_usd` も 1 件目から変わらない）。欠けたと数えるのは、前の `result` の後にメインループの応答が届いていたときだけにする。数えたら `   model usage not reported for 14 turns (cost and model totals undercount)` を添えて、値が少なく出ていることを伝える（ターン数は欠けた `result` の `num_turns` の合計で、以後の `result` でも消さない）。`{}` だけで数えていた頃は、消費がすべて集計に入っている実行（応答ごとの使用量の合計が `modelUsage` と一致する）でも、「253 ターン分が集計に入っていない」と誤って警告していた。何もしなかった通知のターン（`usage` が 0）は数えない
- `duration_ms` と `num_turns` はその `result` の分なので足さない。モデル別の枠の大きさ（`contextWindow` / `maxOutputTokens`）が `model_usage_since_last_result` に無ければセッション側の値で補う
- 空の `f64` の `Iterator::sum` は `-0.0` を返し `$-0.0000` と表示されるので、コストは `fold(0.0, ...)` で足す（1 ターンも消費せずに終わった再開の実行で踏む）

### レート制限の自動停止判定

`rate_limit_event` による自動停止は、**実際にリクエストを止める枠だけ**を基準にします。判定に使うのは `rate_limit_info.unifiedWindows` の `five_hour` / `seven_day` の使用率で、これを枠ごとに `rate_control::evaluate` へかけます（使用率は `utilization_percent` で % の小数 2 桁に丸めてから比べる。`0.57 * 100.0` は `56.99999999999999` になり、「57% used」と表示しながら閾値 57 の `>=` が成り立たなかった。閾値 29 / 57 / 58 で起きる。前述「停止の 2 種類」。5 時間枠だけが触れているなら一時停止、7 日枠が触れていれば恒久停止）。top-level の `utilization` は `rateLimitType` が指す枠の値でしかないため、そのまま閾値と比較してはいけません。

実データ（13 セッション）には `rateLimitType:"overage"` / `utilization:1.03` の警告が 188 件あり、同じイベントの `unifiedWindows.five_hour` は 0.13、`status` は `allowed_warning`（リクエストは通っている）でした。overage は月次の追加課金枠で、このアカウントでは `overageDisabledReason:"org_level_disabled"` により組織レベルで無効化されており実行に影響しません。top-level を基準にしていた頃は、5 時間枠が 13% でも `⛔ Rate limit auto-stop: 103% used (overage) (warning at 100%) >= threshold 90% resets 09:00` を出して全タスクを止めていました。top-level の `resetsAt` も overage 枠のもの（09:00）で、5 時間枠の実際のリセット（13:10）とは別物です。

- `seven_day_overage_included` は判定に使いません。overage 込みで分母が変わる派生指標で、実データでは常に `seven_day` より小さくなります（`seven_day:0.31` に対し `0.19`）。
- 停止行には判定に使った枠の名前・使用率・**その枠自身の** `resetsAt` を出し、`[5h 13% / 7d 54%]` の形で実測値を併記します。`surpassedThreshold` は top-level の `rateLimitType` について通過を報告した閾値なので、停止理由が別の枠になったときは併記しません（overage の `warning at 100%` を 5 時間枠の停止行に持ち込むと、その枠の警告閾値だと誤読される）。
- 一時停止の行は `⏸ Rate limit pause: 90% used (five_hour) ... >= threshold 90% — resuming at 11:50` の形で、恒久停止（`⛔ Rate limit auto-stop`）と区別できるようにします。恒久停止を選んだのが閾値超過以外の理由（`reset time unavailable` / `implausible reset <n>s ahead`）のときは括弧で併記します。これを落とすと、なぜ待たずに止めたのかがログから追えません。
- pause file に残す `reason` は、待機の根拠として**実際に成立している条件**を書きます。閾値超過で待つ場合は `Basis::reason`（`five_hour 90% >= threshold 90%`）、`rejected` で待つ場合は `request rejected (five_hour); five_hour at 42%` のように拒否された事実と実測値を書きます。`rejected` は閾値超過とは別の理由で起きる（実データでは 5 時間枠が 42% でも拒否される）ため、閾値の不等式を無条件に書くと、pause file とデッドライン超過時の停止メッセージに**成立していない不等式**が残り、後から「なぜ待っていたのか」を誤読します。
- 停止判定に使わない枠（overage）の警告は `⚠ Rate limit warning: 103% used (overage, no auto-stop) (warning at 100%) [5h 13% / 7d 54%] resets 09:00` として表示だけ行います。判定に使う枠の実測値は主語が何であれ併記します（主語が 5 時間枠でも、警告に出ない 7 日枠の残量や、壊れて判定から外れた枠があることは、なぜ止まった/止まらなかったのかを読むのに要る）。
- 判定は `allowed` と `allowed_warning` の両方で行います。両者の違いはサーバー側が警告閾値を跨いだかどうかだけで、`rate_limit_threshold` をサーバーの警告閾値より低く設定すると `allowed` のまま超過し得ます（実データの `allowed` は最大 5h 89% / 7d 68%）。表示は従来どおり `allowed` では補足情報があるときだけ出します（1 セッションで 480 件の高頻度イベントのため）。行を出すときは、警告の行と同じ形で枠ごとの使用率を添えます（`ℹ Rate limit status: allowed (five_hour overage:rejected ...) [5h 13% / 7d 72%] resets 02:30`）。警告が出る前でも、枠をどこまで使っているかは次の実行を始めるかどうかの判断材料になります。使用率だけを理由に行は増やしません。
- `unifiedWindows` を持たない形式へのフォールバックでは、`rateLimitType` が `overage` のときだけ判定をスキップし、それ以外は従来どおり top-level `utilization` で判定します。使用率が読めない枠（欠損・NaN・負値）は判定から外し、読める枠だけで判定します。判定基準が無い曖昧な警告では停止しない（fail-open）方針です。本当に枯れていれば `rejected` か、実行を止める枠側の警告として届きます。usage-gate という第 2 の停止経路もあるため、ここで曖昧なイベントを理由に全体を止める必要はありません。
- `rejected` は必ず後続を止めます（fail-closed）。ただし止め方は原因の枠で分けます。`rateLimitType` が `five_hour` で、かつ 7 日枠の実測値が読めて閾値未満で、かつ overage を使っていない（`isUsingOverage` / `overageInUse` がいずれも true でない）ことを確認できたときだけ、その枠のリセットまでの一時停止にします。それ以外は恒久停止です。overage が絡む拒否は月次の追加課金枠まで使い切った状態であり、5 時間枠のリセットを待っても再開できません（実データの `overageResetsAt` は 28 日先）。

処理済み状態は有効な設定ファイルと同じディレクトリの `state.json` に保存されます（デフォルト: `~/.config/token-burn/state.json`）。レート制限で中断したセッションの再開情報は、同じディレクトリの別ファイル `resume.json` に置きます（前述「中断セッションの再開（resume）」。`state.json` に同居させない理由もそこに書いています）。エージェント名は昇順、各エージェント内のエントリは処理時刻の降順（同時刻はパス昇順で安定化）で書き出します。内側のマップを `serde_json::Map` へ `collect()` してはいけません。`preserve_order` feature を有効にしていない serde_json の `Map` は `BTreeMap` であり、collect した時点でキー（パス）昇順へ再ソートされ、並べ替えが丸ごと捨てられます（実際の `state.json` も全エージェントがパスのアルファベット順になっていました）。順序を保つために `OrderedEntries` ラッパーで `serialize_map` を直接使います。

`[settings]` の `limit` は 1 以上である必要があります。
`[settings]` の `parallelism` は 1 以上である必要があります（CLI の `--workers` / `-w` で実行ごとに上書き可能）。
`[settings]` の `rate_limit_threshold` は 1〜100 の範囲で指定する必要があります（デフォルト: 95）。`rate_limit_event` の `unifiedWindows` が示す 5 時間枠 / 7 日枠の使用率がこの閾値以上になると、現在のタスク完了後に後続タスクの実行を止めます（月次の追加課金枠 `overage` の使用率では停止しません。前述「レート制限の自動停止判定」）。止め方は枠の周期で分かれ、**5 時間枠ならその枠のリセットまでの一時停止、7 日枠なら恒久停止**です（前述「停止の 2 種類」）。`rejected` イベント受信時も同様に止めます。ai-usage 連携が有効な場合は、各タスク完了後に該当 agent の実使用率（weekly / five_hour）でも `usage-gate` が同じ判定を行います。
`[settings]` の `skip_within` と `cleanup_after` には `d` / `h` / `m` / `s` を使った有効な期間文字列を指定する必要があり、不正または `chrono::Duration` で表現できない値は設定読み込み時にエラーになります。期間自体は表現できても日時の減算範囲を超える場合、`skip_within` は警告後に前回リセット時刻へフォールバックし、レポートクリーンアップはエラーを返します。
`[settings]` の `resume_interrupted`（デフォルト `true`）を `false` にすると、レート制限で中断したセッションの保存も再開も行いません（前述「中断セッションの再開（resume）」）。

### 処理済み履歴の共有範囲（dedup_scope）

`state.json` は展開エージェント名ごとに履歴を記録するため、既定ではアカウント A で処理したリポジトリもアカウント B からは未処理のままです。同じ CLI を 2 アカウントで回すと、B は A の続きからではなく同じ先頭ターゲットを再処理します。`[settings]` の `dedup_scope` は**スキップ判定で参照する範囲**を決めます（`global` | `provider` | `agent`、デフォルト `agent` = 従来の分離挙動）。

- `global`: 全エージェント横断。`state.json` にしか無い名前（改名・削除済みエージェント）の記録も参照する
- `provider`: 同じ `provider` のエージェント同士のみ共有。`provider` 未設定のエージェント（空文字 `""` や空白のみも未設定として扱う）と、現在の設定に無い名前は自分自身の記録だけを見る。`state.json` は provider を持たず現在の `RuntimeAgent` 一覧からしか復元できないため、別 provider の履歴を誤って引き当てて実行を握り潰すより取りこぼす方へ倒している
- `agent`: 実行中のエージェントのみ（従来どおり）

**書き込み側は変えません**。完了は常に実際に実行したエージェント名のキーへ記録するため、`state.json` のスキーマも「どのアカウントが処理したか」の履歴も保たれ、広がるのは参照側だけです（`State::last_processed_in_scope`）。

共有 scope（`global` / `provider`）は `skip_within` を必須にします。`skip_within` 省略時のカットオフは `sched.state_cutoff` = 実行中エージェントの前回リセット時刻でエージェント固有のため、他エージェントの履歴へ適用するとスキップ範囲が「どのエージェントで起動したか」次第で揺れます。設定側は `Config::validate`、CLI 上書き側は `resolve_dedup_scope` (`main.rs`) が同じ検査をします（CLI で `agent` から `global` へ引き上げた場合は `validate` を通らないため二重に置いています）。

CLI の `--dedup-scope <global|provider|agent>` で実行ごとに上書きできます。別アカウントが処理済みのリポジトリを意図的にもう一度回したいときは `--dedup-scope agent` を指定します。`skip_within` 必須の検査は `run` / `list` の分岐内で行います。共通部で解決すると、処理済み判定を一切使わない `status` / `clean` まで `--dedup-scope global` でエラーになります（`--dedup-scope` はグローバルオプションなのでどのサブコマンドにも付けられる）。スキップ表示は件数だけでなく scope・窓・どのエージェントの記録で弾いたかの内訳（`SkipSummary`）を出します。件数のみだと「統合が効いてスキップされた」のか「ターゲット探索が壊れて候補が消えた」のかを実行ログから切り分けられないためです。

`[[scan]]` で `username` を指定した場合、リポジトリ可視性（public/private）はローカルディレクトリ名ではなく `origin` の remote URL に含まれるリポジトリ名（大文字小文字を無視）で照合されます。`username` を指定しない通常スキャンでは `origin` remote がなくても対象に含まれ、可視性は `Unknown` になります。

remote URL は、有効な `scheme://`（git の `is_url` と同じ `[A-Za-z0-9][A-Za-z0-9+.-]*://`）で始まるものを URL、それ以外で最初の `:` より前に `/` が無いものを scp 形式（`[<user>@]<host>:<path>`。user は省略できる）として読み、`:` より前に `/` があるものはローカルのパスとして扱います。scp 形式を `@` の有無で判定していた頃は、ssh の Host 別名を使う `gh-work:owner/repo.git` や `github.com:owner/repo.git` を読めず、`username` 指定時にそのリポジトリが警告なしで外れていました。owner / repo 抽出は末尾 2 セグメントを採用するため、GitLab のサブグループ（例: `git@gitlab.example.com:group/subgroup/repo.git`）でも直近の親 (`subgroup`) を owner、`repo` を repository 名として認識します。GitHub の `owner/repo.git` のような 2 セグメント構成はそのまま機能します。

`[[scan]]` のディレクトリスキャンではシンボリックリンクはスキップされます（循環リンクによる無限再帰を防止）。

読み取りに失敗したディレクトリ（権限不足、走査中の削除等）は警告を出してスキップし、走査を続けます。存在しない `base_dirs`、取得に失敗した `DirEntry` と同じ「警告して継続」の方針です。`username` 指定時に `origin` remote を読む `git remote get-url origin` が失敗した場合は、origin が無いだけ（終了コード 2。git 2.30 以降）なら警告せずに外し、それ以外の git のエラー（`.git/config` の破損で 128 の `fatal: bad config line`、`detected dubious ownership` など）は終了コードと stderr の要約を添えて警告してから外します（`read_origin_url`）。すべてを「origin 無し」へ潰していた頃は、`Found N repositories` の N が黙って減るだけで原因を追えませんでした。走査中の `readdir` 失敗（マウント断・削除・ACL 変更）も `flatten()` で握り潰さず警告します。黙って捨てると、そのリポジトリが警告も無く対象から消え、`Found N repositories` の N が静かに減るだけで理由を追えません。以前は `find_repos` の `read_dir` だけがエラーを `run` / `list` まで伝播していたため、スキャン対象ですらない中間ディレクトリが 1 つ読めないだけでリポジトリを 1 件も処理せず異常終了していました。

複数の `[[scan]]` 設定で同一ディレクトリが重複検出された場合、ターゲットは1件に正規化されます（同一リポジトリの重複実行を防止）。

同じディレクトリかどうかは、実体のパス（`platform::path_key`。シンボリックリンクと、大文字小文字を区別しないボリュームでの綴りの違いを `canonicalize` で解決したもの）で比べます。字面で比べていた頃は、`~/github` と `~/GitHub`、リンク経由のパスと実体のパスが別のターゲットになり、2 つのワーカーが同じリポジトリを同時に編集していました。`state.json` と `resume.json` のキーも同じ実体のパスです。以前の版が字面のまま書いたキーも読み（`platform::recorded_keys`）、その記録を書き換えるときに実体のキーへ移します。画面の表示とワーカーの `cd` には、設定やコマンドラインに書かれた綴りを使います。

この重複排除は、`token-burn run PATH...` で特定ディレクトリを強制実行する場合にも適用されます。`[[targets]]` に同じディレクトリの項目が複数あるときは、スキャン・`PATH` 指定・実行中の追加のどれでも最後の項目に従います（最後の項目に `prompt` が無ければ、前の項目の `prompt` も使わない）。

`--public-only` と `PATH` を同時に指定したときは、`scanner::resolve_visibility` が `[[scan]]` の `username` ごとのリポジトリ一覧と `origin` から可視性を調べてから絞ります。調べずに絞ると、公開リポジトリを渡しても必ず 0 件になります。

`[[targets]]` には `defer = true` を指定でき、true のターゲットは実行リストの末尾に集められます（`scan` 由来のターゲットは常に `defer=false`）。`resolve_targets` の最後で `sort_by_key` による安定ソートが行われるため、`scan` 内の Visibility 順や `[[targets]]` 同士の追加順は各グループ (defer=false / defer=true) 内で維持されます。`token-burn run PATH...` で明示指定した場合は CLI 指定順を優先するため `defer` フラグは反映しません。

### 実行順（最終ファイル変更日時が古い順）

処理済みフィルタ (`filter_by_state`) の後、`limit` を適用する前に `sort_by_least_recent` (`main.rs`) が **最終ファイル変更日時の古い順** にターゲットを並べ替えます。`defer` の優先度はそのまま維持し、その内側だけを並べ替える安定ソートのため、変更日時が同じターゲット同士の順序（`scan` 内の Visibility 順 / `[[targets]]` の追加順）は変わりません。変更日時を取得できなかったリポジトリは判断材料が無いので各グループの末尾に置きます。中断セッションを再開できるターゲットは、`defer`（と有効なら可視性）の内側で変更日時より前に並べます（前述「中断セッションの再開（resume）」）。`token-burn run PATH...` で明示指定した場合は CLI 指定順を優先するため並べ替えません。

可視性（`public_first`）でグループ化するかどうかは `public_first_enabled` (`main.rs`) が判定し、**いずれかの `[[scan]]` が `public_first = true` のときだけ** `visibility` をソートキーへ入れます。無条件に入れていた頃は、`public_first` を読むのが `scanner::scan_directories` の 1 箇所だけなのに最終順序が必ず public 優先になり、`public_first = false` が黙って無視されていました（`limit` と併用すると、公開リポジトリが `limit` 件以上ある限り非公開リポジトリへ永久に到達しない）。`[[scan]]` が無い構成（`[[targets]]` のみ）でもグループ化しません。

処理済みカットオフ（`skip_within` / 前回リセット）は絶対時刻の窓であり、窓をまたいだ時点で処理済み履歴が一斉に無効化されます。ターゲット順が固定のままだとそのたびにリストの先頭 `limit` 件だけが再処理され、末尾のリポジトリには永遠に到達しませんでした（実測: 先頭 10 件が 2 日おきに再処理される一方、11 件目以降は 2 か月近く未処理）。古い順に並べ替えることで、カットオフが切れても前回処理した分は後ろへ回り、放置されているリポジトリから消化されます。

順序の基準は `state.json` の処理時刻ではなくリポジトリ自身の最終ファイル変更日時です。レート制限（429）で中断されて実際には何も変更できなかった実行を「処理済み」と数えてしまわないためです。

最終ファイル変更日時は `scanner::repo_last_modified` が `git ls-files` の列挙する追跡対象ファイルの mtime の最大値として求めます。ディレクトリを素朴に走査すると `target/` や `node_modules/` のビルド成果物が混ざり、`cargo build` しただけのリポジトリが「たった今変更された」ように見えてしまいます。追跡対象に限定すればビルド成果物と `.gitignore` 対象は自然に除外され、未コミットの編集は mtime としてそのまま拾えます。1 リポジトリにつき `git ls-files` の子プロセス起動が要るため、`repo_last_modified_map` が blocking タスクとして並行実行します。`list` / `run` のターゲット一覧にはこの日時が `(modified: ...)` としてローカル時刻で併記され、実行順の根拠を目視で確認できます。

### 対象選択 TUI（`--interactive` / `-i`）

`token-burn run -i` は実行前に対象選択 TUI（`src/tui.rs`、ratatui）を開き、**実行するリポジトリと実行順**をユーザーが確定します。ワーカーは `pending-0001..N` を番号順に claim するため、画面で確定した並びがそのまま処理順になります。

- **処理済みも含めて候補を全件表示し、未処理の先頭 `limit` 件を初期選択済み**にします。履歴フィルタ前の候補を保持し、`filter_by_state` が `SkipSummary.directories` に記録したパスを TUI へ渡します。処理済みは `✓` と凡例で示し、初期選択からだけ外します。手動選択・全選択で再実行でき、全件処理済みでも TUI を開きます（未選択の Enter は既存の 0 件チェックで止める）。`--fresh` / 明示パスは履歴を無視し、スキャン設定と `--public-only` は維持します。そのまま Enter を押せば非対話実行と同じ対象になり、`limit` の外側も選べます。確定後に `limit` や履歴フィルタを再適用せず、選択結果をそのまま実行対象にします。対話実行では「処理済みのためスキップ」の件数を表示しません
- 初期の並びは既存のソート結果（最終変更が古い順 / 再開できるものは各グループの先頭 / `defer` は後ろ）そのまま。TUI で並べ替えた場合はユーザー指定が優先されます
- 中断セッションを再開する行には `↻` を付けます（前述「中断セッションの再開（resume）」）。選択から外した行は、再開の保留（`retry_after`）の根拠にもしません
- **`J` / `K` で行を動かすと実行順も入れ替わります**（選択済み同士を入れ替えたときだけ番号を交換するので、未選択行を跨いだだけでは選択済み同士の相対順は変わりません）。項目を `swap` するだけだと選択番号ごと運ばれてしまい、画面の番号が降順に乱れる一方で実行順は Space を押した順のまま残ります（並べ替え操作が実質無効になる）
- 実行順は**選択済みの行にだけ 1 から採番**して表示します。番号が出ていないと「並べ替えたつもりの順で処理される」ことを確認できません
- 選択 0 件のまま Enter を押しても実行しません（フッターに理由を表示）。全解除の誤操作をそのまま「対象なし」で走らせると、TUI を出した意味がないまま何も起きずに終わります
- キー: `↑↓` / `j` `k` 移動、`Space` 選択トグル、`J` `K`（`Shift+↑↓` も可）で行を上下に移動して並べ替え、`a` 全選択、`n` 全解除、`g` / `G` 先頭・末尾、`Enter` 決定、`q` / `Esc` / `Ctrl-C` キャンセル。`Shift+矢印` を取れない端末があるため `J` / `K` を主操作として案内します
- **TTY が無ければエラー**にします（`token-burn run -i > log` や CI）。`--interactive` を明示したのに選択画面が出ないまま実行が始まると、意図と違う対象へトークンを使います。TUI は opt-in なので、非対話実行は従来どおりオプション無しで動きます
- 状態遷移（カーソル・選択・並べ替え）は `SelectorState::on_key` に閉じ込め、描画と端末制御から切り離しています。端末を用意せずキー処理をユニットテストするためです
- `Tab` / `Shift+Tab` で実行設定へ切り替え、ワーカー数（1 以上）・停止閾値（1〜100%）・ドライランを変更できます。CLI / config の実効値を `RunSettings` で渡し、`SelectorState` が編集後の値を持ち、`Outcome::Confirmed` で対象と設定をまとめて返します。ヘッダー・実行計画・実行処理は同じ確定値を使い、config は書き換えません。設定画面の Enter / Esc は対象へ戻るだけで、実行は対象画面の Enter（ドライランなら Preview）で確定します。設定の上下・Space 操作では対象の選択と順序を変更しません
- 列幅は**表示幅（端末セル数、`unicode-width`）**で数えます（`truncate_chars` / `pad_end` / `display_path`）。`format!("{:<width$}")` はバイト幅で数えるため日本語を含むリポジトリ名で列がずれますが、char 数で数えても揃いません。ratatui は `unicode-width` でレイアウトするため、East Asian Wide 文字（1 文字 2 セル）を含む名前では char 数基準だと 1 文字ごとに 1 セルずつ後続の列が右へずれ、狭いペインでは行末がリスト枠で切り落とされます。パスはホームを `~` に畳んだうえで**先頭**を `…` で落とします（末尾にリポジトリ名が来るため、切るなら前を捨てる方が識別しやすい）。パス列は固定列（`FIXED_COLUMNS_WIDTH` = 75 桁）を引いた残りの幅で描き、最低幅まで広げません（16 桁へ切り上げていた頃は、91 桁未満の端末で `display_path` が作った「…＋末尾」の右側を ratatui が切り落とし、リポジトリ名の側が見えなかった）。残りが無ければパスを出しません

`execute_plan_tmux` へは `sched.next_reset.timestamp()` を絶対 Unix epoch として渡し、全ワーカーの `gate-claim --deadline-epoch` とモニターの起動情報（`monitor.json` の `deadline_epoch`）に同じ値を設定します。スキャン、TUI の操作、起動時のキャッシュ取得にかかった時間を足してはいけません。相対秒数から tmux 起動時に作り直すと、実際のリセット後まで新規タスクを開始してしまいます。

## 実装上の注意点

- tmux へ渡すスクリプトパスは `tmux_script_arg`（= `shell_escape`）でクォートします。tmux は `new-session` / `split-window` の shell-command を `sh -c` 経由で実行するため、`std::env::temp_dir()`（= `TMPDIR`）に空白が含まれる環境では未クォートだと `/tmp/tb` を `space` `test/worker-0.sh` を引数に起動しようとしてペインが即死します。しかも **tmux 自身は exit 0 を返す**ため直後の `ensure!(status.success())` では検知できず、後続の split-window が「no such session」で失敗して真因と無関係なエラーになります。生成するシェルスクリプトの内側は `shell_escape` 済みで、この tmux 呼び出しだけが取りこぼしでした。 モニターの起動コマンド（`<exe> monitor --manifest <path>`）も、実行ファイルと起動情報のパスを同じく `shell_escape` でクォートします。
- ワーカーは全タスク完了後、`CURRENT_FAILED_MARKER` を空にして `trap - INT TERM` でキャンセル trap を外してから `exit 0` します。trap を残したまま終了すると、解除直前に届いた INT/TERM で `handle_cancel` だけが走り、処理するタスクが無いのに直前タスクの failed マーカーを立て直してしまいます。

- レポート出力先 (`resolve_report_dir` / `main.rs`) は設定値を必ず絶対パスへ正規化します（`config::resolve_directory` 経由）。相対パスのまま返すと、レポートディレクトリの作成（`executor` 側。プロセスの cwd で解決）と、そこへ書き込むタスクスクリプトの `tee` / `--raw-output`（対象リポジトリへ `cd` した後で解決）が別ディレクトリを指し、ログのパイプラインが `No such file or directory` で失敗して全ターゲットが `failed-N` になります（`state.json` に 1 件も記録されない）。`report_dir = "reports"` のような素直な設定で踏みます。
- `format-stream` の入力読み取りは `read_lines_lossy` で行い、不正な UTF-8 バイトは U+FFFD へ置換します。`BufRead::lines()` は非 UTF-8 バイトを含む行に `Err(InvalidData)` を返し、そこで中断すると以降の**正常な JSON も含めて**標準出力と `--raw-output` の両方から失われます。タスクスクリプトは `claude ... 2>&1 | token-burn format-stream ... | tee log` で stderr を同じパイプへ合流させており、stream-json の 1 行は macOS の `PIPE_BUF`（512 バイト）を常に超えるため、stdout の途中に stderr の書き込みが割り込んでマルチバイト文字が分断されるだけで不正な UTF-8 が生じ得ます。中断すると `FORMAT_EXIT != 0` で `failed-N` になるうえ、パイプが閉じて `claude` 本体が SIGPIPE で落ち、表示整形の都合で数時間の実行を巻き添えにします。
- `format-stream` の生ログと表示先は `output::DrainWriter` で包みます。最初の書き込みエラーを標準エラーへ警告して保持し、以後その出力先への書き込みを捨て、入力は EOF まで処理します。生ログの作成失敗でも同様に読み取りを開始し、書ける出力先とレート制限の検査を維持します。生ログは `LineWriter` で 1 行ごとに書き出します。`BufWriter` に溜めたままだと、ペインでの Ctrl-C やモニターの kill-session（SIGHUP）で整形器が落ちたとき、走行中のタスクの jsonl から直近の最大 8KB（短いセッションなら全部）が消えていました。EOF 後は保持したエラーを返しますが、停止シグナルの書き込みも失敗した場合は専用終了コード 11 を優先します。エラーをその場で伝播すると、上流の Claude が SIGPIPE で終了し、後続の停止イベントも検査できません。
- `format-stream` の失敗結果の本文は `classify::result_message` で抽出します。起動時エラーは `result` 文字列を持たず `errors[]` だけを返す場合があるため、分類器と表示で同じ抽出規則を使います。
- モニターは毎秒の観測で `worker-done-*` を**タスクマーカーより先に**数えます（`controller::read_observation`。ディレクトリを 2 回走査する）。ワーカーは `done-*` / `failed-*` / `retry-*` を書き切ってから `worker-done-*` を作るため、この順序なら「worker-done は見えているのにそのワーカーのタスクマーカーが見えていない」状態は起こりません。1 回の走査で両方を数えると、走査中に作られたファイルが見えるかどうかはディレクトリの並び次第なので、最後のワーカーが走査中に完走した場合に古いタスク件数と新しいワーカー終了数が組み合わさり、全件成功でも `🛑 Stopped: 9/10 processed` と誤報告し得ます（bash 版では、間に ai-usage の取得を挟む逆順で実際に起きていた）。
- モニターの ai-usage の取得間隔（10 秒）は取得の**完了**から数えます（`monitor::usage` のループは取得を終えてから眠る）。`--json` と statusline の 2 回の起動で最長 60 秒かかるため、開始から数えると、遅い取得のたびに間隔を空けずに再取得し続けます。
- `ai-usage --json` の枠データは `kind`（`five_hour` / `daily` / `weekly` / `monthly`）を読み、そこから `state_cutoff` の周期を導きます。スロット名（`weekly` / `five_hour`）と実際の枠長は一致しません。実データでは antigravity が `five_hour` スロットに `kind:"daily"`（24 時間枠）を、pixellab が `weekly` スロットに `kind:"monthly"`（月次枠）を返します。スロット名で決め打ちすると 24 時間枠を 5 時間として扱い、`state_cutoff`（= 直前の枠の開始点）が未来へ飛んで `filter_by_state` の `last >= cutoff` が恒偽になり、処理済みフィルタが黙って無効化されます（毎回同じ先頭ターゲットだけを再処理し続ける）。未知の `kind` はスロット名の既定周期へ落とします。
- `scanner` から `git` を起動する箇所は `run_git_capture` に集約し、パスを `OsStr` のまま渡します。`git` を起動できない場合（PATH に無い、ファイル記述子が足りないなど）は 1 プロセスにつき 1 回だけ理由を警告します（黙って `None` にすると全リポジトリが対象外になって `No targets found` だけが出て、原因の手掛かりがゼロになる）。最終更新日時の取得で同時に起動する `git` は 16 個（`GIT_CONCURRENCY`）までです。全リポジトリの分を一度に起動していた頃は、macOS の既定の上限（`ulimit -n` が 256）で 200 件のうち 60 件ほどしか取得できず、残りは日時不明として実行順の末尾へ回っていました。
- 名前が UTF-8 でないリポジトリは、警告を出してスキャンの対象から外します。パスは `state.json`・`session.json`・ワーカーの引数に文字列として入るので、1 件でも混ざると runner への引き継ぎに失敗し、ほかのリポジトリも処理できません。

- リセット日時計算 (`schedule.rs`) は `naive_local()` をベースに行います。`DateTime::date_naive()` もローカル日付を返し、UTC 日付は `naive_utc().date()` で取得します。`weekday()` とローカル日付を整合させ、Asia/Tokyo の深夜帯（UTC 前日）でも曜日がずれないようにします。前回リセット（`state_cutoff`）は、次回のリセット**時刻**ではなくリセットの**日付**から 7 日引いて求めます。夏時間への切り替えで存在しない時刻（23:30 など）は翌日の 0 時へずれるので、ずれた後の時刻から引くとカットオフも 1 日遅くなり、その週に処理したリポジトリをもう一度処理します。
- リセット時刻が DST（夏時間）遷移に重なる場合も `resolve_local_datetime` (`schedule.rs`) で解決します。曖昧な時刻（秋の繰り戻しで 2 回出現する時刻）は早い方を採用し、存在しない時刻（春の繰り上げでスキップされる時刻）は遷移直後の最初の有効な瞬間にフォールバックします。`from_local_datetime().earliest()` は存在しない時刻に対して `None` を返すため、`America/New_York` の `02:30` のように DST ギャップへ重なるリセット時刻だと、設定読み込みは成功するのに `status` / `run` が実行時に毎回失敗していました。これを防ぐ実装です。
- 状態ファイル (`state.json`) の書き込みは「同一ディレクトリのテンポラリファイル (`.state.json.tmp.<PID>.<nanos>`) に書き出し → `rename` で本体に置き換える」 atomic rename パターンで行います。排他ロックは `state.json` 本体ではなく sidecar の `.state.json.lock` に取ります。本体をロックすると `rename` 後にロック対象 inode が古くなり、別ワーカーが新しい `state.json` を同時ロックできて更新を失うためです。`write_all` 途中の ENOSPC やプロセスクラッシュでも本体が壊れず、書き込み失敗時はテンポラリファイルを掃除します（次回起動時に残骸が積み重ならない）。ロック取得後に既存の JSON が壊れていた場合や、権限・I/O エラーで読み取れない場合は、空状態として上書きせず更新をエラーで中断し、原本と処理済み履歴を保全します。読み取り側の `State::load` も同じ方針で、存在しない場合のみ空状態として扱い、権限・I/O エラーはエラーとして伝搬します（JSON 破損時のみ警告を出して空状態で続行）。ここを空状態へ潰すと `filter_by_state` が全ターゲットを未処理と判断して消化済みリポジトリを再実行しクォータを二重消費するうえ、`token-burn mark` 側は書き込みで正しくエラーになるため `state.json` が更新されず、次回以降も同じ状態が再現して延々と同じターゲットを処理し続けます。`resume.json` の書き込みも同じ方式（sidecar の `.resume.json.lock`）ですが、計画時の読み込みだけは壊れていても警告して空として扱います（前述「中断セッションの再開（resume）」）。
- tmux ワーカー起動前の `chmod +x` は終了コードを検証します。`output()` の戻り値だけ確認する旧実装では `chmod` が非ゼロで終了しても無視されてしまい、`permission denied` が tmux ペイン内で初めて顕在化していました。
- モニターが ai-usage を期限付きで起動するときは、子を新しいプロセスグループの先頭にし、期限切れではグループごと終了させます（`monitor::process`）。直接の子（`bash -c`）だけを殺すと、孫の ai-usage が stdout のパイプを握ったまま残り、EOF を待つ読み取りが期限を過ぎても終わりません。bash 版のモニターでは、同じ理由で監視サブシェルの子 `sleep` がコマンド置換のパイプを握り、即座に終わるコマンドでも期限いっぱい固まっていました。
- tmux セッション作成後にペイン分割・ワーカー起動が失敗した場合は、そのセッションを kill して一時実行ディレクトリを削除します。セッションだけ作成されて後続コマンドが失敗すると、従来は孤立セッションと `/tmp/token-burn` 配下の実行資産が残っていました。
- tmux のセッション対象はすべて `=` 付きの厳密一致（`-t =token-burn`、ウィンドウは `=token-burn:`、ペインは `=token-burn:.0` 等）にします。終了・生存確認だけでなく、接続、分割、レイアウト、設定も同じです。起動直後にモニターが終了すると、素の名前は `token-burn-notes` などの無関係なセッションへ前方一致してしまいます。モニターの終了処理（`close_session` / `force_kill`）も `-t =<session>` を使います。`new-session -s` はターゲットではなく新しい名前の指定なので素の名前を渡します。
- 実行開始時の取得（開始時の判定と statusline 用キャッシュの初期化）で ai-usage を同期起動する `spawn_ai_usage_sync_with_timeout` (`executor/mod.rs`) は、env を「空文字の値は unset」という設定側の規約（シェル経路の `env_prefix_parts` が `env -u KEY` へ変換するのと同じ意味）で適用します。`Command::envs()` へ素通しすると空文字がそのまま子プロセスへ渡り、`CLAUDE_CONFIG_DIR = ""` を「既定に戻す」つもりで書いた profile で ai-usage が cwd 相対の設定ディレクトリを見に行って別アカウントの使用率を拾います。その値で実行開始時の判定（保留・停止）が走り、statusline にも別アカウントの使用率が出ます。
- 実行開始時の取得の `spawn_ai_usage_sync_with_timeout` は専用スレッドの tokio ランタイムで stdout/stderr を並行に読み、子の終了と両パイプの EOF をまとめて 30 秒以内に待ちます。子が終了しても孫がパイプを保持すると EOF は届かないため、子の終了後に無期限の `join` をしてはいけません。Unix では独立したプロセスグループを作り、タイムアウトや読み取りエラー時はグループ全体を終了して直接の子を回収します。非同期読み取りのキャンセルにより EOF 待ちも打ち切れ、パイプ容量を超える出力もデッドロックせず回収できます。
- `format-stream` の `truncate_str` は「返却文字列の char 数を `max` 以下に保つ」契約を満たします。省略記号 `"..."` を付ける余地が無い `max <= 3` の場合は先頭から `max` 文字までで切り詰めます（実コードの呼び出しサイトは最小でも 30 程度のため、契約強化に伴う表示変更はありません）。
- 同じ `truncate_str` は**改行（LF / CR）を空白へ畳んでから**切り詰めます。呼び出し元はすべて「1 行の中へ埋め込む」用途ですが、実データの Bash `command` はヒアドキュメントや複数行スクリプトで改行を含み、2,797 件中 284 件が先頭 60 文字以内で改行していました。そのまま埋め込むと 1 行のはずのツール行が複数行へ割れ、`\x1b[2m` を開いたまま改行して閉じる `\x1b[0m` が最終行にしか出ません（実ログの整形結果で 145 件）。このモジュールは `break_open_line` まで作り込んで「1 イベント 1 行」を守っているので、切り詰め側でも行を割らないことを保証します。`task_notification` の `summary` のように別のフィールドが複数行になる場合も同じ経路で守られます。
- **制御文字の除去。** 端末へ書く前に、外から来た文字列のエスケープシーケンス（CSI・OSC・DCS など）と C0/C1 制御文字を取り除きます（`util::sanitize`。format-codex と共通）。`truncate_str` は入口で除き（制御文字を含まない文字列は処理を通らない）、改行を残す経路（テキストのデルタ・ブロック開始時の本文・ストリームを伴わない本文・Edit の差分の行・JSON 以外の行）は `util::sanitize_fragment` を通します（断片の境目で `\r\n` が割れても空行を作らないよう CR は捨てる。ESC は必ず捨てるので、シーケンスが断片をまたいでも端末の操作にはならない）。API リトライのエラー文は `truncate_inline` で 1 行に畳みます。素通しにしていた頃は、実データで `make help` の色付きの出力が完了行にそのまま出ており、`clear` や TUI のコマンドの出力（画面消去・代替画面・tmux のスクロールバックを消す `CSI 3 J`）や MCP・WebFetch の結果に混ざった OSC（ペインのタイトル・OSC 52 のクリップボード）が端末を操作し得ました。CRLF は 1 つの改行として空白 1 つに畳みます。除去は、行に分ける・空白を畳む・切り詰めるより**先**に行います（`util::without_controls`。除くものが無ければ複製しない）。閉じていない OSC などは改行で終わるとみなすので、改行を先に空白へ変えると、後ろの本文まで一緒に消えます。
- **表示する長さの上限。** ツールの入力は何万文字でも届き得るので、`tool_specific_detail` の各関数は値ごとに切り詰め、`extract_tool_detail` が最後に詳細の全体を 400 文字（`MAX_DETAIL`）で切ります。Edit の差分は行数に加えて 1 行も 500 文字までです（圧縮した JS や 1 行の JSON を編集すると、1 行が数 MB になる）。項目を足すときは、`tests/detail.rs` の `no_tool_input_can_break_the_detail_line` に入力のキーを足してください（全ツールの全項目について、制御文字と長い値が漏れないことを確かめている）。
- 合成 user メッセージの hook feedback を切り出す `split_hook_feedback` は、`to_lowercase()` した文字列のバイト位置を元文字列へ流用しません。小文字化はバイト長を保存せず、`İ`(U+0130, 2 バイト) は 3 バイトへ伸び、`K`(U+212A KELVIN SIGN, 3 バイト) は 1 バイトへ縮むため、伸びた側では範囲外スライス、縮んだ側では非文字境界スライスで **panic** します。マーカーは純 ASCII なので、元文字列上で ASCII の大文字小文字だけ無視して探す（`find_ascii_case_insensitive`）と位置が常に正しく、UTF-8 では ASCII バイトが多バイト列の内部に現れないため結果は必ず文字境界になります。`format-stream` はパイプ中段なので、panic はパイプを閉じて上流の `claude` を SIGPIPE で道連れにし、数時間の実行を巻き添えにします。
- レポートディレクトリのクリーンアップ (`cleanup.rs`) は 1 件の失敗で止めず、消せなかったディレクトリはパスと理由を添えて警告して残りの削除を続けます（`CleanupReport { deleted, failures, preview }`）。レポートの古さは、名前にある開始時刻だけでなく終了時刻（`.runtime/snapshot.json` の更新時刻）でも測り、両方が `cleanup_after` より古いものだけを消します。開始時刻だけで決めていた頃は、`cleanup_after` より長く続いた実行のログが、終わった直後の自動クリーンアップで消えていました。`clean --dry-run` は同じ判定を `preview_old_reports` で行い、何も消しません。`clean` は消せなかったものがあれば非ゼロで終わり、`run` の後の自動クリーンアップは警告だけです。最初の失敗で `Err` を返していた頃は、消せないディレクトリが 1 つあるだけで、それより後の古いログ（1 タスクで 100MB を超えることもある）が永久に残り、エラーにパスも出ませんでした。シンボリックリンクはスキップします。`Path::is_dir()` はリンクを追跡するため、リンク先のディレクトリを誤って削除しないよう `is_symlink()` で除外します。
- デタッチ実行後のログを整形する `strip_ansi` (`executor/util.rs`) は、エスケープシーケンスの解析を整形器と同じ `format_stream::util::skip_escape` に任せます（改行・タブなどの制御文字は残す）。charset designation（`\x1b(B` / `\x1b(0`）は中間バイトと終端バイトまで読み飛ばし、終端バイト（`B` 等）を文字として漏らしません。以前は独自の解析を持っており、同じ種類の取りこぼしを 2 か所で別々に直していたうえ、閉じていない OSC が改行を越えてログの残りをすべて消す、ASCII の終端バイトが来ない CSI がその間の日本語を消す、DCS / APC の中身が本文として残る、という差が残っていました。
- リセット時刻の整形（`format_stream::rate_limit::format_reset_datetime`、`monitor::ui::format_clock`）は `checked_add_offset` で現地時刻へ直します。`DateTime::date_naive()` は、現地時刻が chrono の範囲を超える値（UTC で +262142 年の末日の数時間）で panic し、壊れた resetsAt で format-stream が落ちて自動停止の停止シグナルも書かれませんでした。
- 完了行のパス（`file:` / `bash-edits:`）も外部入力なので、`truncate_path_tail` は先に `truncate_inline` で制御文字を除いて 1 行にしてから末尾を残して切ります。
- `rate_control` のテストで、早期解除より後の観測時刻は `after_lift(&lifted, n)`（解除時刻 + n 秒）で作ります。テストの冒頭で取った `now` から `now + 1` を作ると、`lift_pause` が解除時刻を取るまでに秒をまたいだとき解除と同じ秒になり、観測が無視されて並列の全テストの負荷の下でだけ失敗していました。
- `-` で始まるプロンプト（箇条書きや front matter の `---` で始まる `.md`）では、claude / codex の command の末尾に `--` を足します（`scripts::end_options_before`）。足さないと、プロンプトをオプションと読んで起動に失敗します。ほかのプロンプトでは足しません。受け取った引数の後ろにオプションを足すラッパースクリプトでは、`--` があるとそのオプションが位置引数になるためです。claude / codex 以外のコマンドは `--` を解釈するとは限らないので、そのまま渡します。
- 実行中に追加したタスクのスクリプトには、runner が起動時に調べた token-burn のパスを書きます（`append::add` の `exe`）。追加のたびに `current_exe()` で調べると、実行中に token-burn を入れ替えた Linux では `… (deleted)` という存在しないパスになります。
- `init` は、設定ファイルがシンボリックリンクなら `prompts/` を実体の隣に作ります（読み込む側の `Config::parse` が実体の隣を探すため）。
- タスクスクリプトは対象ディレクトリへの `cd` をパイプラインと分けて発行します。`build_shell_command` は `cd` を含めず、`build_task_script` が手前で `cd <dir> || { ...; return 0; }` を出します。`cd X && cmd 2>&1 | format-stream | tee log` と書くと bash は `cd X && (3 要素パイプライン)` と解釈するため、cd 失敗時はパイプラインが実行されず `PIPESTATUS` が cd の 1 要素だけになります。すると `FORMAT_EXIT` / `TEE_EXIT` が空文字に展開されて `[ "" -ne 0 ]` が `integer expression expected` を吐き（ワーカーペインに漏れる）、記録されるエラーも真因と無関係な「logging pipeline failed」になっていました。スキャンから実行までの間に対象リポジトリが削除・リネームされると発生します。
- 実行用一時ディレクトリの準備は `prepare_run_tmp_dir` (`executor/mod.rs`) が行い、`remove_dir_all` の失敗を（`NotFound` を除き）エラーとして伝播したうえで、作成後に unix では `0o700` を設定します。旧実装の `let _ = remove_dir_all(...)` は削除失敗を握り潰して、消せなかったディレクトリをそのまま再利用していました。`temp_dir()` が共有の `/tmp` になる環境（Linux。macOS は `TMPDIR` がユーザーごと）では、他ユーザーが先に `/tmp/token-burn` を作っておくと sticky bit により削除が失敗する一方 `create_dir_all` は成功するため、他人の所有ディレクトリへワーカースクリプトやプロンプトを書き込んでしまいます。

## 開発文書

ビルドとテストの手順を変えたら[開発ガイド](docs/development.ja.md)も更新する。重要な設計判断は理由と見送った案を添えて `docs/adr/` に連番で記録し、`docs/adr/README.md` に番号、題名、状態、本文へのリンクを追加する。
