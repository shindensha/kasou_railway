# 04 駅配線・信号システム設計書

| 文書ID | DES-04 | 関連要件 | STN-001〜018, SIG-001〜008, NFR-001 |
|---|---|---|---|

---

## 1. 基本方針

1. **1つの線路グラフ、2つのビュー**：地図上の線路（地理ビュー）と駅配線図（模式ビュー）は同じトポロジ（[03_map_track.md](03_map_track.md) §3.1）を編集する。配線図は模式座標（`schematic_x, schematic_y`）を別に持つだけで、独自の線路を持たない（STN-016）。
2. **安全は連動で保証**：列車同士が衝突しないことは、ダイヤやAIの出来ではなく、**軌道回路（TVD）・閉塞・進路鎖錠**で保証する（NFR-001, DSP-021）。
3. **自動生成→手動調整**：信号・閉塞・進路は自動生成し、プレイヤーは個別に上書き・固定できる。上流（配線）変更時は固定されていない部分だけ再生成する。

---

## 2. 駅配線エディタ（STN-001〜006, STN-017, STN-018）

### 2.1 駅エリア

- 駅は地図上の多角形 `StationArea` と、その内側にあるノード・セグメントの集合で定義する。
- エリア境界と本線が交わる点に**境界ノード**を自動作成する（エリア外との接続点）。
- 種別：`Passenger`（旅客駅）、`Freight`（貨物駅）、`SignalBox`（信号場：旅客扱いなし、STN-018）、`Junction`（分岐点）、`Depot`（車両基地）。

### 2.2 配線図キャンバス（Konva）

| 操作 | 内容 |
|---|---|
| 線路を引く | グリッド（既定 横20px＝論理長）にスナップする折れ線。確定時に実長を入力（既定は地理長から推定） |
| 分岐器を置く | 線路上をクリック → 片開き左/右、両開き、シングルスリップ、ダブルスリップ、ダイヤモンドクロッシング、シーサス |
| ホームを置く | 線路に沿ってドラッグ（片面・島式）。有効長（m）を数値入力 |
| 番線番号 | 線路をクリックして番号・名称（「1番線」「中線」）を設定 |
| 線路種別 | 本線/副本線/側線/留置線/引上線/着発線 |
| 用途タグ | 通過線、待避線、折返し線、入出庫線 |
| 車止め | 線路端に配置 |
| テンプレート | 相対式2線、島式1面2線、2面3線、2面4線（待避型・緩急接続型）、3面6線、頭端式、Y形分岐、単線行違い（1線スルー/2線分岐） |

**地図との対応**：配線図の線路は、駅エリア内の地理位置に自動配置される（本線に平行、線間距離 4.0m）。地理ビューで手動調整も可能。

### 2.3 データ

```rust
pub struct Station { id, name, kind, area: Polygon, km_post: f64, line_ids: Vec<LineId>,
                     platforms: Vec<Platform>, track_roles: Vec<TrackRole>, schematic: SchematicLayout,
                     min_dwell_s: u32, default_turnback_s: u32, interlocking_id: Option<InterlockingId> }
pub struct Platform { id, name: String, faces: Vec<PlatformFace> }       // 島式は2面
pub struct PlatformFace { track: TrackSpan, side: Left|Right, effective_len_m: f64, number: String }
pub struct TrackSpan { seg: SegmentId, from_m: f64, to_m: f64 }
pub struct TrackRole { span: TrackSpan, class: Main|SubMain|Siding|Stabling|Headshunt, tags: BitSet<Through|Refuge|Turnback|DepotAccess> }
pub struct Switch { node: NodeId, kind, number: u8 /*番数*/, hand: Left|Right|Symmetric,
                    lead_len_m: f64, speed_diverge_kmh: u16, speed_straight_kmh: Option<u16>,
                    throw_time_s: f32 /*転換時間 既定6s*/, normal_leg: Leg }
```

