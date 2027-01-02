//! 確定した線路網の編集操作（M2 の仕上げ：T-109・T-111・T-112・T-115・T-116）。
//!
//! どの操作も読み込んだ線路網（[`Network`]）を直接変える純粋な関数で、保存は [`crate::netmodel::edit`] が差分で行う。
//!
//! - 線形を保った分割：分岐器・平面交差・渡り線を入れるとき。曲線の半径を固定してから IP を2組に分け、
//!   縦断・手動の構造物・速度制限・路線・キロ程の飛びも分ける。分岐器は直線区間にしか置けない
//! - 並行線の追従の解除：分割する線路の組（親と並行線）は、先に並行線を独立させる
//! - 確定（既存線路への分岐接続・平面交差を含む）、線路の更新（端がほかとつながっていれば端は固定）、削除、
//!   渡り線、路線の名前・起点キロ程・キロ程の飛び
//!
//! trace: T-109, T-111, T-112, T-115, T-116
//!
//! エラーコード（線路の編集）：
//! - E-TRK-214 曲線部では分けられない（分岐・交差は直線部に置く）
//! - E-TRK-215 ほかの線路とつながった端は動かせない
//! - E-TRK-216 指定した線路・路線・分岐器がない（`netmodel::not_found`）
//! - E-TRK-217 平面交差にするには高さの差が 0.5m 以内であること
//! - E-TRK-218 属性（軌間・電化方式・デッドセクション・最高速度）が正しくない
//! - E-TRK-219 手動の区間（構造物・速度制限）が正しくない
//! - E-TRK-220 接続の位置が線路から遠い・分岐でつなぐ線路を複線以上で確定しようとした
//! - E-TRK-221 分岐の角度が 25° を超える
//! - E-TRK-222 並行線は先に追従を解除する
//! - E-TRK-223 渡り線を置けない（並行していない・位置が範囲外）
//! - E-TRK-224 分岐器の番数は 4〜40
//! - E-TRK-225 路線の編集の値が正しくない
//! - E-TRK-227 ルート候補の計算をキャンセルした（`route.rs`）

use crate::align::IpInput;
use crate::api::{ApiError, ApiResult};
use crate::netmodel::{next_key, not_found, structure_from_id, structure_id};
use crate::network::{
    center_ips, class_from_str, dead_from_str, elec_from_str, gauges_from_str, solve_ips, to_input,
    CommitInput, CommitResult, Network, SegGeom,
};
use crate::profile::VipInput;
use rail_core::geo::LonLat;
use rail_core::ErrorCode;
use rail_geo::crossing::{plan_crossings, Trace};
use rail_geo::offset::{parallel_ips, track_offsets, TRACK_SPACING_M};
use rail_geo::speed::ManualLimit;
use rail_geo::structure::StructureSpan;
use rail_geo::vertical::{VerticalIp, VerticalProfile};
use rail_geo::{ElementKind, Enu, IntersectionPoint, RadiusMode, Solved, Transition};
use rail_track::{
    Dir, KmBreak, NodeId, NodeKind, Route, SegmentId, SwitchLegs, TrackAttrs, TrackClass, Travel,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

fn err(n: u16, msg: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::new("TRK", n), msg.into())
}

fn track_err(e: rail_track::TrackError) -> ApiError {
    ApiError::from(e.to_domain())
}

/// 分岐器の既定の番数
pub const DEFAULT_SWITCH_NUMBER: u8 = 10;
/// 分岐の角度の上限 [度]（分岐器から先の最初の直線と、本線の向きのなす角）
const MAX_BRANCH_ANGLE_DEG: f64 = 25.0;
/// 平面交差にできる高さの差 [m]
const LEVEL_TOL_M: f64 = 0.5;

// ---- 線形の取り出し ----

/// 解いた結果の半径を IP に書き込む（自動の半径を固定して、分けても形が変わらないようにする）。
fn freeze(ips: &[IntersectionPoint], h: &Solved) -> Vec<IntersectionPoint> {
    ips.iter()
        .enumerate()
        .map(|(k, ip)| match h.curves.iter().find(|c| c.ip == k) {
            Some(c) => IntersectionPoint {
                radius_m: Some(c.radius_m),
                mode: RadiusMode::Manual,
                ..ip.clone()
            },
            None => ip.clone(),
        })
        .collect()
}

/// 線路の縦断の VIP（並行線は親のものを自分の長さに合わせて伸び縮みさせる）。
pub(crate) fn seg_vips(net: &Network, s: SegmentId) -> Vec<VipInput> {
    let Some(g) = net.geom.get(&s) else { return vec![] };
    if !g.vips.is_empty() || g.parent.is_none() {
        return g.vips.clone();
    }
    let Some(p) = g.parent.and_then(|p| net.geom.get(&p)) else {
        return vec![];
    };
    let own = net.graph.segment(s).map(|x| x.length_m).unwrap_or(0.0);
    let base = p.vips.last().map(|v| v.s_m).unwrap_or(own).max(1e-9);
    p.vips
        .iter()
        .map(|v| VipInput {
            s_m: v.s_m * own / base,
            ..*v
        })
        .collect()
}

pub(crate) fn profile_of(vips: &[VipInput]) -> VerticalProfile {
    VerticalProfile {
        ground: vec![],
        vips: vips
            .iter()
            .map(|v| VerticalIp {
                s_m: v.s_m,
                z_m: v.z_m,
                rv_m: v.rv_m,
                locked: false,
            })
            .collect(),
    }
}

fn children_of(net: &Network, s: SegmentId) -> Vec<SegmentId> {
    net.geom
        .iter()
        .filter(|(_, g)| g.parent == Some(s))
        .map(|(k, _)| *k)
        .collect()
}

fn max_structure_id(net: &Network) -> i64 {
    net.structures.values().flatten().map(|x| x.0).max().unwrap_or(0)
}

fn max_speed_id(net: &Network) -> i64 {
    net.speeds.values().flatten().map(|x| x.0).max().unwrap_or(0)
}

/// 並行線を親から独立させる（自分の IP と VIP を持たせる）。親でない線路なら何もしない。
pub fn detach(net: &mut Network, s: SegmentId) -> ApiResult<bool> {
    let Some(g) = net.geom.get(&s).cloned() else {
        return Err(not_found("線路", s.raw()));
    };
    if g.parent.is_none() {
        return Ok(false);
    }
    let ips = net.ips_of(s)?;
    let h = solve_ips(&ips)?;
    let vips = seg_vips(net, s);
    net.geom.insert(
        s,
        SegGeom {
            ips: freeze(&ips, &h),
            vips,
            parent: None,
            offset_m: 0.0,
        },
    );
    Ok(true)
}

/// `s` を含む組（親と並行線）をすべて独立させる。
fn detach_group(net: &mut Network, s: SegmentId) -> ApiResult<()> {
    let parent = net.geom.get(&s).and_then(|g| g.parent);
    let root = parent.unwrap_or(s);
    for c in children_of(net, root) {
        detach(net, c)?;
    }
    Ok(())
}

/// 線路の位置 `o`（a からの距離）の点と、局所平面での向き（単位ベクトル）。
fn pose(h: &Solved, o: f64) -> (LonLat, (f64, f64)) {
    let (x, y, hd) = h.pose_at(o);
    (h.enu.to_lonlat(x, y), (hd.cos(), hd.sin()))
}

