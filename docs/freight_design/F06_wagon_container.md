# F06 貨車・コンテナ・機関車・編成 設計書

| 文書ID | FDS-06 | 関連要件 | FWAG-001〜012, FIND-004 |
|---|---|---|---|

---

## 1. 形式と個体

CR-01 により、編成は「車両個体の順序付きリスト」。貨車・コンテナ・機関車はすべて個体として追跡する（FWAG-005, FWAG-006）。

```rust
pub struct WagonType {               // 貨車形式（ゲーム内の架空形式名。実在形式名に似せた分類名は可）
    pub id, name: String, class: WagonClass,          // 下表
    pub length_m: f32, tare_t: f32, max_load_t: f32, volume_m3: Option<f32>,
    pub axle_count: u8, max_speed_kmh: u16, brake_ratio: f32,
    pub loading_gauge: GaugeProfileId,                // 車両限界（FWAG-011）
    pub products: Vec<ProductId>,                     // 積める品目（FWAG-007）
    pub container_slots: Option<ContainerDeck>,       // コンテナ車のみ
    pub hazmat_ok: bool, kickable: bool,              // 危険物可否、突放可否
    pub conversion_factor: (f32 /*空*/, f32 /*積*/),   // 換算両数（FWAG-009）
}
pub struct Wagon { pub id, type_id, number: String /*「タキ1001」風の番号*/, home: StationId,
                   pub location: VehicleLocation, pub load: Option<CargoLoad>, pub odometer_km: f64,
                   pub status: Empty | Loading | Loaded | Unloading | Maintenance | Reserved(LotId) }
pub enum VehicleLocation { InConsist{consist, position}, OnTrack{track, offset_m}, AtSpot{spot} }
```

### 1.1 貨車の分類（既定）

| 区分 | 用途 | 品目 |
|---|---|---|
| タンク車 | 液体 | 原油・石油製品・化学品（液体） |
| ホッパ車 | ばら積み（下から抜く） | 石灰石・セメント・穀物・石炭 |
| 無蓋車 | ばら積み・重量物 | 石炭・スクラップ・チップ |
| 有蓋車 | 袋物・パレット | 紙・化学品（固体） |
| 長物車 | 長尺・重量物 | 鋼材 |
| コンテナ車 | コンテナ | コンテナ品目 |
| 大物車 | 特大貨物 | 変圧器・大型機械（FWAG-008、F09） |

実在の形式記号（タキ・ホキ・コキ・チキ・シキ等）は分類名として一般的に使われているため、UIの分類表示に使ってよい。個々の形式名・番号はゲーム内で架空のものを付ける（[F15](F15_risk_legal.md) §3）。

---

## 2. コンテナ（FWAG-002, FWAG-006）

```rust
pub struct ContainerType { id, name, size: Ft12 | Ft20 | Ft31 | Ft40 | Custom(f32),
                           kind: Dry | Reefer | Ventilated | Tank | Bulk | Special,
                           tare_t: f32, max_load_t: f32, volume_m3: f32, products: Vec<ProductId>, owner: Railway | Private }
pub struct Container { id, type_id, number, location: ContainerLocation, load: Option<CargoLoad>, status }
pub enum ContainerLocation { OnWagon{wagon, slot}, AtStock{platform, slot}, OnTruck{truck}, AtSite{site} }
```

**コンテナ車への積付け**：コンテナ車は「デッキ長」と「積載荷重」を持ち、積付けは次を満たすこと。

```text
Σ コンテナの長さ（＋間隔） ≤ デッキ長
Σ (コンテナ自重＋積荷) ≤ 貨車の最大積載
台車ごとの荷重のかたより ≤ 上限（大型1個を片側に寄せない：簡易に「中央寄せ」規則）
例：デッキ20m級のコンテナ車 → 12ft×5個 または 31ft×2個 または 20ft×3個（設定どおり）
```

---

## 3. 機関車（FWAG-012）

```rust
pub struct LocoType { id, name, power: Electric{systems: Vec<PowerSystem>} | Diesel | Hybrid,
                      mass_t, length_m, max_speed_kmh, tractive_curve: Vec<(f32 kmh, f32 kN)>,
                      brake_ratio, tonnage_table: Vec<(GradePermille, Tonnes)> /*牽引定数*/ , can_shunt: bool }
```

