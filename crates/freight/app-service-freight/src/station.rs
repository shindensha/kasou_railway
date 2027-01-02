//! 駅と配線（T-201〜T-204・FT-003）。
//!
//! 駅は線路網の上の「エリア（多角形）」で、エリアの内側の線路が駅の線路になる（04章 §2.1）。
//! 配線図は線路網と同じ線路を模式的に表示するだけで、独自の線路を持たない（STN-016）。
//! 配線図で「番線を足す」と、本線から分岐して並行に走り本線に戻る本物の線路ができ、
//! 地図にも現れ、走行計算で経由できる（T-201 の受け入れ条件）。
//!
//! エラーコード（駅）：
//! - E-STN-401 駅の入力が正しくない（名前・種別・エリア）
//! - E-STN-402 ホーム・線路の役割・分岐器の入力が正しくない
//! - E-STN-403 指定した駅・ホーム・線路・分岐器がない
//! - E-STN-404 ホームと合わない（ホームの途中で線路を分ける、線路が短くなってホームがはみ出す）
//! - E-STN-405 番線を足せない（範囲・間隔・番数）
//! - E-STN-406 有効長が足りない（編成長＋停止余裕 > 有効長、T-202）
//! - E-STN-407 経由・停車の指定が経路と合わない（[`crate::runpath`]）
//! - E-STN-408 テンプレートを当てはめられない（駅の条件・長さ・位置、[`crate::template`]）
//! - E-STN-411〜414 機回しができない（配線・編成・長さ・建築限界など、[`crate::runaround`]）
//!
//! trace: T-201, T-202, T-203, T-204, FT-003

use crate::align::IpInput;
use crate::api::{ApiError, ApiResult};
use crate::netedit::{profile_of, seg_vips, AttrsInput, Connect};
use crate::network::{solve_ips, CommitInput, Network};
use crate::profile::{ProfileInput, VipInput};
use rail_core::geo::LonLat;
use rail_core::ErrorCode;
use rail_geo::Enu;
use rail_station::{
    default_effective_len, default_route_priority, layout, EndKind, Hand, PlatformFace, SchematicInput,
    SchematicLayout, Side, Station, StationKind, SwitchInfo, TrackRole, TrackUse,
};
use rail_track::{NodeId, NodeKind, SegmentId, TrackClass};
use serde::{Deserialize, Serialize};

pub(crate) fn err(n: u16, msg: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::new("STN", n), msg)
}

fn not_found(what: &str, id: i64) -> ApiError {
    err(403, format!("{what} {id} がありません"))
}

/// 配線図の1段の線間 [m]（番線を足すときの既定の線間）
pub const TRACK_SPACING_M: f64 = 4.0;

/// ホーム・荷役区間が線路に収まっているか（線形を変えて短くなったときなど）。
pub(crate) fn check_platforms_fit(net: &Network) -> ApiResult<()> {
    for seg in net.graph.segments() {
        if let Some((what, t)) = (net.facilities.on(seg.id).into_iter()).find(|(_, t)| {
            t.to_m > seg.length_m + 0.5
                || t.to_m.min(seg.length_m) - t.from_m < crate::facility::MIN_SPAN_M - 1e-6
        }) {
            return Err(err(
                404,
                format!(
                    "線路 {} が {:.0} m になり、{what}（{:.0}〜{:.0} m）がはみ出します。先に{what}を直してください",
                    seg.id.raw(),
                    seg.length_m,
                    t.from_m,
                    t.to_m
                ),
            ));
        }
    }
    for f in net.platforms.values() {
        let Some(seg) = net.graph.segment(f.segment) else {
            continue;
        };
        if f.to_m > seg.length_m + 0.5 {
            return Err(err(
                404,
                format!(
                    "線路 {} が {:.0} m になり、ホーム（{:.0}〜{:.0} m）がはみ出します。先にホームを直してください",
                    f.segment.raw(),
                    seg.length_m,
                    f.from_m,
                    f.to_m
                ),
            ));
        }
        if f.effective_len_m > seg.length_m + 0.5 {
            return Err(err(
                404,
                format!(
                    "線路 {} が {:.0} m になり、ホームの有効長（{:.0} m）が線路より長くなります。先にホームを直してください",
                    f.segment.raw(),
                    seg.length_m,
                    f.effective_len_m
                ),
            ));
        }
    }
    Ok(())
}

fn class_code(c: TrackClass) -> &'static str {
    match c {
        TrackClass::Main => "main",
        TrackClass::SubMain => "submain",
        TrackClass::Siding => "siding",
        TrackClass::Depot => "depot",
    }
}

fn class_from(s: &str) -> Option<TrackClass> {
    Some(match s {
        "main" => TrackClass::Main,
        "submain" => TrackClass::SubMain,
        "siding" => TrackClass::Siding,
        "depot" => TrackClass::Depot,
        _ => return None,
    })
}

/// 線路の折れ線（経度緯度、約 5 m 間隔）。
pub(crate) fn seg_polyline(net: &Network, s: SegmentId) -> ApiResult<Vec<LonLat>> {
    Ok(solve_ips(&net.ips_of(s)?)?.polyline(5.0))
}

fn area_enu(st: &Station) -> Enu {
    let n = st.area.len().max(1) as f64;
    let (lon, lat) = st
        .area
        .iter()
        .fold((0.0, 0.0), |a, p| (a.0 + p.0 / n, a.1 + p.1 / n));
    Enu::new(LonLat::new(lon, lat))
}

/// 駅の線路（エリアに長さの半分以上が入る線路）。
pub fn station_segments(net: &Network, st: &Station) -> Vec<SegmentId> {
    let enu = area_enu(st);
    let poly: Vec<(f64, f64)> = st
        .area
        .iter()
        .map(|p| enu.to_local(LonLat::new(p.0, p.1)))
        .collect();
    net.graph
        .segments()
        .filter_map(|s| {
            let line: Vec<(f64, f64)> = seg_polyline(net, s.id)
                .ok()?
                .into_iter()
                .map(|p| enu.to_local(p))
                .collect();
            rail_station::area::belongs(&poly, &line).then_some(s.id)
        })
        .collect()
}

fn end_kind(net: &Network, n: NodeId) -> EndKind {
    match net.graph.node(n).map(|x| &x.kind) {
        Some(NodeKind::Switch(_)) => EndKind::Switch(
            net.switch_numbers
                .get(&n)
                .copied()
                .unwrap_or(crate::netedit::DEFAULT_SWITCH_NUMBER),
        ),
        Some(NodeKind::BufferStop) => EndKind::Buffer,
        _ => EndKind::Open,
    }
}

/// 線路の有効長の既定値 [m]（両端の分岐器の支障限界を除く）。
pub fn default_effective(net: &Network, s: SegmentId) -> f64 {
    let Some(seg) = net.graph.segment(s) else {
        return 0.0;
    };
    default_effective_len(seg.length_m, end_kind(net, seg.a), end_kind(net, seg.b))
}