/// 線形を保って線路 `s` を `o` で分ける。返り値は（分割点のノード、後半の線路、分割点での向き）。
/// 分割点は直線区間（端から 1m 以上）でなければならない。
pub fn split_with_geometry(
    net: &mut Network,
    s: SegmentId,
    o: f64,
) -> ApiResult<(NodeId, SegmentId, (f64, f64))> {
    detach_group(net, s)?;
    let ips = net.ips_of(s)?;
    let h = solve_ips(&ips)?;
    let ips = freeze(&ips, &h);
    let on_line = h
        .elements
        .iter()
        .any(|e| e.kind == ElementKind::Line && o >= e.s0 + 1.0 && o <= e.s0 + e.len - 1.0);
    if !on_line {
        return Err(err(
            214,
            format!(
                "分岐器・交差は直線区間に置いてください（線路 {} の {o:.0}m は曲線か端に近すぎます）",
                s.raw()
            ),
        ));
    }
    let (pos, dir) = pose(&h, o);
    // 分割点が載っている接線（IP k〜k+1）
    let (px, py) = h.enu.to_local(pos);
    let local: Vec<(f64, f64)> = ips.iter().map(|ip| h.enu.to_local(ip.p)).collect();
    let k = (0..local.len() - 1)
        .min_by(|&i, &j| {
            seg_dist((px, py), local[i], local[i + 1]).total_cmp(&seg_dist((px, py), local[j], local[j + 1]))
        })
        .unwrap_or(0);
    let cut = IntersectionPoint {
        p: pos,
        radius_m: None,
        mode: RadiusMode::Auto,
        transition: Transition::Auto,
    };
    let mut first: Vec<IntersectionPoint> = ips[..=k].to_vec();
    first.push(cut.clone());
    let mut second = vec![cut.clone()];
    second.extend_from_slice(&ips[k + 1..]);
    // 縦断
    let vips = seg_vips(net, s);
    let prof = profile_of(&vips);
    let z0 = prof.z_at(o).unwrap_or(0.0);
    let mut v1: Vec<VipInput> = vips.iter().filter(|v| v.s_m < o - 1e-6).copied().collect();
    v1.push(VipInput {
        s_m: o,
        z_m: z0,
        rv_m: None,
    });
    let mut v2 = vec![VipInput {
        s_m: 0.0,
        z_m: z0,
        rv_m: None,
    }];
    v2.extend(
        vips.iter()
            .filter(|v| v.s_m > o + 1e-6)
            .map(|v| VipInput { s_m: v.s_m - o, ..*v }),
    );
    if vips.is_empty() {
        v1.clear();
        v2.clear();
    }
    if let Some(f) = net
        .platforms
        .values()
        .find(|f| f.segment == s && f.from_m < o - 1e-6 && f.to_m > o + 1e-6)
    {
        return Err(crate::station::err(
            404,
            format!(
                "線路 {} の {o:.0}m はホーム（{:.0}〜{:.0}m）の途中なので分けられません",
                s.raw(),
                f.from_m,
                f.to_m
            ),
        ));
    }
    if let Some((what, t)) =
        (net.facilities.on(s).into_iter()).find(|(_, t)| t.from_m < o - 1e-6 && t.to_m > o + 1e-6)
    {
        return Err(crate::station::err(
            404,
            format!(
                "線路 {} の {o:.0}m は{what}（{:.0}〜{:.0}m）の途中なので分けられません",
                s.raw(),
                t.from_m,
                t.to_m
            ),
        ));
    }
    let (n, rest) = net.graph.split_segment(s, o, pos).map_err(track_err)?;
    net.facilities.split(s, rest, o);
    for f in net.platforms.values_mut() {
        if f.segment == s && f.from_m >= o - 1e-6 {
            f.segment = rest;
            f.from_m = (f.from_m - o).max(0.0);
            f.to_m -= o;
        }
    }
    if let Some(r) = net.roles.get(&s).cloned() {
        net.roles.insert(rest, r);
    }
    // 継目・信号機：分けた点より先にあるものは後ろの線路へ
    for loc in net
        .joints
        .values_mut()
        .map(|j| &mut j.loc)
        .chain(net.signals.values_mut().map(|x| &mut x.loc))
    {
        if loc.seg == s && loc.at_m > o + 1e-6 {
            loc.seg = rest;
            loc.at_m -= o;
        }
    }
    let (l1, l2) = (solve_ips(&first)?.total_len, solve_ips(&second)?.total_len);
    net.graph.set_length(s, l1).map_err(track_err)?;
    net.graph.set_length(rest, l2).map_err(track_err)?;
    for loc in net
        .joints
        .values_mut()
        .map(|j| &mut j.loc)
        .chain(net.signals.values_mut().map(|x| &mut x.loc))
    {
        if loc.seg == s {
            loc.at_m = loc.at_m.clamp(0.0, l1);
        } else if loc.seg == rest {
            loc.at_m = loc.at_m.clamp(0.0, l2);
        }
    }
    net.facilities.clamp(s, l1);
    net.facilities.clamp(rest, l2);
    // 分割で線路が短くなったぶん、ホームの範囲と有効長が新しい線路長を超えないよう収める
    for f in net.platforms.values_mut() {
        let limit = if f.segment == s {
            Some(l1)
        } else if f.segment == rest {
            Some(l2)
        } else {
            None
        };
        if let Some(lim) = limit {
            f.to_m = f.to_m.min(lim);
            f.effective_len_m = f.effective_len_m.min(lim);
        }
    }
    net.geom.insert(
        s,
        SegGeom {
            ips: first,
            vips: v1,
            parent: None,
            offset_m: 0.0,
        },
    );
    net.geom.insert(
        rest,
        SegGeom {
            ips: second,
            vips: v2,
            parent: None,
            offset_m: 0.0,
        },
    );
    // 手動の構造物・速度制限
    let mut sid = max_structure_id(net);
    let (keep, moved) = split_ranges(
        net.structures.remove(&s).unwrap_or_default(),
        o,
        |x| (x.from_m, x.to_m),
        |x, f, t| StructureSpan {
            from_m: f,
            to_m: t,
            ..*x
        },
        &mut sid,
    );
    if !keep.is_empty() {
        net.structures.insert(s, keep);
    }
    if !moved.is_empty() {
        net.structures.insert(rest, moved);
    }
    let mut rid = max_speed_id(net);
    let (keep, moved) = split_ranges(
        net.speeds.remove(&s).unwrap_or_default(),
        o,
        |x| (x.from_m, x.to_m),
        |x, f, t| ManualLimit {
            from_m: f,
            to_m: t,
            ..*x
        },
        &mut rid,
    );
    if !keep.is_empty() {
        net.speeds.insert(s, keep);
    }
    if !moved.is_empty() {
        net.speeds.insert(rest, moved);
    }
    // 路線とキロ程の飛び
    for r in net.lines.values_mut() {
        let mut steps = Vec::with_capacity(r.steps.len() + 1);
        for t in &r.steps {
            if t.seg == s {
                match t.dir {
                    Dir::AtoB => steps.extend([
                        *t,
                        Travel {
                            seg: rest,
                            dir: Dir::AtoB,
                        },
                    ]),
                    Dir::BtoA => steps.extend([
                        Travel {
                            seg: rest,
                            dir: Dir::BtoA,
                        },
                        *t,
                    ]),
                }
            } else {
                steps.push(*t);
            }
        }
        r.steps = steps;
        for b in &mut r.breaks {
            if b.seg == s && b.offset_m > o {
                b.seg = rest;
                b.offset_m -= o;
            }
        }
    }
    Ok((n, rest, dir))
}

fn seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

type IdRanges<T> = Vec<(i64, T)>;
/// 既存の線路への接続の分割結果：（分岐点、元の線路、後半、分割点での向き）
type SplitEnd = Option<(NodeId, SegmentId, SegmentId, (f64, f64))>;

/// 区間の列を `o` で分ける（後半は `o` を引く）。またがる区間は2つにし、後半に新しい ID を振る。
fn split_ranges<T: Copy>(
    v: Vec<(i64, T)>,
    o: f64,
    range: impl Fn(&T) -> (f64, f64),
    make: impl Fn(&T, f64, f64) -> T,
    next_id: &mut i64,
) -> (IdRanges<T>, IdRanges<T>) {
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for (id, x) in v {
        let (f, t) = range(&x);
        if t <= o {
            a.push((id, x));
        } else if f >= o {
            b.push((id, make(&x, f - o, t - o)));
        } else {
            a.push((id, make(&x, f, o)));
            *next_id += 1;
            b.push((*next_id, make(&x, 0.0, t - o)));
        }
    }
    (a, b)
}

// ---- 属性 ----

/// 画面から受け取る線路の属性（T-115）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttrsInput {
    /// "1067" | "1435" | "1067,1435" | "762"
    pub gauges: String,
    /// "none" | "dc1500" | "dc750" | "dc600" | "ac20000_50" | "ac20000_60" | "ac25000_60"
    pub electrification: String,
    /// null | "dc_ac" | "ac_frequency" | "ac_phase"
    pub dead_section: Option<String>,
    pub max_speed_kmh: Option<u16>,
    /// 建築限界（null は既定：標準、トンネルは狭小）"reduced" | "standard" | "large"
    #[serde(default)]
    pub clearance: Option<String>,
    /// 許容軸重 [t]（null は線種の既定）
    #[serde(default)]
    pub max_axle_load_t: Option<f64>,
}

impl Default for AttrsInput {
    fn default() -> Self {
        Self {
            gauges: "1067".into(),
            electrification: "dc1500".into(),
            dead_section: None,
            max_speed_kmh: None,
            clearance: None,
            max_axle_load_t: None,
        }
    }
}

impl AttrsInput {
    pub fn to_attrs(&self, class: TrackClass) -> ApiResult<TrackAttrs> {
        Ok(TrackAttrs {
            gauges: gauges_from_str(&self.gauges).map_err(|_| err(218, "軌間が正しくありません"))?,
            electrification: elec_from_str(&self.electrification)
                .map_err(|_| err(218, "電化方式が正しくありません"))?,
            track_class: class,
            max_speed_kmh: self.max_speed_kmh,
            dead_section: dead_from_str(self.dead_section.clone())
                .map_err(|_| err(218, "デッドセクションが正しくありません"))?,
            clearance: match self.clearance.as_deref() {
                None | Some("") => None,
                Some(c) => Some(
                    rail_track::Clearance::from_code(c)
                        .ok_or_else(|| err(218, "建築限界が正しくありません"))?,
                ),
            },
            max_axle_load_t: match self.max_axle_load_t {
                Some(v) if !(5.0..=40.0).contains(&v) || !v.is_finite() => {
                    return Err(err(218, "許容軸重は 5〜40 t にしてください"))
                }
                v => v,
            },
        })
    }
    pub fn from_attrs(a: &TrackAttrs) -> Self {
        Self {
            gauges: crate::network::gauges_to_str(a.gauges),
            electrification: crate::network::elec_to_str(a.electrification),
            dead_section: crate::network::dead_to_str(a.dead_section).map(str::to_string),
            max_speed_kmh: a.max_speed_kmh,
            clearance: a.clearance.map(|c| c.code().to_string()),
            max_axle_load_t: a.max_axle_load_t,
        }
    }
}

/// 画面から受け取る区間（手動の構造物・速度制限）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RangeInput {
    pub from_m: f64,
    pub to_m: f64,
    /// 構造物の種類（構造物のとき）
    #[serde(default)]
    pub kind: Option<String>,
    /// 速度 [km/h]（速度制限のとき）
    #[serde(default)]
    pub v_kmh: Option<f64>,
}

