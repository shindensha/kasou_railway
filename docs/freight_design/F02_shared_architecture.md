# F02 共通化アーキテクチャ設計書

| 文書ID | FDS-02 | 関連要件 | FGEN-009, FSH-001〜005 |
|---|---|---|---|

---

## 1. 方針

- **1つのリポジトリ（モノレポ）に2つの製品**（創造鉄路と創造貨物鉄路）。共通化は開発上のコードだけで、ゲーム内の連携（世界・セーブ・車両の共有）は行わない（FOI-10）。線路・地形・信号連動・走行計算・ダイヤ・最適化・指令・保存の中核は共有 crate、画面の基本部品は共有パッケージとして使う。
- 共有部は「旅客専用」「貨物専用」の知識を持たない。製品固有の概念は製品側 crate が**拡張**として足す。
- 共有部を変えるPRは、**両製品のテストを通さないとマージできない**（FSH-005）。
- 創造鉄路の設計に必要な変更は「変更要求（CR）」として本書 §4 に列挙し、創造鉄路側の設計書にも反映する（FSH-004）。

## 2. リポジトリ構成（創造鉄路 02章 §3 を拡張）

```text
<repo>/
├─ docs/design/            … 創造鉄路の設計書
├─ docs/freight_design/    … 本設計書
├─ apps/
│  ├─ sozo-tetsuro/        … 創造鉄路（Tauri）
│  └─ freight/             … 貨物（Tauri）
├─ packages/               … 共有UI（TypeScript）
│  ├─ ui-core/             … レイアウト骨格、パネル、トースト、ショートカット
│  ├─ map-view/            … MapLibre 地図・出典表示・線路オーバーレイ
│  ├─ schematic-editor/    … Konva 配線図エディタ（駅・操車場）
│  ├─ diagram-canvas/      … 運行図表・時間×線路図の描画基盤
│  └─ charts/              … 性能曲線・運転曲線など
├─ crates/
│  ├─ shared/              … 共有コア（旧 crates/ 直下を移動）
│  │  ├─ rail-core  rail-geo  rail-terrain  rail-interlock  rail-runcalc
│  │  ├─ rail-timetable  rail-opt  rail-roster  rail-sim  rail-store  rail-net
│  ├─ passenger/           … 創造鉄路固有（app-service-passenger ほか）
│  └─ freight/             … 貨物固有（§3）
├─ tools/
│  ├─ freight-data/        … 工場データ構築パイプライン（Python、オフライン専用、配布物に含めない）
│  └─ trace/ benchgen/ …
└─ .github/workflows/      … ci-shared.yml / ci-passenger.yml / ci-freight.yml
```

## 3. 貨物固有の crate

| crate | 内容 | 依存する共有crate |
|---|---|---|
| `freight-world` | 産業ノード、品目、レシピ、生産エンジン、倉庫・消費地 | rail-core |
| `freight-underlay` | 同梱の下絵DBの読込（表示範囲の照会）、採用時の形のコピー | rail-core, rail-store |
| `freight-stock` | 貨車・コンテナ・機関車の形式と個体、積付け規則、編成検査（牽引定数・危険物・限界） | rail-core, rail-runcalc |
| `freight-yard` | 操車場・引き込み線・コンテナホームの能力、荷役、入換作業、仕訳計画 | rail-interlock, rail-timetable, rail-opt |
| `freight-logistics` | 輸送需要、貨物ロット、経路探索、列車割当、輸送枠、空車回送、モーダル選択、トラック集配 | freight-world, freight-stock, rail-timetable, rail-opt |
| `freight-sim` | 長期シミュレーション（ミクロ/メソ切替）、産業ティック、貨物イベント、評価指標 | rail-sim, 上記すべて |
| `app-service-freight` | Tauriコマンド・ユースケース | 上記すべて |

依存は一方向（共有 → 製品）。共有 crate が `freight-*` に依存したら CI で失敗させる（`cargo tree` 検査）。

```mermaid
flowchart LR
  subgraph shared[共有コア]
    core[rail-core] --> runcalc[rail-runcalc] & interlock[rail-interlock]
    runcalc & interlock --> tt[rail-timetable] --> opt[rail-opt] --> sim[rail-sim]
    core --> store[rail-store]
  end
  subgraph fr[貨物固有]
    world[freight-world] --> logi[freight-logistics]
    stock[freight-stock] --> yard[freight-yard] --> logi
    refd[freight-underlay] --> world
    logi --> fsim[freight-sim]
  end
  core --> world & stock & refd
  runcalc --> stock
  interlock & tt & opt --> yard
  tt & opt --> logi
  sim --> fsim
  store --> refd
```

## 4. 創造鉄路の設計への変更要求（CR）

両製品に有益な形で共有コアを一般化する。各CRは創造鉄路の要件を損なわないこと（創造鉄路の既存テストが全て通ること）を受け入れ条件とする。

