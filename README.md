# web-mcp-poc

ブラウザのページ操作を MCP ツールとして公開する最小構成。1サイト1ツールのPoC。

前提として押さえておくこと:

- **ブラウザはMCPサーバになれない。** ページにも拡張にも待ち受けソケットAPIが無い
- **ページ内で動けるのはJSだけ。** Rustのバイナリは置けない
- だから「ページは手順を実行するだけ」「プロトコルはローカルの2プロセスが喋る」

```mermaid
flowchart LR
  CC["MCPクライアント<br/>Claude Code / Cursor"] -->|stdio<br/>1行1JSON| BR["mcp-bridge"]
  BR <-->|名前付きパイプ<br/>NDJSON + token| H["nm-host<br/>Chromeの子プロセス"]
  H <-->|stdin/stdout<br/>4byte長 + JSON| SW["拡張SW<br/>background.js"]
  SW -->|executeScript(func)| P["ページ<br/>page-runner.js"]
  R["recipes/*.json"] -.-> BR
```

| 部品 | 実行場所 | 起動するのは | 責務 |
|---|---|---|---|
| `mcp-bridge` | ローカル | MCPクライアント | MCPプロトコル、レシピ読込 |
| `nm-host` | ローカル | Chrome / Edge | native messaging、パイプ、origin検証 |
| `extension/background.js` | ブラウザ(SW) | ブラウザ | タブ解決、注入、中継 |
| `extension/page-runner.js` | ページ(isolated world) | SW | DOM操作だけ |
| `recipes/*.json` | ディスク | — | 何をツールとして出すか |

## 3つの区間でフレーミングが違う

ここが一番バグる。**区間ごとに別物**なので、実装時は必ず分けて書く。

| 区間 | 形式 | 上限 |
|---|---|---|
| MCPクライアント ↔ bridge | stdio、**1行1JSON**（LF区切り） | 実質なし |
| bridge ↔ nm-host | 名前付きパイプ、**NDJSON** | 自前 |
| nm-host ↔ Chrome | stdin/stdout、**4byte長(LE) + UTF-8 JSON** | ホスト→Chrome **1MiB** / Chrome→ホスト 64MiB |
| SW ↔ ページ | `executeScript({func, args})` の構造化クローン | ブラウザ内 |

`1MiB` は**ホスト→Chrome方向だけ**。つまり**ツールの戻り値**が切られる。大きい結果を返すツールは必ず `limit` 付きで設計する。

## 設計判断と、実際に踏んだ罠

| 判断 | 理由 |
|---|---|
| パイプ名を `web-mcp-poc-<pid>` にする | 固定名だと **ChromeとEdgeの同時利用で2個目のホストが `access denied` で死ぬ**。実測済み |
| 受け渡しは `host.json`（pipe/token/pid） | ブリッジは起動時にこれを読む。ホストは終了時に自分の分だけ消す |
| パイプに token 認証 | 同一ユーザーの任意プロセスが叩けるのを防ぐ |
| origin を完全一致で検証 | `allowed_origins` と二重チェック。`--parent-window` 等の余分な引数は無視 |
| 拡張IDを `key` で固定 | しないとアンパックのたびにIDが変わり `allowed_origins` が壊れる |
| `extension_ids` を配列で持つ | dev ID と ストアID の両方を信頼するため（Dual-ID） |
| レシピは `deny_unknown_fields` | `timeout` と `timeoutMs` の取り違えを起動時に落とす |
| 式評価を実装しない | `${var}` の単純置換だけ。評価器は作らない |
| 状態は `%LOCALAPPDATA%\web-mcp-poc` | per-user。管理者権限不要、アンインストールはフォルダ削除1回 |
| 実行中exeは同ボリュームに退避してから削除 | Windowsは実行中イメージを別ドライブへ移動できない（`os error 17`）。`del` は相対名+`current_dir`で（二重引用符をcmdが壊す） |

**拡張のJSを変えたときの注意**: Chromeは `version` が変わらないとサービスワーカーのスクリプトを使い回す。`↻` リロードでは直らないケースを2回確認済み。**`version` を上げて、削除→読み込み直し**が確実。

## ファイル構成

