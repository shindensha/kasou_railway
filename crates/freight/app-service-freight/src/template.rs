//! 配線テンプレート（04章 §2.2、F05 §4.2、STN-017・STN-018、T-205）。
//!
//! テンプレートは「番線を足す・ホームを置く・番線名と用途を付ける」操作の並び。駅の本線（駅エリアに
//! 入る最も長い本線）の、エリアの内側の範囲 `[a, b]` に対する割合で位置を決める。番線を足すたびに
//! 本線が分割されて線路の ID が変わるので、各操作の位置は最初の線形の上の点（局所座標）で覚え、
//! 実行するときにその点を通る線路を探して当てはめる。全体で1つの「元に戻す」操作になる。
//!
//! 設計の一覧（相対式2線・島式1面2線・2面3線・2面4線・3面6線・頭端式・Y形分岐・単線行違い）のうち、
//! 本線に並行する番線の追加で作れるものと、貨物駅のテンプレート（F05 §4.2）を用意する。
//! 島式・3面6線・シーサスなど線路を自由に引く必要があるものは、配線図の線路を引く操作の後で足す。
//!
//! trace: T-205

use crate::api::ApiResult;
use crate::network::{solve_ips, Network};
use crate::station::{add_track, err, save_platform, set_role, AddTrackInput, PlatformInput, RoleInput};
use rail_core::geo::LonLat;
use rail_geo::Enu;
use rail_station::{StationKind, TrackUse};
use rail_track::{SegmentId, TrackClass};
use serde::{Deserialize, Serialize};

/// 位置の基準になる線路。
#[derive(Debug, Clone, Copy)]
enum Base {
    /// 駅の本線（範囲 [a, b]）
    Main,
    /// 複線のもう1本の本線
    Partner,
    /// テンプレートで k 番目に作った番線
    Made(usize),
}

/// 側（基準の線路の向きに対して）。Outer は複線のもう1本と反対側（作った番線では、作った側）。
#[derive(Debug, Clone, Copy, PartialEq)]
enum SideSpec {
    Left,
    Right,
    Outer,
    Inner,
}

#[derive(Debug, Clone)]
struct AddOp {
    base: Base,
    from: f64,
    to: f64,
    side: SideSpec,
    number: u8,
    ends: &'static str,
    class: &'static str,
    name: &'static str,
    uses: &'static [TrackUse],
}

#[derive(Debug, Clone)]
enum Op {
    Add(AddOp),
    Platform {
        base: Base,
        from: f64,
        to: f64,
        side: SideSpec,
        group: &'static str,
    },
    Role {
        base: Base,
        at: f64,
        name: &'static str,
        uses: &'static [TrackUse],
    },
}

/// 駅の条件。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    /// 単線（並行する本線がない）
    Single,
    /// 複線（並行する本線がある）
    Double,
    /// 単線・複線のどちらでも
    Any,
    /// 駅の中に線路の終端がある（頭端式）
    Terminal,
}

struct Template {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    need: Need,
    min_len_m: f64,
    kind: Option<StationKind>,
    ops: Vec<Op>,
}

// テンプレートの表を1行ずつ読みやすく書くための補助（引数は AddOp の項目そのもの）
#[allow(clippy::too_many_arguments)]
fn add(
    base: Base,
    from: f64,
    to: f64,
    side: SideSpec,
    number: u8,
    ends: &'static str,
    class: &'static str,
    name: &'static str,
    uses: &'static [TrackUse],
) -> Op {
    Op::Add(AddOp {
        base,
        from,
        to,
        side,
        number,
        ends,
        class,
        name,
        uses,
    })
}

fn platform(base: Base, from: f64, to: f64, side: SideSpec, group: &'static str) -> Op {
    Op::Platform {
        base,
        from,
        to,
        side,
        group,
    }
}

fn role(base: Base, at: f64, name: &'static str, uses: &'static [TrackUse]) -> Op {
    Op::Role { base, at, name, uses }
}

use Base::{Made, Main, Partner};
use SideSpec::{Inner, Left, Outer, Right};
use TrackUse as U;