### 2.4 有効長（STN-003）

- `effective_len_m` = 出発信号機（または車止め・停止位置目標）から、後方の警標（他線路との支障限界）までの長さ。配線図に両端の位置を表示し、ドラッグで調整。
- 列車の停車設定時に `編成長 + 停止余裕（既定 5m） ≤ 有効長` を検証。違反はエラー（STN-003, ROS-010）。

---

## 3. 配線能力の自動判定（STN-007, STN-008）

駅ごとに、次の能力を自動計算して配線図上にバッジ表示する。上流変更時は再計算。

| 能力 | 定義 |
|---|---|
| `CanCross(dir_a, dir_b, len)` | 単線の上り列車と下り列車が、長さ `len` 以下なら駅構内で互いに待ち合わせて行き違えるか |
| `CanOvertake(dir, len_wait, len_pass)` | 同方向の待避列車（長さ `len_wait`）が停車中に、通過列車（`len_pass`）が別線を通過できるか |
| `SimultaneousEntry(dir_a, dir_b)` | 上下列車が同時進入できるか（安全側線・過走余裕の有無） |
| `CanTurnBack(dir, len)` | 折返し可能か |

### 3.1 判定アルゴリズム（交換可否）

```text
fn can_cross(st, len_up, len_down) -> CrossCapability
  // 単線区間側の境界ノード（上り側 Bu、下り側 Bd）を得る
  P_down = 境界Bu から入って 停止可能な番線(有効長 ≥ len_down) までの進路集合
  P_up   = 境界Bd から入って 停止可能な番線(有効長 ≥ len_up)  までの進路集合
  for p in P_down, q in P_up:
      if track(p) == track(q): continue                 // 同じ番線では行き違えない
      // 待ち合わせ後、それぞれが反対側の境界へ出られるか
      if exists exit route from track(p) to Bd and from track(q) to Bu
         and 停車中の相手列車の占有TVDと交差しない:
           record (p, q, simultaneous = !conflict(p, q) && overlap_ok(p) && overlap_ok(q))
  return { possible: any, pairs, simultaneous_entry: any(pair.simultaneous) }
```

- 「同時進入可」は、両方の進路が互いに競合せず、かつ各進路の**過走余裕（オーバーラップ）**が相手の進路と重ならない場合。重なる場合は「片方停車後に他方進入」になり、占有時間（[06](06_timetable_optimization.md) §3）に反映される。
- **1線スルー**（片方の番線が直線）では通過列車側の速度制限が緩いことを判定結果に含める（`through_track` = 分岐器の定位直線のみを通る番線）。

### 3.2 判定アルゴリズム（追越し可否）

```text
fn can_overtake(st, dir, len_wait, len_pass)
  for 待避番線 w in 停止可能番線(dir, 有効長 ≥ len_wait):
     for 通過経路 r in 入口境界(dir) → 出口境界(dir) の進路:
        if r が w の TVD を通らず、w への進入進路・w からの出発進路と
           「待避列車の停車中」に競合しない:
             record (w, r, r通過速度上限)
  return 最良（通過側の制限速度が最も高い）組
```

---

## 4. 信号・閉塞の構成要素

### 4.1 軌道回路（TVD：Train Vacancy Detection section）

- 線路を区切る**列車検知区間**。どの線路位置も必ずちょうど1つのTVDに属する（T-207で検証）。
- 分岐器を含むTVDは分岐器全体（警標まで）を含む。
- 占有状態：`Clear` / `Occupied(train_ids)` / `Failed`（故障時は安全側＝占有扱い、EVT-003）。

### 4.2 信号機

```rust
pub struct Signal { id, at: EdgeRef /*設置位置と向き*/, kind: Home|Starting|Block|Distant|Repeater|Shunt|Permissive,
                    aspects: AspectSet, sight_distance_m: f32, auto_generated: bool, pinned: bool }
```