// ---- 駅 ----

/// 駅の入力。
#[derive(Debug, Clone, Deserialize)]
pub struct StationInput {
    pub id: Option<i64>,
    pub name: String,
    /// passenger・freight・signalbox・junction・depot・yard・siding・container_terminal
    pub kind: String,
    /// エリアの頂点 [経度, 緯度]
    pub area: Vec<[f64; 2]>,
}

/// 駅エリアの境界と交わる線路を、交わる所で分ける（境界ノード、04章 §2.1）。
/// 曲線部・ホームの途中・線路の端の近く（5 m 以内）など分けられない所は分けない。返り値は分けた数。
pub fn split_at_boundary(net: &mut Network, st: &Station) -> usize {
    let enu = area_enu(st);
    let poly: Vec<(f64, f64)> = st
        .area
        .iter()
        .map(|p| enu.to_local(LonLat::new(p.0, p.1)))
        .collect();
    let mut cuts: Vec<(SegmentId, f64)> = Vec::new();
    let ids: Vec<SegmentId> = net.graph.segments().map(|s| s.id).collect();
    for s in ids {
        let Ok(ips) = net.ips_of(s) else { continue };
        let Ok(h) = solve_ips(&ips) else { continue };
        let len = h.total_len;
        let inside = |x: f64| {
            let (px, py, _) = h.pose_at(x);
            rail_station::area::contains(&poly, enu.to_local(h.enu.to_lonlat(px, py)))
        };
        let n = len.ceil().max(1.0) as usize;
        let mut prev = inside(0.0);
        for k in 1..=n {
            let x = (k as f64).min(len);
            let cur = inside(x);
            if cur != prev {
                // 境界の位置を二分法で細かく求める
                let (mut lo, mut hi) = ((x - 1.0).max(0.0), x);
                for _ in 0..30 {
                    let m = (lo + hi) / 2.0;
                    if inside(m) == prev {
                        lo = m;
                    } else {
                        hi = m;
                    }
                }
                let o = (lo + hi) / 2.0;
                if o > 5.0 && o < len - 5.0 {
                    cuts.push((s, o));
                }
            }
            prev = cur;
        }
    }
    // 同じ線路では後ろから分ける（前の位置は元の線路のまま）
    cuts.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
    let mut done = 0;
    for (s, o) in cuts {
        let before = net.clone();
        if crate::netedit::split_with_geometry(net, s, o).is_ok() {
            done += 1;
        } else {
            *net = before;
        }
    }
    done
}

pub fn save_station(net: &mut Network, i: &StationInput) -> ApiResult<(String, i64)> {
    let kind = StationKind::from_code(&i.kind).ok_or_else(|| err(401, "駅の種別が正しくありません"))?;
    let st = Station {
        name: i.name.trim().to_string(),
        kind,
        area: i.area.iter().map(|p| (p[0], p[1])).collect(),
    };
    let issues = st.validate();
    if !issues.is_empty() {
        return Err(err(401, issues.join("。")));
    }
    let (label, id, area_changed) = match i.id {
        None => (
            format!("駅「{}」の作成（{}）", st.name, kind.label_ja()),
            net.stations.keys().next_back().copied().unwrap_or(0) + 1,
            true,
        ),
        Some(id) => {
            let Some(prev) = net.stations.get(&id) else {
                return Err(not_found("駅", id));
            };
            (format!("駅「{}」の変更", st.name), id, prev.area != st.area)
        }
    };
    net.stations.insert(id, st.clone());
    if area_changed {
        split_at_boundary(net, &st);
    }
    Ok((label, id))
}

/// 駅を消す（ホームもいっしょに消える。線路と線路の役割は残る）。
pub fn delete_station(net: &mut Network, id: i64) -> ApiResult<String> {
    let st = net.stations.remove(&id).ok_or_else(|| not_found("駅", id))?;
    net.platforms.retain(|_, f| f.station != id);
    net.facilities.remove_station(id);
    Ok(format!("駅「{}」の削除", st.name))
}

// ---- 線路の役割（T-204・FT-003） ----

/// 線路の役割の入力。番線名と用途が空なら役割を外す。
#[derive(Debug, Clone, Deserialize)]
pub struct RoleInput {
    pub segment: i64,
    pub number: String,
    pub uses: Vec<String>,
    /// main・submain・siding・depot（並行線も含めず、この線路だけ）
    pub class: String,
}

pub fn set_role(net: &mut Network, i: &RoleInput) -> ApiResult<String> {
    let s = SegmentId::new(i.segment);
    let mut attrs = net
        .graph
        .segment(s)
        .map(|x| x.attrs.clone())
        .ok_or_else(|| not_found("線路", i.segment))?;
    let class = class_from(&i.class).ok_or_else(|| err(402, "線路の種別が正しくありません"))?;
    let number = i.number.trim().to_string();
    if number.chars().count() > 20 {
        return Err(err(402, "番線名は 20 文字までです"));
    }
    let mut uses = Vec::new();
    for u in &i.uses {
        let u =
            TrackUse::from_code(u).ok_or_else(|| err(402, format!("線路の用途が正しくありません：{u}")))?;
        if !uses.contains(&u) {
            uses.push(u);
        }
    }
    uses.sort();
    attrs.track_class = class;
    net.graph
        .set_attrs(s, attrs)
        .map_err(|e| err(402, e.to_string()))?;
    if number.is_empty() && uses.is_empty() {
        net.roles.remove(&s);
    } else {
        net.roles.insert(
            s,
            TrackRole {
                number: number.clone(),
                uses,
            },
        );
    }
    let name = if number.is_empty() {
        format!("線路 {}", i.segment)
    } else {
        number
    };
    Ok(format!("{name} の種別・用途の変更"))
}

// ---- ホーム（T-202） ----

#[derive(Debug, Clone, Deserialize)]
pub struct PlatformInput {
    pub id: Option<i64>,
    pub station: i64,
    pub segment: i64,
    pub from_m: f64,
    pub to_m: f64,
    /// left・right
    pub side: String,
    #[serde(default)]
    pub group: String,
    /// None なら既定値（両端の分岐器の支障限界を除いた長さ）
    #[serde(default)]
    pub effective_len_m: Option<f64>,
}