fn structures_from(input: &[RangeInput], len: f64) -> ApiResult<Vec<StructureSpan>> {
    input
        .iter()
        .map(|r| {
            let kind = r
                .kind
                .as_deref()
                .and_then(structure_from_id)
                .ok_or_else(|| err(204, "構造物の種類が正しくありません"))?;
            let (f, t) = (r.from_m.max(0.0), r.to_m.min(len));
            if !(f.is_finite() && t.is_finite() && t > f) {
                return Err(err(219, "区間の始めと終わりが正しくありません"));
            }
            Ok(StructureSpan {
                kind,
                from_m: f,
                to_m: t,
                manual: true,
            })
        })
        .collect()
}

fn speeds_from(input: &[RangeInput], len: f64) -> ApiResult<Vec<ManualLimit>> {
    input
        .iter()
        .map(|r| {
            let v = r
                .v_kmh
                .filter(|v| v.is_finite() && *v >= 5.0 && *v <= 360.0)
                .ok_or_else(|| err(219, "速度は 5〜360 km/h で指定してください"))?;
            let (f, t) = (r.from_m.max(0.0), r.to_m.min(len));
            if !(f.is_finite() && t.is_finite() && t > f) {
                return Err(err(219, "区間の始めと終わりが正しくありません"));
            }
            Ok(ManualLimit {
                from_m: f,
                to_m: t,
                v_kmh: v,
            })
        })
        .collect()
}

// ---- 確定 ----

/// 既存の線路への接続（分岐、T-112）：線路と、その a 端からの距離か、線路の近くの点（地図でクリックした所）。
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Connect {
    pub segment: i64,
    #[serde(default)]
    pub offset_m: Option<f64>,
    #[serde(default)]
    pub lon: Option<f64>,
    #[serde(default)]
    pub lat: Option<f64>,
}

/// 接続の位置（線路の a 端からの距離）。点で指定したときは線路に下ろす（20m 以内）。
fn connect_offset(net: &Network, c: &Connect) -> ApiResult<f64> {
    if let Some(o) = c.offset_m {
        return Ok(o);
    }
    let (Some(lon), Some(lat)) = (c.lon, c.lat) else {
        return Err(err(220, "接続の位置がありません"));
    };
    let h = solve_ips(&net.ips_of(SegmentId::new(c.segment))?)?;
    let p = h.enu.to_local(LonLat::new(lon, lat));
    let (d, o) = nearest_on(&h, p, &h.enu);
    if d > 20.0 {
        return Err(err(
            220,
            format!("接続する点が線路 {} から {d:.0}m 離れています", c.segment),
        ));
    }
    Ok(o)
}

fn away_dir(ips: &[IntersectionPoint], enu: &Enu, at_start: bool) -> (f64, f64) {
    let n = ips.len();
    let (a, b) = if at_start {
        (ips[0].p, ips[1].p)
    } else {
        (ips[n - 1].p, ips[n - 2].p)
    };
    let (ax, ay) = enu.to_local(a);
    let (bx, by) = enu.to_local(b);
    let l = (bx - ax).hypot(by - ay).max(1e-12);
    ((bx - ax) / l, (by - ay) / l)
}

/// 下書きを線路網に加える（確定）。`input.profile.vips` は確定前の検査で決めたもの。
pub fn commit_into(net: &mut Network, input: &CommitInput) -> ApiResult<CommitResult> {
    let p = &input.profile;
    let class = class_from_str(&p.class).map_err(|_| err(203, "線種が正しくありません"))?;
    if !matches!(input.track_count, 1 | 2 | 4) {
        return Err(err(207, "線数は 1・2・4 から選んでください"));
    }
    if (input.connect_start.is_some() || input.connect_end.is_some()) && input.track_count != 1 {
        return Err(err(220, "既存の線路に分岐でつなぐ線路は、単線で確定してください（複線にする所は確定の後に渡り線でつなぎます）"));
    }
    let attrs = input.attrs.to_attrs(class)?;
    let mut center_ips_v = center_ips(&p.ips);
    // 既存の線路への接続：先に分割して、分割点を端にする。
    // 両端が同じ線路を指すときは、距離が大きい側（後ろ側）を先に分割し、
    // 続く手前側の分割で後ろ側の分岐器の脚（a 側）が後半の線路に付け替わるのを反映する。
    let mut ends: [SplitEnd; 2] = [None, None];
    let mut plan: Vec<(usize, SegmentId, f64)> = Vec::new();
    for (k, c) in [input.connect_start, input.connect_end].iter().enumerate() {
        let Some(c) = c else { continue };
        let t = SegmentId::new(c.segment);
        if net.graph.segment(t).is_none() {
            return Err(not_found("線路", c.segment));
        }
        let o = connect_offset(net, c)?;
        plan.push((k, t, o));
    }
    let same_seg = plan.len() == 2 && plan[0].1 == plan[1].1;
    if same_seg {
        if (plan[0].2 - plan[1].2).abs() < 2.0 {
            return Err(err(214, "始点と終点の接続位置が近すぎます"));
        }
        if plan[0].2 < plan[1].2 {
            plan.swap(0, 1);
        }
    }
    for (step, &(k, t, o)) in plan.iter().enumerate() {
        let (n, rest, dir) = split_with_geometry(net, t, o)?;
        let pos = net
            .graph
            .node(n)
            .map(|x| x.pos)
            .ok_or_else(|| not_found("ノード", n.raw()))?;
        let idx = if k == 0 { 0 } else { center_ips_v.len() - 1 };
        center_ips_v[idx].p = pos;
        ends[k] = Some((n, t, rest, dir));
        if same_seg && step == 1 {
            let hi_k = plan[0].0;
            if let Some((hi_n, _, hi_rest, hi_dir)) = ends[hi_k] {
                ends[hi_k] = Some((hi_n, rest, hi_rest, hi_dir));
            }
        }
    }
    let center = solve_ips(&center_ips_v)?;
    let offs = track_offsets(input.track_count, TRACK_SPACING_M);
    let offset_err = |e: rail_geo::offset::OffsetError| err(209, e.to_string());
    let parent_ips = parallel_ips(&center, &center_ips_v, offs[0]).map_err(offset_err)?;
    let parent = solve_ips(&parent_ips)?;
    // 分岐の向きと角度
    for (k, e) in ends.iter().enumerate() {
        let Some((_, _, _, dir)) = e else { continue };
        let away = away_dir(&parent_ips, &parent.enu, k == 0);
        let dot = away.0 * dir.0 + away.1 * dir.1;
        let ang = dot.abs().clamp(-1.0, 1.0).acos().to_degrees();
        if ang > MAX_BRANCH_ANGLE_DEG {
            return Err(err(
                221,
                format!("分岐の角度が {ang:.0}° で大きすぎます（{MAX_BRANCH_ANGLE_DEG:.0}° まで）。分岐器の近くは既存の線路に沿わせてください"),
            ));
        }
    }
    let vips = p.vips.clone().unwrap_or_default();
    let mut seg_ids = Vec::new();
    for (k, off) in offs.iter().enumerate() {
        let rel = off - offs[0];
        let (ips, len) = if k == 0 {
            (parent_ips.clone(), parent.total_len)
        } else {
            let ips = parallel_ips(&parent, &parent_ips, rel).map_err(offset_err)?;
            let len = solve_ips(&ips)?.total_len;
            (ips, len)
        };
        let (Some(first), Some(last)) = (ips.first(), ips.last()) else {
            return Err(err(202, "IP が足りません"));
        };
        let a = match (k, &ends[0]) {
            (0, Some((n, ..))) => *n,
            _ => net.graph.add_node(first.p, NodeKind::BufferStop),
        };
        let b = match (k, &ends[1]) {
            (0, Some((n, ..))) => *n,
            _ => net.graph.add_node(last.p, NodeKind::BufferStop),
        };
        let sid = net.graph.add_segment(a, b, len).map_err(track_err)?;
        net.graph.set_attrs(sid, attrs.clone()).map_err(track_err)?;
        let g = if k == 0 {
            let scale = if center.total_len > 0.0 {
                parent.total_len / center.total_len
            } else {
                1.0
            };
            let v = vips
                .iter()
                .map(|v| VipInput {
                    s_m: if (v.s_m - center.total_len).abs() < 1e-6 {
                        parent.total_len
                    } else {
                        v.s_m * scale
                    },
                    ..*v
                })
                .collect();
            SegGeom {
                ips,
                vips: v,
                parent: None,
                offset_m: 0.0,
            }
        } else {
            SegGeom {
                ips: vec![],
                vips: vec![],
                parent: Some(seg_ids[0]),
                offset_m: rel,
            }
        };
        net.geom.insert(sid, g);
        seg_ids.push(sid);
    }
    let new_s = seg_ids[0];
    // 分岐器（分岐していく側が b なら、a 側が先端）
    for (k, e) in ends.iter().enumerate() {
        let Some((n, t, rest, dir)) = *e else { continue };
        let away = away_dir(&parent_ips, &parent.enu, k == 0);
        let toward_b = away.0 * dir.0 + away.1 * dir.1 > 0.0;
        let (toe, normal) = if toward_b { (t, rest) } else { (rest, t) };
        net.graph
            .set_kind(
                n,
                NodeKind::Switch(SwitchLegs {
                    toe,
                    branches: vec![normal, new_s],
                }),
            )
            .map_err(track_err)?;
        net.switch_numbers.insert(n, DEFAULT_SWITCH_NUMBER);
    }
    // 手動の構造物・速度制限（1本目に付ける）
    let mut sid = max_structure_id(net);
    let st = structures_from(&p.manual_structures_ranges(), parent.total_len)?;
    if !st.is_empty() {
        net.structures.insert(
            new_s,
            st.into_iter()
                .map(|x| {
                    sid += 1;
                    (sid, x)
                })
                .collect(),
        );
    }
    let mut rid = max_speed_id(net);
    let sp = speeds_from(&p.manual_speeds, parent.total_len)?;
    if !sp.is_empty() {
        net.speeds.insert(
            new_s,
            sp.into_iter()
                .map(|x| {
                    rid += 1;
                    (rid, x)
                })
                .collect(),
        );
    }
    // 平面交差（ダイヤモンドクロッシング）
    for other in &p.level_crossings {
        make_level_crossings(net, new_s, SegmentId::new(*other))?;
    }
    // 路線（1本目の線路。平面交差で分かれていればその列）
    let line_id = next_key(&net.lines);
    let steps = chain_from(net, new_s);
    net.lines.insert(
        line_id,
        Route {
            name: format!("路線 {line_id}"),
            steps,
            start_km_m: 0.0,
            breaks: vec![],
        },
    );
    let kind = match input.track_count {
        1 => "単線",
        2 => "複線",
        _ => "複々線",
    };
    let label = format!("線路の確定（{kind} {:.2} km）", center.total_len / 1000.0);
    Ok(CommitResult {
        label,
        segments: seg_ids.iter().map(|s| s.raw()).collect(),
        line_id,
    })
}