| 種別 | 用途 |
|---|---|
| 場内（Home） | 駅への進入 |
| 出発（Starting） | 駅からの出発 |
| 閉塞（Block） | 駅間の閉塞境界（自動閉塞） |
| 遠方・中継 | 見通し補助（エキスパートのみ） |
| 入換（Shunt） | 基地・構内の入換、低速（既定 25km/h） |

### 4.3 現示と速度（SIG-006）

既定の5現示（設定で3/4/5/6現示を切替）：

| 現示 | 記号 | 次の信号まで | 既定許容速度 |
|---|---|---|---|
| 停止 | R | 進入不可 | 0 |
| 警戒 | YY | 次の停止信号まで短距離 | 25 km/h |
| 注意 | Y | 次が停止 | 45 km/h |
| 減速 | YG | 次が注意 | 75 km/h |
| 進行 | G | 制限なし | 線路制限 |

**分岐側の進路**では、進路上の分岐器制限速度を上限として現示を決める（例：12番分岐の副本線へ進入→ 45km/h 以下なので Y）。

### 4.4 閉塞区間（Block Section）

- 信号機と次の信号機（同方向）の間。1つ以上のTVDで構成。
- **自動閉塞**：閉塞区間内のTVDがすべて `Clear` かつ次の信号の状態に応じて現示が自動で決まる。

---

## 5. 信号・閉塞区間の自動生成（SIG-001, SIG-002）

### 5.1 駅構内

1. 番線の両端（停止位置目標の先、過走余裕を確保）に出発信号機。
2. 駅エリア境界の外側（入口側）に場内信号機。場内信号の位置は、最も外側の分岐器の先端から過走余裕＋ `制動距離の余裕` の手前。
3. 分岐器ごとにTVDを切る。番線ごとにTVDを切る。

### 5.2 駅間（自動閉塞）

閉塞信号の間隔 `L_block` を、制動距離から決める：

```text
必要信号間隔（3現示）: L_block ≥ D_brake(V_line) + D_sight + D_overlap
  D_brake(V) = V² / (2·b_design)     b_design: 設計常用減速度（既定 0.7 m/s² ≒ 2.5 km/h/s）
  D_sight    = 見通し・反応距離（既定 V×3s）
  D_overlap  = 過走余裕（既定 50m）
5現示では YG→Y→R の2区間で減速できればよいので L_block ≥ (D_brake + D_sight)/2 + D_overlap
```

**例**：V=120km/h（33.3m/s）、b=0.7 → D_brake = 793m、D_sight = 100m、D_overlap = 50m → 3現示 943m、5現示 497m。

手順：駅間の線路を出発信号の先から次駅の場内信号まで走査し、`L_block`（勾配で補正：下り勾配は制動距離×(1+0.03·|i‰|/10)）ごとに閉塞信号を配置。端数は均等に配分する。

### 5.3 手動編集

- 信号機の移動・削除・追加、TVDの分割・結合が可能。
- 手動で触れた要素は `pinned=true` となり、再生成で動かさない。
- 編集後、**検証**を必ず実行：(a)すべての線路がTVDに属する、(b)信号間隔が `D_brake(V_lim)` を満たす（満たさない区間は自動で速度制限を下げる提案）、(c)分岐器TVDの境界が警標より外側。

---

## 6. 進路（SIG-004, STN-011）

### 6.1 定義

```rust
pub struct Route {
    pub id: RouteId,
    pub entry: SignalId, pub exit: SignalId,           // 始端信号 → 終端信号
    pub path: Vec<EdgeSpan>,                            // 通過する線路
    pub tvds: Vec<TvdId>,                               // 通過するTVD（順序付き）
    pub points: Vec<(SwitchId, Position)>,              // 必要な分岐器の向き（定位/反位）
    pub flank: Vec<(SwitchId, Position)>,               // 側面防護：横から入られないよう固定する分岐器
    pub overlap: Overlap,                               // 終端信号の先の過走余裕（TVD・分岐器を含む）
    pub release: ReleaseMode,                           // 区分解錠 | 一括解錠
    pub approach_lock_s: u32,                           // 接近鎖錠の解錠待ち（既定 90s。ゲーム時間）
    pub speed_kmh: u16,                                 // 進路上の最小制限
    pub kind: Main | Shunt | Call_on,
}
```

