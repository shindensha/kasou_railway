# 02 システムアーキテクチャ設計書

| 文書ID | DES-02 | 関連要件 | GEN-001〜013, NFR-002/005/006/007/008, SEC-001〜004 |
|---|---|---|---|

---

## 1. 技術選定の結論

| 層 | 採用 | 代替案 | 判断理由 |
|---|---|---|---|
| アプリ殻 | **Tauri 2** | Electron | 配布サイズが小さく、Rustコアと直結できる。Windows 11はWebView2標準搭載 |
| UI | **React 18+ / TypeScript（strict）** | Svelte | 開発者・ライブラリが豊富、Claude Codeでの実装実績が多い |
| UI状態 | **Zustand**（UI一時状態のみ）＋ **TanStack Query**（Rustからの取得キャッシュ） | Redux | 正本はRust側に置くため、UI側は軽量でよい |
| 地図 | **MapLibre GL JS** | OpenLayers | WebGL描画、ラスタータイル・カスタムレイヤ、BSD-3-Clause |
| 配線図・エディタ | **Konva.js（react-konva）** | Pixi.js | ヒットテスト・ドラッグが組込み、2D図形編集に向く |
| グラフ（性能曲線・運転曲線・運行図表） | **D3.js（スケール・軸・ズーム）＋ Canvas 2D描画** | SVG全面描画 | 5,000本規模のスジをSVGで描くとDOMが重い。D3はスケール計算と操作に限定し、描画はCanvasで行う |
| コアエンジン | **Rust（Cargo workspace）** | TypeScriptのみ | 大規模シミュレーション・最適化の速度、決定論、型安全。UIを使わずCLIでテストできる |
| 保存 | **SQLite（rusqlite、bundled）** | sql.js | Rust側で一元管理、トランザクション・WAL・オンラインバックアップAPI |
| 最適化（LP/MILP） | **HiGHS（`highs` crate、静的リンク、MIT）** を標準 | OR-Tools CP-SAT | Rustから静的リンクでき、オフライン・単一exeで完結。§1.1参照 |
| 最適化（組合せ） | **自作ヒューリスティック**（局所修復・LNS・タブー探索） | ― | 局所的な交換・追越し修復は問題特化の方が速く説明しやすい |
| 乱数 | `rand_chacha::ChaCha8Rng`（シード固定） | ― | プラットフォーム非依存で再現可能 |
| テスト | cargo test / proptest / insta（スナップショット）/ criterion（ベンチ）/ Vitest / WebdriverIO + tauri-driver | Playwright | Tauriの公式E2E手段がWebDriverであるため |

### 1.1 OR-Tools の扱い（GEN-013）

- **ライセンス**：OR-Tools は Apache License 2.0 で提供されている。同梱時は LICENSE と NOTICE の同梱、改変時の明示が必要。
- **Windows実行環境**：公式のC++バイナリ配布はVisual Studio 2022のC++ツールセットを前提とし、Windows 10 64bitで検証されている。配布先のユーザーPCに必要なのはMSVCランタイム（VC++再頒布可能パッケージ）のみで、インストーラに含めるかアプリ側にDLLを同梱する。
- **Rustからの利用**：公式のRustバインディングはない。`cp_sat` crate など非公式バインディングは OR-Tools のインストールとC++コンパイラを前提としており、保守状況にばらつきがある。
- **推奨構成**：OR-Tools を使う場合は、CP-SATを呼ぶ小さなC++実行ファイル `ortools-sidecar.exe` を作り、Tauriの `externalBin`（サイドカー）として同梱する。モデルは protobuf（`CpModelProto`）で標準入力に渡し、結果を標準出力で受け取る。プロセス分離により、ソルバのクラッシュがアプリ全体を落とさない。
- **結論**：プロトタイプの既定ソルバは HiGHS（MIT、Rustに静的リンク）とし、`Solver` トレイトの裏で OR-Tools サイドカーを差し替え可能にする。T-012（技術スパイク）で両方式の速度・解の質・配布サイズを比較し、最終決定する（[17_open_issues.md](17_open_issues.md) OI-07）。
- **決定（2026-12-08、2026-12-23 実装）**：既定は OR-Tools CP-SAT のサイドカー、HiGHS は予備。公式の Windows 版は EPL-2.0 の部品を含むので、CP-SAT に要る部品だけをソースから作って静的に結ぶ（`tools/ortools-sidecar`、VC++ のランタイムも不要）。