- 交直両用・交流専用・直流専用・ディーゼル。電化方式の境界（創造鉄路 TRK-020/024）では、対応しない機関車は進めない → **機関車付替え**の作業（F07 §5）を挟む必要がある。
- 入換用（小型ディーゼル）と本線用を区別（`can_shunt`）。本線用でも入換は可能（設定）。

---

## 4. 編成の検査（FWAG-009〜011）

列車・入換の編成が作られる・変わるたびに検査する。違反はエラー（発車不可）か警告。

### 4.1 牽引定数（FWAG-009、追加提案）

```text
最急勾配 g_max（列車の経路上、列車長で平均化した勾配の最大値）
被牽引重量 W = Σ 貨車（自重＋積荷）
W ≤ 牽引定数(機関車, g_max)            … 機関車の牽引定数表を線形補間
重連（機関車2両以上）は表の和 × 重連係数（既定 0.95）
走行計算（CR-04）でも上り勾配での立ち往生を検査し、両方で判定
```

### 4.2 換算両数・有効長

```text
換算両数 = Σ 各車の換算値（空車・積車で異なる）    … 列車の長さ・重さの目安
編成長 ≤ 経路上の停車・待避する着発線の有効長（創造鉄路 STN-003）
```

### 4.3 連結順序の規則（FWAG-004, FWAG-010）

| 規則 | 内容（既定。設定で変更可） |
|---|---|
| 危険物の隔離 | 引火性液体のタンク車は機関車の直後に連結しない（間に1両以上）。異なる危険物区分の組合せに隔離両数を設定 |
| 特大貨物 | 大物車の前後に控車（緩衝用の貨車）を連結 |
| 重量配分 | 重い貨車を列車の後部に集中させない（後部の積車重量比が上限以下） |
| ブレーキ | 編成全体のブレーキ率が下限以上（ブレーキの効かない回送貨車の両数制限） |
| 解結の利便 | 途中駅で切り離す貨車群は、切り離しやすい位置（後部）にまとめる（違反は警告：入換時間が増える） |

### 4.4 限界・軸重（FWAG-011、追加提案）

- 線路区間の建築限界プロファイル（標準／狭小トンネル／架線高さ）と、車両限界（積荷を含む）を比較。特大貨物は積荷の外形で照査。
- 線路の許容軸重 ≥ 車両の軸重（積荷込み）。
- 経路探索で違反区間を通らない経路を選ぶ（特大貨物ミッション、F09）。

---

## 5. 混結（FWAG-003）

コンテナ車と他の貨車を同じ列車に連結できる。ただし：

- 列車の最高速度 = 編成内の最低の最高速度（例：高速コンテナ車110km/h＋タンク車95km/h → 95km/h）。
- E&S駅でのコンテナ荷役中は、同じ列車の車扱貨車の入換（切り離し）はできない（同じ線路を占有）。順序は入換計画で調整。

---

## 6. 編成エディタ（FUI-003 の仕様、詳細は F10）

- 列車を横一列の貨車アイコンで表示（機関車を左）。ドラッグで並べ替え、右クリックで切り離し位置を指定。
- 各貨車に積荷・行先（着駅）・危険物記号を表示。行先ごとに色分けし、**同じ行先が連続しているか**が一目で分かる。
- 検査結果（牽引定数・危険物・有効長）を上部にバッジ表示、違反箇所を赤枠。

## 7. 受け入れ条件

| ID | 条件 |
|---|---|
| AC-F06-1 | 全品目に適合する貨車またはコンテナが1つ以上ある |
| AC-F06-2 | コンテナ積付けの長さ・重量・かたよりの違反がエラーになる |
| AC-F06-3 | 牽引定数超過・有効長超過・危険物の隔離違反がエラーになる |
| AC-F06-4 | 非電化区間に電気機関車の列車が経路を作れない |
| AC-F06-5 | 限界・軸重違反の区間を経路探索が避ける |
| AC-F06-6 | 貨車・コンテナの位置が常にちょうど1か所に定まる（不変条件） |