### 6.2 自動生成

すべての信号 S について、Sの前方を深さ優先探索し、次の同方向の主信号（または車止め）に達した経路を進路とする。分岐器の向きを記録し、側面防護は「進路のTVDに接続する分岐器のうち、進路側に開くと横から車両が入り得るもの」を逆向きに固定する。

### 6.3 競合表（Conflict Table）

進路の組 (A, B) について：

| 関係 | 条件 | 同時設定 |
|---|---|---|
| 共有TVD | `A.tvds ∩ B.tvds ≠ ∅`（過走余裕含む） | 不可 |
| 分岐器の向き矛盾 | 同じ分岐器を異なる向きで要求 | 不可 |
| 側面防護矛盾 | AのflankとBのpointsが矛盾 | 不可 |
| 対向 | 同一線路を逆向き（単線） | 不可 |
| 独立 | 上記なし | 可 |

競合表は駅単位で事前計算し、ダイヤの競合検出（[06](06_timetable_optimization.md)）と指令の進路設定の両方で使う。配線図上で進路を選ぶと、競合する進路を半透明赤で表示する（STN-011）。

---

## 7. 連動ロジック（SIG-005, NFR-001）

### 7.1 進路の状態遷移

```mermaid
stateDiagram-v2
  [*] --> Idle
  Idle --> Requested: 設定要求（AI/指令/自動進路）
  Requested --> Idle: 拒否（競合・占有・故障）
  Requested --> Setting: 競合なし → 分岐器転換開始・鎖錠予約
  Setting --> Locked: 全分岐器が所定位置で鎖錠（転換時間経過）
  Setting --> Idle: 転換失敗（分岐器故障）→ 予約解除
  Locked --> Cleared: 進路上TVD全Clear・過走余裕確保 → 始端信号に進行系現示
  Cleared --> Approached: 列車が接近区間に進入（接近鎖錠成立）
  Cleared --> Locked: 取消要求（接近前）→ 信号を停止に戻す
  Approached --> Occupied: 列車が始端信号を通過
  Approached --> CancelPending: 取消要求 → 信号停止、接近鎖錠タイマー開始
  CancelPending --> Idle: タイマー満了（列車が停止信号手前で停止した前提）
  Occupied --> Occupied: TVDごとに区分解錠
  Occupied --> Idle: 最後のTVDが解放 → 進路解錠
```

### 7.2 安全不変条件（Safety Invariants）

連動ロジックとシミュレーションの安全カーネル（[08](08_dispatch_mode.md) §3）は、次の不変条件を**常に**満たす。違反は不具合であり、テスト（プロパティテスト・ファジング）で検出する。

| ID | 不変条件 |
|---|---|
| INV-1 | 進行系現示（R以外）の信号の進路上にあるTVDは、すべて `Clear` かつ当該進路に予約されている |
| INV-2 | 1つのTVDは同時に高々1つの進路（主進路）にしか予約されない |
| INV-3 | 予約・鎖錠中の進路に含まれる分岐器は転換されない |
| INV-4 | 列車が占有しているTVDに含まれる分岐器は転換されない |
| INV-5 | 単線の駅間区間は、同時に一方向にしか進路（閉塞）が開かない（方向てこ／閉塞方式） |
| INV-6 | 2つの列車が同一TVDを占有するのは、`Call_on`（誘導）・`Shunt`（入換・連結）進路で、かつ後続の速度が許容値以下（既定 15km/h）のときに限る |
| INV-7 | 故障中のTVDは占有扱い、故障中の分岐器は転換不可・鎖錠状態不明として進路に使えない |
| INV-8 | 接近鎖錠中の進路は、タイマー満了または列車の始端信号手前停止の確認まで解錠されない |