/// `s` から a→b に平面交差・普通の接続点を直進でたどった線路の列（確定した線路が交差で分かれたとき用）。
fn chain_from(net: &Network, s: SegmentId) -> Vec<Travel> {
    let mut out = vec![Travel {
        seg: s,
        dir: Dir::AtoB,
    }];
    let mut seen = BTreeSet::from([s]);
    while let Some(last) = out.last().copied() {
        let Some(seg) = net.graph.segment(last.seg) else {
            break;
        };
        let at = if last.dir == Dir::AtoB { seg.b } else { seg.a };
        let next = match net.graph.node(at).map(|n| &n.kind) {
            Some(NodeKind::Crossing(l)) => l.partner(last.seg),
            _ => None,
        };
        let Some(nx) = next.filter(|x| seen.insert(*x)) else {
            break;
        };
        let Some(ns) = net.graph.segment(nx) else { break };
        out.push(Travel {
            seg: nx,
            dir: if ns.a == at { Dir::AtoB } else { Dir::BtoA },
        });
    }
    out
}

fn trace_of_seg(net: &Network, s: SegmentId, enu: &Enu) -> ApiResult<(Trace, Solved)> {
    let h = solve_ips(&net.ips_of(s)?)?;
    let pts = h.polyline(5.0).into_iter().map(|p| enu.to_local(p)).collect();
    Ok((Trace::from_points(pts), h))
}

/// 新しい線路（とその分割片）と相手（とその分割片）の交点を、すべて平面交差にする。
fn make_level_crossings(net: &mut Network, mine: SegmentId, other: SegmentId) -> ApiResult<()> {
    if net.graph.segment(other).is_none() {
        return Err(not_found("線路", other.raw()));
    }
    let enu = Enu::new(
        net.graph
            .node(net.graph.segment(mine).map(|s| s.a).unwrap_or(NodeId::new(0)))
            .map(|n| n.pos)
            .unwrap_or(LonLat::new(135.0, 35.0)),
    );
    let mut mine_set = vec![mine];
    let mut other_set = vec![other];
    for _ in 0..20 {
        let mut found = None;
        'outer: for &m in &mine_set {
            let (tm, _) = trace_of_seg(net, m, &enu)?;
            for &o in &other_set {
                let (to, _) = trace_of_seg(net, o, &enu)?;
                if let Some(c) = plan_crossings(&tm, &to, 1.0).first() {
                    found = Some((m, c.s_a, o, c.s_b));
                    break 'outer;
                }
            }
        }
        let Some((m, sm, o, so)) = found else {
            return Ok(());
        };
        let zm = profile_of(&seg_vips(net, m)).z_at(sm);
        let zo = profile_of(&seg_vips(net, o)).z_at(so);
        if let (Some(a), Some(b)) = (zm, zo) {
            if (a - b).abs() > LEVEL_TOL_M {
                return Err(err(
                    217,
                    format!(
                        "平面交差にするには、交点の高さを相手（{b:.1}m）にそろえてください（いまは {a:.1}m）"
                    ),
                ));
            }
        }
        let (n1, r1, _) = split_with_geometry(net, m, sm)?;
        let (n2, r2, _) = split_with_geometry(net, o, so)?;
        net.graph.join_as_crossing(n1, n2).map_err(track_err)?;
        mine_set.push(r1);
        other_set.push(r2);
    }
    Ok(())
}

// ---- 更新・削除 ----

/// 確定した線路の更新の入力。
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct UpdateInput {
    pub segment: i64,
    pub ips: Vec<IpInput>,
    pub vips: Vec<VipInput>,
    pub class: String,
    #[serde(default)]
    pub attrs: AttrsInput,
    /// 並行線にも同じ属性を付ける
    #[serde(default = "yes")]
    pub attrs_to_group: bool,
    #[serde(default)]
    pub structures: Vec<RangeInput>,
    #[serde(default)]
    pub speeds: Vec<RangeInput>,
    /// 制約無視モード
    #[serde(default)]
    pub relaxed: bool,
}

fn yes() -> bool {
    true
}

/// 端がほかの線路とつながっているか（つながっていれば、その端の IP は動かせない）。
pub(crate) fn end_locked(net: &Network, n: NodeId) -> bool {
    net.graph.segments_at(n).len() > 1
}

/// 確定した線路の線形・縦断・属性・手動の構造物と速度制限を変える。並行線は追従して作り直す。
pub fn update(net: &mut Network, u: &UpdateInput) -> ApiResult<String> {
    let s = SegmentId::new(u.segment);
    let seg = net
        .graph
        .segment(s)
        .cloned()
        .ok_or_else(|| not_found("線路", u.segment))?;
    if net.geom.get(&s).is_some_and(|g| g.parent.is_some()) {
        return Err(err(
            222,
            "並行線は親の線路を編集するか、追従を解除してから編集してください",
        ));
    }
    if u.ips.len() < 2 {
        return Err(err(202, "IP が足りません"));
    }
    let class = class_from_str(&u.class).map_err(|_| err(203, "線種が正しくありません"))?;
    let ips = center_ips(&u.ips);
    for (end, ip) in [(seg.a, ips[0].clone()), (seg.b, ips[ips.len() - 1].clone())] {
        if end_locked(net, end) {
            let at = net.graph.node(end).map(|n| n.pos).unwrap_or(ip.p);
            if at.haversine(&ip.p).0 > 0.05 {
                return Err(err(215, "ほかの線路とつながっている端は動かせません"));
            }
        }
    }
    let h = solve_ips(&ips)?;
    net.graph.set_length(s, h.total_len).map_err(track_err)?;
    for (end, ip) in [(seg.a, ips[0].clone()), (seg.b, ips[ips.len() - 1].clone())] {
        if !end_locked(net, end) {
            net.graph.set_node_pos(end, ip.p).map_err(track_err)?;
        }
    }
    net.geom.insert(
        s,
        SegGeom {
            ips: ips.clone(),
            vips: u.vips.clone(),
            parent: None,
            offset_m: 0.0,
        },
    );
    let attrs = u.attrs.to_attrs(class)?;
    net.graph.set_attrs(s, attrs.clone()).map_err(track_err)?;
    // 並行線：長さと端の位置を作り直す
    for c in children_of(net, s) {
        let cips = net.ips_of(c)?;
        let ch = solve_ips(&cips)?;
        net.graph.set_length(c, ch.total_len).map_err(track_err)?;
        if let Some(cs) = net.graph.segment(c).cloned() {
            for (end, ip) in [(cs.a, cips[0].clone()), (cs.b, cips[cips.len() - 1].clone())] {
                if !end_locked(net, end) {
                    net.graph.set_node_pos(end, ip.p).map_err(track_err)?;
                }
            }
        }
        if u.attrs_to_group {
            net.graph.set_attrs(c, attrs.clone()).map_err(track_err)?;
        } else if let Some(mut a) = net.graph.segment(c).map(|x| x.attrs.clone()) {
            a.track_class = class;
            net.graph.set_attrs(c, a).map_err(track_err)?;
        }
    }
    let mut sid = max_structure_id(net);
    let st = structures_from(&u.structures, h.total_len)?;
    net.structures.remove(&s);
    if !st.is_empty() {
        net.structures.insert(
            s,
            st.into_iter()
                .map(|x| {
                    sid += 1;
                    (sid, x)
                })
                .collect(),
        );
    }
    let mut rid = max_speed_id(net);
    let sp = speeds_from(&u.speeds, h.total_len)?;
    net.speeds.remove(&s);
    if !sp.is_empty() {
        net.speeds.insert(
            s,
            sp.into_iter()
                .map(|x| {
                    rid += 1;
                    (rid, x)
                })
                .collect(),
        );
    }
    crate::station::check_platforms_fit(net)?;
    net.facilities.clamp(s, h.total_len);
    Ok(format!("線路 {} の変更", u.segment))
}