```
web-mcp-poc/
├── Cargo.toml                  # workspace
├── package.json                # vitest / bun scripts
├── vitest.config.ts            # environment: happy-dom
├── crates/
│   ├── recipe/                 # レシピ検証 + MCPツール記述子生成
│   ├── nm-host/                # framing / 設定 / インストーラ
│   └── mcp-bridge/             # MCP dispatch + パイプ中継
├── extension/
│   ├── manifest.json           # MV3, nativeMessaging, key(固定ID)
│   ├── background.js           # SW: 再接続・タブ解決・注入
│   ├── page-runner.js          # ページ内オペレータ（import禁止）
│   └── shared.js               # matchUrl（SWとテスト共用）
├── recipes/localhost.json      # ダミーサイトの search ツール
├── site/server.ts              # ダミーショップ (Bun.serve)
├── scripts/smoke-e2e.mjs       # Chrome抜きのE2E
└── tests/                      # page-runner / shared
```

## クイックスタート

要件: Chrome または Edge 116+ / Rust 1.75+ / Bun 1.1+

```bash
cargo build --release
bun install
bun run site                 # http://127.0.0.1:8787/
```

1. 拡張を読み込む: `chrome://extensions`（または `edge://extensions`）→ デベロッパーモード → **パッケージ化されていない拡張機能を読み込む** → `extension/`
2. 表示されたIDを控える（このリポジトリ同梱の `key` なら `didffpegonkjgigpelhdicnngoopnljk`）
3. インストール:

```bash
./target/release/nm-host install --extension-id <EXTENSION_ID> --recipes recipes
```

```
installed: C:\Users\<you>\AppData\Local\web-mcp-poc
host:      ...\nm-host.exe
bridge:    ...\mcp-bridge.exe
trusted:   <EXTENSION_ID>
extension: D:\...\web-mcp-poc\extension
next:
  1. chrome://extensions -> Load unpacked
  2. { "mcpServers": { "web-mcp-poc": { "command": "...\\mcp-bridge.exe" } } }
```

4. ブラウザを再起動（または拡張を読み込み直す）
5. MCPクライアントに設定を追加:

```json
{ "mcpServers": { "web-mcp-poc": {
  "command": "C:\\Users\\<you>\\AppData\\Local\\web-mcp-poc\\mcp-bridge.exe" } } }
```

6. 動作確認:

```bash
echo '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search","arguments":{"q":"ap"}}}' \
  | "$LOCALAPPDATA/web-mcp-poc/mcp-bridge.exe"
```

| q | 期待値 |
|---|---|
| `ap` | `{"items":["apple","apricot"],"status":"2 result(s)","total":2,"truncated":false}` |
| `banana` | `{"items":["banana"],"status":"1 result(s)",...}` |
| `zzz` | `{"items":[],"status":"0 result(s)",...}` ← 0件でもエラーにしない |

### アンインストール

```bash
./target/release/nm-host uninstall
```

レジストリ2つ（Chrome/Edge）を消し、ホストを止め、インストール先を削除する。実行中のexeは同ボリュームに退避してから消える。

### インストールせずに開発する

```bash
./target/release/nm-host register --extension-id <ID> --recipes recipes [--offline]
```

`target/release` のバイナリをそのまま登録する。`--offline` はレジストリを触らない（CI・スモーク用）。

## CLI

| コマンド | 動き |
|---|---|
| `nm-host`（引数なし） | native messaging ホストとして動く。Chromeが起動する。手で叩かない |
| `nm-host install --extension-id <ID>... [--recipes <DIR>]` | コピー + マニフェスト + レジストリ（Chrome/Edge） |
| `nm-host uninstall` | 逆操作 |
| `nm-host register --extension-id <ID>... [--recipes <DIR>] [--offline]` | その場登録（開発用） |
| `mcp-bridge` | MCPサーバ（stdio） |
| `mcp-bridge --check` | レシピを読んで検証だけして終了（`config.json` が必要） |

`--extension-id` は繰り返し可、カンマ区切りも可。IDは `a-p` 32文字のみ。

## レシピ仕様