| CR | 対象（創造鉄路設計書） | 変更内容 | 創造鉄路への利点 | 貨物タスク |
|---|---|---|---|---|
| CR-01 | 05 §1.2、07、10 §4.5 | **編成を「車両個体の順序付きリスト」に一般化**。`Consist { vehicles: Vec<VehicleSlot{ instance_id, orientation, position }> }`。形式・両数だけの指定（旅客の列車計画）は「必要条件」として残し、運用で個体を割り当てる | 増解結・編成の向きの扱いが正確になる | FT-002 |
| CR-02 | 04 §2、10 §4.3 | 駅種別に `Yard`（操車場）、`Siding`（引き込み線・専用線）、`ContainerTerminal` を追加。線路用途タグに `arrival_departure`, `classification`, `departure`, `headshunt`, `loading`, `container_platform`, `runaround`, `hump` を追加 | 車両基地の引上線・機回し線の表現が増える | FT-003 |
| CR-03 | 06 §1、08 §5 | **入換作業（ShuntJob）を列車と並ぶ第一級の計画要素**にする。ダイヤ（時刻）・連動（入換進路）・シミュ（実行）・指令（変更）が同じオブジェクトを扱う | 出入庫・留置線の入換を明示的に計画できる | FT-004 |
| CR-04 | 05 §1〜4 | **機関車牽引**：引張力は機関車、質量・抵抗は機関車＋被牽引車の合計、ブレーキ力は各車のブレーキ率の合計で計算。牽引定数（勾配ごとの最大牽引重量）の照査 | 客車列車・甲種輸送の表現 | FT-005 |
| CR-05 | 02 §2 | `app-service` を共通部と製品部に分割。UI部品をパッケージ化 | 保守性 | FT-007 |
| CR-06 | 08 §2 | **長期連続シミュ**（日付の繰越し、日をまたぐ運用・在庫）と**メソモード** | 数日分の検証（創造鉄路 SIM-002）が速くなる | FT-701 |
| CR-07 | 08 §7 | イベント種別を登録式（`EventRegistry`）にし、製品が独自イベントを追加可能に | ― | FT-702 |
| CR-08 | 10 §1 | 読取専用の同梱DB（下絵データ）を `ATTACH` で開く仕組み | 将来の同梱データにも使える | FT-104 |
| CR-09 | 10 §2〜5 | セーブを「共通スキーマ＋製品拡張スキーマ」に分割。`application_id` を製品別（創造鉄路 'KRW1'、貨物 'KRF1'）、移行チェーンも共通と製品で別管理 | 将来の拡張が安全 | FT-006 |
| CR-10 | 05、07 | **機回し**（機関車を列車の反対端へ移す）と**推進運転**（入換時の後押し、速度制限付き）の走行計算・連動対応 | 頭端駅での機関車列車の表現 | FT-009 |
| CR-11 | 03 §9、05 §1 | 線路に**建築限界・許容軸重**、車両に**車両限界・軸重**の属性を追加し、経路探索で照査 | 甲種輸送・特殊車両 | FT-009 |
| CR-12 | 08 §3 | 安全カーネルの不変条件 INV-6（同一TVDの2車両）を、入換の**連結作業・突放**に対応させる（後続速度・相対速度の上限を入換モードで定義） | 連結の安全性の明確化 | FT-501 |

## 5. 共有しないもの

| 項目 | 理由 |
|---|---|
| 旅客の停車時間・乗降モデル | 貨物は荷役時間モデル（F05）を使う |
| 旅客の運用自動生成（最小編成数） | 貨物は貨車の需給・空車回送（F08 §5）。機関車運用は共通の運用エンジンを流用 |
| 乗務員運用 | 本作では機関士・入換作業員を抽象化（台数制約のみ）。必要なら共通のものを後で導入（[F17](F17_open_issues.md) FOI-08） |
| 製品別の画面・メニュー | UI部品は共有、画面構成は製品ごと |

## 6. 版とリリース

- 共有 crate は製品と同じリポジトリでバージョンを揃える（個別公開しない）。
- 製品のリリースは別タグ（`passenger-v0.x`, `freight-v0.x`）。共有部の破壊的変更は両製品を同時に更新する。
- セーブ形式：共通スキーマ版と製品スキーマ版の2つの番号を持つ（[F11](F11_database.md) §2）。

## 7. 受け入れ条件

| ID | 条件 |
|---|---|
| AC-F02-1 | 共有 crate が `freight-*`・`passenger` に依存しない（CI検査） |
| AC-F02-2 | CR-01〜12 実装後も創造鉄路の全テストが通る |
| AC-F02-3 | 両製品のセーブファイルを相互に誤って開けない |
| AC-F02-4 | 共有部の変更PRで両製品のCIが走る |