pub fn save_platform(net: &mut Network, i: &PlatformInput) -> ApiResult<(String, i64)> {
    if !net.stations.contains_key(&i.station) {
        return Err(not_found("駅", i.station));
    }
    let s = SegmentId::new(i.segment);
    let len = net
        .graph
        .segment(s)
        .map(|x| x.length_m)
        .ok_or_else(|| not_found("線路", i.segment))?;
    let side = match i.side.as_str() {
        "left" => Side::Left,
        "right" => Side::Right,
        _ => return Err(err(402, "ホームの側は left か right です")),
    };
    let eff = match i.effective_len_m {
        Some(v) => v,
        None => {
            let d = default_effective(net, s);
            if d < 10.0 {
                return Err(err(
                    402,
                    format!("この線路の有効長の既定値は {d:.0} m で短すぎます。有効長を入れてください"),
                ));
            }
            d
        }
    };
    let f = PlatformFace {
        station: i.station,
        segment: s,
        from_m: i.from_m,
        to_m: i.to_m,
        side,
        group: i.group.trim().to_string(),
        effective_len_m: eff,
    };
    let issues = f.validate(len);
    if !issues.is_empty() {
        return Err(err(402, issues.join("。")));
    }
    let (label, id) = match i.id {
        None => (
            format!("ホームの追加（線路 {}、有効長 {eff:.0} m）", i.segment),
            net.platforms.keys().next_back().copied().unwrap_or(0) + 1,
        ),
        Some(id) => {
            if !net.platforms.contains_key(&id) {
                return Err(not_found("ホーム", id));
            }
            (format!("ホームの変更（有効長 {eff:.0} m）"), id)
        }
    };
    net.platforms.insert(id, f);
    Ok((label, id))
}

pub fn delete_platform(net: &mut Network, id: i64) -> ApiResult<String> {
    net.platforms.remove(&id).ok_or_else(|| not_found("ホーム", id))?;
    Ok("ホームの削除".into())
}

// ---- 分岐器（T-203） ----

/// 分岐側の制限速度を上書きする（None で番数からの既定値に戻す）。
pub fn set_switch_speed(net: &mut Network, node: i64, speed_kmh: Option<f64>) -> ApiResult<String> {
    let n = NodeId::new(node);
    if !matches!(net.graph.node(n).map(|x| &x.kind), Some(NodeKind::Switch(_))) {
        return Err(not_found("分岐器", node));
    }
    match speed_kmh {
        Some(v) if !(v.is_finite() && (5.0..=200.0).contains(&v)) => {
            Err(err(402, "制限速度は 5〜200 km/h で指定してください"))
        }
        Some(v) => {
            net.switch_speeds.insert(n, v);
            Ok(format!("分岐器 {node} の制限速度を {v:.0} km/h に変更"))
        }
        None => {
            net.switch_speeds.remove(&n);
            Ok(format!("分岐器 {node} の制限速度を番数からの既定値に戻す"))
        }
    }
}

/// 線路 `s` が節点 `n` から離れていく向き（局所平面、単位ベクトル）。
fn leg_dir(net: &Network, s: SegmentId, n: NodeId, enu: &Enu) -> Option<(f64, f64)> {
    let seg = net.graph.segment(s)?;
    let mut pts = seg_polyline(net, s).ok()?;
    if seg.b == n && seg.a != n {
        pts.reverse();
    }
    let p0 = enu.to_local(*pts.first()?);
    // 4点目（約 15 m 先）まで見る
    let p1 = enu.to_local(*pts.get(3).or(pts.last())?);
    let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
    let l = dx.hypot(dy);
    (l > 1e-6).then(|| (dx / l, dy / l))
}

/// 分岐器の属性（開き方向は線形から）。
pub fn switch_info(net: &Network, n: NodeId) -> Option<SwitchInfo> {
    let Some(NodeKind::Switch(legs)) = net.graph.node(n).map(|x| &x.kind) else {
        return None;
    };
    let number = net
        .switch_numbers
        .get(&n)
        .copied()
        .unwrap_or(crate::netedit::DEFAULT_SWITCH_NUMBER);
    let enu = Enu::new(net.graph.node(n)?.pos);
    let hand = match (legs.branches.first(), legs.branches.get(1)) {
        (Some(a), Some(b)) => match (leg_dir(net, *a, n, &enu), leg_dir(net, *b, n, &enu)) {
            (Some(da), Some(db)) => Hand::from_dirs(da, db),
            _ => Hand::Symmetric,
        },
        _ => Hand::Symmetric,
    };
    Some(SwitchInfo::new(number, hand, net.switch_speeds.get(&n).copied()))
}

// ---- 番線を足す（T-201） ----

/// 番線の追加：本線 `segment` の `from_m`〜`to_m` の間で、横 `spacing_m` に並行する線路を作る。
#[derive(Debug, Clone, Deserialize)]
pub struct AddTrackInput {
    pub segment: i64,
    pub from_m: f64,
    pub to_m: f64,
    /// left・right（線路の a→b に向かって）
    pub side: String,
    #[serde(default = "spacing_default")]
    pub spacing_m: f64,
    /// 分岐器の番数
    #[serde(default = "number_default")]
    pub number: u8,
    /// both（両端で本線につなぐ）・start（始点側だけ、終点は車止め）・end（終点側だけ）
    #[serde(default = "both")]
    pub ends: String,
    /// 新しい線路の種別（main・submain・siding・depot）
    #[serde(default = "submain")]
    pub class: String,
    /// 番線名（空でもよい）
    #[serde(default)]
    pub name: String,
}

fn spacing_default() -> f64 {
    TRACK_SPACING_M
}
fn number_default() -> u8 {
    crate::netedit::DEFAULT_SWITCH_NUMBER
}
fn both() -> String {
    "both".into()
}
fn submain() -> String {
    "submain".into()
}