```json
{
  "schemaVersion": 1,
  "match": "http://127.0.0.1:8787/*",
  "tools": [{
    "name": "search",
    "description": "Search the dummy shop and return matching item names.",
    "input": {
      "q": { "type": "string", "required": true, "description": "Substring, e.g. \"ap\"." }
    },
    "steps": [
      { "op": "fill", "sel": "#q", "value": "${q}" },
      { "op": "click", "sel": "#search" },
      { "op": "waitFor", "sel": "#status", "text": "result(s)", "timeoutMs": 5000 },
      { "op": "extract", "sel": "#status", "as": "status" },
      { "op": "extractAll", "sel": "#list .item", "limit": 20, "as": "items" }
    ],
    "result": {
      "items": "${items.items}",
      "total": "${items.total}",
      "truncated": "${items.truncated}",
      "status": "${status}"
    }
  }]
}
```

- `input` は機械的に MCP の `inputSchema` になる（`required` を拾って `"required": [...]`）
- `match` はタブ選択用のURLグロブ（`*` のみワイルドカード、末尾 `/*` はオリジン直下にも一致）
- `result` を省略すると、その時点の変数すべてを返す
- 検証は起動時（`load_dir`）。`schemaVersion` 不一致 / ツール名重複 / 未知フィールド / `${var}` の未定義参照 / `limit: 0` はエラー

### op一覧

| op | フィールド | 動作 |
|---|---|---|
| `fill` | `sel`, `value` | `value` を設定し `input` + `change` を発火（React対策） |
| `click` | `sel` | `element.click()` |
| `waitFor` | `sel`, `text?`, `timeoutMs?`, `pollMs?` | 要素の出現待ち。`text` 指定時は `textContent` に含まれるまで待つ |
| `extract` | `sel`, `attr?`, `as` | `attr` 無しは trim した `textContent` |
| `extractAll` | `sel`, `attr?`, `limit`, `as` | `{ items, total, truncated }` を束縛 |
| `selectOption` | `sel`, `value` | 設定 + `input`/`change` |
| `key` | `sel`, `keys` | 各キーで keydown/keyup |
| `assertText` | `sel`, `contains` | 不一致でステップ失敗 |
| `sleep` | `ms` | |
| `fetchJson` | `url`, `as?` | ページ文脈の `fetch`（`credentials: "include"`） |
| `go` | `url` | 最後に遷移。`{navigated}` を返して以降のステップは実行しない |

### テンプレート

`${name}` / `${name.path}` / `${name[0].x}` のみ。

- 文字列全体が1個のプレースホルダなら**型を保つ**（配列・真偽値・数値がそのまま入る）
- 文字列中に埋め込むと `String()` される
- 未定義は「全体なら `undefined`」「埋め込みなら空文字」

## 実装ガイド（この順で作ると再現できる）

### 1. `crates/recipe` — レシピ → MCPツール

```rust
pub const SCHEMA_VERSION: u32 = 1;

pub fn parse(text: &str) -> Result<Recipe, String>;
impl Recipe {
    pub fn mcp_tools(&self) -> Vec<Value>;   // {name, description, inputSchema}
    pub fn errors(&self) -> Vec<String>;     // 構造 + 変数 + 重複
}
pub fn load_dir(dir: &Path) -> Result<Vec<Recipe>, String>;  // ファイル間の重複名も検出
pub fn template_vars(text: &str) -> Vec<String>;             // ${a.b[0]} → "a"
```

`Tool.steps` は **`Vec<Value>` のまま保持**する。検証は `serde_json::from_value::<Step>` で行い、ページへは生JSONを流す。型に落として再シリアライズすると、キー名がズレる事故が起きる。

### 2. `crates/nm-host` — framing

```rust
pub const MAX_FROM_CHROME: usize = 64 * 1024 * 1024;
pub const MAX_TO_CHROME: usize = 1024 * 1024;

pub fn read_frame<R: Read>(r: &mut R) -> io::Result<Option<Vec<u8>>>;  // EOF は Ok(None)
pub fn write_frame<W: Write>(w: &mut W, body: &[u8]) -> io::Result<()>; // 1MiB超は Err
```

ヘッダは `u32::to_le_bytes`。途中で切れたヘッダ/ボディは `UnexpectedEof`。

設定とパス:

```rust
pub struct Config { host_name, extension_ids: Vec<String>, recipes_dir, pipe_name }
pub fn state_dir() -> PathBuf;        // %LOCALAPPDATA%\web-mcp-poc / ~/.web-mcp-poc
pub fn pipe_name_for(base: &str, pid: u32) -> String;  // "base-1234"
pub struct Rendezvous { pipe, token, pid }             // host.json
```

### 3. `crates/nm-host` — ホスト本体

`nm-host`（引数なし）で:

1. `Config::load()`
2. 引数から `chrome-extension://...` を探して `check_origin(origin, &extension_ids)`
3. `pipe_name_for(pipe_name, pid)` でパイプ名を決め、`Rendezvous` を `host.json` に保存
4. 別スレッドでパイプをバインドし、受け付けたクライアントを token で認証
5. メインスレッドは `read_frame(stdin)` → NDJSON でパイプへ。パイプからの NDJSON は `write_frame(stdout)` へ
6. 終了時に `rendezvous.clear_if_ours()`

**必ず stderr にだけログを出す**。stdoutはプロトコル専用で、`console.log` 相当を混ぜると即死する。

### 4. `crates/mcp-bridge` — MCP dispatch

```rust
pub fn handle(
    request: &Value,
    recipes: &[Recipe],
    call_page: &mut dyn FnMut(&Value) -> Result<Value, String>,
) -> Option<Value>;  // id が無ければ None（通知）
```

| method | 返すもの |
|---|---|
| `initialize` | `protocolVersion`（クライアントの値をエコー）/ `capabilities.tools.listChanged=false` / `serverInfo.name="web-mcp-poc"` |
| `ping` | `{}` |
| `tools/list` | 全レシピの `mcp_tools()` |
| `tools/call` | `{content:[{type:"text",text:<JSON文字列>}], isError}` |
| その他 | `error.code = -32601` |

**ツール実行の失敗はJSON-RPCエラーにしない**。`isError: true` の正常応答として返す:

- ステップ失敗 → `step 2 (waitFor) failed: timeout waiting for #list .item`
- 未知ツール → `unknown tool: nope`
- 転送失敗 → `native host not connected (...)`

`call_page` に渡すペイロード:

```json
{ "tool": { "match": "...", "steps": [...], "result": {...} }, "args": { "q": "ap" } }
```

ブリッジ側の接続:

1. `Rendezvous::load()` → `host.json` が無ければ「ホスト未起動」エラー
2. パイプへ接続、最初の1行で `{"type":"auth","token":...}`
3. `{"type":"call","id":..,"tool":..,"args":..}` を送り、同じ `id` の応答が来るまで読む（他idは読み捨て）

### 5. `extension/background.js` — 中継

```js
port = chrome.runtime.connectNative("com.webmcp.poc");
```

- `connectNative` 中はSWが生き続ける（Chrome 105+）
- `onDisconnect` で 1秒後に再接続。`onStartup` / `onInstalled` / 1分alarm でも `connect()`
- 受信: `{type:"call", id, tool, args}`
- タブ解決: `chrome.tabs.query({})` から `matchUrl(match, tab.url)` で探す。無ければ `match` から `*` 以降を落としたURLで `tabs.create` し、`status === "complete"` まで待つ
- 注入: `chrome.scripting.executeScript({ target:{tabId}, func: runInPage, args:[{steps, args, result}] })`
- 返信: `{type:"result", id, result}` / `{type:"error", id, error}`

### 6. `extension/page-runner.js` — ページ側

**import禁止。モジュールスコープ参照も禁止。** `chrome.scripting.executeScript({func})` は関数を `toString()` してページで実行するため、外側の変数は見えない。

返り値の契約:

```js
{ ok: true,  result: <result テンプレート or 変数全部> }
{ ok: false, step: 2, op: "waitFor", message: "timeout waiting for #list .item" }
```

失敗してもthrowせず、この形で返す（ステップ番号が無いとセレクタのデバッグが地獄）。

### 7. ダミーサイト

`Bun.serve` で `index.html` を返すだけ。検索ボタンは**300ms遅延**で `.item` を描画し、`#status` を `"N result(s)"` にする。これで `waitFor` が実働する。

## 検証