fn templates() -> Vec<Template> {
    vec![
        Template {
            id: "passing",
            name: "単線行違い（1線スルー）",
            description: "本線をまっすぐ通し、片側に行違い・待避の番線を1本",
            need: Need::Single,
            min_len_m: 500.0,
            kind: None,
            ops: vec![
                add(
                    Main,
                    0.1,
                    0.9,
                    Outer,
                    10,
                    "both",
                    "submain",
                    "2番線",
                    &[U::Refuge],
                ),
                role(Main, 0.5, "1番線", &[U::Through]),
                platform(Main, 0.35, 0.65, Inner, "1"),
                platform(Made(0), 0.35, 0.65, Outer, "2"),
            ],
        },
        Template {
            id: "passing_safety",
            name: "単線行違い（安全側線付き）",
            description: "行違いの両方の番線の先に安全側線を置き、上下列車が同時に進入できる",
            need: Need::Single,
            min_len_m: 500.0,
            kind: None,
            ops: vec![
                add(
                    Main,
                    0.1,
                    0.9,
                    Outer,
                    10,
                    "both",
                    "submain",
                    "2番線",
                    &[U::Refuge],
                ),
                add(Made(0), 0.70, 0.86, Outer, 8, "start", "siding", "安全側線", &[]),
                add(Main, 0.14, 0.30, Inner, 8, "end", "siding", "安全側線", &[]),
                role(Main, 0.5, "1番線", &[U::Through]),
                platform(Main, 0.4, 0.65, Inner, "1"),
                platform(Made(0), 0.35, 0.6, Outer, "2"),
            ],
        },
        Template {
            id: "three_track",
            name: "2面3線（単線）",
            description: "本線を中線として通し、両側に番線（行違い・待避）",
            need: Need::Single,
            min_len_m: 600.0,
            kind: None,
            ops: vec![
                add(Main, 0.1, 0.9, Left, 10, "both", "submain", "2番線", &[U::Refuge]),
                add(
                    Main,
                    0.2,
                    0.8,
                    Right,
                    10,
                    "both",
                    "submain",
                    "3番線",
                    &[U::Refuge],
                ),
                role(Main, 0.5, "1番線", &[U::Through]),
                platform(Made(0), 0.3, 0.7, Outer, "1"),
                platform(Made(1), 0.3, 0.7, Outer, "2"),
            ],
        },
        Template {
            id: "terminal",
            name: "頭端式",
            description: "線路の終端に、行き止まりの番線を3本（折返し）",
            need: Need::Terminal,
            min_len_m: 500.0,
            kind: None,
            ops: vec![
                add(
                    Main,
                    0.3,
                    0.97,
                    Left,
                    10,
                    "start",
                    "submain",
                    "2番線",
                    &[U::Turnback],
                ),
                add(
                    Main,
                    0.4,
                    0.97,
                    Right,
                    10,
                    "start",
                    "submain",
                    "3番線",
                    &[U::Turnback],
                ),
                role(Main, 0.98, "1番線", &[U::Turnback]),
                platform(Main, 0.6, 0.95, Left, "1"),
            ],
        },
        Template {
            id: "junction",
            name: "Y形分岐（分岐点）",
            description: "本線から分岐線が分かれる分岐点（旅客扱いなし）。分岐線の先は線路モードで延ばす",
            need: Need::Single,
            min_len_m: 400.0,
            kind: Some(StationKind::Junction),
            ops: vec![add(Main, 0.4, 0.9, Outer, 10, "start", "main", "分岐線", &[])],
        },
        Template {
            id: "small_siding",
            name: "小駅（引き込み線）",
            description: "着発線1本と、工場へ向かう専用線（荷役線）1本",
            need: Need::Single,
            min_len_m: 500.0,
            kind: Some(StationKind::Freight),
            ops: vec![
                add(
                    Main,
                    0.1,
                    0.9,
                    Outer,
                    10,
                    "both",
                    "submain",
                    "着発線",
                    &[U::ArrivalDeparture],
                ),
                add(
                    Main,
                    0.2,
                    0.6,
                    Inner,
                    10,
                    "start",
                    "siding",
                    "専用線",
                    &[U::Loading],
                ),
                role(Main, 0.8, "本線", &[U::Through]),
            ],
        },
        Template {
            id: "flat_yard_small",
            name: "平面操車場（小）",
            description: "着発線2・仕訳線4・引上線1・機回し線1",
            need: Need::Single,
            min_len_m: 900.0,
            kind: Some(StationKind::Yard),
            ops: vec![
                add(
                    Main,
                    0.08,
                    0.92,
                    Left,
                    10,
                    "both",
                    "submain",
                    "着発1",
                    &[U::ArrivalDeparture],
                ),
                add(
                    Main,
                    0.12,
                    0.88,
                    Right,
                    10,
                    "both",
                    "submain",
                    "着発2",
                    &[U::ArrivalDeparture],
                ),
                add(
                    Made(0),
                    0.15,
                    0.85,
                    Left,
                    8,
                    "both",
                    "siding",
                    "仕訳1",
                    &[U::Classification],
                ),
                add(
                    Made(2),
                    0.15,
                    0.85,
                    Left,
                    8,
                    "both",
                    "siding",
                    "仕訳2",
                    &[U::Classification],
                ),
                add(
                    Made(3),
                    0.15,
                    0.85,
                    Left,
                    8,
                    "both",
                    "siding",
                    "仕訳3",
                    &[U::Classification],
                ),
                add(
                    Made(4),
                    0.15,
                    0.85,
                    Left,
                    8,
                    "both",
                    "siding",
                    "仕訳4",
                    &[U::Classification],
                ),
                add(
                    Made(1),
                    0.1,
                    0.4,
                    Right,
                    8,
                    "end",
                    "siding",
                    "引上線",
                    &[U::Headshunt],
                ),
                add(
                    Made(1),
                    0.5,
                    0.9,
                    Right,
                    8,
                    "both",
                    "siding",
                    "機回し線",
                    &[U::Runaround],
                ),
                role(Main, 0.5, "本線", &[U::Through]),
            ],
        },
        Template {
            id: "container_es",
            name: "コンテナ駅（E&S）",
            description: "着発線＝荷役線（コンテナホーム付き）2本。入換なしで荷役する",
            need: Need::Single,
            min_len_m: 600.0,
            kind: Some(StationKind::ContainerTerminal),
            ops: vec![
                add(
                    Main,
                    0.1,
                    0.9,
                    Left,
                    10,
                    "both",
                    "submain",
                    "荷役1",
                    &[U::ArrivalDeparture, U::ContainerPlatform],
                ),
                add(
                    Main,
                    0.15,
                    0.85,
                    Right,
                    10,
                    "both",
                    "submain",
                    "荷役2",
                    &[U::ArrivalDeparture, U::ContainerPlatform],
                ),
                role(Main, 0.5, "本線", &[U::Through]),
                platform(Made(0), 0.25, 0.75, Outer, "コンテナ1"),
                platform(Made(1), 0.3, 0.7, Outer, "コンテナ2"),
            ],
        },
        Template {
            id: "double_refuge",
            name: "2面4線（待避型、複線）",
            description: "複線の両側に待避線。島式ホーム2面で、本線を通過する列車が待避中の列車を追い越す",
            need: Need::Double,
            min_len_m: 600.0,
            kind: None,
            ops: vec![
                add(
                    Main,
                    0.1,
                    0.9,
                    Outer,
                    10,
                    "both",
                    "submain",
                    "待避1",
                    &[U::Refuge],
                ),
                add(
                    Partner,
                    0.1,
                    0.9,
                    Outer,
                    10,
                    "both",
                    "submain",
                    "待避2",
                    &[U::Refuge],
                ),
                role(Main, 0.5, "本線1", &[U::Through]),
                role(Partner, 0.5, "本線2", &[U::Through]),
                platform(Made(0), 0.3, 0.7, Inner, "1"),
                platform(Made(1), 0.3, 0.7, Inner, "2"),
            ],
        },
        Template {
            id: "double_side",
            name: "相対式2線（複線）",
            description: "複線の両外側にホーム（番線は増やさない）",
            need: Need::Double,
            min_len_m: 300.0,
            kind: None,
            ops: vec![
                platform(Main, 0.3, 0.7, Outer, "1"),
                platform(Partner, 0.3, 0.7, Outer, "2"),
                role(Main, 0.5, "1番線", &[]),
                role(Partner, 0.5, "2番線", &[]),
            ],
        },
        Template {
            id: "depot",
            name: "車両基地（留置線4本）",
            description: "入出庫線と、行き止まりの留置線4本",
            need: Need::Any,
            min_len_m: 800.0,
            kind: Some(StationKind::Depot),
            ops: vec![
                add(
                    Main,
                    0.1,
                    0.9,
                    Outer,
                    10,
                    "both",
                    "depot",
                    "入出庫線",
                    &[U::DepotAccess],
                ),
                add(
                    Made(0),
                    0.15,
                    0.9,
                    Outer,
                    8,
                    "start",
                    "depot",
                    "留置1",
                    &[U::Stabling],
                ),
                add(
                    Made(1),
                    0.15,
                    0.9,
                    Outer,
                    8,
                    "start",
                    "depot",
                    "留置2",
                    &[U::Stabling],
                ),
                add(
                    Made(2),
                    0.15,
                    0.9,
                    Outer,
                    8,
                    "start",
                    "depot",
                    "留置3",
                    &[U::Stabling],
                ),
                add(
                    Made(3),
                    0.15,
                    0.9,
                    Outer,
                    8,
                    "start",
                    "depot",
                    "留置4",
                    &[U::Stabling],
                ),
            ],
        },
    ]
}

