# ライブモニター

実行中に token-burn が表示する内容です。各ワーカーのペインは Claude Code の stream-json 出力や Codex CLI の JSON イベントを読める行に整形して表示し、モニターのペインは実行全体の進捗を表示します。分割画面の構成は [usage.ja.md](usage.ja.md#分割画面での実行) で説明しています。

## モニターのペイン

モニターのペインは、実行全体の進捗に加えて、ai-usage の使用量、マシンの負荷、ディスクの空き容量を表示します。上から次の順に並びます。

- **見出し**: エージェント、モデル、effort、コマンド、リセット時刻、タスク数、ワーカー数、ログの場所
- **AI Usage**: ai-usage 連携時、`ai-usage --statusline --logos`（各アカウントの 5h / 週次の使用率バー）を 10 秒ごとに更新します。`ai-usage --json` でキャッシュを更新してから `--input` で描きます。この表示は ai-usage の共有キャッシュ（既定 120 秒）を通した値で、停止の判定（usage-gate）は実行中のアカウントを `--refresh` で取り直した値で行います。各コマンドの期限は 30 秒で、取得に失敗したら直前の表示を残します。取得を待つ間も、進捗と負荷の表示は止まりません
- **System**: 直近 5 分の CPU とメモリの使用率をグラフで、スワップとディスクを数値とバーで表示します（下記）
- **エラー**: 失敗したタスクの理由。ペインの高さが足りなければ `+N more errors` にまとめます。セッションを閉じた後も、同じ一覧を起動元の端末に表示し、全件をログのディレクトリの `errors.txt` に残します（[usage.ja.md](usage.ja.md#分割画面での実行)）
- **通知と進捗**: 一時停止・停止の通知と、デッドラインまでの残り時間・進捗バー・件数。進捗バーはペインの幅に合わせて縮み、件数と失敗の数は削りません。一時停止の通知には、その一時停止の記録にある条件を `Paused: request rejected (five_hour); five_hour at 42% — resuming at 13:10` のように出します（いつも閾値の超過に見える文言にはしない）。枠のリセットがデッドライン以降なら、再開時刻の代わりに `the window resets at 13:10, after the deadline` と表示します。ペインがとても低いときは、進捗の上の空行を最初に省き、エラーの行を残します

一時停止中は、ai-usage 連携があればモニターが約 30 秒ごとに実行中のアカウントの使用率を `--refresh` で取り直します。最初の確認は、止まった原因の観測から 35 秒が過ぎるまで待ちます（それより前に取った使用率は観測より前の値かもしれないため）。前の実行から持ち越した一時停止は、見つけたらすぐ確かめます。手動リセットなどで止まった原因の枠が戻ったと判定できたら、一時停止を解除し、回復を確認した旨を通知します。ワーカーは見積もった再開時刻を待たずに次のタスクへ進みます（判定の条件は [レート制限](rate-limits.ja.md#手動リセットでの早めの再開)）。ai-usage が `--refresh` に対応していない古い版のときは、この確認をやめて警告を出し、見積もった時刻まで待ちます。

`Model:` と `Effort:` は、起動直後にはコマンドの明示指定を表示し、実行中のセッション記録で確認した値へ更新します。Claude の effort は会話記録から、Codex のモデルと effort は rollout から読み取ります。実行中のタスクが出力したセッション ID と一致する記録だけを使います。ワーカーごとに値が異なる場合は併記し、未取得の値は `collecting...` と表示します。Claude Code がモデルを呼ばずに自分で書く応答（上限到達やログイン切れ。モデルは `<synthetic>` と記録される）では、モデルの表示を置き換えません。人向けの出力で動かす Codex（`codex_output = "human"`）はセッション ID を出さないので、明示指定の値だけを表示し、それ以外は `not reported` と表示します。ホームディレクトリの外に設定を置く場合は、エージェントの環境変数 `CLAUDE_CONFIG_DIR` または `CODEX_HOME` で場所を指定してください。

System 欄の表示例（70 桁）:

```text
 System · last 5m · 8 CPUs
  CPU   ▆▇██▇▅▇██▇▆▆▇██▇▅▆██▇▆▆   70%  load 70.9 62.7 73.3
  Mem   ▅▅▅▅▅▅▅▅▆▆▆▆▆▆▆▆▆▆▆▆▆▆▆   71%  17.0/24.0 GiB · pressure normal
  Swap  5.9/7.0 GiB · out 1.2 MiB/s · compressed 5.4 GiB
  Disk  Macintosh HD █████████████████████▒▒▒░  86%  70.8 GB available
```

| 行 | 内容 |
|---|---|
| `CPU` | マシン全体の使用率。数値は直近 5 秒の平均、`load` はロードアベレージ（1 分・5 分・15 分） |
| `Mem` | 使用済みメモリの割合。macOS はアクティビティモニタの「使用済みメモリ」、Linux は MemTotal − MemAvailable で、どちらもファイルキャッシュを含めない。macOS ではメモリの逼迫度（`pressure normal` / `WARNING` / `CRITICAL`）も出し、逼迫した区間はグラフが黄・赤になる |
| `Swap` | スワップの使用量と、直近のスワップアウトの速さ。macOS では圧縮メモリの量も出す |
| `Disk` | 使用中・パージ可能・空きのバーと、利用可能な容量（下記） |

Windows では Win32 API から CPU 使用率・物理メモリ・ディスク容量を取得します。ロードアベレージ、スワップ、圧縮メモリは取得不可です。OS から直接読むディスク容量は、runner の作業ディレクトリがあるドライブの値です。動作環境は [Windows での実行](windows.ja.md) を参照してください。

ディスクは、ai-usage 連携時は `ai-usage --disk --json` を 30 秒ごとに実行し、Finder と同じ基準の利用可能・空き・パージ可能な容量を出します。ai-usage の設定の `[tui].disk_mounts` に書いたボリュームも並びます。ai-usage 連携が無い場合と、ai-usage が `--disk` に対応していない古い版の場合は、起動ディスクの容量を OS から読みます（パージ可能な量は分からないので出しません）。取得に失敗したときは、直前の値に経過時間（`3m ago`）を添えます。

グラフの横軸は直近 5 分、縦軸は 0〜100% で固定です。ペインの幅が変わっても、グラフが表す時間は変わりません。記録を始めて 5 分経つまでは左側が空白になり、0%（最下段の `▁`）と区別できます。

Ctrl-C を 1 回押すと、新しいタスクの開始を止めて実行中のタスクを待ちます。停止した状態でもう一度押すと、待たずにセッションを閉じます。

起動時のキャッシュ取得も 30 秒で打ち切ります。子の終了だけでなく標準出力・標準エラーの EOF までを期限内に待ち、タイムアウト時は Unix の同じプロセスグループに属する孫プロセスも終了させます。取得失敗は警告し、モニターでの取得を続けます。

## セッションと結果

- **コマンドのキャンセル**: `command_lifecycle` の `state:"cancelled"` を `⚠ Command cancelled` と表示します。result の後に届く場合や、本文・思考の途中でも独立した行へ出します。開始・完了イベントは非表示とし、タスクの結果分類には引き続き最後の `result` を使います（末尾に続く、何もしなかった通知のターンの `result` は読み飛ばします）
- **ツールの出力に端末を操作させない**: ストリームが運ぶ内容（Bash の出力、MCP・WebFetch の結果、モデルの本文、Edit の差分、結果メタデータの識別子・状態遷移・コマンド名、stderr の行）のエスケープシーケンスと制御文字は、ペインに出す前に取り除きます。実ログでは `make help` の色が完了行にそのまま付いており、`clear` や TUI のコマンドの出力でペインとそのスクロールバックが消えたり、ペインのタイトルやクリップボード（OSC 52）を書き換えられたりし得ました
- **ログ・表示先の障害**: `format-stream` は生ログを 1 行ごとに書き出すので、Ctrl-C やセッションの終了で、走行中のタスクの jsonl の末尾が失われません。生ログを作成できない場合や、生ログ・表示先への書き込みに失敗した場合、標準エラーへ警告して入力を EOF まで読み続けます。書ける出力先への出力とレート制限の検査を続け、読み終えてからエラーを返します。停止シグナルも書けない場合は終了コード 11 を優先し、ワーカー全体を止めます
- **起動時エラーの本文**: `result` 本文がない失敗では、`errors[]` の空でない文字列を連結して表示します。再開先のセッションが見つからない場合などの原因を整形済みログで確認できます
- **セッションヘッダー**: `init` イベントからモデル・Claude Code バージョン・権限モードを 1 行で表示（Claude Code はターンごとに `init` を出し、実ログでは 1 プロセスで最大 8 回届く。セッション・モデル・バージョン・権限モードが同じ繰り返しは出さない）（`ℹ Session <model> (v<version>, <permissionMode>)`）。これらはストリーム中の他のイベントには現れず、`result.modelUsage` からは実際に課金されたモデルしか分からないため、CLI バージョンと `bypassPermissions` で実行したかどうかが失われていた
- **文脈圧縮**: `compact_boundary` イベントの圧縮前後のトークン数と所要時間を表示（例: `967,397 → 17,174 tokens, 97.1s`）。長時間のセッションで文脈が変わった時点を追える。累積削減トークン数を 1 回分の削減量としては表示しない。圧縮に失敗したときは `⚠ Context compaction failed: <理由>` を表示する。圧縮できないまま文脈が上限に達すると、実行はそこで進めなくなるため
- **モデル別使用量**: 結果サマリーにモデルごと（Opus、Haiku等）のトークン使用量・コスト・キャッシュ読み取り/書き込み・Web検索回数、そして各モデルのコンテキスト上限/最大出力上限（例: `ctx:1M` / `max_out:64K`）を表示。出力と費用がゼロでも、キャッシュの読み書きを含む入力があれば、入力の合計とモデル別の内訳を表示する。
- **サブエージェント込みの総消費量**: `result.usage` はメインループの消費しか含まないため、`modelUsage` の合計が上回るときだけ `📊 total in:<n> out:<n> (thinking:<n>, incl. subagents)` を併記。実ログでは cache_read が `2,110,689` → `220,321,325` と 100 倍以上乖離しており、見出しの `in/out` だけでは実際の消費量を桁違いに過小評価する。併記する思考トークンは `modelUsage[].thinkingTokens` の合計で、実ログではメインループ分 89,291 に対し 1,219,128（総出力の 66%）だった。落とすとサブエージェントへ消えたトークンの最大の内訳が見えなくなる。サブエージェントを 1 つも起動していなければ、差は文脈の圧縮など Claude Code 自身の呼び出しの分なので、`incl. internal calls` と書く。両者が一致するときは表示しない
- **複数の result イベント**: 1 ファイルに複数の `result` が入ることがある。`result.usage` はその結果のターン分、`modelUsage` はそれまでの累計なので、メインループ分を結果ごとに足してから比較する。後続の結果で、以前のメインループ分をサブエージェント分と誤表示しない。モデル別使用量は `model_usage_since_last_result` を結果ごとに足した「この実行」の分を表示する（このフィールドを持たない旧形式は `modelUsage`）。Claude Code は背景のタスクが走っている間 `result` を保留し、後でまとめて書く。このとき最初の 1 件がそれまでの全ターンのモデル別使用量を持ち、続く結果の `model_usage_since_last_result` は `{}` になるが、集計から漏れた消費は無い。前の結果の後にメインループの応答があったのにモデル別使用量が報告されなかったときだけ、`model usage not reported for 14 turns (cost and model totals undercount)` を添えて、値が実際より少ないことを示す
- **再開したセッションのフッター**: `total_cost_usd` / `modelUsage` / `duration_api_ms` はセッションの累計で、`--resume` で再開した実行では中断前のプロセスの消費まで含む。セッションの値がこの実行の集計を上回るときは、`💰 $6.6085 (session $40.2602)` のようにこの実行のコストを主に、累計を補足に出し、API 時間を `session-api:74m 38s` と書く。実ログでは、サブエージェントを使っていない 14 ターンの再開で、中断前の出力 448,091 トークンが `incl. subagents` の総計としてサブエージェントの消費に見えていた
- **思考進捗ドット**: Claude Code は利用者に見せない思考の本文を伏せるため `thinking_delta` の本文は空文字で届き、進捗は `estimated_tokens`（増分）にだけ入る。50 トークンごとにドットを 1 つ出す。本文のバイト長だけを見ていた頃は実データ 7,516 件すべてでドットが 0 個になり、中身のない `💭 ` 行だけが並んでいた
- **思考のナレーション**: 本文が届く思考（`thinking_display: "updates"` のナレーション。実データで思考ブロックの約 35%）は、本文そのものを `💭 リモート同期は完了済みで、次はライブラリを更新します。` のように 1 行で表示する（500 文字まで）。改行は空白に畳み、制御文字は出さない。サブエージェントのナレーションは `  💭 @<タスク名> <本文>`（200 文字まで）。本文をドットに数えていた頃は、ナレーションがログに 1 件も残っていなかった
- **思考トークンの内訳**: `output_tokens_details.thinking_tokens` を `📊 in:<n> out:<n> (thinking:<n>)` として表示。実ログでは出力トークンの 10〜52% を思考が占めるため、内訳が無いと何にトークンを使ったのか分からない
- **API応答時間**: 実行時間に加えてAPI応答時間・初回トークン到達時間（`ttft`）・初回ストリームトークン到達時間（`stream:`。キュー/リトライ待ちを除いた純粋なストリーム遅延）・リクエスト送信までの所要時間（`req:<n>ms`）を表示
- **fast mode 表示**: fast mode が有効な場合は状態を表示し、利用できない理由が返された場合は `fast_mode_disabled_reason` も表示
- **terminal_reason / permission_denials**: 異常終了時の `terminal_reason`（`completed` 以外）と権限拒否されたツール呼び出しの件数/ツール名を結果サマリーに表示
- **ツール呼び出しの集計**では、Claude Code の `result.tool_calls` から、拒否された件数と拒否されなかった件数を `tool calls refused:3 not-refused:776` のように表示します。`read_only`、`sent`、`may_change` を区分ごとに合算し、0 件の区分は省きます。拒否があれば警告色になります。`not-refused` には実行時に失敗した呼び出しも含み得ます。`permission_denials` は別に表示します。
- **結果メタデータ**: `usage.service_tier`、`usage.speed`、空でない推論リージョン、iteration 数、result origin 種別を表示
- **セッション失敗の原因**: `result.is_error` が true なら `error (HTTP 429): <本文>` を表示。実データでは 47 ドル・30 分を消費したセッションが `subtype:"success"` のまま支出上限エラーで終わっており、フッターに出ていたのは `terminal api_error` の 1 行だけで、読み落とすと正常完了に見えた
- **VCS 状態変更**: git hook による自動 commit / push（`vcs_state_changed`）を `⎇ VCS push (main)` のようにブランチ付きで表示。無人実行中にコミットや push が作られた事実はセッション後の変更追跡の起点で、`main` へ push したのか作業ブランチへ push したのかで影響範囲が全く違う。一方で 1 件数百 KB に達する `commands_changed`（スキル/コマンド一覧のスナップショット）は実行内容と無関係なため非表示

## ツール

- **Bash の警告**は、ツールが正常終了しても Claude Code が `hiddenRunFailure` を報告したときに表示します。たとえば `⚠ Bash [hidden-failure:tests]` はテストの失敗を示します。種別は `tests` と `other` だけを表示し、未知の種別は `[hidden-failure]` とします。ツール自体がエラーを返したときは `✗` とエラー要約を優先します。この警告でタスクの成否や再開の判定は変わりません。
- **ツールの補足情報**として、`Read` で大きな読み取りを明示的に許可した場合は `allow_large`、`SendMessage` の送信が待ち行列に入った場合は `queued-for-agent` を表示します。ツールの呼び出し ID に一致する拒否元があれば `refused-by:hook` のように完了行に添えます。
- **ツール詳細の強化**: Claude の stream-json に含まれる `Read` の offset/limit/view range、パースできないツール入力（モデルの不正 JSON 出力、またはレート制限・切断による途中切れ）の文字数表示（`unparsed:<n> chars`）、`Edit` の一括置換状態、`Bash` の timeout/background/sandbox 無効化状態、`BashOutput` の対象 background bash id（`bash:<id>`）と任意の filter、`Agent` / `Task` の識別子と説明およびバックグラウンド状態、`Grep`/`Glob` の output mode・type・ignore-case・only-matching・multiline・glob・head/context/offset 制限、`ScheduleWakeup` の待機時間/理由、`WebFetch` の URL とプロンプト要約、`WebSearch` のクエリと include/exclude ドメイン件数・既定以外の検索の種類（`mode:extended`）、`ToolSearch` のクエリと `max_results`、`Monitor` の説明/タイムアウト/condition/persistent 状態、`TaskStop` の task id（複数指定含む）と理由、`TaskList` 呼び出し、`TaskGet` の task id、`TaskOutput` の task id / `block` / `timeout`、`Workflow` の起動対象（インライン script の `meta.name` から抽出したワークフロー名とスクリプト文字数、または名前指定ワークフロー / スクリプトパス）、`TaskCreate` の `subject` / `description` / `activeForm`、`TaskUpdate` の `taskId` / `status` / `owner` / `subject` / `description`、`SendMessage` の要約、`SlashCommand` の実行コマンド文字列、既存ログなどに含まれる `AskUserQuestion` の質問/選択肢、Tavily search の期間フィルタ（`start=2026-08-01` / `end=...`）とドメイン絞り込み（1 件なら `site=ast-grep.github.io`、複数なら `site=2 domains`、除外は `-site=...`）、Tavily/Codex MCP の model/sandbox/approval 詳細、Context7 MCP ツールの library/query を表示
- **権限拒否の理由**: `system` / `permission_denied` のツール名、任意の Agent ID・判定種別・拒否理由を `⚠ Permission denied: Bash @agent-id (asyncAgent): ...` のように表示。理由は改行を除去して省略し、思考や本文の途中に届いても独立した行へ出す
- **モデルへ渡らない結果**: `tool_use_result.contentNotInModelContext` が boolean の `true` のとき、完了行へ `not-in-context` を付ける。成功したツールでもモデルがその結果を文脈に持たない状態を確認できる
- **ツールエラー要約**: `tool_result` の `is_error:true` を検出すると、エラー内容の先頭の有意な 1 行を 120 文字までに省略してモニターに併記（単一行/複数行の `<tool_use_error>` ラッパーは除去）。jsonl を開かずに失敗の原因が分かる
- **ツール結果メタデータ**: top-level `tool_use_result` に含まれる出力切り詰め、適用 limit、stale read ヒント、Edit/Write が書き込み前にユーザによる変更を検出した場合の `user-modified` マーカー、Edit が古い読み取り状態から自動回復した場合の `stale-recovered` マーカー、Claude Code がメモリ用ディレクトリへ印を付けた場合の `memdir-stamped` マーカー、失敗理由（`error:` / `message:`）、Bash 等の標準出力/標準エラー要約（`stdout:` / `stderr:`）、MCP/Codex の構造化応答要約（`structured:`）、文字列または text ブロック配列で返る MCP 成功結果の要約（`result:`）、Edit 結果のファイルパスと structured patch 規模（`file:<path>`、`patch:<hunks> ... +追加/-削除`、`replace_all`）、自動バックグラウンド化、待機時間の clamp、永続化出力サイズ、戻りコード解釈、Agent の duration/token/tool 数、`ListAgents` の一覧件数（`agents:<n>`）、サブエージェント種別（`agent:`）・解決モデル（`model:`）・サブエージェントの編集行数（`edits:+追加/-削除`）、非同期 Agent の識別子（`agent-id:`）と `SendMessage` で再開した Agent の識別子（`resumed-agent:`）、Grep/ToolSearch の結果件数と mode、WebSearch の結果件数/検索回数/所要時間、WebFetch の HTTP ステータスコードと応答サイズ（`http:200 OK`、`bytes:120.2KB`）、Read の部分読み取り行数（`lines:<n>/<total>`）またはオフセット付き範囲（`lines:<start>-<end>/<total>`）と token cap 切り詰め（`truncated:token-cap`）、git commit 操作（sha/kind/branch。例: `commit:abc1234 cherry-picked branch:main`）、タスク件数/task id/task type、TaskOutput の取得状態、読み取り可能な Agent 出力ファイル、Monitor の timeout/persistent 状態、TaskUpdate の状態遷移と status 以外の変更フィールド（`updated:<field1>,<field2>`）、async Agent 起動（`run_in_background=true` 時に `async`）、ScheduleWakeup の予定時刻、Skill のコマンド名と許可ツール件数（`allowed-tools:<n>`）、起動したワークフロー名（`workflow:<name>`）などの重要情報を表示
- **長時間ツールの進捗表示**: `tool_progress` の経過時間を表示し、長時間実行中にモニターが停止したように見える状態を防止。`⏱ Bash running (1m 30s) — Run the full test suite` のようにツールの説明も添えるので、並列に動くサブエージェントのどの処理かが分かる。サブエージェントが API のリトライ待ちのときは、`(45s, API retry 3/10: overloaded 529)` と書いて黄色で表示する
- **Bash 経由のファイル変更**: `sed -i` / `cargo fmt` / `depup` など Edit/Write を通らない書き換えは `filePath` も `structuredPatch` も出ず痕跡が残らない。`tool_use_result.bashEditDiff` から `bash-edits:<path> +追加/-削除`（複数なら件数）を表示する（実データでは Bash 結果 102 件が該当し、うち 36 件が実変更）。差分の詳細が省かれていても `changedFiles` に変更が載っていれば（`mv` でファイルを移した場合など）、`bash-edits:<path> (diff omitted)` と出します
- **実測したバックグラウンドメタデータ**: バックグラウンド移行時の待機期限を `wait-timeout:<期間>`、作業ディレクトリの注意を `cwd-hint:<要約>`、権限ルールによる未実行を `not-executed:permission-rule` として表示
- **モデルの拒否の可視化**: `model_refusal_fallback` の切り替え元・切り替え先モデルとカテゴリを表示し、イベント内の content / explanation は出力しない。別のモデルで再試行せずに終わった拒否は `⚠ Model refused without a fallback: <モデル> (category:<カテゴリ>)` と表示する
- **実 stream-json の境界形式**: assistant レベルのモデル切り替え（`from.model` → `to.model`）と、キャッシュミス理由・対象 input token 数を表示し、partial message の繰り返しは message id 単位で重複抑止。モデル関連フィールドで実測した壊れた末尾 SGR 断片（例: `claude-opus-5[1m]`）は、セッションヘッダー・fallback・Agent メタデータ・モデル別使用量の全経路で `claude-opus-5` へ正規化。タスクイベントと重複する高頻度の `background_tasks_changed` スナップショットは非表示にし、表示対象の system / rate-limit 通知が本文・思考 delta の途中へ到着しても、単語や思考行へ連結せず独立した行に表示（無視対象イベントでは改行を増やさない）。JSON として解釈できない行（`2>&1` で合流した stderr の `API Error: ...` など）も同じ扱いで、開いている思考・テキスト行を閉じてから独立行へ出す。Agent 起動時の任意 `model` / `isolation`、`isImage:true` の `image` マーカーを表示。`structuredPatch[].lines` は `+` / `-` で始まる全行を数え、内容自体が `++` / `--` で始まる追加・削除行も取りこぼさない。JSON として読めてもイベントでない行（数値・文字列・配列・`null`・`type` の無いオブジェクト）は、捨てずに JSON 以外の行と同じく素通しで出します
- **ストリーム欠落の補完**: API リトライ後、メインループの `assistant` が `message_start` や content block を伴わず届く場合がある。その本文・ツール呼び出し・Edit 差分を `assistant` から補い、通常のストリームがある場合はメッセージ ID で二重表示を防ぐ。`assistant` の API エラー本文も、ストリームの有無にかかわらず警告として表示する

## サブエージェント

状態更新には `Task failed (テスト実行): API error` のように対象の説明を添えます。同じセッションの開始・進捗イベントとタスク ID で照合します。開始・進捗を含まない抜粋ログでは `(task:<id>)` を表示し、ID も無ければ状態とエラーだけを表示します。

- **サブエージェント監視**: Claude Codeのチーム/エージェントタスクの開始・進捗・状態更新・完了をリアルタイム表示。`task_started` は具体的な `subagent_type` を優先し、失敗通知は要約を併記、`task_updated` の `killed` は失敗として強調表示
- **サブエージェント結果集計**: `result.subagent_stats` から起動・完了・失敗・強制終了・起動拒否の件数、バックグラウンド/入れ子起動数、最大深度を表示。トップレベルが成功でも配下のサブエージェントが失敗した場合は警告表示
- **サブエージェント停止の可視化**: `task_notification` の `status="stopped"`（`TaskStop` 等で停止された場合）もモニターに表示。`usage` が無い通知では duration/token を 0 として表示しない。`reason` が `unfinished_at_resume` / `worker_restart` ならそれも添える。再開したプロセスが、前のプロセスで終わりを記録できなかったタスクを閉じた印で、この実行の中で止めたものではない
- **サブエージェント失敗理由**: サブエージェントが失敗・強制終了したとき、その原因（API エラー等）を完了通知に併記
- **ツール完了行のサブエージェント帰属**: サブエージェント内で走ったツールの結果はメインループの出力と同じストリームへ混ざり、実ログでは完了行の 69%（2,309 / 3,350 件）がサブエージェント由来だった。ツール名の直後に ` @<タスク名>`（Agent 起動時の description）を添えるため、22 個が並列で動いていても `✓ Bash` の羅列から誰の作業かを追える
- **サブエージェント内部のツール使用とテキスト出力**: `stream_event` はメインループ専用（実データ 98,061 件すべてが `parent_tool_use_id: null`）で、サブエージェントが何のコマンドを打ったかは `assistant` イベントにしか現れない。これを拾わないとツール完了行の 44%（1,178 / 2,695 件）が `✓ Bash @<タスク名>` だけになる。`🔧 <ツール名> @<タスク名> <詳細>` としてメインループと同じ形で表示し、サブエージェントの最終レポート（実データ 179 ブロック / 363KB）も `💬 @<タスク名> <先頭 1 行>` に畳んで出す。サブエージェントの中で成功した Bash の結果には構造化された出力が付かないので、完了行に出力の先頭を `[result:<70 文字まで>]` として添える
- **入れ子起動の深さ**: サブエージェントがさらにサブエージェントを起動した場合、`task_started` の行に `depth:<n>` を添える。`result.subagent_stats.max_depth` は最終集計しか持たないため、これが無いと「どのタスクが深いのか」を追えない。入れ子は実行時間とトークン消費が指数的に膨らむ要因そのもの。`spawn_depth` を持たないサブエージェント発の background Bash（実データ 84 件）は `owned_by_subagent` から `nested` として印を付ける
- **進捗行の累積トークン**: `task_progress` に `tokens:<n>`（`usage.total_tokens`）を併記。実データ 1,254 件すべてに入り 10 万トークン級が常態で、`result.usage` はメインループ分しか持たないため、これが無いとどのサブエージェントが枠を食っているかを実行中に読み取れない
- **サブエージェント種別の内訳**: `result.subagent_stats.by_type` から `[Explore:5 general-purpose:4 codex:2]` を併記。`codex` が 2 体なのか `Explore` が 5 体なのかでコストの意味が全く違うため、件数だけの `spawned:12` では読み取れない

## 通知とリトライ

- **システム通知の可視化**: stop hook エラーなどの Claude Code システム通知に加え、`hook_progress` / `hook_response` に stderr や output が含まれる場合のフック診断も表示。成功したフックが `systemMessage` を持つ JSON を返したときは、その本文だけを `ℹ Hook <名前>: <本文>` として表示する
- **案内**: `system` / `informational` の本文を `ℹ Notice: <本文>` として表示する。警告は黄色にし、その後に実行が止まる案内は `⚠ Notice (execution stops): <本文>` とする
- **保存できなかったセッション**: ディスクの空きや割り当ての不足で Claude Code が会話の記録や設定を保存できなかったとき、`⚠ Session writes lost (ENOSPC): transcript, global_config — resuming this session may miss part of the conversation` を表示する。このとき終了コードは 0 のままなので、ほかの行からは分からない
- **プラグインの UI ログ**: プラグインが画面へ出すログ（`system` / `ui_log`。例: プラグインのフックが実行されなかった旨）を `ℹ <プラグイン名>: <本文>` として表示
- **フック差し戻しの可視化**: Stop フックが exit 2 / タイムアウトで終わると Claude Code はその内容を合成 user メッセージ（`isSynthetic`）としてモデルへ差し戻すが、これは `hook_response` にも `notification` にも現れない。第 1 行が `<Event> hook feedback:` のものを `⚠ Hook feedback (Stop): ⏱ Stop hook timed out after 120s: cargo` として表示する。無人実行では Stop フックが自動コミット / push を担うため、落とすと「仕事は終わったのにコミットされていない」理由をログから追えない。同じ合成メッセージでもスキル本文の注入（`Base directory for this skill: ...`）は SKILL.md 全文を含んで巨大なうえ `Skill` ツール行と重複するため非表示
- **APIリトライ表示**: 一時的な障害時のリトライ試行回数とエラー情報を表示。待っている間はほかに何も届かないので、何を待っているのかも添える。応答の無かった時間、上限に達した枠とリセット時刻（`waiting for the five_hour limit (resets 02:30)`）、次の試行までの時間（10 秒以上のとき）の 3 つ

## Codex CLI

token-burn は `codex exec` を `--json` 付きで起動し、そのイベントを `token-burn format-codex` で整形して表示します。生のイベントはログの隣に `<NNNN>_<name>.jsonl` として保存します。

- **累積 diff を出さない**: Codex の人間向けの出力は、ファイルを変更するたびにターン全体の diff を出し直す。9 時間のタスクでは 141MB のログのうち 126MB がこの diff で、1 回あたり 100〜500KB あった。ペインには diff の末尾しか映らず、動いていても止まって見えた。変更したファイルは 1 件 1 行（`📝 update src/engine.rs`）で表示する。変更の中身はリポジトリで `git diff` を見る
- **コマンド**: 開始時に `🔧 $ <コマンド>`、終了時に `✓ $ <コマンド> (12.3s) → <出力の最終行>` を表示する。失敗時は `✗ exit 2 $ <コマンド> (14.9s)` と出力の末尾 3 行。`/bin/zsh -lc '…'` の包みは表示でだけ省く
- **沈黙のハートビート**: Codex は文脈の圧縮中や高い effort での推論中に何も出力しない。9 時間のタスクでは 3〜6.5 分の沈黙が 10 回あった。イベントが 2 分届かないと `⏳ No codex events for 2m 00s [10:18:03]` を出し、以後 2 分ごとに繰り返す。実行中のコマンドがあればその名前も添える。この行は「イベントが届いていない」ことだけを伝え、原因は推測しない
- **その他のイベント**: エージェントの発言（`💬`）、ターンごとのトークン使用量（`📊 in:<n> (cached:<n>) out:<n>`）、ターンの失敗とエラー（`❌`）、MCP ツールの呼び出し、Web 検索（`🔎 search: <検索語> (20 listed)` / `🔎 open: <URL>` / `🔎 find: <パターン>`）、計画の進捗、サブエージェントの呼び出し
- **取りこぼさない記録**: 生のイベントは不正な UTF-8 を含めてバイト単位のまま保存する。ログやペインへ書けなくなっても入力は最後まで読み続けるため、パイプ切れで codex を巻き込んで止めることはない。書き込みに失敗したタスクは失敗として記録する

Codex 自身の人間向けの出力のままにしたい場合は、エージェントに `codex_output = "human"` を指定します（[エージェント](configuration.ja.md#エージェント)を参照）。

レート制限の警告と停止は [rate-limits.ja.md](rate-limits.ja.md) にまとめています。