/// 番線を足す。返り値は新しい線路の ID。
pub fn add_track(net: &mut Network, i: &AddTrackInput) -> ApiResult<(String, i64)> {
    let s = SegmentId::new(i.segment);
    let seg = net
        .graph
        .segment(s)
        .cloned()
        .ok_or_else(|| not_found("線路", i.segment))?;
    let class = class_from(&i.class).ok_or_else(|| err(405, "線路の種別が正しくありません"))?;
    let sign = match i.side.as_str() {
        "left" => 1.0,
        "right" => -1.0,
        _ => return Err(err(405, "側は left か right です")),
    };
    let (conn_a, conn_b) = match i.ends.as_str() {
        "both" => (true, true),
        "start" => (true, false),
        "end" => (false, true),
        _ => return Err(err(405, "つなぐ端は both・start・end のどれかです")),
    };
    if !(i.spacing_m.is_finite() && (3.5..=10.0).contains(&i.spacing_m)) {
        return Err(err(405, "線間は 3.5〜10 m で指定してください"));
    }
    if !(4..=40).contains(&i.number) {
        return Err(err(405, "番数は 4〜40 で指定してください"));
    }
    let name = i.name.trim().to_string();
    if name.chars().count() > 20 {
        return Err(err(405, "番線名は 20 文字までです"));
    }
    let lead = (i.spacing_m * f64::from(i.number)).max(20.0);
    let need = lead * f64::from(u8::from(conn_a) + u8::from(conn_b)) + 20.0;
    if !(i.from_m.is_finite() && i.to_m.is_finite())
        || i.from_m < 1.0
        || i.to_m > seg.length_m - 1.0
        || i.to_m - i.from_m < need
    {
        return Err(err(
            405,
            format!(
                "番線を置く範囲は線路の中（1〜{:.0} m）で、{need:.0} m 以上にしてください（{} 番・線間 {:.1} m）",
                seg.length_m - 1.0,
                i.number,
                i.spacing_m
            ),
        ));
    }
    let h = solve_ips(&net.ips_of(s)?)?;
    let on = |x: f64| {
        let (px, py, _) = h.pose_at(x);
        h.enu.to_lonlat(px, py)
    };
    let off = |x: f64| {
        let (px, py, hd) = h.pose_at(x);
        let d = i.spacing_m * sign;
        h.enu.to_lonlat(px - hd.sin() * d, py + hd.cos() * d)
    };
    // 分岐器の近くの曲線は小さめの半径（番数に応じて）
    let ip = |p: LonLat, curve: bool| IpInput {
        lon: p.lon,
        lat: p.lat,
        radius_m: curve.then_some(20.0 * f64::from(i.number)),
        transition: false,
    };
    let mut ips = Vec::new();
    if conn_a {
        ips.push(ip(on(i.from_m), false));
        ips.push(ip(off(i.from_m + lead), true));
    } else {
        ips.push(ip(off(i.from_m), false));
    }
    if conn_b {
        ips.push(ip(off(i.to_m - lead), true));
        ips.push(ip(on(i.to_m), false));
    } else {
        ips.push(ip(off(i.to_m), false));
    }
    let new_len = crate::align::solve(&ips)?.total_len;
    let prof = profile_of(&seg_vips(net, s));
    let vips = match (prof.z_at(i.from_m), prof.z_at(i.to_m)) {
        (Some(za), Some(zb)) => Some(vec![
            VipInput {
                s_m: 0.0,
                z_m: za,
                rv_m: None,
            },
            VipInput {
                s_m: new_len,
                z_m: zb,
                rv_m: None,
            },
        ]),
        _ => None,
    };
    let connect = |x: f64| Connect {
        segment: i.segment,
        offset_m: Some(x),
        ..Default::default()
    };
    let input = CommitInput {
        profile: ProfileInput {
            ips,
            vips,
            class: class_code(class).into(),
            track_count: 1,
            ..Default::default()
        },
        track_count: 1,
        connect_start: conn_a.then(|| connect(i.from_m)),
        connect_end: conn_b.then(|| connect(i.to_m)),
        attrs: AttrsInput::from_attrs(&seg.attrs),
    };
    let r = crate::netedit::commit_into(net, &input).map_err(|e| {
        // 曲線部など、分岐器を置けない所は番線の誤りとして伝える
        if e.code.starts_with("E-TRK-21") || e.code == "E-TRK-221" {
            err(405, e.message_ja.clone())
        } else {
            e
        }
    })?;
    // 駅の番線は路線にしない
    net.lines.remove(&r.line_id);
    let new_s = SegmentId::new(r.segments.first().copied().unwrap_or(0));
    if let Some(ns) = net.graph.segment(new_s).cloned() {
        for n in [ns.a, ns.b] {
            match net.graph.node(n).map(|x| &x.kind) {
                Some(NodeKind::Switch(_)) => {
                    net.switch_numbers.insert(n, i.number);
                }
                _ if net.graph.segments_at(n).len() == 1 => {
                    net.graph
                        .set_kind(n, NodeKind::BufferStop)
                        .map_err(|e| err(405, e.to_string()))?;
                }
                _ => {}
            }
        }
    }
    if !name.is_empty() {
        net.roles.insert(
            new_s,
            TrackRole {
                number: name.clone(),
                uses: vec![],
            },
        );
    }
    let label = if name.is_empty() {
        format!("番線の追加（{new_len:.0} m）")
    } else {
        format!("{name} の追加（{new_len:.0} m）")
    };
    Ok((label, new_s.raw()))
}

// ---- 配線能力（T-206）・車両基地（T-213） ----

/// 貨車1両の換算長 [m]（仕訳線の収容両数の目安、F05 §4.1）
pub const WAGON_LEN_M: f64 = 15.0;

/// 駅の線路ごとの有効長（ホームがあればその最大、なければ既定値）。
pub fn effective_map(net: &Network, segs: &[SegmentId]) -> std::collections::BTreeMap<SegmentId, f64> {
    segs.iter()
        .map(|s| {
            let from_platform = net
                .platforms
                .values()
                .filter(|f| f.segment == *s)
                .map(|f| f.effective_len_m)
                .reduce(f64::max);
            (*s, from_platform.unwrap_or_else(|| default_effective(net, *s)))
        })
        .collect()
}

/// 駅の線路の端の節点が A 側（駅の軸の小さい側）か B 側か。
fn node_sides(
    net: &Network,
    st: &Station,
    segs: &[SegmentId],
) -> ApiResult<std::collections::BTreeMap<NodeId, rail_station::End>> {
    let enu = area_enu(st);
    let mut inputs = Vec::new();
    let mut nodes = std::collections::BTreeSet::new();
    for s in segs {
        let Some(seg) = net.graph.segment(*s) else {
            continue;
        };
        nodes.insert(seg.a);
        nodes.insert(seg.b);
        inputs.push(SchematicInput {
            id: s.raw(),
            line: seg_polyline(net, *s)?
                .into_iter()
                .map(|p| enu.to_local(p))
                .collect(),
            main: seg.attrs.track_class == TrackClass::Main,
        });
    }
    let pts: Vec<(i64, (f64, f64))> = nodes
        .iter()
        .filter_map(|n| Some((n.raw(), enu.to_local(net.graph.node(*n)?.pos))))
        .collect();
    let l = layout(&inputs, &pts, TRACK_SPACING_M);
    let (lo, hi) = l
        .switches
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |a, w| {
            (a.0.min(w.x), a.1.max(w.x))
        });
    let mid = (lo + hi) / 2.0;
    Ok(l.switches
        .iter()
        .map(|w| {
            (
                NodeId::new(w.id),
                if w.x < mid {
                    rail_station::End::A
                } else {
                    rail_station::End::B
                },
            )
        })
        .collect())
}

/// 留置線の表示。
#[derive(Debug, Clone, Serialize)]
pub struct StablingTrackView {
    pub segment: i64,
    pub number: String,
    pub effective_len_m: f64,
    /// 判定に使った列車長での収容本数
    pub capacity: u32,
    /// one_end（片側が車止め）・both_ends
    pub access: rail_station::depot::Access,
}

/// 操車場・車両基地の集計（F05 §4.1、04章 §10）。
#[derive(Debug, Clone, Serialize)]
pub struct YardSummary {
    pub arrival_departure: usize,
    pub classification: usize,
    /// 仕訳線の収容両数（有効長 ÷ 貨車1両の換算長 15 m の和）
    pub classification_cars: u32,
    pub stabling: Vec<StablingTrackView>,
}