| 観点 | HiGHS（静的リンク） | OR-Tools CP-SAT（サイドカー） |
|---|---|---|
| ライセンス | MIT | Apache-2.0（NOTICE同梱） |
| 配布 | アプリ本体に内包 | 別exe＋DLL（数十MB） |
| 得意 | 時刻を連続変数にしたMILP | 順序決定・離散選択が多いスケジューリング |
| ビルド | cmake + C++コンパイラ（CIで1回） | VS2022 + 公式バイナリ |
| オフライン | 可 | 可 |

---

## 2. 全体構成

```mermaid
flowchart TB
  subgraph WebView["WebView2（React / TypeScript）"]
    UI[画面コンポーネント]
    MAP[MapLibre 地図ビュー]
    KON[Konva 配線図エディタ]
    DIA[Canvas+D3 運行図表/グラフ]
    VM[ビューモデル・UI状態<br/>Zustand / TanStack Query]
    UI --- MAP & KON & DIA
    UI --> VM
  end
  subgraph Core["Tauri Core（Rust）"]
    API[app-api: Tauriコマンド/イベント/Channel]
    SVC[app-service: ユースケース・コマンド実行・Undo]
    subgraph Engine["エンジン crates（UI非依存）"]
      CORE[rail-core<br/>ドメインモデル]
      GEO[rail-geo<br/>線形・地形]
      TER[rail-terrain<br/>TerrainProvider]
      INT[rail-interlock<br/>閉塞・連動]
      RUN[rail-runcalc<br/>走行計算]
      TT[rail-timetable<br/>ダイヤ・競合]
      OPT[rail-opt<br/>最適化]
      ROS[rail-roster<br/>車両・乗務員運用]
      SIM[rail-sim<br/>指令シミュ]
      DEM[rail-demand<br/>需要]
    end
    STO[rail-store<br/>SQLite]
    NET[rail-net<br/>許可ホスト限定HTTP]
    API --> SVC --> Engine
    SVC --> STO
    TER --> NET
  end
  CLI[railsim-cli<br/>ヘッドレス実行] --> Engine
  CLI --> STO
  VM <-->|invoke / event / Channel| API
  NET -->|HTTPS| GSI[(国土地理院<br/>cyberjapandata.gsi.go.jp)]
  STO --> SAVE[(プロジェクト .krw<br/>SQLite)]
  STO --> CACHE[(タイルキャッシュ<br/>SQLite)]
```

### 2.1 処理の分担

| 処理 | 担当 | 理由 |
|---|---|---|
| 地図タイルの描画 | WebView（MapLibre） | GPU描画 |
| 地図タイルの取得 | **Rust（rail-net）** 経由のカスタムプロトコル `gsi://` | 通信先の一元管理、キャッシュ、規約遵守（MAP-004, SEC-003） |
| 線形計算・標高サンプリング | Rust | 精度と再現性 |
| 配線図の図形編集（ドラッグ等） | WebView（Konva） | 応答性。確定時にRustへコマンド送信 |
| 走行計算・閉塞占有・競合検出・最適化 | Rust（ワーカースレッド） | 計算量 |
| 運行図表の描画 | WebView（Canvas） | Rustから列車ごとの折れ線（Float32Array）をChannelで受け取る |
| 指令シミュレーション | Rust（専用スレッド） | 固定刻み・決定論 |
| 永続化 | Rust | トランザクション管理 |

**NFR-005（地図表示と計算処理の分離）**：エンジン crates は `tauri` や `web-sys` に依存してはならない（CIで `cargo tree` を検査）。

---

## 3. リポジトリ構成

```text
kasou_railway/
├─ docs/design/                 … 本設計書
├─ apps/desktop/                … Tauriアプリ
│  ├─ src/                      … React（TypeScript）
│  │  ├─ features/{map,track,station,signal,vehicle,timetable,roster,crew,dispatch,analysis,settings}/
│  │  ├─ shared/{ipc,ui,hooks,i18n,canvas}/
│  │  └─ main.tsx
│  └─ src-tauri/
│     ├─ src/{main.rs,commands/,events/,protocol/}
│     ├─ capabilities/default.json
│     └─ tauri.conf.json
├─ crates/
│  ├─ rail-core/  rail-geo/  rail-terrain/  rail-interlock/  rail-runcalc/
│  ├─ rail-timetable/  rail-opt/  rail-roster/  rail-sim/  rail-demand/
│  ├─ rail-store/  rail-net/  app-service/  railsim-cli/
│  └─ ortools-sidecar/          … （採用時のみ）C++
├─ fixtures/                    … テスト用プロジェクト（.krw）・期待値JSON
├─ bench/                       … ベンチマーク定義（S/M/L/XL）
├─ tools/                       … trace検査、フィクスチャ生成
└─ .github/{workflows,ISSUE_TEMPLATE,pull_request_template.md}
```