### 7.3 擬似コード（進路設定）

```text
fn request_route(il: &mut Interlocking, r: RouteId, who: Requester) -> Result<(), RouteRefusal>
  let route = il.routes[r]
  if il.state[r] != Idle { return Err(AlreadyActive) }
  for c in il.conflicts[r]: if il.state[c] != Idle { return Err(Conflict(c)) }
  for t in route.tvds ∪ route.overlap.tvds:
      if il.tvd[t].reserved_by.is_some() { return Err(Reserved(t)) }
      if il.tvd[t].failed { return Err(Failed(t)) }
  for (sw, pos) in route.points ∪ route.flank:
      if il.switch[sw].failed { return Err(SwitchFailed(sw)) }
      if il.switch[sw].locked_by_other(r) && il.switch[sw].pos != pos { return Err(SwitchLocked(sw)) }
      if il.tvd_of(sw).occupied() && il.switch[sw].pos != pos { return Err(SwitchOccupied(sw)) }
  // ここまで来たら予約（原子的に）
  reserve all tvds, lock all switches (target pos), state[r] = Setting
  schedule event SwitchesInPosition(r) at now + max(throw_time of switches needing move)
  Ok(())
```

---

## 8. 閉塞方式（SIG-003, SIG-008）

すべての方式を `BlockSystem` トレイトで抽象化し、駅間区間ごとに選べる。

```rust
pub trait BlockSystem {
    fn can_grant(&self, section: SectionId, dir: Dir, st: &State) -> bool;   // 進入許可を出せるか
    fn on_enter(&mut self, section, train, st);
    fn on_exit(&mut self, section, train, st);
    fn headway_model(&self) -> HeadwayModel;                                // 占有時間計算への寄与
}
```

| 方式 | 適用 | 振る舞い | 占有時間モデル |
|---|---|---|---|
| 自動閉塞（ABS、複線） | 複線駅間 | 閉塞区間ごと。TVD空きで自動現示 | 閉塞区間単位 |
| 単線自動閉塞 | 単線駅間 | 方向てこで方向を決め、その方向のみ閉塞信号が動作。区間内列車がいる間は方向転換不可 | 駅間全体を方向付き資源＋閉塞区間（続行運転可） |
| 特殊自動閉塞相当（単線・駅間1閉塞） | 閑散単線 | 駅間を1閉塞として扱う（続行不可） | 駅間全体を1資源 |
| 票券閉塞相当（通票・タブレット） | 非電化閑散線（雰囲気重視） | 駅間に1つの「通票」。通票所持列車のみ進入。授受時間（既定 30s）を停車に加算 | 駅間全体を1資源＋授受時間 |
| 移動閉塞（CBTC相当、追加提案） | 高頻度線 | 先行列車の後端＋安全余裕までを移動権限 | 連続（先行後端からの制動距離） |

**シンプル設定**（SIM-019）：閉塞方式・信号はすべて自動（複線＝自動閉塞、単線＝単線自動閉塞）。UIに閉塞の詳細を出さないが、エンジンは同じ連動・閉塞で動く。

---

## 9. 番線の自動割当（STN-009, STN-010）

### 9.1 入力

駅に停車・通過する列車の集合、各列車の到着・出発時刻（または通過時刻）、進入方向、退出方向、編成長、種別、固定番線（手動、STN-010）、優先番線（設定：「上り普通は2番線」など）。

### 9.2 方式