/// 配線能力の表示。
#[derive(Debug, Clone, Serialize)]
pub struct CapabilityView {
    pub capability: rail_station::Capability,
    pub yard: YardSummary,
}

fn access_of(net: &Network, s: SegmentId) -> rail_station::depot::Access {
    let buf = |n: NodeId| matches!(net.graph.node(n).map(|x| &x.kind), Some(NodeKind::BufferStop));
    match net.graph.segment(s) {
        Some(seg) if buf(seg.a) || buf(seg.b) => rail_station::depot::Access::OneEnd,
        _ => rail_station::depot::Access::BothEnds,
    }
}

/// 駅の配線能力（長さ `train_len_m` の列車で判定、T-206）と、操車場・車両基地の集計（T-213）。
pub fn capability(net: &Network, id: i64, train_len_m: f64) -> ApiResult<CapabilityView> {
    if !(train_len_m.is_finite() && (10.0..=2000.0).contains(&train_len_m)) {
        return Err(err(402, "列車長は 10〜2000 m で指定してください"));
    }
    let st = net.stations.get(&id).ok_or_else(|| not_found("駅", id))?;
    let segs = station_segments(net, st);
    let inside: std::collections::BTreeSet<SegmentId> = segs.iter().copied().collect();
    let eff = effective_map(net, &segs);
    let sides = node_sides(net, st, &segs)?;
    let side_of = |n: NodeId| sides.get(&n).copied().unwrap_or(rail_station::End::A);
    let speed = |n: NodeId| switch_info(net, n).map_or(f64::INFINITY, |i| i.speed_kmh());
    let cap = rail_station::CapInput {
        graph: &net.graph,
        inside: &inside,
        effective: &eff,
        side_of: &side_of,
        switch_speed: &speed,
    }
    .evaluate(train_len_m);
    let has = |s: &SegmentId, u: TrackUse| net.roles.get(s).is_some_and(|r| r.uses.contains(&u));
    // 番線は子の分岐器で区間に分かれるので、本数は番線名ごとに数える（名前がなければ区間ごと）
    let count = |u: TrackUse| {
        let mut names = std::collections::BTreeSet::new();
        for s in segs.iter().filter(|s| has(s, u)) {
            let n = net.roles.get(s).map(|r| r.number.clone()).unwrap_or_default();
            names.insert(if n.is_empty() { format!("#{}", s.raw()) } else { n });
        }
        names.len()
    };
    let mut yard = YardSummary {
        arrival_departure: count(TrackUse::ArrivalDeparture),
        classification: count(TrackUse::Classification),
        classification_cars: 0,
        stabling: vec![],
    };
    for s in &segs {
        let e = eff.get(s).copied().unwrap_or(0.0);
        if has(s, TrackUse::Classification) {
            yard.classification_cars += (e / WAGON_LEN_M).floor().max(0.0) as u32;
        }
        let depot = net
            .graph
            .segment(*s)
            .is_some_and(|x| x.attrs.track_class == TrackClass::Depot);
        // 分岐器の間の短い区間（有効長 20 m 未満）は留置に使えないので出さない
        if (has(s, TrackUse::Stabling) || (depot && !has(s, TrackUse::DepotAccess))) && e >= 20.0 {
            yard.stabling.push(StablingTrackView {
                segment: s.raw(),
                number: net.roles.get(s).map(|r| r.number.clone()).unwrap_or_default(),
                effective_len_m: e,
                capacity: rail_station::depot::capacity(e, train_len_m),
                access: access_of(net, *s),
            });
        }
    }
    Ok(CapabilityView {
        capability: cap,
        yard,
    })
}

