---
name: aexcompat-harness-cli
description: aexcompat-harness の headless CLI (AEX の inspect、session render、画像比較) をエージェントや自動化シェルから実行するときの手順と落とし穴。コマンド書式の調べ方、worker の場所と鮮度、%TEMP% でのステージング失敗の切り分け、before/after の画素比較を扱う。aexcompat-harness.exe を --headless で実行する前、`trusted worker staging failed` や `"message":"redacted"` が出たとき、render の出力が既にあると言われたときに読む。
---

# aexcompat-harness headless CLI

AEXCompat の harness を GUI なしで、エージェントや CI から動かすための運用ノート。
Claude Code ではこのファイルが project skill として読まれる。Claude Code 以外の
エージェントは `AGENTS.md` からここを参照する。

ここに書くのは「CLI 自身が教えてくれないこと」だけにする。コマンドの引数は
実装から出力される contract を正本とし、ここに引数表は写さない。

## 1. ビルドと実行場所

- worker: `pwsh -File tools\build-native.ps1` で `target\minihost-build\aex_worker.exe` ができる。
- harness: `cargo build --release --manifest-path broker\Cargo.toml -p aexcompat-harness -p aexcompat-broker`
  で `broker\target\release\aexcompat-harness.exe` ができる。
- harness が使う worker は、**カレントディレクトリから親へ辿って最初に見つかった
  checkout** (`guest\Cargo.toml` と `broker\Cargo.toml` を両方持つディレクトリ) の
  `target\minihost-build\aex_worker.exe` である。そこで見つからなければ exe の
  場所から辿る。別 worktree の harness.exe を呼んでも、cwd がこの checkout なら
  この checkout の worker が使われる。リポジトリの外を cwd にして実行すると、
  exe 側の checkout に落ちる。cwd はリポジトリルートにしておくのが無難。

## 2. コマンド書式は contract を読む

```powershell
broker\target\release\aexcompat-harness.exe --headless --print-cli-contract
```

`commands[]` の各要素に `argv` (引数の並び)、`result` (stdout に出る JSON の種類)、
`note` (制約) がある。人間向けの短い一覧は `--headless --help`。

contract から読み取りにくい点:

- **`--headless` を常に先頭に付ける。** 付けずに引数を間違えると、エラーにならず
  GUI が開いて戻ってこない。付けていれば構造化エラーを stderr に出して exit 64 で終わる。
- 成功時は stdout に JSON、失敗時は stderr に診断を出して非 0 で終わる。stdout の
  JSON は 1 回の実行で 1 つ。
- `--render-experimental-session` は末尾の slot/value なしの 8 引数、
  `--render-experimental-session-param` は slot と value を足した 10 引数
  (どちらも先頭のコマンド名を除いた数)。
- **AEX のパスは絶対パスで渡す。** 相対パスだと
  `session open failed: in-place plugin path must be absolute` で失敗する。
- **output に既存のファイルを指定すると `output image already exists` で失敗する。**
  上書きはしない。毎回新しい名前を渡すか、事前に消す。
- output は PNG 1 枚。`argb16` / `argb32f` では、深度を保った生データの副ファイル
  (`<名前>.rgba16le` など) も同じ場所に書く。どちらのパスも stdout の JSON の
  `output_png` / `output_raw` に出る (`argb8` では `output_raw` は null)。
- 合否は stdout の JSON の `passed` を見る。プラグインが出力を書かなかった場合など、
  出力検証で落ちたときは非 0 で終わり、stdout は空になる。stderr には 1 行の
  説明文が出て、その中に `diagnostics={...}` と `report={...}` の JSON が
  埋め込まれる (stderr 全体は JSON ではない)。

## 3. worker の鮮度

`minihost\src` が `aex_worker.exe` より新しい場合、dispatch は**拒否されない**。
#729 以降、これは記録だけになっている。render の JSON の
`worker_diagnostics.worker_freshness_warning` に理由が入り、そのまま render は
続いて `passed: true` にもなりうる。理由は `source_newer_than_worker` のほか、
`worker_revision_mismatch` (worker のビルド元 commit が今の checkout と違う)、
`worker_provenance_unavailable` / `worker_provenance_indeterminate`、
`metadata_unavailable` がある。worker が最新ならこのキーは出ない。