1. **候補生成**：列車ごとに、進入境界→番線→退出境界の進路が存在し、有効長・軌間・電化が適合する番線の集合。通過列車は通過可能な線路（通過線優先）。
2. **区間グラフ彩色**：各列車の番線占有区間 `[到着進路設定開始, 出発進路の後端解放]`（占有時間は §06-3 の計算値）を区間とし、重なる列車は同じ番線にできない。区間の開始時刻順に、固定番線を先に確定し、残りは「優先番線 → 同方向の本線 → 副本線」の順で空いているものを割り当てる（貪欲法）。
3. **進路競合の考慮**：番線が空いていても、到着進路が他列車の出発進路と同時刻に競合するなら、その組合せのコストを上げる。貪欲法で解けない（候補なし）列車が出たら、駅単位の小さなMILP（[06](06_timetable_optimization.md) §6.4）で再割当する。
4. 解けない場合は競合として報告（時刻調整が必要）し、競合検出・自動調整の対象にする。

### 9.3 固定

- 列車×駅で番線を固定（`pinned=true`）すると、自動割当・最適化はその番線を変えない。
- 固定番線が他の固定と矛盾した場合はエラー表示（自動解決しない）。

---

## 10. 車両基地・留置線（STN-012〜015）

- 基地は `Station(kind=Depot)`。留置線（`Stabling`）、検修線、洗浄線、引上線を配置。
- **収容能力**：留置線ごとに `capacity = floor((有効長 + 連結間隔) / (編成長 + 連結間隔))` を、編成長の組合せから計算。1本の留置線に縦列で複数編成を留置可能（先入れ後出しの制約あり：奥の編成は手前を出さないと出庫不可）。
- **入出庫**：本線との接続（入出庫線）を通る進路で、入庫列車・出庫列車（回送種別）として扱う（STN-013）。運用自動生成（[07](07_rolling_stock_crew.md)）が自動作成する。
- **夜間留置**：運行日の終わりに各編成がどの留置線・どの位置にいるかを `StablingPlan` として保持し、翌日の初期位置とする。基地外（駅の側線・本線上）の留置も可（STN-014）。
- 収容超過・順序矛盾（奥の編成が先に出庫）はエラー（STN-015）。

---

## 11. 速度照査（SIG-007、追加提案）

- **ATS-P相当**：停止信号・制限速度に対するブレーキパターン `V_pattern(d) = sqrt(2·b_pat·d)` を作り、列車速度がパターンを超えたら常用最大ブレーキ（さらに超えたら非常ブレーキ）。
- **ATC相当**：閉塞区間ごとに許容速度信号を与え、超過時にブレーキ。
- 列車AI（運転）は通常パターン内で運転するため介入は起きないが、イベントやプレイヤー操作で異常が起きた場合の最終防護として働く。

---

## 12. 例外・故障

| 事象 | 連動の振る舞い |
|---|---|
| 信号設備故障（EVT-003） | 当該信号は停止現示固定。指令が「代用手信号／誘導」を指示すると `Call_on` 進路で15km/h以下の進入を許可 |
| 分岐器故障（EVT-004） | 転換不可。現在位置で鎖錠できない場合、その分岐器を使う全進路が使用不可 |
| TVD故障 | 占有扱い。指令が確認後に「解除」操作可能（実際の線路上に列車がいないことをエンジンが保証している場合のみ） |
| 線路支障（EVT-005） | 当該TVDを `Blocked` にし、進路に含められない |

## 13. 受け入れ条件

| ID | 条件 |
|---|---|
| AC-04-1 | テンプレート10種の交換可否・追越し可否・同時進入可否が期待表と一致 |
| AC-04-2 | 全線路がちょうど1つのTVDに属する |
| AC-04-3 | 自動配置された信号間隔が §5.2 の式を満たす |
| AC-04-4 | 2面3線テンプレートの進路数・競合表が期待値と一致 |
| AC-04-5 | 連動のプロパティテスト（ランダムな進路要求・取消・列車移動10万ステップ）で INV-1〜8 の違反0 |
| AC-04-6 | 有効長不足の停車・留置が拒否される |
| AC-04-7 | 固定番線を尊重し、競合のない番線割当を返す。解なしは競合として報告 |