### 3.1 crate 依存関係（循環禁止）

```mermaid
flowchart LR
  core[rail-core] --> geo[rail-geo]
  core --> terrain[rail-terrain]
  geo --> terrain
  core --> interlock[rail-interlock]
  geo --> interlock
  core --> runcalc[rail-runcalc]
  geo --> runcalc
  runcalc --> timetable[rail-timetable]
  interlock --> timetable
  timetable --> opt[rail-opt]
  timetable --> roster[rail-roster]
  opt --> roster
  timetable --> sim[rail-sim]
  interlock --> sim
  opt --> sim
  roster --> sim
  demand[rail-demand] --> sim
  core --> store[rail-store]
  terrain --> net[rail-net]
  sim & roster & store & terrain --> svc[app-service]
  svc --> cli[railsim-cli]
  svc --> tauri[src-tauri]
```

（矢印は「左が右に使われる」＝右が左に依存）

---

## 4. 主要インターフェース

### 4.1 Rust トレイト（抜粋）

```rust
/// 地形データ取得の抽象（MAP-005）。海外対応時は実装を追加するだけにする。
pub trait TerrainProvider: Send + Sync {
    fn id(&self) -> &'static str;                       // "gsi-jp"
    fn coverage(&self) -> Coverage;                      // 対応範囲（日本の外接矩形＋判定関数）
    fn attribution(&self) -> Attribution;                // 出典表示文字列とリンク
    fn elevation_at(&self, p: LonLat) -> Result<Option<f64>, TerrainError>; // None=無効値（海・欠測）
    fn elevation_profile(&self, line: &[LonLat], step_m: f64)
        -> Result<Vec<ElevSample>, TerrainError>;
    fn raster_tile(&self, layer: LayerId, z: u8, x: u32, y: u32) -> Result<TileBytes, TerrainError>;
}

/// 最適化ソルバの抽象（GEN-012/013）
pub trait MilpSolver: Send + Sync {
    fn name(&self) -> &'static str;                      // "highs" | "ortools-cpsat"
    fn solve(&self, model: &MilpModel, limits: SolveLimits, cancel: &CancelToken)
        -> Result<SolveOutcome, SolverError>;            // Optimal/Feasible(gap)/Infeasible/TimeLimit
}

/// 編集・指令はすべてコマンド（Undo/Redo・リプレイの単位）
pub trait Command: Send + Sync {
    fn kind(&self) -> CommandKind;
    fn apply(&self, w: &mut World) -> Result<Applied, DomainError>;   // Applied に逆操作を含む
    fn serialize(&self) -> serde_json::Value;                         // 履歴保存用
}
```

### 4.2 IPC（Tauri）

| 種類 | 用途 | 形式 |
|---|---|---|
| `invoke("cmd_name", args)` | 単発の取得・編集コマンド | JSON（serde） |
| イベント `emit("domain://changed", {...})` | 変更通知（どのエンティティが変わったか） | JSON（差分ID列） |
| `Channel<T>` | 大量データ（スジ折れ線、シミュ状態フレーム） | バイナリ（`Vec<u8>`をArrayBufferとして受信。レイアウトは `shared/ipc/frames.ts` に定義） |
| カスタムプロトコル `gsi://{layer}/{z}/{x}/{y}` | MapLibreのタイル取得 | Rust側で取得・キャッシュしてPNGを返す |

コマンド命名：`<domain>_<verb>`（例：`track_add_segment`、`timetable_move_train`、`dispatch_hold_train`）。全コマンドは `Result<T, ApiError>` を返し、`ApiError` は `{code, message_ja, detail, entity_ids[]}` を持つ（NFR-006）。

### 4.3 シミュレーション状態フレーム（Channel、1フレーム）