```bash
cargo test          # 41 tests
bun run test        # 17 tests
bun run smoke       # Chrome不要のE2E
bun run check       # 上記3つを順に
```

| ファイル | 何を守るか |
|---|---|
| `crates/recipe/tests/recipe_test.rs` | パース、`inputSchema` 生成、変数の未定義参照、重複名、未知フィールド |
| `crates/nm-host/tests/framing_test.rs` | ラウンドトリップ、連続フレーム、切り詰め、1MiB境界、origin |
| `crates/nm-host/tests/install_test.rs` | ID検証、複数ID、レジストリキー、マニフェスト生成、状態ディレクトリ、パイプ名の一意性、`host.json` |
| `crates/mcp-bridge/tests/mcp_test.rs` | initialize、通知、tools/list、未知メソッド、ツールエラーの扱い |
| `tests/page-runner.test.ts` | op実行、`waitFor` のtext待ち、失敗ステップ番号、テンプレートの型保持 |
| `tests/shared.test.ts` | URLグロブ（メタ文字エスケープ、オリジン直下、大文字小文字） |

`scripts/smoke-e2e.mjs` は**Chromeの代役**を務める。実 `nm-host` を起動し、4byte framed で要求を読み、`mcp-bridge` を stdio で駆動して往復を確認。ホストを落として「未接続がツールエラーになる」ことも検証する。`LOCALAPPDATA` を一時ディレクトリに向けるので本番設定は汚さない。

実ブラウザでの確認（拡張を読み込んだ後）:

```bash
echo '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search","arguments":{"q":"ap"}}}' \
  | "$LOCALAPPDATA/web-mcp-poc/mcp-bridge.exe"
```

## 統合する場合

自分のシステムに組み込むときに触る場所。

### 差し替える定数

| 場所 | 値 | 変えたときの影響 |
|---|---|---|
| `nm_host::HOST_NAME` | `com.webmcp.poc` | レジストリキー名とマニフェストの `name`。**再登録が必要** |
| `nm_host::PIPE_NAME` | `web-mcp-poc` | パイプ名のベース。`-<pid>` は自動で付く |
| `state_dir()` | `%LOCALAPPDATA%\web-mcp-poc` / `~/.web-mcp-poc` | exe・設定・`host.json` の置き場 |
| `Config.extension_ids` | 1件 | 本番ID + ストアIDを配列で |
| `extension/manifest.json` の `key` | 生成済み公開鍵 | 消すとIDがパス依存になる。ストア版からは必ず外す |
| `recipes/` | `localhost.json` | サイトごとに1ファイル |

`HOST_NAME` を変えると旧キーが `HKCU\...\NativeMessagingHosts\<旧名>` に残る。`uninstall` は現行の名前しか消さないので手で消す。

### exeをspawnせず自分のプロセスに同居させる

`mcp_bridge::handle()` はトランスポートを知らない純粋関数なので、stdioループを自前で書けばデーモンに組み込める。

```rust
let recipes = recipe::load_dir(&config.recipes_dir)?;
let stdin = io::stdin();

for line in stdin.lock().lines() {
    let request: Value = serde_json::from_str(&line?)?;
    let mut call_page = |payload: &Value| my_transport.call(payload);
    if let Some(response) = mcp_bridge::handle(&request, &recipes, &mut call_page) {
        println!("{}", serde_json::to_string(&response)?);
    }
}
```

`call_page` の中身（パイプ接続・token・再試行）は `crates/mcp-bridge/src/main.rs` の `PipeClient` をそのまま流用できる。

### CIで回す

`bun run smoke` は Chrome を使わない（偽Chromeとして 4byte framed を喋る）ので、そのままCIに置ける。Windowsランナーなら実物と同じパス解決で、`--offline` によりレジストリも触らない。

```yaml
- run: cargo test
- run: bun install && bun run test
- run: cargo build --release && node scripts/smoke-e2e.mjs
```

### レシピの破損検知

セレクタはサイトの変更で必ず壊れる。レシピの `steps` を Playwright 用ランナーに食わせれば、拡張なしでCIで検知できる。opの集合を小さく保ってあるのはこのため。