/// 線路を消す。親を消すと並行線もいっしょに消える。端の分岐器・平面交差は、残った本数に合わせて直す。
pub fn delete(net: &mut Network, s: SegmentId) -> ApiResult<String> {
    if net.graph.segment(s).is_none() {
        return Err(not_found("線路", s.raw()));
    }
    let mut group = vec![s];
    if net.geom.get(&s).is_some_and(|g| g.parent.is_none()) {
        group.extend(children_of(net, s));
    }
    let touched: BTreeSet<NodeId> = group
        .iter()
        .filter_map(|x| net.graph.segment(*x))
        .flat_map(|x| [x.a, x.b])
        .collect();
    let before = net.graph.clone();
    for x in &group {
        net.geom.remove(x);
        net.structures.remove(x);
        net.speeds.remove(x);
        net.roles.remove(x);
        net.platforms.retain(|_, f| f.segment != *x);
        net.facilities.remove_track(*x);
        net.joints.retain(|_, j| j.loc.seg != *x);
        net.signals.retain(|_, g| g.loc.seg != *x);
        net.block_cfg.remove(x);
    }
    net.graph.remove_segments(&group).map_err(track_err)?;
    for n in touched {
        normalize_node(net, n)?;
    }
    // 路線：消えた線路を除き、途切れたら分ける
    let gone: BTreeSet<SegmentId> = group.iter().copied().collect();
    let mut next_line = next_key(&net.lines);
    let old = std::mem::take(&mut net.lines);
    for (id, r) in old {
        let color = net.line_colors.remove(&id).flatten();
        let mut parts: Vec<Vec<Travel>> = vec![vec![]];
        for t in r.steps.iter().filter(|t| !gone.contains(&t.seg)) {
            let cont = parts
                .last()
                .and_then(|p| p.last())
                .is_none_or(|prev| net.graph.next(*prev).contains(t));
            if !cont {
                parts.push(vec![]);
            }
            if let Some(p) = parts.last_mut() {
                p.push(*t);
            }
        }
        for (k, steps) in parts.into_iter().filter(|p| !p.is_empty()).enumerate() {
            let lid = if k == 0 {
                id
            } else {
                next_line += 1;
                next_line - 1
            };
            let segs: BTreeSet<SegmentId> = steps.iter().map(|t| t.seg).collect();
            let mut route = Route {
                name: if k == 0 {
                    r.name.clone()
                } else {
                    format!("{}（{}）", r.name, k + 1)
                },
                steps,
                start_km_m: r.start_km_m,
                breaks: r
                    .breaks
                    .iter()
                    .filter(|b| segs.contains(&b.seg))
                    .copied()
                    .collect(),
            };
            if k > 0 {
                // 分かれた後ろの部分は、元のキロ程を続ける
                route.start_km_m = r
                    .km_at(
                        &before,
                        route.steps[0].seg,
                        if route.steps[0].dir == Dir::AtoB {
                            0.0
                        } else {
                            f64::MAX
                        },
                    )
                    .unwrap_or(r.start_km_m);
            }
            net.lines.insert(lid, route);
            net.line_colors.insert(lid, color.clone());
        }
    }
    Ok(if group.len() > 1 {
        format!("線路 {} と並行線の削除", s.raw())
    } else {
        format!("線路 {} の削除", s.raw())
    })
}

/// 線路が減ったノードを直す：0本なら消す、1本なら車止め、2本なら普通の接続点。
fn normalize_node(net: &mut Network, n: NodeId) -> ApiResult<()> {
    let Some(node) = net.graph.node(n).cloned() else {
        return Ok(());
    };
    let segs = net.graph.segments_at(n);
    match segs.len() {
        0 => {
            net.graph.remove_node(n).map_err(track_err)?;
            net.switch_numbers.remove(&n);
            net.switch_speeds.remove(&n);
        }
        1 => {
            net.graph.set_kind(n, NodeKind::BufferStop).map_err(track_err)?;
            net.switch_numbers.remove(&n);
            net.switch_speeds.remove(&n);
        }
        2 if matches!(node.kind, NodeKind::Switch(_) | NodeKind::Crossing(_)) => {
            net.graph.set_kind(n, NodeKind::Plain).map_err(track_err)?;
            net.switch_numbers.remove(&n);
            net.switch_speeds.remove(&n);
        }
        _ => {}
    }
    Ok(())
}

// ---- 渡り線 ----

/// 渡り線の入力：線路 `from` の a から `at_m` の所から、隣の線路 `to` へ。`reverse` なら b→a に走る列車用。
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct CrossoverInput {
    pub from: i64,
    pub to: i64,
    pub at_m: f64,
    #[serde(default)]
    pub reverse: bool,
    #[serde(default = "ten")]
    pub number: u8,
}

fn ten() -> u8 {
    DEFAULT_SWITCH_NUMBER
}

/// 線形 `h` の上で点 `p`（局所平面 `enu`）に最も近い所：（距離、そこまでの線路の距離）。1m 間隔で調べる。
fn nearest_on(h: &Solved, p: (f64, f64), enu: &Enu) -> (f64, f64) {
    let n = h.total_len.ceil().max(1.0) as usize;
    let mut best = (f64::INFINITY, 0.0);
    for i in 0..=n {
        let s = (i as f64).min(h.total_len);
        let (x, y, _) = h.pose_at(s);
        let (qx, qy) = enu.to_local(h.enu.to_lonlat(x, y));
        let d = (qx - p.0).hypot(qy - p.1);
        if d < best.0 {
            best = (d, s);
        }
    }
    best
}

/// 渡り線（片渡り）を入れる。両渡りは向きを変えてもう1組入れる。返り値は渡り線の線路。
pub fn crossover(net: &mut Network, c: &CrossoverInput) -> ApiResult<(String, i64)> {
    let (a, b) = (SegmentId::new(c.from), SegmentId::new(c.to));
    if a == b {
        return Err(err(223, "渡り線は別の線路との間に置いてください"));
    }
    if !(4..=40).contains(&c.number) {
        return Err(err(224, "番数は 4〜40 で指定してください"));
    }
    if !c.at_m.is_finite() {
        return Err(err(223, "渡り線の位置が正しくありません"));
    }
    let ha = solve_ips(&net.ips_of(a)?)?;
    let hb = solve_ips(&net.ips_of(b)?)?;
    let enu = ha.enu;
    let (x0, y0, hd) = ha.pose_at(c.at_m);
    let (d, _) = nearest_on(&hb, (x0, y0), &enu);
    if !(1.0..=30.0).contains(&d) {
        return Err(err(
            223,
            format!("隣の線路までの間隔 {d:.1}m では渡り線を置けません（1〜30m）"),
        ));
    }
    let len_along = (d * f64::from(c.number)).max(20.0);
    let at2 = if c.reverse {
        c.at_m - len_along
    } else {
        c.at_m + len_along
    };
    if at2 <= 1.0 || at2 >= ha.total_len - 1.0 {
        return Err(err(223, "渡り線が線路の端からはみ出します"));
    }
    let (x1, y1, _) = ha.pose_at(at2);
    let (_, o_b) = nearest_on(&hb, (x1, y1), &enu);
    // 向きが同じか
    let (_, _, hd_b) = hb.pose_at(o_b);
    if (hd.cos() * hd_b.cos() + hd.sin() * hd_b.sin()) < 0.5 {
        return Err(err(223, "向きが違う線路には渡り線を置けません"));
    }
    let za = profile_of(&seg_vips(net, a)).z_at(c.at_m);
    let zb = profile_of(&seg_vips(net, b)).z_at(o_b);
    let (n1, rest_a, _) = split_with_geometry(net, a, c.at_m)?;
    let (n2, rest_b, _) = split_with_geometry(net, b, o_b)?;
    let (p1, p2) = (
        net.graph
            .node(n1)
            .map(|n| n.pos)
            .ok_or_else(|| not_found("ノード", n1.raw()))?,
        net.graph
            .node(n2)
            .map(|n| n.pos)
            .ok_or_else(|| not_found("ノード", n2.raw()))?,
    );
    let len = p1.haversine(&p2).0.max(1.0);
    let x = net.graph.add_segment(n1, n2, len).map_err(track_err)?;
    let attrs = net.graph.segment(a).map(|s| s.attrs.clone()).unwrap_or_default();
    net.graph.set_attrs(x, attrs).map_err(track_err)?;
    let ip = |p: LonLat| IntersectionPoint {
        p,
        radius_m: None,
        mode: RadiusMode::Auto,
        transition: Transition::Auto,
    };
    let vips = match (za, zb) {
        (Some(za), Some(zb)) => vec![
            VipInput {
                s_m: 0.0,
                z_m: za,
                rv_m: None,
            },
            VipInput {
                s_m: len,
                z_m: zb,
                rv_m: None,
            },
        ],
        _ => vec![],
    };
    net.geom.insert(
        x,
        SegGeom {
            ips: vec![ip(p1), ip(p2)],
            vips,
            parent: None,
            offset_m: 0.0,
        },
    );
    let (k1, k2) = if c.reverse {
        // b→a に走る列車：A では先（rest_a）から来て渡る、B では手前（b）へ出る
        (
            SwitchLegs {
                toe: rest_a,
                branches: vec![a, x],
            },
            SwitchLegs {
                toe: b,
                branches: vec![rest_b, x],
            },
        )
    } else {
        (
            SwitchLegs {
                toe: a,
                branches: vec![rest_a, x],
            },
            SwitchLegs {
                toe: rest_b,
                branches: vec![b, x],
            },
        )
    };
    net.graph.set_kind(n1, NodeKind::Switch(k1)).map_err(track_err)?;
    net.graph.set_kind(n2, NodeKind::Switch(k2)).map_err(track_err)?;
    net.switch_numbers.insert(n1, c.number);
    net.switch_numbers.insert(n2, c.number);
    Ok((format!("渡り線の追加（線路 {} → {}）", c.from, c.to), x.raw()))
}