/// 留置計画の入力：留置線ごとに、奥（車止め側、両端が開いていれば a 端側）から手前の順の編成。
#[derive(Debug, Clone, Deserialize)]
pub struct StablingInput {
    pub tracks: Vec<StablingTrackInput>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StablingTrackInput {
    pub segment: i64,
    pub consists: Vec<rail_station::depot::Stabled>,
}

/// 留置計画の検査結果（線路ごと）。
#[derive(Debug, Clone, Serialize)]
pub struct StablingResult {
    pub segment: i64,
    pub number: String,
    pub effective_len_m: f64,
    pub used_m: f64,
    pub issues: Vec<String>,
}

/// 留置計画を調べる（収容超過・出庫の順の矛盾、STN-015）。
pub fn check_stabling(net: &Network, i: &StablingInput) -> ApiResult<Vec<StablingResult>> {
    let mut out = Vec::new();
    for t in &i.tracks {
        let s = SegmentId::new(t.segment);
        if net.graph.segment(s).is_none() {
            return Err(not_found("線路", t.segment));
        }
        if t.consists
            .iter()
            .any(|c| !(c.length_m.is_finite() && c.length_m > 0.0))
        {
            return Err(err(402, "編成の長さが正しくありません"));
        }
        let e = effective_map(net, &[s]).get(&s).copied().unwrap_or(0.0);
        let issues = rail_station::depot::check_track(e, access_of(net, s), &t.consists);
        out.push(StablingResult {
            segment: t.segment,
            number: net.roles.get(&s).map(|r| r.number.clone()).unwrap_or_default(),
            effective_len_m: e,
            used_m: t.consists.iter().map(|c| c.length_m).sum::<f64>()
                + rail_station::depot::COUPLING_GAP_M * t.consists.len().saturating_sub(1) as f64,
            issues: issues.iter().map(ToString::to_string).collect(),
        });
    }
    Ok(out)
}

// ---- 画面に返す形 ----

#[derive(Debug, Clone, Serialize)]
pub struct StationView {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub kind_label: String,
    pub area: Vec<[f64; 2]>,
    /// 駅の線路の数
    pub tracks: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrackView {
    pub id: i64,
    pub length_m: f64,
    /// main・submain・siding・depot
    pub class: String,
    pub number: String,
    pub uses: Vec<String>,
    /// 進路の既定優先度（小さいほど優先、T-204）
    pub priority: u8,
    /// a・b 端の種類（switch・buffer・crossing・open）
    pub ends: [String; 2],
    pub default_effective_len_m: f64,
    pub parallel: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SwitchView {
    pub node: i64,
    pub info: SwitchInfo,
    pub hand_label: String,
    pub speed_kmh: f64,
    /// 先端・定位・反位の線路
    pub legs: Vec<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlatformView {
    pub id: i64,
    pub station: i64,
    pub segment: i64,
    pub from_m: f64,
    pub to_m: f64,
    pub side: String,
    pub group: String,
    pub effective_len_m: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct StationDetail {
    pub station: StationView,
    pub layout: SchematicLayout,
    pub tracks: Vec<TrackView>,
    pub switches: Vec<SwitchView>,
    pub platforms: Vec<PlatformView>,
}

fn station_view(net: &Network, id: i64, st: &Station) -> StationView {
    StationView {
        id,
        name: st.name.clone(),
        kind: st.kind.code().into(),
        kind_label: st.kind.label_ja().into(),
        area: st.area.iter().map(|p| [p.0, p.1]).collect(),
        tracks: station_segments(net, st).len(),
    }
}

fn platform_view(id: i64, f: &PlatformFace) -> PlatformView {
    PlatformView {
        id,
        station: f.station,
        segment: f.segment.raw(),
        from_m: f.from_m,
        to_m: f.to_m,
        side: if f.side == Side::Left { "left" } else { "right" }.into(),
        group: f.group.clone(),
        effective_len_m: f.effective_len_m,
    }
}

/// 駅の一覧。
pub fn list(net: &Network) -> Vec<StationView> {
    net.stations
        .iter()
        .map(|(id, st)| station_view(net, *id, st))
        .collect()
}

/// すべてのホーム（走行計算の停車の選択などに使う）。
pub fn platforms(net: &Network) -> Vec<PlatformView> {
    net.platforms
        .iter()
        .map(|(id, f)| platform_view(*id, f))
        .collect()
}

/// 駅の詳細（配線図・線路・分岐器・ホーム）。
pub fn detail(net: &Network, id: i64) -> ApiResult<StationDetail> {
    let st = net.stations.get(&id).ok_or_else(|| not_found("駅", id))?;
    let segs = station_segments(net, st);
    let enu = area_enu(st);
    let mut inputs = Vec::new();
    let mut tracks = Vec::new();
    let mut nodes = std::collections::BTreeSet::new();
    for s in &segs {
        let Some(seg) = net.graph.segment(*s) else {
            continue;
        };
        let line: Vec<(f64, f64)> = seg_polyline(net, *s)?
            .into_iter()
            .map(|p| enu.to_local(p))
            .collect();
        inputs.push(SchematicInput {
            id: s.raw(),
            line,
            main: seg.attrs.track_class == TrackClass::Main,
        });
        let role = net.roles.get(s).cloned().unwrap_or_default();
        let end = |n: NodeId| {
            match net.graph.node(n).map(|x| &x.kind) {
                Some(NodeKind::Switch(_)) => "switch",
                Some(NodeKind::Crossing(_)) => "crossing",
                Some(NodeKind::BufferStop) => "buffer",
                _ => "open",
            }
            .to_string()
        };
        for n in [seg.a, seg.b] {
            if matches!(
                net.graph.node(n).map(|x| &x.kind),
                Some(NodeKind::Switch(_) | NodeKind::Crossing(_))
            ) {
                nodes.insert(n);
            }
        }
        tracks.push(TrackView {
            id: s.raw(),
            length_m: seg.length_m,
            class: class_code(seg.attrs.track_class).into(),
            priority: default_route_priority(seg.attrs.track_class, &role.uses),
            number: role.number,
            uses: role.uses.iter().map(|u| u.code().to_string()).collect(),
            ends: [end(seg.a), end(seg.b)],
            default_effective_len_m: default_effective(net, *s),
            parallel: net.geom.get(s).is_some_and(|g| g.parent.is_some()),
        });
    }
    let node_pts: Vec<(i64, (f64, f64))> = nodes
        .iter()
        .filter_map(|n| Some((n.raw(), enu.to_local(net.graph.node(*n)?.pos))))
        .collect();
    let switches = nodes
        .iter()
        .filter_map(|n| {
            let info = switch_info(net, *n)?;
            let Some(NodeKind::Switch(legs)) = net.graph.node(*n).map(|x| &x.kind) else {
                return None;
            };
            Some(SwitchView {
                node: n.raw(),
                hand_label: info.hand.label_ja().into(),
                speed_kmh: info.speed_kmh(),
                info,
                legs: std::iter::once(legs.toe)
                    .chain(legs.branches.iter().copied())
                    .map(|x| x.raw())
                    .collect(),
            })
        })
        .collect();
    let platforms = net
        .platforms
        .iter()
        .filter(|(_, f)| f.station == id)
        .map(|(pid, f)| platform_view(*pid, f))
        .collect();
    Ok(StationDetail {
        station: station_view(net, id, st),
        layout: layout(&inputs, &node_pts, TRACK_SPACING_M),
        tracks,
        switches,
        platforms,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(crate) mod tests {
    use super::*;
    use crate::netmodel::tests::store;
    use rail_geo::Enu;

    const O: (f64, f64) = (139.70, 35.60);

    fn ll(x: f64, y: f64) -> [f64; 2] {
        let p = Enu::new(LonLat::new(O.0, O.1)).to_lonlat(x, y);
        [p.lon, p.lat]
    }

    /// 東西 2km の直線の本線と、その中ほどを囲む駅エリア
    pub(crate) fn net_with_station() -> (Network, i64, SegmentId) {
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
        let input = CommitInput {
            profile: ProfileInput {
                ips: vec![ip(0.0), ip(2000.0)],
                vips: Some(vec![
                    VipInput {
                        s_m: 0.0,
                        z_m: 10.0,
                        rv_m: None,
                    },
                    VipInput {
                        s_m: 2000.0,
                        z_m: 10.0,
                        rv_m: None,
                    },
                ]),
                class: "main".into(),
                track_count: 1,
                ..Default::default()
            },
            track_count: 1,
            ..Default::default()
        };
        let r = crate::netedit::commit_into(&mut n, &input).unwrap();
        let (_, id) = save_station(
            &mut n,
            &StationInput {
                id: None,
                name: "見本貨物駅".into(),
                kind: "yard".into(),
                area: vec![
                    ll(500.0, -60.0),
                    ll(1500.0, -60.0),
                    ll(1500.0, 60.0),
                    ll(500.0, 60.0),
                ],
            },
        )
        .unwrap();
        // 境界で分かれた、駅の中の本線（500〜1500 m）
        let _ = r;
        let main = station_segments(&n, &n.stations[&id])
            .into_iter()
            .find(|s| n.graph.segment(*s).unwrap().attrs.track_class == TrackClass::Main)
            .unwrap();
        assert!((n.graph.segment(main).unwrap().length_m - 1000.0).abs() < 0.1);
        (n, id, main)
    }

    #[test]
    fn add_track_creates_real_branch_seen_by_schematic() {
        let (mut n, id, main) = net_with_station();
        let lines_before = n.lines.len();
        let (_, t) = add_track(
            &mut n,
            &AddTrackInput {
                segment: main.raw(),
                from_m: 200.0,
                to_m: 800.0,
                side: "left".into(),
                spacing_m: 4.0,
                number: 10,
                ends: "both".into(),
                class: "submain".into(),
                name: "2番線".into(),
            },
        )
        .unwrap();
        let t = SegmentId::new(t);
        // 本物の線路：両端が10番の分岐器で、路線は増えない
        let seg = n.graph.segment(t).unwrap().clone();
        assert_eq!(n.lines.len(), lines_before);
        for e in [seg.a, seg.b] {
            assert!(matches!(n.graph.node(e).unwrap().kind, NodeKind::Switch(_)));
            assert_eq!(n.switch_numbers[&e], 10);
        }
        assert!((seg.length_m - 600.0).abs() < 5.0, "{}", seg.length_m);
        assert_eq!(n.roles[&t].number, "2番線");
        assert_eq!(seg.attrs.track_class, TrackClass::SubMain);
        // 配線図：駅には本線の中央部と番線、番線は段 1（左）を通る
        let d = detail(&n, id).unwrap();
        assert_eq!(d.station.kind_label, "操車場");
        assert!(d.tracks.iter().any(|x| x.id == t.raw() && x.number == "2番線"));
        let sch = d.layout.segs.iter().find(|x| x.id == t.raw()).unwrap();
        assert!(sch.points.iter().any(|p| p.1 == 1), "{:?}", sch.points);
        assert_eq!(d.switches.len(), 2);
        // 開き方向：a 端の分岐器は左へ、b 端は（逆から見るので）右へ開く
        let hands: Vec<_> = d.switches.iter().map(|s| s.info.hand).collect();
        assert!(
            hands.contains(&Hand::Left) && hands.contains(&Hand::Right),
            "{hands:?}"
        );
        assert_eq!(d.switches[0].speed_kmh, 35.0);
        // 有効長の既定値：両端 10 番 → 600 − 36 × 2
        let tv = d.tracks.iter().find(|x| x.id == t.raw()).unwrap();
        assert!((tv.default_effective_len_m - (seg.length_m - 72.0)).abs() < 1e-6);
        // 縦断は本線の高さ
        assert_eq!(n.geom[&t].vips.first().unwrap().z_m, 10.0);
    }

    #[test]
    fn roles_platforms_and_switch_speed() {
        let (mut n, id, main) = net_with_station();
        let (_, t) = add_track(
            &mut n,
            &AddTrackInput {
                segment: main.raw(),
                from_m: 200.0,
                to_m: 700.0,
                side: "right".into(),
                spacing_m: 4.0,
                number: 12,
                ends: "start".into(),
                class: "siding".into(),
                name: String::new(),
            },
        )
        .unwrap();
        let ts = SegmentId::new(t);
        // 片側だけつないだ線路の先は車止め
        let seg = n.graph.segment(ts).unwrap().clone();
        assert!(matches!(n.graph.node(seg.b).unwrap().kind, NodeKind::BufferStop));
        // 用途（CR-02 の貨物の用途を含む）と種別
        set_role(
            &mut n,
            &RoleInput {
                segment: t,
                number: "仕訳1".into(),
                uses: vec!["classification".into(), "stabling".into()],
                class: "siding".into(),
            },
        )
        .unwrap();
        assert_eq!(
            n.roles[&ts].uses,
            vec![TrackUse::Stabling, TrackUse::Classification]
        );
        assert!(set_role(
            &mut n,
            &RoleInput {
                segment: t,
                number: "x".into(),
                uses: vec!["bad".into()],
                class: "siding".into()
            }
        )
        .is_err());
        // ホーム：既定の有効長（12 番の分岐器側だけ除く）
        let (_, pid) = save_platform(
            &mut n,
            &PlatformInput {
                id: None,
                station: id,
                segment: t,
                from_m: 100.0,
                to_m: 400.0,
                side: "left".into(),
                group: "1".into(),
                effective_len_m: None,
            },
        )
        .unwrap();
        assert!((n.platforms[&pid].effective_len_m - (seg.length_m - 43.2)).abs() < 1e-6);
        let e = save_platform(
            &mut n,
            &PlatformInput {
                id: Some(pid),
                station: id,
                segment: t,
                from_m: 100.0,
                to_m: 9999.0,
                side: "left".into(),
                group: "1".into(),
                effective_len_m: Some(200.0),
            },
        )
        .unwrap_err();
        assert_eq!(e.code, "E-STN-402");
        // ホームの途中では線路を分けられない（E-STN-404）
        let e = crate::netedit::split_with_geometry(&mut n, ts, 250.0).unwrap_err();
        assert_eq!(e.code, "E-STN-404");
        // 分岐器の制限速度の上書き（T-203）：分岐側の速度帯に効く
        let sw = seg.a;
        set_switch_speed(&mut n, sw.raw(), Some(30.0)).unwrap();
        let z = crate::netedit::switch_zones(&n, ts);
        assert_eq!(z[0].speed_kmh, Some(30.0));
        assert_eq!(z[0].number, 12);
        assert!(set_switch_speed(&mut n, sw.raw(), Some(500.0)).is_err());
        set_switch_speed(&mut n, sw.raw(), None).unwrap();
        assert_eq!(switch_info(&n, sw).unwrap().speed_kmh(), 45.0);
        // 線路を消すとホーム・役割も消える。駅を消すとホームも消える
        crate::netedit::delete(&mut n, ts).unwrap();
        assert!(n.platforms.is_empty() && !n.roles.contains_key(&ts));
        assert_eq!(delete_station(&mut n, id).unwrap(), "駅「見本貨物駅」の削除");
    }

    #[test]
    fn split_clamps_platform_effective_len_and_validates_track_name() {
        let (mut n, id, main) = net_with_station();
        let (_, mpid) = save_platform(
            &mut n,
            &PlatformInput {
                id: None,
                station: id,
                segment: main.raw(),
                from_m: 50.0,
                to_m: 250.0,
                side: "left".into(),
                group: String::new(),
                effective_len_m: Some(900.0),
            },
        )
        .unwrap();
        // 本線の別位置を分割すると、残ったホームの有効長は新しい線路長以下に収まる
        crate::netedit::split_with_geometry(&mut n, main, 400.0).unwrap();
        let len = n.graph.segment(main).unwrap().length_m;
        assert!(n.platforms[&mpid].effective_len_m <= len + 1e-6);
        assert!(check_platforms_fit(&n).is_ok());
        // 有効長が線路長を超えている場合は check_platforms_fit が E-STN-404 を返す
        n.platforms.get_mut(&mpid).unwrap().effective_len_m = len + 50.0;
        assert_eq!(check_platforms_fit(&n).unwrap_err().code, "E-STN-404");
        // 番線名が 20 文字を超える番線追加は E-STN-405
        assert_eq!(
            add_track(
                &mut n,
                &AddTrackInput {
                    segment: main.raw(),
                    from_m: 50.0,
                    to_m: 350.0,
                    side: "left".into(),
                    spacing_m: 4.0,
                    number: 8,
                    ends: "both".into(),
                    class: "submain".into(),
                    name: "あ".repeat(21),
                },
            )
            .unwrap_err()
            .code,
            "E-STN-405"
        );
    }

    #[test]
    fn errors_and_roundtrip_through_database() {
        let (mut n, id, main) = net_with_station();
        let bad = |from_m, to_m, number| AddTrackInput {
            segment: main.raw(),
            from_m,
            to_m,
            side: "left".into(),
            spacing_m: 4.0,
            number,
            ends: "both".into(),
            class: "submain".into(),
            name: String::new(),
        };
        assert_eq!(
            add_track(&mut n, &bad(200.0, 260.0, 10)).unwrap_err().code,
            "E-STN-405"
        );
        assert_eq!(
            add_track(&mut n, &bad(200.0, 800.0, 2)).unwrap_err().code,
            "E-STN-405"
        );
        assert_eq!(
            save_station(
                &mut n,
                &StationInput {
                    id: None,
                    name: "".into(),
                    kind: "freight".into(),
                    area: vec![]
                }
            )
            .unwrap_err()
            .code,
            "E-STN-401"
        );
        assert_eq!(
            save_station(
                &mut n,
                &StationInput {
                    id: None,
                    name: "x".into(),
                    kind: "nope".into(),
                    area: vec![]
                }
            )
            .unwrap_err()
            .code,
            "E-STN-401"
        );
        // 保存と読み込み（共通スキーマ v5）
        let (_, t) = add_track(&mut n, &bad(200.0, 800.0, 16)).unwrap();
        set_role(
            &mut n,
            &RoleInput {
                segment: t,
                number: "着発1".into(),
                uses: vec!["arrival_departure".into()],
                class: "submain".into(),
            },
        )
        .unwrap();
        save_platform(
            &mut n,
            &PlatformInput {
                id: None,
                station: id,
                segment: t,
                from_m: 50.0,
                to_m: 450.0,
                side: "right".into(),
                group: String::new(),
                effective_len_m: Some(400.0),
            },
        )
        .unwrap();
        let sw = n.graph.segment(SegmentId::new(t)).unwrap().a;
        set_switch_speed(&mut n, sw.raw(), Some(55.0)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut s = store(&dir);
        let mut h: rail_core::command::History<rail_store::Store> = rail_core::command::History::default();
        let e = rail_store::edit::RowEdit::new(
            "駅",
            crate::netmodel::diff(
                &crate::netmodel::to_rows(&Network::default()),
                &crate::netmodel::to_rows(&n),
            ),
        );
        h.execute(&mut s, Box::new(e)).unwrap();
        let back = crate::network::load(s.conn()).unwrap();
        assert_eq!(back.stations, n.stations);
        assert_eq!(back.roles, n.roles);
        assert_eq!(back.platforms, n.platforms);
        assert_eq!(back.switch_speeds, n.switch_speeds);
        assert_eq!(back.switch_numbers, n.switch_numbers);
        let d = detail(&back, id).unwrap();
        assert_eq!(d.platforms.len(), 1);
        assert_eq!(
            d.tracks.iter().find(|x| x.id == t).unwrap().uses,
            vec!["arrival_departure"]
        );
    }

    #[test]
    fn added_track_is_used_by_run_and_platform_length_is_checked() {
        use crate::runpath::{compute, RunInput, StopInput};
        // T-201：配線図で追加した番線を走行計算で経由できる。T-202：有効長が足りない停車は誤り
        let (mut n, id, main) = net_with_station();
        let (_, t) = add_track(
            &mut n,
            &AddTrackInput {
                segment: main.raw(),
                from_m: 100.0,
                to_m: 900.0,
                side: "left".into(),
                spacing_m: 4.0,
                number: 10,
                ends: "both".into(),
                class: "submain".into(),
                name: "2番線".into(),
            },
        )
        .unwrap();
        let mut d = crate::stock::StockData::default();
        crate::stock_presets::add_samples(&mut d).unwrap();
        let (&cid, _) = d.consists.iter().next().unwrap();
        let (&line, _) = n.lines.iter().next().unwrap();
        let run = |n: &Network, via: Vec<i64>, stops: Vec<StopInput>| {
            compute(
                &d,
                n,
                &RunInput {
                    consist_id: cid,
                    line_id: line,
                    reverse: false,
                    stops,
                    via,
                    propelling: false,
                },
            )
        };
        let direct = run(&n, vec![], vec![]).unwrap();
        let via = run(&n, vec![t], vec![]).unwrap();
        // 分岐側 35 km/h の制限を通るので遅い
        assert!(via.result.total_ms.unwrap() > direct.result.total_ms.unwrap());
        assert!(via.result.profile.iter().any(|p| p.vmax_kmh <= 35.0 + 1e-9));
        assert!(direct.result.profile.iter().all(|p| p.vmax_kmh > 35.0));
        // 逆向きでも経由できる
        let back = compute(
            &d,
            &n,
            &RunInput {
                consist_id: cid,
                line_id: line,
                reverse: true,
                stops: vec![],
                via: vec![t],
                propelling: false,
            },
        )
        .unwrap();
        assert!(back.result.total_ms.is_some());
        // ホーム：編成長 222.6 m、有効長 200 m では停車できない
        let (_, pid) = save_platform(
            &mut n,
            &PlatformInput {
                id: None,
                station: id,
                segment: t,
                from_m: 150.0,
                to_m: 650.0,
                side: "left".into(),
                group: String::new(),
                effective_len_m: Some(200.0),
            },
        )
        .unwrap();
        let stop = StopInput {
            at_m: None,
            platform: Some(pid),
            dwell_s: 120.0,
        };
        let e = run(&n, vec![t], vec![stop.clone()]).unwrap_err();
        assert_eq!(e.code, "E-STN-406");
        assert!(
            e.message_ja.contains("2番線 に停車できません") && e.message_ja.contains("有効長 200.0 m"),
            "{}",
            e.message_ja
        );
        // 番線を経由しなければ、そのホームには止まれない
        assert_eq!(run(&n, vec![], vec![stop.clone()]).unwrap_err().code, "E-STN-407");
        // 有効長を広げれば停車でき、ホームの進行方向側の端で止まる
        save_platform(
            &mut n,
            &PlatformInput {
                id: Some(pid),
                station: id,
                segment: t,
                from_m: 150.0,
                to_m: 650.0,
                side: "left".into(),
                group: String::new(),
                effective_len_m: Some(500.0),
            },
        )
        .unwrap();
        let ok = run(&n, vec![t], vec![stop]).unwrap();
        assert_eq!(ok.result.sections.len(), 2);
        let at = ok.result.sections[0].to_m;
        assert!((at - (600.0 + 650.0)).abs() < 5.0, "{at}");
        assert!(ok.result.total_ms.unwrap() > via.result.total_ms.unwrap() + 120_000);
    }
}