```text
header : u32 magic 'KRSF', u32 version, i64 sim_time_ms, u32 n_trains, u32 n_signals_changed
train  : n_trains × { u32 train_id, u32 edge_id, f32 offset_m, f32 speed_mps, u8 state, u8 flags, u16 delay_s }
signal : n_signals_changed × { u32 signal_id, u8 aspect }
```

UIは60Hzで補間描画し、Rustは既定10Hzでフレームを送る（倍速時は間引き）。

---

## 5. 実行モデルと決定論（NFR-002, RUN-004）

### 5.1 スレッド

| スレッド | 内容 |
|---|---|
| Tauriメイン | IPC受付。重い処理は持たない |
| `svc-writer`（1本） | `World` への書き込みを直列化（コマンドキュー）。SQLite書込みも担当 |
| `calc-pool`（rayon、N=論理コア−1） | 走行計算・占有時間・競合検出など **純関数** の並列計算 |
| `sim`（1本） | 指令シミュレーションの固定刻みループ |
| `solver`（1本、キャンセル可） | 最適化 |
| `net`（tokio、少数） | タイル取得 |

### 5.2 決定論のルール（実装規約）

1. 時刻は **i64ミリ秒**。物理積分は f64 だが、刻み幅は固定（走行計算 Δs=1m または Δt=100ms、シミュ Δt=100ms）。
2. 並列計算は「各列車独立に計算 → **ID順に整列してから** 統合」する。並列の完了順に依存する処理を書かない。
3. `HashMap` の反復順に依存しない（出力前に整列するか `BTreeMap`/`IndexMap` を使う）。
4. 乱数はシナリオシードから `ChaCha8Rng` をサブシステムごとに派生（`seed ^ hash("events")` 等）。
5. 浮動小数の総和はKahan加算または固定順序。FMAの有無で結果が変わる箇所は避ける（`-C target-cpu=native` を使わない）。
6. ソルバの結果は時間制限に依存し得るため、**再現性が必要な場面（リプレイ・CI）では反復回数制限＋シード固定**で呼ぶ。プレイ中の時間制限付き結果は採用時点で「確定データ」としてログに残す。

検証：CIで同一シナリオを2回実行し、ログのSHA-256が一致すること（TC-NFR-002）。

---

## 6. ドメインモデル概要（rail-core）

詳細なテーブルは [10_database.md](10_database.md)。主要エンティティ：

```text
Project ─ Settings(リアリティ, 規格, 単位)
Topology: Node, TrackSegment(Alignment, VerticalProfile, Structures, Attributes), SwitchNode
Line(路線, キロ程)  Station(エリア, Platforms, SchematicLayout)  Depot(StablingTracks)
Signalling: TVD(軌道回路), Signal, BlockSection, Route, RouteConflict, BlockSystem
Vehicles: VehicleType(PerformanceCurves), UnitInstance(個体), Formation(編成テンプレ)
Timetable: DayType, Pattern, Train(列車), TrainStop(時刻), Margin, Coupling
Roster: VehicleDuty(運用), DutyItem ; CrewDuty(行路), CrewItem
Scenario: EventConfig, Objectives ; SimRun, EventLog, Snapshot
```

位置は **線形参照**（`EdgeRef{segment_id, offset_m, direction}`）で統一する。地理座標は表示・地形計算にのみ使う。

---

## 7. エラー処理方針（NFR-006）

| 層 | 方針 |
|---|---|
| エンジン | `thiserror` による型付きエラー。panicは不具合扱い（`#![deny(clippy::unwrap_used)]`、テストのみ許可） |
| app-service | エラーを `ApiError{code}` に変換。コード体系 `E-<領域>-<番号>`（例：`E-TRK-004 最小曲線半径違反`） |
| UI | 入力エラーは該当フィールド横に表示、操作エラーはトースト、致命的エラーは保存を試みたうえでダイアログ（ログフォルダを開くボタン付き） |
| panic | `std::panic::set_hook` でログ出力＋自動保存の緊急スナップショット（別ファイル）。外部送信はしない（NFR-012） |
| ネットワーク | タイル取得失敗は地図上に「未取得」ハッチ表示、指数バックオフ（最大3回）、オフラインモード表示 |

---

## 8. セキュリティ設計（SEC-001〜004, GEN-006〜008）

### 8.1 通信制限（三重化）