/// 分岐器の番数を変える。
pub fn set_switch_number(net: &mut Network, node: i64, number: u8) -> ApiResult<String> {
    let n = NodeId::new(node);
    if !matches!(net.graph.node(n).map(|x| &x.kind), Some(NodeKind::Switch(_))) {
        return Err(not_found("分岐器", node));
    }
    if !(4..=40).contains(&number) {
        return Err(err(224, "番数は 4〜40 で指定してください"));
    }
    net.switch_numbers.insert(n, number);
    Ok(format!("分岐器 {node} を {number} 番に"))
}

// ---- 路線 ----

/// 路線の変更の入力（T-116）。キロ程の飛びは路線の起点からの距離で指定する。
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LineInput {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    pub start_km_m: f64,
    #[serde(default)]
    pub breaks: Vec<BreakInput>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BreakInput {
    pub distance_m: f64,
    pub km_m: f64,
}

pub fn update_line(net: &mut Network, l: &LineInput) -> ApiResult<String> {
    let name = l.name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(err(225, "路線名は 1〜60 文字にしてください"));
    }
    if !l.start_km_m.is_finite() || l.start_km_m.abs() > 1.0e7 {
        return Err(err(225, "起点キロ程が正しくありません"));
    }
    if let Some(c) = &l.color {
        let ok = c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit());
        if !ok {
            return Err(err(225, "色は #RRGGBB で指定してください"));
        }
    }
    let graph = net.graph.clone();
    let r = net.lines.get_mut(&l.id).ok_or_else(|| not_found("路線", l.id))?;
    let mut breaks = Vec::new();
    for b in &l.breaks {
        if !(b.distance_m.is_finite() && b.km_m.is_finite()) || b.distance_m < -1e-6 {
            return Err(err(225, "キロ程の飛びが正しくありません"));
        }
        // 路線の起点からの距離 → 線路とその a 端からの距離
        let mut d = 0.0;
        let mut placed = None;
        for t in &r.steps {
            let len = graph.segment(t.seg).map(|s| s.length_m).unwrap_or(0.0);
            if b.distance_m <= d + len + 1e-6 {
                let within = (b.distance_m - d).max(0.0);
                placed = Some(KmBreak {
                    seg: t.seg,
                    offset_m: if t.dir == Dir::AtoB { within } else { len - within },
                    km_m: b.km_m,
                });
                break;
            }
            d += len;
        }
        breaks.push(placed.ok_or_else(|| {
            err(
                225,
                format!("キロ程の飛びの位置 {:.0}m が路線の外です", b.distance_m),
            )
        })?);
    }
    r.name = name.to_string();
    r.start_km_m = l.start_km_m;
    r.breaks = breaks;
    net.line_colors.insert(l.id, l.color.clone());
    Ok(format!("路線 {} の変更", l.id))
}

// ---- 選んだ線路の詳細（編集画面用） ----

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SegDetail {
    pub id: i64,
    pub parent: Option<i64>,
    pub children: Vec<i64>,
    pub offset_m: f64,
    pub length_m: f64,
    pub ips: Vec<IpInput>,
    pub vips: Vec<VipInput>,
    pub class: &'static str,
    pub attrs: AttrsInput,
    pub structures: Vec<RangeInput>,
    pub speeds: Vec<RangeInput>,
    /// 端がほかとつながっていて動かせない
    pub start_locked: bool,
    pub end_locked: bool,
    /// この線路を通る路線
    pub lines: Vec<i64>,
    /// 端の分岐器（ノード ID、番数）
    pub switches: Vec<(i64, u8)>,
    /// この線路が分岐器の分岐側（反位）なら、その区間（制限速度の計算用、T-110）
    pub switch_zones: Vec<crate::profile::SwitchZoneInput>,
}

/// 分岐器の分岐側を通る区間の長さ [m]（分岐器のリード長の目安）
const SWITCH_ZONE_M: f64 = 30.0;

pub(crate) fn switch_zones(net: &Network, s: SegmentId) -> Vec<crate::profile::SwitchZoneInput> {
    let Some(seg) = net.graph.segment(s) else {
        return vec![];
    };
    let mut out = Vec::new();
    for (end, at_a) in [(seg.a, true), (seg.b, false)] {
        let Some(NodeKind::Switch(legs)) = net.graph.node(end).map(|n| &n.kind) else {
            continue;
        };
        // 分岐側（反位）は2本目の脚。先端の脚は、どちらへ行くかで速度が変わるので制限しない
        if legs.branches.get(1) != Some(&s) {
            continue;
        }
        let n = net
            .switch_numbers
            .get(&end)
            .copied()
            .unwrap_or(DEFAULT_SWITCH_NUMBER);
        let l = SWITCH_ZONE_M.min(seg.length_m);
        let (f, t) = if at_a {
            (0.0, l)
        } else {
            (seg.length_m - l, seg.length_m)
        };
        out.push(crate::profile::SwitchZoneInput {
            from_m: f,
            to_m: t,
            number: n,
            speed_kmh: net.switch_speeds.get(&end).copied(),
        });
    }
    out
}

pub fn detail(net: &Network, s: SegmentId) -> ApiResult<SegDetail> {
    let seg = net.graph.segment(s).ok_or_else(|| not_found("線路", s.raw()))?;
    let g = net.geom.get(&s).ok_or_else(|| not_found("線路", s.raw()))?;
    let ips = net.ips_of(s)?;
    let switches = [seg.a, seg.b]
        .iter()
        .filter(|n| matches!(net.graph.node(**n).map(|x| &x.kind), Some(NodeKind::Switch(_))))
        .map(|n| {
            (
                n.raw(),
                net.switch_numbers
                    .get(n)
                    .copied()
                    .unwrap_or(DEFAULT_SWITCH_NUMBER),
            )
        })
        .collect();
    Ok(SegDetail {
        id: s.raw(),
        parent: g.parent.map(|p| p.raw()),
        children: children_of(net, s).iter().map(|c| c.raw()).collect(),
        offset_m: g.offset_m,
        length_m: seg.length_m,
        ips: to_input(&ips),
        vips: seg_vips(net, s),
        class: crate::network::class_to_str(seg.attrs.track_class),
        attrs: AttrsInput::from_attrs(&seg.attrs),
        structures: net
            .structures
            .get(&s)
            .into_iter()
            .flatten()
            .map(|(_, x)| RangeInput {
                from_m: x.from_m,
                to_m: x.to_m,
                kind: Some(structure_id(x.kind).into()),
                v_kmh: None,
            })
            .collect(),
        speeds: net
            .speeds
            .get(&s)
            .into_iter()
            .flatten()
            .map(|(_, x)| RangeInput {
                from_m: x.from_m,
                to_m: x.to_m,
                kind: None,
                v_kmh: Some(x.v_kmh),
            })
            .collect(),
        start_locked: end_locked(net, seg.a),
        end_locked: end_locked(net, seg.b),
        lines: net
            .lines
            .iter()
            .filter(|(_, r)| r.steps.iter().any(|t| t.seg == s))
            .map(|(k, _)| *k)
            .collect(),
        switches,
        switch_zones: switch_zones(net, s),
    })
}