/// テンプレートの一覧（画面に出す）。
#[derive(Debug, Clone, Serialize)]
pub struct TemplateView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub need: Need,
    pub min_len_m: f64,
    /// 駅の種別も変える（分岐点・操車場など）
    pub kind: Option<String>,
}

pub fn list() -> Vec<TemplateView> {
    templates()
        .into_iter()
        .map(|t| TemplateView {
            id: t.id.into(),
            name: t.name.into(),
            description: t.description.into(),
            need: t.need,
            min_len_m: t.min_len_m,
            kind: t.kind.map(|k| k.code().to_string()),
        })
        .collect()
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApplyTemplateInput {
    pub station: i64,
    pub template: String,
}

/// 局所座標の折れ線（弧長で位置を求める）。
#[derive(Debug, Clone)]
struct Poly {
    pts: Vec<(f64, f64)>,
    cum: Vec<f64>,
}

impl Poly {
    fn new(pts: Vec<(f64, f64)>) -> Self {
        let mut cum = vec![0.0];
        for w in pts.windows(2) {
            let d = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
            cum.push(cum.last().copied().unwrap_or(0.0) + d);
        }
        Self { pts, cum }
    }
    fn len(&self) -> f64 {
        self.cum.last().copied().unwrap_or(0.0)
    }
    /// 割合 `f`（0〜1）の位置と、そこでの向き（単位ベクトル）。
    fn at(&self, f: f64) -> ((f64, f64), (f64, f64)) {
        let s = f.clamp(0.0, 1.0) * self.len();
        let i = self
            .cum
            .partition_point(|c| *c <= s)
            .clamp(1, self.pts.len().max(2) - 1);
        let (a, b) = (self.pts[i - 1], self.pts[i]);
        let seg = (self.cum[i] - self.cum[i - 1]).max(1e-9);
        let t = ((s - self.cum[i - 1]) / seg).clamp(0.0, 1.0);
        let d = ((b.0 - a.0) / seg, (b.1 - a.1) / seg);
        ((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t), d)
    }
    /// 点 `p` への最短距離と、そこまでの弧長。
    fn project(&self, p: (f64, f64)) -> (f64, f64) {
        let mut best = (f64::INFINITY, 0.0);
        for (i, w) in self.pts.windows(2).enumerate() {
            let (a, b) = (w[0], w[1]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l2 = dx * dx + dy * dy;
            let t = if l2 > 0.0 {
                (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let q = (a.0 + dx * t, a.1 + dy * t);
            let d = (q.0 - p.0).hypot(q.1 - p.1);
            if d < best.0 {
                best = (d, self.cum[i] + l2.sqrt() * t);
            }
        }
        best
    }
}

/// 線路の折れ線（局所座標、約 2 m 間隔）。弧長は線路の a 端からの距離にほぼ等しい。
fn seg_poly(net: &Network, s: SegmentId, enu: &Enu) -> ApiResult<Poly> {
    let h = solve_ips(&net.ips_of(s)?)?;
    Ok(Poly::new(
        h.polyline(2.0).into_iter().map(|p| enu.to_local(p)).collect(),
    ))
}

/// 2点を通る線路を探す：(線路, 始点の距離, 終点の距離)。
fn locate(net: &Network, enu: &Enu, p: (f64, f64), q: (f64, f64)) -> ApiResult<(SegmentId, f64, f64)> {
    let mut best: Option<(f64, SegmentId, f64, f64)> = None;
    for s in net.graph.segments() {
        let Ok(poly) = seg_poly(net, s.id, enu) else {
            continue;
        };
        let (dp, op) = poly.project(p);
        let (dq, oq) = poly.project(q);
        let d = dp.max(dq);
        if d < 1.5 && best.as_ref().is_none_or(|b| d < b.0) {
            // 弧長を線路の長さに合わせる
            let k = s.length_m / poly.len().max(1e-9);
            best = Some((d, s.id, op * k, oq * k));
        }
    }
    best.map(|(_, s, a, b)| (s, a, b)).ok_or_else(|| {
        err(
            408,
            "テンプレートの位置に線路が見つかりません（駅の線路を先に変えていないか確かめてください）",
        )
    })
}

/// 基準の線路の上の位置と、その線路で使う側（Left なら true）。
#[derive(Debug, Clone)]
struct BaseRef {
    poly: Poly,
    /// Outer が左か
    outer_left: bool,
}

/// テンプレートを駅に当てはめる。返り値は作った番線の ID。
pub fn apply(net: &mut Network, i: &ApplyTemplateInput) -> ApiResult<(String, Vec<i64>)> {
    let t = templates()
        .into_iter()
        .find(|t| t.id == i.template)
        .ok_or_else(|| err(408, format!("テンプレート「{}」がありません", i.template)))?;
    let st = net
        .stations
        .get(&i.station)
        .cloned()
        .ok_or_else(|| err(403, format!("駅 {} がありません", i.station)))?;
    let n = st.area.len().max(1) as f64;
    let c = st
        .area
        .iter()
        .fold((0.0, 0.0), |a, p| (a.0 + p.0 / n, a.1 + p.1 / n));
    let enu = Enu::new(LonLat::new(c.0, c.1));
    let area: Vec<(f64, f64)> = st
        .area
        .iter()
        .map(|p| enu.to_local(LonLat::new(p.0, p.1)))
        .collect();
    // 駅の本線：エリアに入る長さが最も長い本線（駅より長い線路でもよい）
    let mut main: Option<(f64, SegmentId)> = None;
    for sg in net.graph.segments() {
        if sg.attrs.track_class != TrackClass::Main {
            continue;
        }
        let Ok(p) = seg_poly(net, sg.id, &enu) else {
            continue;
        };
        let inside_len = rail_station::area::inside_fraction(&area, &p.pts) * p.len();
        if inside_len > 1.0 && main.as_ref().is_none_or(|m| inside_len > m.0 + 1e-6) {
            main = Some((inside_len, sg.id));
        }
    }
    let main = main
        .map(|m| m.1)
        .ok_or_else(|| err(408, "駅エリアに本線がありません"))?;
    let mpoly = seg_poly(net, main, &enu)?;
    let mlen = net.graph.segment(main).map_or(0.0, |x| x.length_m);
    let k = mlen / mpoly.len().max(1e-9);
    // エリアの内側の範囲（弧長）
    let inside: Vec<f64> = (0..=((mpoly.len() / 5.0).ceil() as usize))
        .map(|j| (j as f64 * 5.0).min(mpoly.len()))
        .filter(|s| rail_station::area::contains(&area, mpoly.at(s / mpoly.len().max(1e-9)).0))
        .collect();
    let (Some(&lo), Some(&hi)) = (inside.first(), inside.last()) else {
        return Err(err(408, "駅エリアに本線がありません"));
    };
    // 頭端式：本線の終端（ほかの線路がつながらない端）がエリアの中にあること
    let mseg = net
        .graph
        .segment(main)
        .cloned()
        .ok_or_else(|| err(408, "駅エリアに本線がありません"))?;
    let dead = |nd: rail_track::NodeId| net.graph.segments_at(nd).len() == 1;
    let (mut a, mut b, mut reverse) = (lo + 40.0, hi - 40.0, false);
    if t.need == Need::Terminal {
        if dead(mseg.b) && hi >= mpoly.len() - 1.0 {
            b = mpoly.len() - 2.0 / k.max(1e-9);
        } else if dead(mseg.a) && lo <= 1.0 {
            a = 2.0 / k.max(1e-9);
            reverse = true;
        } else {
            return Err(err(
                408,
                format!("「{}」は、駅エリアの中に線路の終端がある駅に使います", t.name),
            ));
        }
    }
    if (b - a) * k < t.min_len_m {
        return Err(err(
            408,
            format!(
                "「{}」には駅エリアの中の本線が {:.0} m 以上必要です（今は {:.0} m）",
                t.name,
                t.min_len_m,
                ((b - a) * k).max(0.0)
            ),
        ));
    }
    // 本線の範囲 [a, b] の折れ線（頭端式で終端が a 側なら逆向きにして、終端を割合 1 にする）
    let mut mpts: Vec<(f64, f64)> = (0..=(((b - a) / 2.0).ceil() as usize))
        .map(|j| mpoly.at(((a + j as f64 * 2.0).min(b)) / mpoly.len().max(1e-9)).0)
        .collect();
    if reverse {
        mpts.reverse();
    }
    let main_poly = Poly::new(mpts);
    // 複線のもう1本：本線の中央から 2.5〜8 m の所を通る別の本線
    let (mid, dir) = main_poly.at(0.5);
    let mut partner: Option<(SegmentId, Poly)> = None;
    for s in net.graph.segments() {
        if s.id == main || s.attrs.track_class != TrackClass::Main {
            continue;
        }
        let Ok(p) = seg_poly(net, s.id, &enu) else {
            continue;
        };
        let (d, _) = p.project(mid);
        if (2.5..=8.0).contains(&d) {
            partner = Some((s.id, p));
            break;
        }
    }
    match (t.need, &partner) {
        (Need::Double, None) => {
            return Err(err(408, format!("「{}」は複線の駅に使います", t.name)));
        }
        (Need::Single | Need::Terminal, Some(_)) => {
            return Err(err(408, format!("「{}」は単線の駅に使います", t.name)));
        }
        _ => {}
    }
    // もう1本の本線の範囲：本線の範囲の両端を投影
    let partner_ref = partner.map(|(_, p)| {
        let (_, oa) = p.project(main_poly.at(0.0).0);
        let (_, ob) = p.project(main_poly.at(1.0).0);
        let pts: Vec<(f64, f64)> = (0..=60)
            .map(|j| {
                let s = oa + (ob - oa) * j as f64 / 60.0;
                p.at(s / p.len().max(1e-9)).0
            })
            .collect();
        Poly::new(pts)
    });
    // 左側の点か（`dir` の向きに対して）
    let is_left = |o: (f64, f64), d: (f64, f64), q: (f64, f64)| d.0 * (q.1 - o.1) - d.1 * (q.0 - o.0) > 0.0;
    let main_ref = BaseRef {
        outer_left: match &partner_ref {
            // もう1本が左にあれば、外側は右
            Some(pp) => !is_left(mid, dir, pp.at(0.5).0),
            None => true,
        },
        poly: main_poly,
    };
    let partner_base = partner_ref.map(|pp| {
        let (pm, pd) = pp.at(0.5);
        BaseRef {
            outer_left: !is_left(pm, pd, mid),
            poly: pp,
        }
    });
    let mut made: Vec<(i64, BaseRef)> = Vec::new();
    let side_left = |b: &BaseRef, s: SideSpec| match s {
        SideSpec::Left => true,
        SideSpec::Right => false,
        SideSpec::Outer => b.outer_left,
        SideSpec::Inner => !b.outer_left,
    };
    for op in &t.ops {
        let base_of = |b: Base, made: &Vec<(i64, BaseRef)>| -> ApiResult<BaseRef> {
            match b {
                Base::Main => Ok(main_ref.clone()),
                Base::Partner => partner_base
                    .clone()
                    .ok_or_else(|| err(408, "複線のもう1本の本線がありません")),
                Base::Made(k) => made
                    .get(k)
                    .map(|x| x.1.clone())
                    .ok_or_else(|| err(408, "テンプレートの定義が正しくありません")),
            }
        };
        match op {
            Op::Add(o) => {
                let bref = base_of(o.base, &made)?;
                let (p, q) = (bref.poly.at(o.from).0, bref.poly.at(o.to).0);
                let (seg, mut of, mut ot) = locate(net, &enu, p, q)?;
                let mut left = side_left(&bref, o.side);
                // 線路の向きが基準と逆なら、範囲と側を入れ替える
                let mut ends = o.ends;
                if of > ot {
                    std::mem::swap(&mut of, &mut ot);
                    left = !left;
                    ends = match ends {
                        "start" => "end",
                        "end" => "start",
                        x => x,
                    };
                }
                let (_, id) = add_track(
                    net,
                    &AddTrackInput {
                        segment: seg.raw(),
                        from_m: of,
                        to_m: ot,
                        side: if left { "left" } else { "right" }.into(),
                        spacing_m: crate::station::TRACK_SPACING_M,
                        number: o.number,
                        ends: ends.into(),
                        class: o.class.into(),
                        name: o.name.into(),
                    },
                )
                .map_err(|e| {
                    err(
                        408,
                        format!("「{}」の「{}」を置けません：{}", t.name, o.name, e.message_ja),
                    )
                })?;
                if !o.uses.is_empty() {
                    set_role(
                        net,
                        &RoleInput {
                            segment: id,
                            number: o.name.into(),
                            uses: o.uses.iter().map(|u| u.code().to_string()).collect(),
                            class: o.class.into(),
                        },
                    )?;
                }
                // 作った番線の向きは置いた線路と同じ。外側＝作った側
                let poly = seg_poly(net, SegmentId::new(id), &enu)?;
                made.push((
                    id,
                    BaseRef {
                        poly,
                        outer_left: left,
                    },
                ));
            }
            Op::Platform {
                base,
                from,
                to,
                side,
                group,
            } => {
                let bref = base_of(*base, &made)?;
                let (p, q) = (bref.poly.at(*from).0, bref.poly.at(*to).0);
                let (seg, mut of, mut ot) = locate(net, &enu, p, q)?;
                let mut left = side_left(&bref, *side);
                if of > ot {
                    std::mem::swap(&mut of, &mut ot);
                    left = !left;
                }
                save_platform(
                    net,
                    &PlatformInput {
                        id: None,
                        station: i.station,
                        segment: seg.raw(),
                        from_m: of,
                        to_m: ot,
                        side: if left { "left" } else { "right" }.into(),
                        group: (*group).into(),
                        effective_len_m: None,
                    },
                )
                .map_err(|e| {
                    err(
                        408,
                        format!("「{}」のホームを置けません：{}", t.name, e.message_ja),
                    )
                })?;
            }
            Op::Role { base, at, name, uses } => {
                let bref = base_of(*base, &made)?;
                let p = bref.poly.at(*at).0;
                let (seg, _, _) = locate(net, &enu, p, p)?;
                let class = net
                    .graph
                    .segment(seg)
                    .map_or(TrackClass::Main, |x| x.attrs.track_class);
                set_role(
                    net,
                    &RoleInput {
                        segment: seg.raw(),
                        number: (*name).into(),
                        uses: uses.iter().map(|u| u.code().to_string()).collect(),
                        class: match class {
                            TrackClass::Main => "main",
                            TrackClass::SubMain => "submain",
                            TrackClass::Siding => "siding",
                            TrackClass::Depot => "depot",
                        }
                        .into(),
                    },
                )?;
            }
        }
    }
    if let Some(kind) = t.kind {
        if let Some(s) = net.stations.get_mut(&i.station) {
            s.kind = kind;
        }
    }
    let ids: Vec<i64> = made.iter().map(|m| m.0).collect();
    // 荷役線・コンテナホームの線路には、荷役区間・ホームも置く（FT-401）
    crate::facility::equip_template(net, i.station, &ids)?;
    Ok((format!("駅「{}」に「{}」を配置", st.name, t.name), ids))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(crate) mod tests {
    use super::*;
    use crate::align::IpInput;
    use crate::network::CommitInput;
    use crate::profile::{ProfileInput, VipInput};
    use crate::station::{capability, save_station, StationInput};

    const O: (f64, f64) = (139.70, 35.60);

    pub(crate) fn ll(x: f64, y: f64) -> [f64; 2] {
        let p = Enu::new(LonLat::new(O.0, O.1)).to_lonlat(x, y);
        [p.lon, p.lat]
    }

    /// 東西の直線の線路（長さ `len`、`tracks` 本）と、x = `x0`〜`x1` を囲む駅。
    pub(crate) fn line_with_station(len: f64, tracks: u8, x0: f64, x1: f64) -> (Network, i64) {
        let mut n = Network::default();
        let ip = |x: f64| {
            let p = ll(x, 0.0);
            IpInput {
                lon: p[0],
                lat: p[1],
                radius_m: None,
                transition: true,
            }
        };
        crate::netedit::commit_into(
            &mut n,
            &CommitInput {
                profile: ProfileInput {
                    ips: vec![ip(0.0), ip(len)],
                    vips: Some(vec![
                        VipInput {
                            s_m: 0.0,
                            z_m: 10.0,
                            rv_m: None,
                        },
                        VipInput {
                            s_m: len,
                            z_m: 10.0,
                            rv_m: None,
                        },
                    ]),
                    class: "main".into(),
                    track_count: tracks,
                    ..Default::default()
                },
                track_count: tracks,
                ..Default::default()
            },
        )
        .unwrap();
        let (_, id) = save_station(
            &mut n,
            &StationInput {
                id: None,
                name: "試験駅".into(),
                kind: "freight".into(),
                area: vec![ll(x0, -40.0), ll(x1, -40.0), ll(x1, 40.0), ll(x0, 40.0)],
            },
        )
        .unwrap();
        (n, id)
    }

    /// x = `x0`〜`x1` を囲む駅を足す（線路は東西の直線、y = 0）。
    pub(crate) fn add_station(n: &mut Network, name: &str, x0: f64, x1: f64) -> i64 {
        save_station(
            n,
            &StationInput {
                id: None,
                name: name.into(),
                kind: "freight".into(),
                area: vec![ll(x0, -40.0), ll(x1, -40.0), ll(x1, 40.0), ll(x0, 40.0)],
            },
        )
        .unwrap()
        .1
    }

    /// テンプレートを当てはめた駅
    pub(crate) fn templated(id: &str) -> (Network, i64) {
        let (mut n, st) = match id {
            "double_refuge" | "double_side" => line_with_station(3000.0, 2, 800.0, 2200.0),
            "terminal" => line_with_station(1500.0, 1, 600.0, 1700.0),
            _ => line_with_station(3000.0, 1, 800.0, 2200.0),
        };
        apply(
            &mut n,
            &ApplyTemplateInput {
                station: st,
                template: id.into(),
            },
        )
        .unwrap_or_else(|e| panic!("{id}：{}", e.message_ja));
        (n, st)
    }

    /// テンプレートの期待表（T-205・T-206 の受け入れ条件、AC-04-1）。列車長 200 m で判定する。
    /// 交換は (可否, 同時進入, 1線スルー)、複線は None。追越しは (A→B, B→A)、折返しは (A 側, B 側)。
    type Row = (
        &'static str,
        Option<(bool, bool, bool)>,
        (bool, bool),
        (bool, bool),
    );
    const EXPECTED: [Row; 11] = [
        ("passing", Some((true, false, true)), (true, true), (true, true)),
        (
            "passing_safety",
            Some((true, true, true)),
            (true, true),
            (true, true),
        ),
        (
            "three_track",
            Some((true, false, true)),
            (true, true),
            (true, true),
        ),
        (
            "terminal",
            Some((false, false, false)),
            (false, false),
            (true, false),
        ),
        (
            "junction",
            Some((false, false, false)),
            (false, false),
            (true, false),
        ),
        (
            "small_siding",
            Some((true, false, true)),
            (true, true),
            (true, true),
        ),
        (
            "flat_yard_small",
            Some((true, true, true)),
            (true, true),
            (true, true),
        ),
        (
            "container_es",
            Some((true, false, true)),
            (true, true),
            (true, true),
        ),
        ("double_refuge", None, (true, true), (false, false)),
        ("double_side", None, (false, false), (false, false)),
        ("depot", Some((true, false, true)), (true, true), (true, true)),
    ];

    #[test]
    fn templates_have_expected_capability() {
        assert_eq!(list().len(), EXPECTED.len());
        for (id, cross, ot, tb) in EXPECTED {
            let (n, st) = templated(id);
            let c = capability(&n, st, 200.0).unwrap().capability;
            assert_eq!(
                c.cross
                    .as_ref()
                    .map(|x| (x.possible, x.simultaneous, x.through_track)),
                cross,
                "{id} の交換"
            );
            assert_eq!(
                (c.overtake_ab.is_some(), c.overtake_ba.is_some()),
                ot,
                "{id} の追越し"
            );
            assert_eq!(
                (c.turnback_a.is_some(), c.turnback_b.is_some()),
                tb,
                "{id} の折返し"
            );
            // 追越しの通過側は本線（定位）なので分岐器の制限なし
            if let Some(o) = &c.overtake_ab {
                assert_eq!(o.pass_speed_kmh, None, "{id}");
            }
        }
    }

    #[test]
    fn yard_and_depot_summaries() {
        // 平面操車場（小）：着発線2・仕訳線4（F05 §4.2）
        let (n, st) = templated("flat_yard_small");
        let y = capability(&n, st, 200.0).unwrap().yard;
        assert_eq!((y.arrival_departure, y.classification), (2, 4));
        assert!(y.classification_cars > 40, "{}", y.classification_cars);
        assert_eq!(n.stations[&st].kind, StationKind::Yard);
        // 車両基地：留置線4本（行き止まり）。長い編成ほど収容本数が減る
        let (n, st) = templated("depot");
        let y = capability(&n, st, 100.0).unwrap().yard;
        let names: std::collections::BTreeSet<_> = y.stabling.iter().map(|x| x.number.clone()).collect();
        assert_eq!(names.len(), 4, "{:?}", y.stabling);
        for name in &names {
            assert!(
                y.stabling.iter().any(|x| &x.number == name
                    && x.capacity >= 1
                    && x.access == rail_station::depot::Access::OneEnd),
                "{name} に長さ 100 m の編成が入る行き止まりの区間がない：{:?}",
                y.stabling
            );
        }
        let long = capability(&n, st, 400.0).unwrap().yard;
        assert!(
            long.stabling.iter().map(|x| x.capacity).sum::<u32>()
                < y.stabling.iter().map(|x| x.capacity).sum::<u32>()
        );
        // T-213：収容超過の留置計画が検出される
        let t = y
            .stabling
            .iter()
            .max_by(|a, b| a.effective_len_m.total_cmp(&b.effective_len_m))
            .unwrap();
        let st_len = |name: &str, len: f64, order: u32| rail_station::depot::Stabled {
            name: name.into(),
            length_m: len,
            depart_order: order,
        };
        let plan = crate::station::StablingInput {
            tracks: vec![crate::station::StablingTrackInput {
                segment: t.segment,
                consists: vec![
                    st_len("A", t.effective_len_m / 2.0, 1),
                    st_len("B", t.effective_len_m / 2.0, 0),
                ],
            }],
        };
        let r = crate::station::check_stabling(&n, &plan).unwrap();
        assert_eq!(r[0].issues.len(), 1);
        assert!(r[0].issues[0].starts_with("収容超過"), "{:?}", r[0].issues);
        // 収まる計画でも、奥の編成が先に出るのは順序の矛盾（片側が車止め）
        let plan = crate::station::StablingInput {
            tracks: vec![crate::station::StablingTrackInput {
                segment: t.segment,
                consists: vec![st_len("A", 50.0, 0), st_len("B", 50.0, 1)],
            }],
        };
        let r = crate::station::check_stabling(&n, &plan).unwrap();
        assert_eq!(r[0].issues.len(), 1, "{:?}", r[0]);
        assert!(r[0].issues[0].starts_with("順序の矛盾"));
    }

    #[test]
    fn template_errors() {
        // 単線のテンプレートは複線に使えない、複線のものは単線に使えない、短い駅には置けない
        let (mut n, st) = line_with_station(3000.0, 2, 800.0, 2200.0);
        let e = apply(
            &mut n,
            &ApplyTemplateInput {
                station: st,
                template: "passing".into(),
            },
        )
        .unwrap_err();
        assert_eq!(e.code, "E-STN-408");
        assert!(e.message_ja.contains("単線の駅に使います"));
        let (mut n, st) = line_with_station(3000.0, 1, 800.0, 2200.0);
        let e = apply(
            &mut n,
            &ApplyTemplateInput {
                station: st,
                template: "double_side".into(),
            },
        )
        .unwrap_err();
        assert!(e.message_ja.contains("複線の駅に使います"));
        let e = apply(
            &mut n,
            &ApplyTemplateInput {
                station: st,
                template: "terminal".into(),
            },
        )
        .unwrap_err();
        assert!(e.message_ja.contains("線路の終端"));
        let (mut n, st) = line_with_station(3000.0, 1, 1200.0, 1600.0);
        let e = apply(
            &mut n,
            &ApplyTemplateInput {
                station: st,
                template: "flat_yard_small".into(),
            },
        )
        .unwrap_err();
        assert!(e.message_ja.contains("900 m 以上必要"), "{}", e.message_ja);
        assert!(apply(
            &mut n,
            &ApplyTemplateInput {
                station: st,
                template: "nope".into()
            }
        )
        .is_err());
    }

    #[test]
    fn boundary_nodes_are_created() {
        // 駅を作ると、エリアの境界で本線が分かれる（04章 §2.1）
        let (n, st) = line_with_station(3000.0, 1, 800.0, 2200.0);
        let segs = crate::station::station_segments(&n, &n.stations[&st]);
        assert_eq!(segs.len(), 1);
        assert!((n.graph.segment(segs[0]).unwrap().length_m - 1400.0).abs() < 0.1);
        assert_eq!(n.graph.segments().count(), 3);
        // 路線は分かれた線路を順にたどる
        let (_, line) = n.lines.iter().next().unwrap();
        assert_eq!(line.steps.len(), 3);
    }
}