```js
for (const step of recipe.steps) {
  switch (step.op) {
    case "fill":   await page.fill(step.sel, render(step.value, vars)); break;
    case "click":  await page.click(step.sel); break;
    case "waitFor": await page.waitForSelector(step.sel, { timeout: step.timeoutMs }); break;
    // 残りは page-runner.js と同じ意味論で写す
  }
}
```

### セキュリティ

- **ページ内容はプロンプトインジェクションの入力**。ツール結果に混ぜるなら「信頼できないデータ」として扱い、書き込み系ツールは既定で無効にする
- パイプのtokenファイルは Windows だと既定ACLで同一ユーザーの任意プロセスが読める。配布物では `icacls` で絞るか DPAPI で包む
- `allowed_origins` はワイルドカード不可。拡張IDを完全一致で
- レシピはコード相当。ネットワークから取らない

### 配布物にする場合

| やつ | 内容 |
|---|---|
| コード署名 | 未署名のexe/インストーラは SmartScreen で止まる。OV/EV証明書で `signtool` |
| インストーラ | `nm-host install` が実処理なので、Inno Setup から叩くだけ（per-user、`PrivilegesRequired=lowest`） |
| 拡張 | Windowsはストア外CRXの導入が原則不可。ストア / `ExtensionInstallForcelist` / Load unpacked の3択 |
| CRT | `+crt-static` でビルドすると VC++ ランタイム不要の単体exeになる |

## トラブルシューティング

Chromeのネイティブログ:

```powershell
chrome.exe --enable-logging --log-level=1 --user-data-dir="%TEMP%\nm-debug"
Get-Content -Wait "$env:LOCALAPPDATA\Google\Chrome\User Data\chrome_debug.log" |
  Select-String "native_messag|launch_context"
```

| 症状 | 原因 / 対処 |
|---|---|
| `Specified native messaging host not found` | レジストリ未登録、またはマニフェストパス違い。ブラウザ再起動 |
| `Access to the specified native messaging host is forbidden` | `allowed_origins` と拡張IDの不一致 |
| `native host not connected` | ブラウザ未起動 / 拡張が無効 / SWがまだ起きてない |
| `no native host is running` | `host.json` が無い＝ホストが一度も起動していない。拡張を読み込み直す |
| `unexpected caller origin` | `extension_ids` に無いID。`install` し直す |
| ツール結果が古い | SWが古いモジュールを保持。`version` を上げて**削除→再読み込み**（`↻`では効かないことがある） |
| `os error 17`（uninstall時） | 実行中exeを別ボリュームへ移動しようとした。同一ボリューム退避に修正済み |
| `step N (waitFor) failed` | セレクタが変わった。レシピを見直す |
| 0件検索で `waitFor` がタイムアウト | 件数ではなく状態テキストを待つ（`#status` + `text`） |

## 配布（ストアに出す場合）

ストアは**独自IDを割り当てて `manifest.json` の `key` を無視**する。そのため:

1. `Config.extension_ids` に dev ID と ストアID の両方を入れる（`--extension-id` を2回）
2. ストア用zipからは `key` を**外す**（残すと `The value of the 'key' field ... does not match` で弾かれる）
3. ページ内容を読むので**プライバシーポリシーURL**が必要
4. ストアが配るのは拡張だけ。`nm-host` は別途インストーラで配る

WindowsのChromeは**ストア外のCRXを原則インストールできない**（企業ポリシー `ExtensionInstallForcelist` 経由のみ）。選択肢は「ストア」「ポリシー配布」「Load unpacked + インストーラ案内」の3つ。

## 制約

- `nm-host` → Chrome は **1MiB上限**。大きい結果は `limit` で切って `truncated` を返す
- 1ホスト = 1ブリッジ接続（同時に繋ぎたいならホスト名を分けて2つ登録する）
- iframe と shadow DOM は未対応（セレクタエンジンの拡張が要る）
- `go` の後はナビゲーションで実行文脈が消えるため、以降のステップは走らない
- レシピは**信頼済みローカル設定**。パイプはtoken認証し、起動できるのは登録済み拡張IDだけだが、レシピ自体はページのできることを何でもできる。ネットワークから読むな

## License

MIT — see [LICENSE](LICENSE).