この警告が出ている結果は、古い worker の挙動を測っている可能性がある。比較や
回帰の判断に使う前に `tools\build-native.ps1` で worker を作り直し、警告が消えた
状態で取り直す。worker を作り直した後は、broker 経由の dispatch に頼る前に
broker の統合テストを流す (`CLAUDE.md` の規則)。

## 4. ステージング失敗の切り分け

harness は worker を一時ディレクトリ (`std::env::temp_dir()`、Windows では
`TMP`、無ければ `TEMP`) の下にコピーしてから起動する。render も最初にパラメータを
調べるのでここを通る。ここが失敗したときの見え方はコマンドで違う。

| コマンド | stderr |
|---|---|
| `--inspect-experimental`、`--render-experimental-session` | `{"classification":"inspection_error","failure_stage":"parameter_inspection","message":"redacted"}` のみ。原因文に `:` が含まれるだけで全体が伏せられる (#1964)。`AEXCOMPAT_LOG=debug` でも原因は出ない |
| `--render-experimental-session-param` | `trusted worker staging failed: <原因>` の生メッセージ |

`redacted` しか出ないときは、同じ AEX で `--render-experimental-session-param` を
1 回実行して stderr を見る。slot と value は何でもよい。原因が出るのは slot の
検証より前で、ステージングが通った場合は `parameter slot N was not discovered`
などで止まるだけである。

原因文の例:

- `open content root: access denied (os error 5)`: 下記のサンドボックスを疑う
- `指定されたファイルが見つかりません。 (os error 2)` (英語環境では
  `The system cannot find the file specified.`): `TMP`/`TEMP` が存在しない
  ディレクトリを指している

`open content root` で os error 5 が出て、同じシェルから PowerShell や Python では
`%TEMP%` にディレクトリを作れる場合、実行ファイル単位で `%TEMP%` への書き込みを
制限するサンドボックス (自動化シェルの一部) が原因である可能性が高い (#1960)。
対処は一時ディレクトリを制限の外に向けること:

```powershell
$env:TMP = '<制限の外にある既存のディレクトリ>'
$env:TEMP = $env:TMP
```

- ディレクトリは**事前に作っておく**。存在しないと os error 2 で失敗する。
- この変数は同じシェルで動く他のツールの一時ディレクトリも変える。ステージング先
  だけを変える専用の設定は #1962 で検討中 (未実装)。

## 5. before/after の画素比較

変更の前後で同じ AEX・同じ入力・同じ時刻を render し、出力を比べる。

```powershell
broker\target\release\aexcompat-harness.exe --headless --compare-images <before.png> <after.png>
```

exit 0 は完全一致、2 は不一致。どちらも stdout に JSON が出て、`status`
(`pixel_exact` / `pixel_difference`)、`differing_pixels`、`max_channel_error`、
`mean_absolute_error` が入る。差の位置 (bbox) は出ないので、位置が要るときは
2 枚の PNG を自分で読んで比べる。寸法が違う 2 枚は `Image size mismatch` で
exit 1 になる (不一致の 2 とは区別される)。

before と after は別の出力名にする (§2 の上書き不可)。worker を作り直して比べる
場合は、§3 の警告が両方とも出ていないことを確認してから比べる。

## 6. 調査用の環境変数

| 変数 | 効果 |
|---|---|
| `AEXCOMPAT_LOG` (無ければ `RUST_LOG`) | broker/harness の tracing の詳細度。既定 `warn`。stderr に出る |
| `AEXCOMPAT_EXTENDED_DIAG` | 設定すると worker の stderr 末尾 (最大 64 KiB、ホストコールバックのトレースを含む) を診断の `stderr_tail` に入れる。セレクタ内で失敗したプラグインの調査向け。出力が大きくなる |
| `AEXCOMPAT_FRAME_DEADLINE_MS` | 対話 render の 1 フレームの締め切り (ミリ秒)。不正な値は exit 64 |

これらの出力には手元のパスが含まれうる。issue や PR に貼るときはパスを伏せる。