/// 線路網から、指定した線路の組（親と並行線）を除いたもの（自分自身との交差を調べないため）。
pub fn without_group(net: &Network, s: SegmentId) -> Network {
    let mut n = net.clone();
    let mut group = vec![s];
    group.extend(children_of(net, s));
    for x in &group {
        n.geom.remove(x);
    }
    let _ = n.graph.remove_segments(&group);
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::ProfileInput;

    fn enu() -> Enu {
        Enu::new(LonLat::new(139.70, 35.60))
    }

    /// 局所平面の座標 [m] の IP
    fn ip(x: f64, y: f64) -> IpInput {
        let p = enu().to_lonlat(x, y);
        IpInput {
            lon: p.lon,
            lat: p.lat,
            radius_m: None,
            transition: true,
        }
    }

    fn flat(len: f64, z: f64) -> Vec<VipInput> {
        vec![
            VipInput {
                s_m: 0.0,
                z_m: z,
                rv_m: None,
            },
            VipInput {
                s_m: len,
                z_m: z,
                rv_m: None,
            },
        ]
    }

    fn commit(net: &mut Network, ips: Vec<IpInput>, count: u8, z: f64) -> CommitResult {
        let len = solve_ips(&center_ips(&ips)).map(|h| h.total_len).unwrap_or(0.0);
        let input = CommitInput {
            profile: ProfileInput {
                ips,
                vips: Some(flat(len, z)),
                class: "main".into(),
                track_count: count,
                ..Default::default()
            },
            track_count: count,
            ..Default::default()
        };
        commit_into(net, &input).unwrap_or_else(|e| panic!("{e:?}"))
    }

    fn ok(net: &Network) {
        assert!(net.graph.validate().is_empty(), "{:?}", net.graph.validate());
        for r in net.lines.values() {
            assert_eq!(r.validate(&net.graph), Ok(()), "{r:?}");
        }
    }

    #[test]
    fn branch_from_existing_line() {
        let mut net = Network::default();
        let a = commit(&mut net, vec![ip(0.0, 0.0), ip(3000.0, 0.0)], 1, 0.0);
        let main = SegmentId::new(a.segments[0]);
        // 1000m の所から、北東へ浅い角度（約 11°）で分かれる支線
        let input = CommitInput {
            profile: ProfileInput {
                ips: vec![ip(1000.0, 0.0), ip(2000.0, 200.0), ip(2500.0, 1500.0)],
                vips: Some(flat(2500.0, 0.0)),
                class: "main".into(),
                track_count: 1,
                ..Default::default()
            },
            track_count: 1,
            connect_start: Some(Connect {
                segment: main.raw(),
                offset_m: Some(1000.0),
                ..Default::default()
            }),
            ..Default::default()
        };
        let b = commit_into(&mut net, &input).unwrap_or_else(|e| panic!("{e:?}"));
        ok(&net);
        let branch = SegmentId::new(b.segments[0]);
        // 本線は 1000m と 2000m に分かれ、分岐器の先端は a 側
        assert_eq!(net.graph.segment(main).map(|s| s.length_m.round()), Some(1000.0));
        let sw = net.graph.segment(branch).map(|s| s.a).unwrap_or(NodeId::new(0));
        let Some(NodeKind::Switch(legs)) = net.graph.node(sw).map(|n| n.kind.clone()) else {
            panic!("分岐器がない")
        };
        assert_eq!(legs.toe, main);
        assert_eq!(net.switch_numbers.get(&sw), Some(&DEFAULT_SWITCH_NUMBER));
        // 本線の路線は2本の線路になり、キロ程は変わらない
        let line = &net.lines[&a.line_id];
        assert_eq!(line.steps.len(), 2);
        assert!((line.length(&net.graph) - 3000.0).abs() < 0.01);
        // 本線の起点から支線の終点まで、路線をまたいで行ける
        assert!(net
            .graph
            .route(
                Travel {
                    seg: main,
                    dir: Dir::AtoB
                },
                branch
            )
            .is_some());
        // 分岐の端はほかとつながっているので動かせない
        let d = detail(&net, branch).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(d.start_locked && !d.end_locked);
        let mut u = UpdateInput {
            segment: branch.raw(),
            ips: vec![ip(1100.0, 0.0), ip(2000.0, 200.0), ip(2500.0, 1500.0)],
            vips: flat(2500.0, 0.0),
            class: "main".into(),
            attrs: AttrsInput::default(),
            attrs_to_group: true,
            structures: vec![],
            speeds: vec![],
            relaxed: false,
        };
        assert_eq!(
            update(&mut net, &u).err().map(|e| e.code),
            Some("E-TRK-215".into())
        );
        // 自由な端は動かせる
        u.ips = vec![d.ips[0].clone(), ip(2000.0, 200.0), ip(2600.0, 1800.0)];
        update(&mut net, &u).unwrap_or_else(|e| panic!("{e:?}"));
        ok(&net);
        // 支線を消すと、分岐器は普通の接続点に戻る
        delete(&mut net, branch).unwrap_or_else(|e| panic!("{e:?}"));
        ok(&net);
        assert_eq!(net.graph.node(sw).map(|n| n.kind.clone()), Some(NodeKind::Plain));
        assert_eq!(net.lines.len(), 1);
    }

    #[test]
    fn branch_errors() {
        let mut net = Network::default();
        let a = commit(
            &mut net,
            vec![ip(0.0, 0.0), ip(2000.0, 0.0), ip(3000.0, 1000.0)],
            1,
            0.0,
        );
        let main = a.segments[0];
        let mut input = CommitInput {
            profile: ProfileInput {
                ips: vec![ip(300.0, 0.0), ip(300.0, 1500.0)],
                vips: Some(flat(1500.0, 0.0)),
                class: "main".into(),
                track_count: 1,
                ..Default::default()
            },
            track_count: 1,
            connect_start: Some(Connect {
                segment: main,
                offset_m: Some(300.0),
                ..Default::default()
            }),
            ..Default::default()
        };
        // 直角に分かれる
        assert_eq!(
            commit_into(&mut net.clone(), &input).err().map(|e| e.code),
            Some("E-TRK-221".into())
        );
        // 曲線の途中
        let len = net
            .graph
            .segment(SegmentId::new(main))
            .map(|s| s.length_m)
            .unwrap_or(0.0);
        input.connect_start = Some(Connect {
            segment: main,
            offset_m: Some(len - 900.0),
            ..Default::default()
        });
        assert_eq!(
            commit_into(&mut net.clone(), &input).err().map(|e| e.code),
            Some("E-TRK-214".into())
        );
        // 複線では分岐でつなげない
        input.track_count = 2;
        assert_eq!(
            commit_into(&mut net.clone(), &input).err().map(|e| e.code),
            Some("E-TRK-220".into())
        );
    }

    #[test]
    fn crossover_and_detach_on_double_track() {
        let mut net = Network::default();
        let r = commit(&mut net, vec![ip(0.0, 0.0), ip(4000.0, 0.0)], 2, 0.0);
        let (t1, t2) = (SegmentId::new(r.segments[0]), SegmentId::new(r.segments[1]));
        assert_eq!(net.geom[&t2].parent, Some(t1));
        let (_, x) = crossover(
            &mut net,
            &CrossoverInput {
                from: t1.raw(),
                to: t2.raw(),
                at_m: 1500.0,
                reverse: false,
                number: 10,
            },
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        ok(&net);
        let x = SegmentId::new(x);
        // 渡り線を入れた組は、並行線の追従を解除している
        assert!(net.geom.values().all(|g| g.parent.is_none()));
        // 1本目の起点から、渡り線を通って2本目の終端へ
        let t2_tail = net
            .graph
            .segments()
            .filter(|s| s.id != x)
            .find(|s| s.b == net.graph.segment(t2).map(|q| q.b).unwrap_or(NodeId::new(0)) || false)
            .map(|s| s.id);
        let _ = t2_tail;
        let route = net
            .graph
            .route(
                Travel {
                    seg: t1,
                    dir: Dir::AtoB,
                },
                x,
            )
            .unwrap_or_default();
        assert_eq!(route.last().map(|t| t.seg), Some(x));
        let after_x = net.graph.next(Travel {
            seg: x,
            dir: Dir::AtoB,
        });
        assert_eq!(after_x.len(), 1, "渡った先は2本目の先へ");
        // 渡り線の長さは線間 4m × 10番 ≒ 40m
        assert!((net.graph.segment(x).map(|s| s.length_m).unwrap_or(0.0) - 40.2).abs() < 1.0);
        // 逆向き（b→a）の片渡りをもう1組で両渡り
        crossover(
            &mut net,
            &CrossoverInput {
                from: t1.raw(),
                to: t2.raw(),
                at_m: 1000.0,
                reverse: true,
                number: 10,
            },
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        ok(&net);
        assert_eq!(
            net.graph
                .nodes()
                .filter(|n| matches!(n.kind, NodeKind::Switch(_)))
                .count(),
            4
        );
        // 曲がった向きの間違い
        assert_eq!(
            crossover(
                &mut net,
                &CrossoverInput {
                    from: t1.raw(),
                    to: t1.raw(),
                    at_m: 500.0,
                    reverse: false,
                    number: 10
                }
            )
            .err()
            .map(|e| e.code),
            Some("E-TRK-223".into())
        );
    }

    #[test]
    fn detach_keeps_geometry() {
        let mut net = Network::default();
        let r = commit(
            &mut net,
            vec![ip(0.0, 0.0), ip(3000.0, 0.0), ip(5000.0, 2000.0)],
            2,
            0.0,
        );
        let child = SegmentId::new(r.segments[1]);
        let before = solve_ips(&net.ips_of(child).unwrap_or_default())
            .map(|h| h.total_len)
            .unwrap_or(0.0);
        assert!(detach(&mut net, child).unwrap_or(false));
        assert!(net.geom[&child].parent.is_none() && net.geom[&child].ips.len() == 3);
        let after = solve_ips(&net.geom[&child].ips)
            .map(|h| h.total_len)
            .unwrap_or(0.0);
        assert!((before - after).abs() < 1e-6, "{before} {after}");
        assert!(!net.geom[&child].vips.is_empty(), "縦断も引き継ぐ");
        // 2回目は何もしない
        assert!(!detach(&mut net, child).unwrap_or(true));
        // 親を消すと、独立した線路は残る
        delete(&mut net, SegmentId::new(r.segments[0])).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(net.graph.segment(child).is_some());
        ok(&net);
    }

    #[test]
    fn level_crossing_on_commit() {
        let mut net = Network::default();
        let ew = commit(&mut net, vec![ip(0.0, 0.0), ip(4000.0, 0.0)], 1, 0.0);
        let ew_s = ew.segments[0];
        let mut input = CommitInput {
            profile: ProfileInput {
                ips: vec![ip(2000.0, -1500.0), ip(2000.0, 1500.0)],
                vips: Some(flat(3000.0, 3.0)),
                class: "main".into(),
                track_count: 1,
                level_crossings: vec![ew_s],
                ..Default::default()
            },
            track_count: 1,
            ..Default::default()
        };
        // 高さが 3m 違うと平面交差にできない
        assert_eq!(
            commit_into(&mut net.clone(), &input).err().map(|e| e.code),
            Some("E-TRK-217".into())
        );
        input.profile.vips = Some(flat(3000.0, 0.0));
        let ns = commit_into(&mut net, &input).unwrap_or_else(|e| panic!("{e:?}"));
        ok(&net);
        let x = net
            .graph
            .nodes()
            .find(|n| matches!(n.kind, NodeKind::Crossing(_)))
            .map(|n| n.id);
        assert!(x.is_some(), "平面交差のノード");
        // 南北の路線は交差をまたいで2本、東西の路線も2本に分かれる
        assert_eq!(net.lines[&ns.line_id].steps.len(), 2);
        assert_eq!(net.lines[&ew.line_id].steps.len(), 2);
        assert!((net.lines[&ew.line_id].length(&net.graph) - 4000.0).abs() < 0.01);
        // 交差では曲がれない
        let ns_first = SegmentId::new(ns.segments[0]);
        let ew_first = SegmentId::new(ew_s);
        assert!(net
            .graph
            .route(
                Travel {
                    seg: ns_first,
                    dir: Dir::AtoB
                },
                ew_first
            )
            .is_none());
        // 南北の線を消すと、交差は普通の接続点に戻る
        let ns_second = net.lines[&ns.line_id].steps[1].seg;
        delete(&mut net, ns_first).unwrap_or_else(|e| panic!("{e:?}"));
        delete(&mut net, ns_second).unwrap_or_else(|e| panic!("{e:?}"));
        ok(&net);
        assert_eq!(
            x.and_then(|x| net.graph.node(x)).map(|n| n.kind.clone()),
            Some(NodeKind::Plain)
        );
    }

    #[test]
    fn line_edit_and_split_lines_on_delete() {
        let mut net = Network::default();
        let a = commit(&mut net, vec![ip(0.0, 0.0), ip(3000.0, 0.0)], 1, 0.0);
        let mut li = LineInput {
            id: a.line_id,
            name: " 東西線 ".into(),
            color: Some("#1f4e79".into()),
            start_km_m: 10_000.0,
            breaks: vec![BreakInput {
                distance_m: 2000.0,
                km_m: 20_000.0,
            }],
        };
        update_line(&mut net, &li).unwrap_or_else(|e| panic!("{e:?}"));
        let r = &net.lines[&a.line_id];
        assert_eq!(r.name, "東西線");
        assert_eq!(r.km_at_distance(&net.graph, 1000.0), 11_000.0);
        assert_eq!(r.km_at_distance(&net.graph, 2500.0), 20_500.0);
        // 線形を変えても、飛びは線路上の位置に付いている
        li.color = Some("red".into());
        assert_eq!(
            update_line(&mut net, &li).err().map(|e| e.code),
            Some("E-TRK-225".into())
        );
        li.color = None;
        li.breaks = vec![BreakInput {
            distance_m: 9000.0,
            km_m: 0.0,
        }];
        assert_eq!(
            update_line(&mut net, &li).err().map(|e| e.code),
            Some("E-TRK-225".into())
        );
        // 真ん中に交差を入れてから片方を消すと、路線は2つに分かれる（後ろはキロ程が続く）
        let mut net2 = Network::default();
        let ew = commit(&mut net2, vec![ip(0.0, 0.0), ip(4000.0, 0.0)], 1, 0.0);
        let main = SegmentId::new(ew.segments[0]);
        let (_, rest, _) = split_with_geometry(&mut net2, main, 1000.0).unwrap_or_else(|e| panic!("{e:?}"));
        let (_, rest2, _) = split_with_geometry(&mut net2, rest, 1000.0).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(net2.lines[&ew.line_id].steps.len(), 3);
        delete(&mut net2, rest).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(net2.lines.len(), 2);
        let tail = net2
            .lines
            .values()
            .find(|r| r.steps[0].seg == rest2)
            .cloned()
            .unwrap_or_else(|| panic!());
        assert!((tail.start_km_m - 2000.0).abs() < 0.01, "{}", tail.start_km_m);
        assert!(tail.name.contains('2'));
    }

    #[test]
    fn manual_structures_and_speeds_split_with_segment() {
        let mut net = Network::default();
        let a = commit(&mut net, vec![ip(0.0, 0.0), ip(3000.0, 0.0)], 1, 0.0);
        let s = SegmentId::new(a.segments[0]);
        let u = UpdateInput {
            segment: s.raw(),
            ips: detail(&net, s).map(|d| d.ips).unwrap_or_default(),
            vips: flat(3000.0, 0.0),
            class: "submain".into(),
            attrs: AttrsInput {
                gauges: "1067,1435".into(),
                electrification: "ac20000_50".into(),
                dead_section: None,
                max_speed_kmh: Some(90),
                clearance: None,
                max_axle_load_t: None,
            },
            attrs_to_group: true,
            structures: vec![RangeInput {
                from_m: 500.0,
                to_m: 1500.0,
                kind: Some("viaduct".into()),
                v_kmh: None,
            }],
            speeds: vec![RangeInput {
                from_m: 800.0,
                to_m: 1200.0,
                kind: None,
                v_kmh: Some(45.0),
            }],
            relaxed: false,
        };
        update(&mut net, &u).unwrap_or_else(|e| panic!("{e:?}"));
        let d = detail(&net, s).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(
            (d.class, d.attrs.gauges.as_str(), d.attrs.electrification.as_str()),
            ("submain", "1067,1435", "ac20000_50")
        );
        assert_eq!(d.structures.len(), 1);
        // 1000m で分けると、またがる区間は前後に分かれる
        let (_, rest, _) = split_with_geometry(&mut net, s, 1000.0).unwrap_or_else(|e| panic!("{e:?}"));
        let d1 = detail(&net, s).unwrap_or_else(|e| panic!("{e:?}"));
        let d2 = detail(&net, rest).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!((d1.structures[0].from_m, d1.structures[0].to_m), (500.0, 1000.0));
        assert_eq!((d2.structures[0].from_m, d2.structures[0].to_m), (0.0, 500.0));
        assert_eq!(
            (d2.speeds[0].from_m, d2.speeds[0].to_m, d2.speeds[0].v_kmh),
            (0.0, 200.0, Some(45.0))
        );
        assert_eq!(d2.attrs.electrification, "ac20000_50", "属性も引き継ぐ");
        // 不正な区間・速度
        let mut bad = u.clone();
        bad.speeds = vec![RangeInput {
            from_m: 0.0,
            to_m: 10.0,
            kind: None,
            v_kmh: Some(1.0),
        }];
        bad.ips = d1.ips.clone();
        bad.vips = flat(1000.0, 0.0);
        assert_eq!(
            update(&mut net, &bad).err().map(|e| e.code),
            Some("E-TRK-219".into())
        );
    }

    #[test]
    fn connect_by_clicked_point() {
        let mut net = Network::default();
        let a = commit(&mut net, vec![ip(0.0, 0.0), ip(3000.0, 0.0)], 1, 0.0);
        let near = enu().to_lonlat(1500.0, 3.0);
        let c = Connect {
            segment: a.segments[0],
            lon: Some(near.lon),
            lat: Some(near.lat),
            ..Default::default()
        };
        assert!((connect_offset(&net, &c).unwrap_or(0.0) - 1500.0).abs() < 1.5);
        let far = enu().to_lonlat(1500.0, 50.0);
        let c2 = Connect {
            segment: a.segments[0],
            lon: Some(far.lon),
            lat: Some(far.lat),
            ..Default::default()
        };
        assert_eq!(
            connect_offset(&net, &c2).err().map(|e| e.code),
            Some("E-TRK-220".into())
        );
        // 終点側でつなぐ（支線が本線に合流）
        let input = CommitInput {
            profile: ProfileInput {
                ips: vec![ip(0.0, 1500.0), ip(600.0, 200.0), ip(1500.0, 3.0)],
                vips: Some(flat(1800.0, 0.0)),
                class: "main".into(),
                track_count: 1,
                ..Default::default()
            },
            track_count: 1,
            connect_end: Some(c),
            ..Default::default()
        };
        let r = commit_into(&mut net, &input).unwrap_or_else(|e| panic!("{e:?}"));
        ok(&net);
        let b = SegmentId::new(r.segments[0]);
        // 合流してくる支線から、本線の終点側（東）へ行ける
        let east_end = net
            .graph
            .segments()
            .find(|s| s.id != b && s.id.raw() != a.segments[0])
            .map(|s| s.id)
            .unwrap_or_else(|| panic!());
        assert!(net
            .graph
            .route(
                Travel {
                    seg: b,
                    dir: Dir::AtoB
                },
                east_end
            )
            .is_some());
    }

    #[test]
    fn connect_both_ends_to_same_segment() {
        // 同じ本線の 500m から分岐し、2500m で同じ本線へ合流する待避線
        let mut net = Network::default();
        let a = commit(&mut net, vec![ip(0.0, 0.0), ip(3000.0, 0.0)], 1, 0.0);
        let main_id = a.segments[0];
        let input = CommitInput {
            profile: ProfileInput {
                ips: vec![
                    ip(500.0, 0.0),
                    ip(1000.0, 100.0),
                    ip(2000.0, 100.0),
                    ip(2500.0, 0.0),
                ],
                vips: Some(flat(2100.0, 0.0)),
                class: "submain".into(),
                track_count: 1,
                ..Default::default()
            },
            track_count: 1,
            connect_start: Some(Connect {
                segment: main_id,
                offset_m: Some(500.0),
                ..Default::default()
            }),
            connect_end: Some(Connect {
                segment: main_id,
                offset_m: Some(2500.0),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = commit_into(&mut net, &input).unwrap_or_else(|e| panic!("{e:?}"));
        ok(&net);
        let siding = SegmentId::new(r.segments[0]);
        // 本線の西端から待避線経由で東端まで経路がつながる
        let route = net.graph.route(
            Travel {
                seg: SegmentId::new(main_id),
                dir: Dir::AtoB,
            },
            siding,
        );
        assert!(route.is_some());
        // 負のキロ程の飛びは拒否
        let bad_line = LineInput {
            id: a.line_id,
            name: "本線".into(),
            color: None,
            start_km_m: 0.0,
            breaks: vec![BreakInput {
                distance_m: -10.0,
                km_m: 0.0,
            }],
        };
        assert_eq!(
            update_line(&mut net, &bad_line).err().map(|e| e.code),
            Some("E-TRK-225".into())
        );
    }
}