1. **Rust側許可リスト**：`rail-net` は `https://cyberjapandata.gsi.go.jp/` 以外への接続を拒否する（ホスト・スキーム・パス接頭辞 `/xyz/` を検査）。リダイレクトは許可ホスト内のみ追従。
2. **Tauri capability**：`tauri-plugin-http` は使わない（WebViewから任意URLへ出られる経路を作らない）。WebViewのfetchはカスタムプロトコル `gsi://` と IPC のみ。
3. **CSP**（`tauri.conf.json`）：

```text
default-src 'self'; img-src 'self' gsi: http://gsi.localhost data: blob:; connect-src 'self' ipc: http://ipc.localhost gsi: http://gsi.localhost;
script-src 'self'; style-src 'self' 'unsafe-inline'; worker-src 'self' blob:; object-src 'none'; frame-src 'none'
```

`http://gsi.localhost` は、Windows（WebView2）がカスタムプロトコル `gsi` を見せるときの形（Tauri の仕様。他の OS では `gsi://localhost`）。中身は同じ Rust 側の処理で、外部への接続ではない（2026-12-07 追記、T-103）。

`unsafe-inline` はMapLibre/Konvaのスタイル属性のため style のみ許可。`script-src` に `unsafe-eval` を入れない。

### 8.2 ファイル読み込み

- 読み込むのは **データのみ**（SQLite、JSON、CSV、PNG）。スクリプト・プラグイン・式評価機能は持たない（SEC-002）。
- 外部SQLite（共有パッケージ）は直接開かず、**一時領域にコピー → `PRAGMA integrity_check` → スキーマ版確認 → 許可テーブルのみ行単位で検証しつつ新規DBへ取り込み**（SQLのトリガ・ビュー・仮想テーブルは取り込まない）。
- JSONは `serde` で厳格に型付け（`deny_unknown_fields`、文字列長・配列長・数値範囲の上限）。
- 上限：取込ファイル 500MB、エンティティ数（列車20万、セグメント50万）、文字列 4KB。
- パス：ユーザーがダイアログで選んだパスのみ扱う。共有パッケージ内のパス参照は持たない（パストラバーサル防止）。

### 8.3 その他

- Tauri capability は最小権限（`fs` は `$APPDATA/kasou_railway` と ダイアログ選択パスのみ、`shell` 無効、サイドカーは固定引数のみ）。
- 自動更新機能はプロトタイプでは持たない（通信制限との整合。[17_open_issues.md](17_open_issues.md) OI-11）。

---

## 9. ログ

- 保存先：`%LOCALAPPDATA%\kasou_railway\logs\`、日次ローテーション、7日保持、最大100MB。
- 形式：JSON Lines（`tracing` + `tracing-appender`）。CI・ChatGPT検証時に解析可能。
- レベル：既定 INFO、設定で DEBUG。個人情報は含めない（ユーザー名を含むパスは `%USERPROFILE%` に置換）。

---

## 10. 受け入れ条件（本書）

| ID | 条件 | 確認方法 |
|---|---|---|
| AC-02-1 | エンジン crates が Tauri/UI に依存しない | CIで `cargo tree -p rail-sim` に `tauri` が含まれない |
| AC-02-2 | 許可外ホストへの通信が不可能 | 単体テスト＋E2E（fetch失敗）＋CSP違反ログ |
| AC-02-3 | 同一入力で同一出力 | 決定論テスト（ログハッシュ一致） |
| AC-02-4 | 致命的エラー時に保存とログが残る | panic注入テスト |
| AC-02-5 | ソルバ差替えが可能 | `MilpSolver` の2実装で同一テストが通る（OR-Tools採用時） |

## 参考（公式資料）

- OR-Tools Windows C++バイナリ導入：https://developers.google.com/optimization/install/cpp/binary_windows
- OR-Tools リポジトリ（Apache-2.0）：https://github.com/google/or-tools
- HiGHS（MIT）：https://highs.dev / https://github.com/ERGO-Code/HiGHS
- Rust `highs` crate：https://docs.rs/highs
- Tauri サイドカー：https://v2.tauri.app/develop/sidecar/
- Tauri Windowsインストーラ（WebView2導入方式）：https://v2.tauri.app/distribute/windows-installer/
- Tauri スコープ：https://v2.tauri.app/security/scope/
- MapLibre GL JS：https://maplibre.org/maplibre-gl-js/docs/
