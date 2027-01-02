//! 貨物駅の構内（FT-401、F05 §1・§2・§7）：操車場・引き込み線・コンテナホームの区画。
//!
//! - **区画**は線路の用途から決まる（[`ZoneKind::of`]）。1つの駅にいくつでも併設できる。区画の線路は
//!   ほかの番線と同じ本物の線路で、本線から走って入れる
//! - **区画を足す**（[`add_zone`]）：選んだ線路から番線を順に分岐させ、用途・番線名を付けて、引き込み線なら
//!   荷役区間（[`LoadingSpot`]）、コンテナホームならホーム（[`ContainerPlatform`]）も置く。1つの操作
//! - **荷役区間と拠点**：荷役区間が拠点の敷地の中か、敷地から [`LINK_M`] 以内なら専用線として結び付く。
//!   位置から求めるので、拠点や線路を動かせば変わる。引き込み線は駅エリアの外（工場の敷地）まで伸びてよい
//! - **集配圏**：コンテナホームのある駅は、道路距離の換算で [`CATCHMENT_KM`] 以内の拠点とトラックで結ばれる。
//!   工場に隣接していなくてよい（FSTN-008）
//!
//! エラーコード：
//! - E-STN-421 区画を足せない（種類・本数・範囲）
//! - E-STN-422 荷役区間・コンテナホームの入力が正しくない
//!
//! trace: FT-401

use crate::api::ApiResult;
use crate::netmodel::next_key;
use crate::network::Network;
use crate::sites::{Site, Sites};
use crate::station::{add_track, default_effective, err, set_role, AddTrackInput, RoleInput, WAGON_LEN_M};
use freight_world::catalog::{Carrier, Catalog};
use freight_world::geom;
use rail_station::{PlatformFace, Side, Station, TrackUse};
use rail_track::{NodeId, NodeKind, SegmentId, TrackClass};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 荷役区間が拠点と結び付く距離（敷地の境界から）[m]
pub const LINK_M: f64 = 200.0;
/// コンテナ駅の集配圏（道路距離の換算）[km]
pub const CATCHMENT_KM: f64 = 50.0;
/// 直線距離から道路距離への迂回係数
pub const DETOUR: f64 = 1.3;
/// 荷役区間・コンテナホームの最短の長さ [m]
pub const MIN_SPAN_M: f64 = 15.0;
/// 車止めの手前の余裕 [m]
const BUFFER_MARGIN_M: f64 = 10.0;

// ---- 保存する形 ----

/// 線路の上の範囲（a 端からの距離）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrackSpan {
    pub segment: i64,
    pub from_m: f64,
    pub to_m: f64,
}

impl TrackSpan {
    fn seg(&self) -> SegmentId {
        SegmentId::new(self.segment)
    }
    fn len(&self) -> f64 {
        self.to_m - self.from_m
    }
    fn overlaps(&self, o: &TrackSpan) -> bool {
        self.segment == o.segment && self.from_m < o.to_m - 1e-6 && o.from_m < self.to_m - 1e-6
    }
}

/// 引き込み線の荷役区間（F05 §3。荷役の能力は FT-403）。
#[derive(Debug, Clone, PartialEq)]
pub struct LoadingSpot {
    pub station: i64,
    pub name: String,
    pub span: TrackSpan,
    /// 選んだ拠点（None は近い拠点に自動で結び付く）
    pub site: Option<i64>,
}

/// コンテナホーム（F05 §5。荷役機械・ストックは FT-404）。
#[derive(Debug, Clone, PartialEq)]
pub struct ContainerPlatform {
    pub station: i64,
    pub name: String,
    /// ホームに面する荷役線
    pub tracks: Vec<TrackSpan>,
}

/// 構内の設備のまとまり（線路網といっしょに編集し、1つの操作で元に戻る）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Facilities {
    pub spots: BTreeMap<i64, LoadingSpot>,
    pub docks: BTreeMap<i64, ContainerPlatform>,
}

impl Facilities {
    fn spans_mut(&mut self) -> impl Iterator<Item = &mut TrackSpan> {
        self.spots
            .values_mut()
            .map(|s| &mut s.span)
            .chain(self.docks.values_mut().flat_map(|d| d.tracks.iter_mut()))
    }

    /// 線路の上の設備：（説明, 範囲）
    pub(crate) fn on(&self, s: SegmentId) -> Vec<(String, TrackSpan)> {
        let id = s.raw();
        let spots = self
            .spots
            .values()
            .map(|x| (format!("荷役区間「{}」", x.name), x.span));
        let docks = self.docks.values().flat_map(|x| {
            x.tracks
                .iter()
                .map(move |t| (format!("コンテナホーム「{}」", x.name), *t))
        });
        spots.chain(docks).filter(|x| x.1.segment == id).collect()
    }

    /// 線路 `s` を `o` で分けた後、先の方にある設備を線路 `rest` へ移す。
    pub(crate) fn split(&mut self, s: SegmentId, rest: SegmentId, o: f64) {
        for x in self.spans_mut() {
            if x.segment == s.raw() && x.from_m >= o - 1e-6 {
                x.segment = rest.raw();
                x.from_m = (x.from_m - o).max(0.0);
                x.to_m -= o;
            }
        }
    }

    /// 線路が長さ `len` になったので、はみ出しを収める。
    pub(crate) fn clamp(&mut self, s: SegmentId, len: f64) {
        for x in self.spans_mut() {
            if x.segment == s.raw() {
                x.to_m = x.to_m.min(len);
                x.from_m = x.from_m.min(x.to_m);
            }
        }
    }

    /// 消えた線路の上の設備を消す（面する線路が残るホームは残す）。
    pub(crate) fn remove_track(&mut self, s: SegmentId) {
        self.spots.retain(|_, x| x.span.segment != s.raw());
        for d in self.docks.values_mut() {
            d.tracks.retain(|t| t.segment != s.raw());
        }
        self.docks.retain(|_, d| !d.tracks.is_empty());
    }

    pub(crate) fn remove_station(&mut self, id: i64) {
        self.spots.retain(|_, x| x.station != id);
        self.docks.retain(|_, x| x.station != id);
    }
}

// ---- 区画 ----

/// 貨物駅の区画（F05 §1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoneKind {
    /// 操車場
    Yard,
    /// 引き込み線
    Siding,
    /// コンテナホーム
    Container,
}

impl ZoneKind {
    pub const ALL: [ZoneKind; 3] = [ZoneKind::Yard, ZoneKind::Siding, ZoneKind::Container];

    /// 線路の用途が属する区画。
    pub fn of(u: TrackUse) -> Option<Self> {
        match u {
            TrackUse::ArrivalDeparture
            | TrackUse::Classification
            | TrackUse::Departure
            | TrackUse::Headshunt
            | TrackUse::Runaround
            | TrackUse::Hump => Some(ZoneKind::Yard),
            TrackUse::Loading => Some(ZoneKind::Siding),
            TrackUse::ContainerPlatform => Some(ZoneKind::Container),
            TrackUse::Through
            | TrackUse::Refuge
            | TrackUse::Turnback
            | TrackUse::DepotAccess
            | TrackUse::Stabling => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ZoneKind::Yard => "操車場",
            ZoneKind::Siding => "引き込み線",
            ZoneKind::Container => "コンテナホーム",
        }
    }

    fn use_of(self) -> TrackUse {
        match self {
            ZoneKind::Yard => TrackUse::Classification,
            ZoneKind::Siding => TrackUse::Loading,
            ZoneKind::Container => TrackUse::ContainerPlatform,
        }
    }

    /// 番線名の既定の頭
    fn prefix(self) -> &'static str {
        match self {
            ZoneKind::Yard => "仕訳",
            ZoneKind::Siding => "荷役",
            ZoneKind::Container => "コンテナ",
        }
    }

    fn max_tracks(self) -> u8 {
        match self {
            ZoneKind::Yard => 16,
            ZoneKind::Siding => 4,
            ZoneKind::Container => 2,
        }
    }
}

/// 区画の追加。
#[derive(Debug, Clone, Deserialize)]
pub struct ZoneInput {
    pub station: i64,
    pub kind: ZoneKind,
    /// 分岐させる線路と、その上の範囲
    pub segment: i64,
    pub from_m: f64,
    pub to_m: f64,
    /// left・right（線路の a→b に向かって）・auto（空いている側）
    pub side: String,
    /// 番線の数
    pub tracks: u8,
    /// both（両端をつなぐ）・start（始点側だけ）・end（終点側だけ）
    pub ends: String,
    /// 番線名の頭（空なら「仕訳」「荷役」「コンテナ」）
    #[serde(default)]
    pub prefix: String,
}

/// 分岐器の番数（構内の側線）
const YARD_SWITCH: u8 = 8;
/// 区画の線路と、ほかの線路・ホームの中ほどの線の、中心どうしの最小の間隔 [m]
const OVERLAP_M: f64 = 2.5;
/// 重なったときの案内
const OVERLAP_HINT: &str = "。反対側にするか、範囲か分岐元の線路を変えてください";
/// コンテナホームをはさむ2本の荷役線の線間 [m]
const DOCK_SPACING_M: f64 = 10.0;

/// 同じ頭の番線名の、次の番号。
fn next_number(net: &Network, segs: &[SegmentId], prefix: &str) -> u32 {
    segs.iter()
        .filter_map(|s| net.roles.get(s)?.number.strip_prefix(prefix)?.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1
}

fn station_of(net: &Network, id: i64) -> ApiResult<&Station> {
    net.stations
        .get(&id)
        .ok_or_else(|| err(403, format!("駅 {id} がありません")))
}

/// 区画を足す。返り値は作った番線（番線名ごとに最も長い線路）。側が `auto` なら、左・右の順に空いている側を選ぶ。
pub fn add_zone(net: &mut Network, i: &ZoneInput) -> ApiResult<(String, Vec<i64>)> {
    if i.side != "auto" {
        return add_zone_on(net, i);
    }
    let on = |net: &Network, side: &str| {
        let mut n = net.clone();
        let z = ZoneInput {
            side: side.into(),
            ..i.clone()
        };
        add_zone_on(&mut n, &z).map(|r| (n, r))
    };
    // 両側とも置けなければ、左の理由と右の理由の両方を出す
    let (n, r) = on(net, "left").or_else(|l| {
        on(net, "right").map_err(|r| {
            if l.message_ja == r.message_ja {
                l
            } else {
                let cut = |m: &str| m.trim_end_matches(OVERLAP_HINT).to_string();
                err(
                    421,
                    format!(
                        "どちらの側にも置けません（左：{}、右：{}）。範囲か分岐元の線路を変えてください",
                        cut(&l.message_ja),
                        cut(&r.message_ja)
                    ),
                )
            }
        })
    })?;
    *net = n;
    Ok(r)
}

fn add_zone_on(net: &mut Network, i: &ZoneInput) -> ApiResult<(String, Vec<i64>)> {
    let st = station_of(net, i.station)?.clone();
    let segs = tracks_of(net, i.station, &st);
    if !segs.contains(&SegmentId::new(i.segment)) {
        return Err(err(421, "分岐させる線路は、この駅の線路から選んでください"));
    }
    let max = i.kind.max_tracks();
    if i.tracks == 0 || i.tracks > max {
        return Err(err(
            421,
            format!("{}の番線は 1〜{max} 本で指定してください", i.kind.label()),
        ));
    }
    let prefix = match i.prefix.trim() {
        "" => i.kind.prefix(),
        x if x.chars().count() <= 15 => x,
        _ => return Err(err(421, "番線名の頭は 15 文字までです")),
    }
    .to_string();
    let first = next_number(net, &segs, &prefix);
    let before: BTreeSet<SegmentId> = net.graph.segments().map(|s| s.id).collect();
    // 分岐で線路が分かれるとホームの位置（m）が変わるので、知らせるときは分かれる前の位置で言う
    let faces = net.platforms.clone();
    let (open_start, open_end) = (i.ends == "end", i.ends == "start");
    let (mut base, mut from, mut to) = (i.segment, i.from_m, i.to_m);
    let mut names = Vec::new();
    for k in 0..u32::from(i.tracks) {
        let spacing = if i.kind == ZoneKind::Container && k > 0 {
            DOCK_SPACING_M
        } else {
            crate::station::TRACK_SPACING_M
        };
        let name = format!("{prefix}{}", first + k);
        let (_, id) = add_track(
            net,
            &AddTrackInput {
                segment: base,
                from_m: from,
                to_m: to,
                side: i.side.clone(),
                spacing_m: spacing,
                number: YARD_SWITCH,
                ends: i.ends.clone(),
                class: "siding".into(),
                name: name.clone(),
            },
        )
        .map_err(|e| {
            err(
                421,
                format!(
                    "{}の {} 本目「{name}」を置けません：{}",
                    i.kind.label(),
                    k + 1,
                    e.message_ja
                ),
            )
        })?;
        set_role(
            net,
            &RoleInput {
                segment: id,
                number: name.clone(),
                uses: vec![i.kind.use_of().code().into()],
                class: "siding".into(),
            },
        )?;
        names.push(name);
        // 次の番線は、この番線の分岐の曲線を過ぎた所から分ける
        let len = seg_len(net, SegmentId::new(id));
        let lead = (spacing * f64::from(YARD_SWITCH)).max(20.0) + 20.0;
        base = id;
        from = if open_start { 2.0 } else { lead };
        to = if open_end { len - 2.0 } else { len - lead };
    }
    let made: Vec<SegmentId> = names
        .iter()
        .filter_map(|n| {
            net.graph
                .segments()
                .filter(|s| !before.contains(&s.id) && net.roles.get(&s.id).is_some_and(|r| r.number == *n))
                .max_by(|a, b| a.length_m.total_cmp(&b.length_m).then(b.id.cmp(&a.id)))
                .map(|s| s.id)
        })
        .collect();
    if let Some(what) = overlap(net, &names, &before, &faces)? {
        return Err(err(
            421,
            format!("{}が{what}と重なります{OVERLAP_HINT}", i.kind.label()),
        ));
    }
    equip(net, i.station, i.kind, &made)?;
    Ok((
        format!("駅「{}」に{}を追加（{} 本）", st.name, i.kind.label(), made.len()),
        made.iter().map(|s| s.raw()).collect(),
    ))
}

/// 新しい番線（名前 `names`、`before` になかった線路）が、ほかの線路か旅客ホーム・貨物ホームと重なるなら、その名前。
/// 分岐の曲線の部分は元の線路に近いので、ほかの線路と交わるかどうかだけを見る。
fn overlap(
    net: &Network,
    names: &[String],
    before: &BTreeSet<SegmentId>,
    faces: &BTreeMap<i64, PlatformFace>,
) -> ApiResult<Option<String>> {
    let is_new =
        |s: SegmentId| !before.contains(&s) && net.roles.get(&s).is_some_and(|r| names.contains(&r.number));
    let whole = |s: SegmentId| TrackSpan {
        segment: s.raw(),
        from_m: 0.0,
        to_m: seg_len(net, s),
    };
    let fresh: Vec<SegmentId> = net
        .graph
        .segments()
        .map(|s| s.id)
        .filter(|s| is_new(*s))
        .collect();
    let Some(first) = fresh.first() else {
        return Ok(None);
    };
    let o = span_points(net, &whole(*first))?[0];
    let plane = |t: &TrackSpan| -> ApiResult<Vec<[f64; 2]>> {
        Ok(span_points(net, t)?
            .iter()
            .map(|p| geom::to_plane(o, *p))
            .collect())
    };
    let bbox = |v: &[[f64; 2]]| {
        v.iter().fold(
            [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY],
            |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])],
        )
    };
    // 新しい線路の、分岐の曲線を過ぎた部分の折れ線と、両端の分岐の部分
    let (mut body, mut leads) = (Vec::new(), Vec::new());
    for s in &fresh {
        let seg = match net.graph.segment(*s) {
            Some(x) => x,
            None => continue,
        };
        let lead = |n: NodeId, from_a: bool| {
            if !diverges(net, n, *s) {
                return 0.0;
            }
            // 次の分岐器までが短く、直線に落ち着かない線路は、全部が分岐の部分
            match lead_out(net, *s, from_a) {
                0.0 => seg.length_m,
                o => o,
            }
        };
        let (la, lb) = (lead(seg.a, true), lead(seg.b, false));
        let all = whole(*s);
        if la + lb < seg.length_m {
            body.push(plane(&TrackSpan {
                from_m: la,
                to_m: seg.length_m - lb,
                ..all
            })?);
        }
        if la > 0.0 {
            leads.push(([seg.a, seg.b], plane(&TrackSpan { to_m: la, ..all })?));
        }
        if lb > 0.0 {
            leads.push((
                [seg.a, seg.b],
                plane(&TrackSpan {
                    from_m: seg.length_m - lb,
                    ..all
                })?,
            ));
        }
    }
    let hull = bbox(
        &body
            .iter()
            .flatten()
            .chain(leads.iter().flat_map(|l| &l.1))
            .copied()
            .collect::<Vec<_>>(),
    );
    let far = |v: &[[f64; 2]]| {
        let b = bbox(v);
        b[0] > hull[2] + 10.0 || b[2] < hull[0] - 10.0 || b[1] > hull[3] + 10.0 || b[3] < hull[1] - 10.0
    };
    let hits = |line: &[[f64; 2]], skip: &[NodeId]| {
        let near = |p: &[f64; 2]| line.windows(2).any(|w| seg_dist(*p, w[0], w[1]) < OVERLAP_M);
        let hit_line = |l: &[[f64; 2]]| {
            l.windows(2)
                .any(|a| line.windows(2).any(|b| crosses([a[0], a[1]], [b[0], b[1]])))
        };
        body.iter().any(|b| b.iter().any(near) || hit_line(b))
            || leads
                .iter()
                .filter(|(n, _)| !n.iter().any(|x| skip.contains(x)))
                .any(|(_, l)| hit_line(l))
    };
    for seg in net.graph.segments() {
        if is_new(seg.id) {
            continue;
        }
        let line = plane(&whole(seg.id))?;
        if !far(&line) && hits(&line, &[seg.a, seg.b]) {
            return Ok(Some(format!("「{}」", track_label(net, seg.id))));
        }
    }
    for (id, f) in &net.platforms {
        let t = TrackSpan {
            segment: f.segment.raw(),
            from_m: f.from_m,
            to_m: f.to_m,
        };
        let line = plane(&t)?;
        if far(&line) {
            continue;
        }
        // ホームは線路の中心から 1.5 m ほど離れて始まる。その中ほどに線を引いて比べる
        let sign = if f.side == Side::Left { 1.0 } else { -1.0 };
        let mid: Vec<[f64; 2]> = line
            .windows(2)
            .flat_map(|w| {
                let d = [w[1][0] - w[0][0], w[1][1] - w[0][1]];
                let l = d[0].hypot(d[1]).max(1e-9);
                let n = [-d[1] / l * 3.5 * sign, d[0] / l * 3.5 * sign];
                w.iter().map(|p| [p[0] + n[0], p[1] + n[1]]).collect::<Vec<_>>()
            })
            .collect();
        if hits(&mid, &[]) {
            return Ok(Some(format!(
                "「{}」のホーム（{:.0}〜{:.0} m）",
                track_label(net, t.seg()),
                faces.get(id).unwrap_or(f).from_m,
                faces.get(id).unwrap_or(f).to_m
            )));
        }
    }
    // 2本の荷役線にはさまれたコンテナホームの本体との重なりも検査する
    for d in net.facilities.docks.values() {
        if d.tracks.len() != 2 {
            continue;
        }
        let (l0, l1) = (plane(&d.tracks[0])?, plane(&d.tracks[1])?);
        let mid: Vec<[f64; 2]> = l0
            .iter()
            .filter_map(|p| {
                let (q, dist) = l1
                    .windows(2)
                    .map(|w| seg_nearest(*p, w[0], w[1]))
                    .min_by(|a, b| a.1.total_cmp(&b.1))?;
                (dist <= DOCK_SPACING_M + 5.0).then_some([(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5])
            })
            .collect();
        if mid.len() >= 2 && !far(&mid) && hits(&mid, &[]) {
            return Ok(Some(format!("コンテナホーム「{}」", d.name)));
        }
    }
    Ok(None)
}

/// 2つの線分が交わるか（端で触れるだけなら交わらない）。
fn crosses(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> bool {
    let side =
        |p: [f64; 2], q: [f64; 2], r: [f64; 2]| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    side(a[0], a[1], b[0]) * side(a[0], a[1], b[1]) < -1e-9
        && side(b[0], b[1], a[0]) * side(b[0], b[1], a[1]) < -1e-9
}

/// 新しい荷役線に、荷役区間かコンテナホームを置く。
fn equip(net: &mut Network, station: i64, kind: ZoneKind, made: &[SegmentId]) -> ApiResult<()> {
    let spans = made.iter().map(|s| {
        usable_span(net, *s).ok_or_else(|| err(421, "荷役に使える長さが足りません。範囲を長くしてください"))
    });
    match kind {
        ZoneKind::Yard => {}
        ZoneKind::Siding => {
            for span in spans.collect::<ApiResult<Vec<_>>>()? {
                let name = track_label(net, span.seg());
                let id = next_key(&net.facilities.spots);
                net.facilities.spots.insert(
                    id,
                    LoadingSpot {
                        station,
                        name,
                        span,
                        site: None,
                    },
                );
            }
        }
        ZoneKind::Container => {
            let tracks = spans.collect::<ApiResult<Vec<_>>>()?;
            let id = next_key(&net.facilities.docks);
            let n = net
                .facilities
                .docks
                .values()
                .filter(|d| d.station == station)
                .count()
                + 1;
            net.facilities.docks.insert(
                id,
                ContainerPlatform {
                    station,
                    name: format!("ホーム{n}"),
                    tracks,
                },
            );
        }
    }
    Ok(())
}

/// 配線テンプレートで作った荷役線・コンテナホームの線路に、まだ設備がなければ置く。
pub(crate) fn equip_template(net: &mut Network, station: i64, made: &[i64]) -> ApiResult<()> {
    let pick = |net: &Network, u: TrackUse| -> Vec<SegmentId> {
        made.iter()
            .map(|s| SegmentId::new(*s))
            .filter(|s| {
                net.roles.get(s).is_some_and(|r| r.uses.contains(&u))
                    && net.facilities.on(*s).is_empty()
                    && usable_span(net, *s).is_some()
            })
            .collect()
    };
    let sidings = pick(net, TrackUse::Loading);
    equip(net, station, ZoneKind::Siding, &sidings)?;
    let docks = pick(net, TrackUse::ContainerPlatform);
    for chunk in docks.chunks(2) {
        equip(net, station, ZoneKind::Container, chunk)?;
    }
    Ok(())
}

// ---- 線路の範囲 ----

fn seg_len(net: &Network, s: SegmentId) -> f64 {
    net.graph.segment(s).map_or(0.0, |x| x.length_m)
}

fn track_label(net: &Network, s: SegmentId) -> String {
    match net.roles.get(&s) {
        Some(r) if !r.number.is_empty() => r.number.clone(),
        _ => format!("線路 {}", s.raw()),
    }
}

/// 分岐側の端から、分岐の曲線を過ぎて直線に落ち着くまでの長さ [m]（150 m までに落ち着かなければ 0）。
fn lead_out(net: &Network, s: SegmentId, from_a: bool) -> f64 {
    let Some(h) = net
        .ips_of(s)
        .ok()
        .and_then(|i| crate::network::solve_ips(&i).ok())
    else {
        return 0.0;
    };
    let head = |o: f64| h.pose_at(if from_a { o } else { h.total_len - o }).2;
    let turn = |a: f64, b: f64| (a - b).sin().abs();
    let limit = 150.0_f64.min(h.total_len - 10.0);
    let start = head(0.0);
    let mut o = 0.0;
    while o < limit {
        if turn(head(o), start) > 0.02 && turn(head(o), head(o + 10.0)) < 0.002 {
            return o;
        }
        o += 1.0;
    }
    0.0
}

/// 端 `n` の分岐器で、線路 `s` が分岐する側か（定位の側・分岐器以外なら偽）。
fn diverges(net: &Network, n: NodeId, s: SegmentId) -> bool {
    matches!(net.graph.node(n).map(|x| &x.kind),
        Some(NodeKind::Switch(legs)) if legs.branches.iter().skip(1).any(|x| *x == s))
}

/// 荷役に使える範囲（分岐器の支障限界と分岐の曲線、車止めの手前 10 m を除く）。短すぎれば None。
pub fn usable_span(net: &Network, s: SegmentId) -> Option<TrackSpan> {
    let seg = net.graph.segment(s)?;
    let margin = |n: NodeId, from_a: bool| match net.graph.node(n).map(|x| &x.kind) {
        Some(NodeKind::Switch(_)) => {
            let number = net
                .switch_numbers
                .get(&n)
                .copied()
                .unwrap_or(crate::netedit::DEFAULT_SWITCH_NUMBER);
            let clear = rail_station::fouling_m(rail_station::EndKind::Switch(number));
            if diverges(net, n, s) {
                clear.max(lead_out(net, s, from_a))
            } else {
                clear
            }
        }
        Some(NodeKind::BufferStop) => BUFFER_MARGIN_M,
        _ => 0.0,
    };
    let round = |x: f64| (x * 10.0).round() / 10.0;
    let t = TrackSpan {
        segment: s.raw(),
        from_m: round(margin(seg.a, true)),
        to_m: round(seg.length_m - margin(seg.b, false)).min(seg.length_m),
    };
    (t.len() >= MIN_SPAN_M).then_some(t)
}

/// 駅の線路と、そこから側線だけを通って続く、ほかの駅に入らない線路（工場の敷地まで伸びた専用線）。
pub fn tracks_of(net: &Network, id: i64, st: &Station) -> Vec<SegmentId> {
    let inside = crate::station::station_segments(net, st);
    let mut seen: BTreeSet<SegmentId> = inside.iter().copied().collect();
    let others: BTreeSet<SegmentId> = net
        .stations
        .iter()
        .filter(|(k, _)| **k != id)
        .flat_map(|(_, s)| crate::station::station_segments(net, s))
        .collect();
    let mut out = inside.clone();
    let mut queue = inside;
    while let Some(s) = queue.pop() {
        let Some(seg) = net.graph.segment(s) else { continue };
        for x in [seg.a, seg.b].into_iter().flat_map(|n| net.graph.segments_at(n)) {
            let siding = net
                .graph
                .segment(x)
                .is_some_and(|q| q.attrs.track_class == TrackClass::Siding);
            if siding && !others.contains(&x) && seen.insert(x) {
                out.push(x);
                queue.push(x);
            }
        }
    }
    out
}

/// 本線から走って行ける線路（分岐器の向きに従う）。
fn reachable(net: &Network) -> BTreeSet<SegmentId> {
    use rail_track::{Dir, Travel};
    let mut seen: BTreeSet<Travel> = BTreeSet::new();
    let mut queue: Vec<Travel> = net
        .graph
        .segments()
        .filter(|s| s.attrs.track_class == TrackClass::Main)
        .flat_map(|s| [Dir::AtoB, Dir::BtoA].map(|dir| Travel { seg: s.id, dir }))
        .collect();
    while let Some(t) = queue.pop() {
        if seen.insert(t) {
            queue.extend(net.graph.next(t));
            // 入換では、線路の上で向きを変えて戻れる
            queue.push(Travel {
                seg: t.seg,
                dir: if t.dir == Dir::AtoB { Dir::BtoA } else { Dir::AtoB },
            });
        }
    }
    seen.into_iter().map(|t| t.seg).collect()
}

// ---- 荷役区間・コンテナホームの編集 ----

#[derive(Debug, Clone, Deserialize)]
pub struct SpotInput {
    pub id: Option<i64>,
    pub station: i64,
    pub name: String,
    #[serde(flatten)]
    pub span: TrackSpan,
    /// 結び付ける拠点（None は自動）
    #[serde(default)]
    pub site: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DockInput {
    pub id: Option<i64>,
    pub station: i64,
    pub name: String,
    pub tracks: Vec<TrackSpan>,
}

fn check_name(name: &str) -> ApiResult<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 20 {
        return Err(err(422, "名前は 1〜20 文字にしてください"));
    }
    Ok(n.to_string())
}

fn check_span(net: &Network, station: i64, t: &TrackSpan) -> ApiResult<()> {
    let st = station_of(net, station)?;
    if !tracks_of(net, station, st).contains(&t.seg()) {
        return Err(err(
            422,
            format!("線路 {} は、この駅と側線でつながっていません", t.segment),
        ));
    }
    let len = seg_len(net, t.seg());
    if !(t.from_m.is_finite() && t.to_m.is_finite())
        || t.from_m < -1e-6
        || t.to_m > len + 1e-6
        || t.len() < MIN_SPAN_M
    {
        return Err(err(
            422,
            format!("範囲は線路の中（0〜{len:.0} m）で {MIN_SPAN_M:.0} m 以上にしてください"),
        ));
    }
    Ok(())
}

/// ほかの荷役区間・ホームと重ならないか（`clash` は自分を除いた設備）。
fn check_free<'a>(
    t: &TrackSpan,
    clash: impl Iterator<Item = (&'static str, &'a String, &'a TrackSpan)>,
) -> ApiResult<()> {
    for (what, name, x) in clash {
        if t.overlaps(x) {
            return Err(err(
                422,
                format!(
                    "{what}「{name}」（{:.0}〜{:.0} m）と重なっています",
                    x.from_m, x.to_m
                ),
            ));
        }
    }
    Ok(())
}

fn others(
    f: &Facilities,
    spot: Option<i64>,
    dock: Option<i64>,
) -> impl Iterator<Item = (&'static str, &String, &TrackSpan)> {
    let a = f
        .spots
        .iter()
        .filter(move |(id, _)| Some(**id) != spot)
        .map(|(_, s)| ("荷役区間", &s.name, &s.span));
    let b = f
        .docks
        .iter()
        .filter(move |(id, _)| Some(**id) != dock)
        .flat_map(|(_, d)| d.tracks.iter().map(move |t| ("コンテナホーム", &d.name, t)));
    a.chain(b)
}

/// 線路に用途を足す・外す。
fn tag(net: &mut Network, s: SegmentId, u: TrackUse, on: bool) {
    let mut r = net.roles.get(&s).cloned().unwrap_or_default();
    r.uses.retain(|x| *x != u);
    if on {
        r.uses.push(u);
        r.uses.sort();
    }
    if r.number.is_empty() && r.uses.is_empty() {
        net.roles.remove(&s);
    } else {
        net.roles.insert(s, r);
    }
}

/// 設備がなくなった線路の用途を外す。
fn untag_empty(net: &mut Network, s: SegmentId, u: TrackUse) {
    let used = match u {
        TrackUse::Loading => net.facilities.spots.values().any(|x| x.span.seg() == s),
        _ => net
            .facilities
            .docks
            .values()
            .any(|d| d.tracks.iter().any(|t| t.seg() == s)),
    };
    if !used {
        tag(net, s, u, false);
    }
}

pub fn save_spot(net: &mut Network, sites: &Sites, i: &SpotInput) -> ApiResult<(String, i64)> {
    let name = check_name(&i.name)?;
    check_span(net, i.station, &i.span)?;
    check_free(&i.span, others(&net.facilities, i.id, None))?;
    if let Some(site) = i.site {
        let s = sites
            .0
            .get(&site)
            .ok_or_else(|| err(422, format!("拠点 {site} がありません")))?;
        let d = distance_m(s, &span_points(net, &i.span)?);
        if d > LINK_M {
            return Err(err(
                422,
                format!(
                    "「{}」の敷地まで {d:.0} m あります。専用線で結べるのは {LINK_M:.0} m 以内です",
                    s.name
                ),
            ));
        }
    }
    let old = match i.id {
        Some(id) => Some(
            net.facilities
                .spots
                .get(&id)
                .map(|x| x.span.seg())
                .ok_or_else(|| err(403, format!("荷役区間 {id} がありません")))?,
        ),
        None => None,
    };
    let id = i.id.unwrap_or_else(|| next_key(&net.facilities.spots));
    let label = format!(
        "荷役区間「{name}」の{}",
        if old.is_some() { "変更" } else { "追加" }
    );
    net.facilities.spots.insert(
        id,
        LoadingSpot {
            station: i.station,
            name,
            span: i.span,
            site: i.site,
        },
    );
    tag(net, i.span.seg(), TrackUse::Loading, true);
    if let Some(s) = old {
        untag_empty(net, s, TrackUse::Loading);
    }
    Ok((label, id))
}

pub fn delete_spot(net: &mut Network, id: i64) -> ApiResult<String> {
    let x = net
        .facilities
        .spots
        .remove(&id)
        .ok_or_else(|| err(403, format!("荷役区間 {id} がありません")))?;
    untag_empty(net, x.span.seg(), TrackUse::Loading);
    Ok(format!("荷役区間「{}」の削除", x.name))
}

pub fn save_dock(net: &mut Network, i: &DockInput) -> ApiResult<(String, i64)> {
    let name = check_name(&i.name)?;
    if i.tracks.is_empty() || i.tracks.len() > 2 {
        return Err(err(422, "コンテナホームに面する線路は 1〜2 本です"));
    }
    for (k, t) in i.tracks.iter().enumerate() {
        check_span(net, i.station, t)?;
        check_free(t, others(&net.facilities, None, i.id))?;
        if i.tracks[..k].iter().any(|x| x.segment == t.segment) {
            return Err(err(422, "ホームの両側には別々の線路を選んでください"));
        }
    }
    let old: Vec<SegmentId> = match i.id {
        Some(id) => net
            .facilities
            .docks
            .get(&id)
            .ok_or_else(|| err(403, format!("コンテナホーム {id} がありません")))?
            .tracks
            .iter()
            .map(TrackSpan::seg)
            .collect(),
        None => Vec::new(),
    };
    let id = i.id.unwrap_or_else(|| next_key(&net.facilities.docks));
    let label = format!(
        "コンテナホーム「{name}」の{}",
        if i.id.is_some() { "変更" } else { "追加" }
    );
    net.facilities.docks.insert(
        id,
        ContainerPlatform {
            station: i.station,
            name,
            tracks: i.tracks.clone(),
        },
    );
    for t in &i.tracks {
        tag(net, t.seg(), TrackUse::ContainerPlatform, true);
    }
    for s in old {
        untag_empty(net, s, TrackUse::ContainerPlatform);
    }
    Ok((label, id))
}

pub fn delete_dock(net: &mut Network, id: i64) -> ApiResult<String> {
    let x = net
        .facilities
        .docks
        .remove(&id)
        .ok_or_else(|| err(403, format!("コンテナホーム {id} がありません")))?;
    for t in &x.tracks {
        untag_empty(net, t.seg(), TrackUse::ContainerPlatform);
    }
    Ok(format!("コンテナホーム「{}」の削除", x.name))
}

// ---- 拠点との結び付き ----

/// 範囲の上の点（約 5 m おき、両端を含む）。
fn span_points(net: &Network, t: &TrackSpan) -> ApiResult<Vec<[f64; 2]>> {
    let h = crate::network::solve_ips(&net.ips_of(t.seg())?)?;
    let k = h.total_len / seg_len(net, t.seg()).max(1e-9);
    let n = (t.len() / 5.0).ceil().clamp(1.0, 1000.0) as usize;
    Ok((0..=n)
        .map(|j| {
            let s = (t.from_m + t.len() * j as f64 / n as f64) * k;
            let (x, y, _) = h.pose_at(s.clamp(0.0, h.total_len));
            let p = h.enu.to_lonlat(x, y);
            [p.lon, p.lat]
        })
        .collect())
}

/// 点から線分への最近点と距離。
fn seg_nearest(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> ([f64; 2], f64) {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l2 = d[0] * d[0] + d[1] * d[1];
    let t = if l2 > 0.0 {
        (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let q = [a[0] + d[0] * t, a[1] + d[1] * t];
    (q, (p[0] - q[0]).hypot(p[1] - q[1]))
}

/// 点と線分の距離。
fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    seg_nearest(p, a, b).1
}

/// 拠点の敷地と、線路の上の点の並びの距離 [m]（敷地の中なら 0）。形のない拠点は、面積の等しい円とみなす。
pub fn distance_m(s: &Site, pts: &[[f64; 2]]) -> f64 {
    let o = [s.lon, s.lat];
    let plane: Vec<[f64; 2]> = pts.iter().map(|p| geom::to_plane(o, *p)).collect();
    match s.polygon.as_deref().filter(|p| p.len() >= 3) {
        Some(poly) => {
            if pts.iter().any(|p| geom::contains(poly, *p)) {
                return 0.0;
            }
            let ring: Vec<[f64; 2]> = poly.iter().map(|p| geom::to_plane(o, *p)).collect();
            let edges = || ring.iter().zip(ring.iter().cycle().skip(1));
            plane
                .iter()
                .flat_map(|p| edges().map(move |(a, b)| seg_dist(*p, *a, *b)))
                .fold(f64::INFINITY, f64::min)
        }
        None => {
            let r = (s.area_m2.max(0.0) / std::f64::consts::PI).sqrt();
            let d = plane
                .iter()
                .map(|p| p[0].hypot(p[1]))
                .fold(f64::INFINITY, f64::min);
            (d - r).max(0.0)
        }
    }
}

// ---- 画面に返す形 ----

#[derive(Debug, Clone, Serialize)]
pub struct ZoneTrackView {
    pub segment: i64,
    pub number: String,
    pub uses: Vec<&'static str>,
    pub length_m: f64,
    pub effective_len_m: f64,
    /// 本線から走って行ける
    pub reachable: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ZoneView {
    pub kind: ZoneKind,
    pub label: &'static str,
    /// 番線の数（分岐器で分かれた線路は番線名でまとめて数える）
    pub count: usize,
    /// 入る貨車の目安（有効長 ÷ 15 m の和）
    pub cars: u32,
    pub tracks: Vec<ZoneTrackView>,
}

/// 結び付く（か、近くの）拠点。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SiteLink {
    pub id: i64,
    pub name: String,
    pub recipe_name: String,
    /// 荷役区間は敷地までの距離 [m]、集配圏は道路距離の換算 [m]
    pub distance_m: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpotView {
    pub id: i64,
    pub name: String,
    pub track: String,
    #[serde(flatten)]
    pub span: TrackSpan,
    /// 選んだ拠点（自動なら None）
    pub chosen: Option<i64>,
    /// 結び付いた拠点（専用線）
    pub site: Option<SiteLink>,
    /// 200 m 以内の拠点（近い順）
    pub near: Vec<SiteLink>,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DockView {
    pub id: i64,
    pub name: String,
    pub tracks: Vec<TrackSpan>,
    pub track_names: Vec<String>,
    /// 着発線に面する（着発線荷役にできる、FT-405）
    pub es: bool,
    pub issues: Vec<String>,
}

/// 荷役区間・ホームを置ける線路。
#[derive(Debug, Clone, Serialize)]
pub struct TrackChoice {
    pub segment: i64,
    pub name: String,
    pub length_m: f64,
    /// 駅エリアの外（工場の敷地まで伸びた専用線など）
    pub outside: bool,
    /// 荷役に使える範囲
    pub usable: Option<TrackSpan>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FacilityView {
    pub station: i64,
    pub zones: Vec<ZoneView>,
    pub spots: Vec<SpotView>,
    pub docks: Vec<DockView>,
    pub tracks: Vec<TrackChoice>,
    /// 集配圏の拠点（コンテナホームがあるとき。コンテナで運ぶ品目を扱う、操業中の拠点。近い順に 30 まで）
    pub catchment: Vec<SiteLink>,
    pub catchment_total: usize,
    pub catchment_km: f64,
}

fn link(c: &Catalog, s: &Site, distance_m: f64) -> SiteLink {
    SiteLink {
        id: s.id,
        name: s.name.clone(),
        recipe_name: c
            .recipes
            .get(&s.recipe)
            .map_or_else(|| s.recipe.clone(), |r| r.name.clone()),
        distance_m,
    }
}

/// コンテナで運ぶ品目を扱う拠点か。
fn uses_containers(c: &Catalog, s: &Site) -> bool {
    let v = crate::sites::view_of(c, s);
    v.capacity.is_some_and(|q| {
        q.inputs.iter().chain(&q.outputs).any(|f| {
            c.products
                .get(&f.product)
                .is_some_and(|p| p.carriers.iter().any(|k| matches!(k, Carrier::Container(_))))
        })
    })
}

fn by_distance(list: &mut [SiteLink]) {
    list.sort_by(|a, b| a.distance_m.total_cmp(&b.distance_m).then(a.id.cmp(&b.id)));
}

/// 駅の構内の設備。
pub fn view(net: &Network, c: &Catalog, sites: &Sites, id: i64) -> ApiResult<FacilityView> {
    let st = station_of(net, id)?;
    let segs = tracks_of(net, id, st);
    let inside: BTreeSet<SegmentId> = crate::station::station_segments(net, st).into_iter().collect();
    let reach = reachable(net);
    let uses = |s: SegmentId| net.roles.get(&s).map_or(&[][..], |r| r.uses.as_slice());
    let zones = ZoneKind::ALL
        .into_iter()
        .filter_map(|kind| {
            let tracks: Vec<ZoneTrackView> = segs
                .iter()
                .filter(|s| uses(**s).iter().any(|u| ZoneKind::of(*u) == Some(kind)))
                .map(|s| ZoneTrackView {
                    segment: s.raw(),
                    number: track_label(net, *s),
                    uses: uses(*s).iter().map(|u| u.label_ja()).collect(),
                    length_m: seg_len(net, *s),
                    effective_len_m: default_effective(net, *s),
                    reachable: reach.contains(s),
                })
                .collect();
            let count = tracks
                .iter()
                .map(|t| t.number.as_str())
                .collect::<BTreeSet<_>>()
                .len();
            (!tracks.is_empty()).then(|| ZoneView {
                kind,
                label: kind.label(),
                count,
                cars: tracks
                    .iter()
                    .map(|t| (t.effective_len_m / WAGON_LEN_M).floor().max(0.0) as u32)
                    .sum(),
                tracks,
            })
        })
        .collect();
    let broken = |s: SegmentId| {
        if reach.contains(&s) {
            Vec::new()
        } else {
            vec![format!("{} は本線とつながっていません", track_label(net, s))]
        }
    };
    let mut spots = Vec::new();
    for (sid, x) in net.facilities.spots.iter().filter(|(_, x)| x.station == id) {
        let pts = span_points(net, &x.span)?;
        let mut near: Vec<SiteLink> = sites
            .0
            .values()
            .filter_map(|s| {
                let d = distance_m(s, &pts);
                (d <= LINK_M).then(|| link(c, s, d))
            })
            .collect();
        by_distance(&mut near);
        let mut issues = broken(x.span.seg());
        let picked = x.site.and_then(|k| near.iter().find(|s| s.id == k));
        if x.site.is_some() && picked.is_none() {
            issues.push("選んだ拠点が近くになくなったので、近い拠点に結び付けています".into());
        }
        if near.is_empty() {
            issues.push(format!(
                "{LINK_M:.0} m 以内に拠点がありません。工場の敷地の中か近くまで線路を伸ばしてください"
            ));
        }
        spots.push(SpotView {
            id: *sid,
            name: x.name.clone(),
            track: track_label(net, x.span.seg()),
            span: x.span,
            chosen: x.site,
            site: picked.or(near.first()).cloned(),
            near,
            issues,
        });
    }
    let docks: Vec<DockView> = net
        .facilities
        .docks
        .iter()
        .filter(|(_, d)| d.station == id)
        .map(|(k, d)| DockView {
            id: *k,
            name: d.name.clone(),
            tracks: d.tracks.clone(),
            track_names: d.tracks.iter().map(|t| track_label(net, t.seg())).collect(),
            es: d
                .tracks
                .iter()
                .any(|t| uses(t.seg()).contains(&TrackUse::ArrivalDeparture)),
            issues: d.tracks.iter().flat_map(|t| broken(t.seg())).collect(),
        })
        .collect();
    let mut catchment = Vec::new();
    if !docks.is_empty() && !st.area.is_empty() {
        let n = st.area.len().max(1) as f64;
        let (lon, lat) = st
            .area
            .iter()
            .fold((0.0, 0.0), |a, p| (a.0 + p.0 / n, a.1 + p.1 / n));
        let o = [lon, lat];
        for s in sites.0.values().filter(|s| s.active) {
            let q = geom::to_plane(o, [s.lon, s.lat]);
            let road = q[0].hypot(q[1]) * DETOUR;
            if road <= CATCHMENT_KM * 1000.0 && uses_containers(c, s) {
                catchment.push(link(c, s, road));
            }
        }
        by_distance(&mut catchment);
    }
    let catchment_total = catchment.len();
    catchment.truncate(30);
    Ok(FacilityView {
        station: id,
        zones,
        spots,
        docks,
        tracks: segs
            .iter()
            .map(|s| TrackChoice {
                segment: s.raw(),
                name: track_label(net, *s),
                length_m: seg_len(net, *s),
                outside: !inside.contains(s),
                usable: usable_span(net, *s),
            })
            .collect(),
        catchment,
        catchment_total,
        catchment_km: CATCHMENT_KM,
    })
}

/// 地図に描く設備（すべての駅）。
#[derive(Debug, Clone, Serialize)]
pub struct FacilityLine {
    /// spot・dock
    pub kind: &'static str,
    pub id: i64,
    pub station: i64,
    pub name: String,
    pub coords: Vec<[f64; 2]>,
}

pub fn map_lines(net: &Network) -> ApiResult<Vec<FacilityLine>> {
    let spots = net
        .facilities
        .spots
        .iter()
        .map(|(id, s)| ("spot", *id, s.station, &s.name, &s.span));
    let docks = net
        .facilities
        .docks
        .iter()
        .flat_map(|(id, d)| d.tracks.iter().map(move |t| ("dock", *id, d.station, &d.name, t)));
    spots
        .chain(docks)
        .map(|(kind, id, station, name, t)| {
            Ok(FacilityLine {
                kind,
                id,
                station,
                name: name.clone(),
                coords: span_points(net, t)?,
            })
        })
        .collect()
}

// ---- 書き込みスレッドを通す入口 ----

pub fn get_view(w: &crate::Writer, id: i64) -> ApiResult<FacilityView> {
    w.call(move |st| {
        let s = st.store.as_ref().ok_or_else(crate::writer::no_project)?;
        let net = crate::network::load(s.conn())?;
        let c = crate::industry::catalog(s.conn())?;
        view(&net, &c, &crate::sites::load(s.conn())?, id)
    })?
}

/// 荷役区間を保存する（拠点までの距離を調べるので、拠点も読む）。
pub fn run_save_spot(w: &crate::Writer, i: SpotInput) -> ApiResult<i64> {
    let sites = w.call(|st| {
        let s = st.store.as_ref().ok_or_else(crate::writer::no_project)?;
        crate::sites::load(s.conn())
    })??;
    crate::netmodel::edit(w, move |n| save_spot(n, &sites, &i))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::template::tests::{line_with_station, ll, templated};

    /// 駅の中の最も長い本線
    fn main_of(n: &Network, st: i64) -> i64 {
        crate::station::station_segments(n, &n.stations[&st])
            .into_iter()
            .filter(|s| n.graph.segment(*s).unwrap().attrs.track_class == TrackClass::Main)
            .max_by(|a, b| seg_len(n, *a).total_cmp(&seg_len(n, *b)))
            .unwrap()
            .raw()
    }

    fn zone(
        n: &Network,
        st: i64,
        kind: ZoneKind,
        r: (f64, f64),
        side: &str,
        tracks: u8,
        ends: &str,
    ) -> ZoneInput {
        ZoneInput {
            station: st,
            kind,
            segment: main_of(n, st),
            from_m: r.0,
            to_m: r.1,
            side: side.into(),
            tracks,
            ends: ends.into(),
            prefix: String::new(),
        }
    }

    /// 操車場・引き込み線・コンテナホームを1つの駅に併設する
    fn combined() -> (Network, i64) {
        let (mut n, st) = line_with_station(3000.0, 1, 800.0, 2200.0);
        let z = zone(&n, st, ZoneKind::Yard, (50.0, 1350.0), "left", 4, "both");
        assert_eq!(add_zone(&mut n, &z).unwrap().1.len(), 4);
        let z = zone(&n, st, ZoneKind::Siding, (50.0, 450.0), "right", 1, "start");
        assert_eq!(add_zone(&mut n, &z).unwrap().1.len(), 1);
        let z = zone(&n, st, ZoneKind::Container, (500.0, 1150.0), "right", 2, "both");
        assert_eq!(add_zone(&mut n, &z).unwrap().1.len(), 2);
        (n, st)
    }

    fn site(id: i64, x: f64, y: f64, half: Option<f64>) -> Site {
        let c = ll(x, y);
        Site {
            id,
            recipe: "paper_mill".into(),
            name: format!("拠点{id}"),
            lon: c[0],
            lat: c[1],
            area_m2: half.map_or(0.0, |h| 4.0 * h * h),
            polygon: half.map(|h| {
                vec![
                    ll(x - h, y - h),
                    ll(x + h, y - h),
                    ll(x + h, y + h),
                    ll(x - h, y + h),
                ]
            }),
            origin: "drawn".into(),
            underlay_key: None,
            capacity_factor: 1.0,
            storage_floors: 1,
            population: None,
            active: true,
        }
    }

    fn sites(list: Vec<Site>) -> Sites {
        Sites(list.into_iter().map(|s| (s.id, s)).collect())
    }

    /// 1つの駅に操車場・引き込み線・コンテナホームを置け、走行ネットワークとして保存される
    /// （FT-401 の受け入れ条件、AC-F05-1、TC-FSTN-001・005・007）
    #[test]
    fn one_station_holds_all_zones_as_real_tracks() {
        let cat = Catalog::builtin().unwrap();
        let (n, st) = combined();
        let v = view(&n, &cat, &Sites::default(), st).unwrap();
        let got: Vec<_> = v.zones.iter().map(|z| (z.kind, z.count)).collect();
        assert_eq!(
            got,
            [
                (ZoneKind::Yard, 4),
                (ZoneKind::Siding, 1),
                (ZoneKind::Container, 2)
            ]
        );
        // どの線路も本線から走って行ける
        for z in &v.zones {
            assert!(z.tracks.iter().all(|t| t.reachable), "{z:?}");
            assert!(z.cars > 0);
        }
        assert_eq!((v.spots.len(), v.docks.len()), (1, 1));
        assert_eq!(v.docks[0].track_names, ["コンテナ1", "コンテナ2"]);
        assert!(v.docks[0].issues.is_empty() && !v.docks[0].es);
        // ホームをはさむ2本は 10 m 離れる
        let d = &v.docks[0];
        let (a, b) = (
            span_points(&n, &d.tracks[0]).unwrap(),
            span_points(&n, &d.tracks[1]).unwrap(),
        );
        let gap = b
            .iter()
            .map(|p| {
                a.iter()
                    .map(|q| {
                        let v = geom::to_plane(*p, *q);
                        v[0].hypot(v[1])
                    })
                    .fold(f64::INFINITY, f64::min)
            })
            .fold(f64::INFINITY, f64::min);
        assert!((9.5..=12.0).contains(&gap), "{gap}");

        // 保存して読み直しても同じ。1つの操作で元に戻る
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::netmodel::tests::store(&dir);
        let h0 = s.content_hash().unwrap();
        let mut h = rail_core::command::History::with_limit(100);
        let m = n.clone();
        let c = crate::netmodel::changes_for(s.conn(), move |x| {
            *x = m;
            Ok("x".into())
        })
        .unwrap();
        h.execute(&mut s, Box::new(c)).unwrap();
        let back = crate::network::load(s.conn()).unwrap();
        assert_eq!(back.facilities, n.facilities);
        assert_eq!(crate::netmodel::to_rows(&back), crate::netmodel::to_rows(&n));
        h.undo(&mut s).unwrap();
        assert_eq!(s.content_hash().unwrap(), h0);
        h.redo(&mut s).unwrap();
        assert_eq!(crate::network::load(s.conn()).unwrap().facilities, n.facilities);
    }

    /// 荷役区間は、敷地にかかるか 200 m 以内の拠点と専用線で結び付く（AC-F05-2）
    #[test]
    fn spots_link_to_nearby_sites() {
        let cat = Catalog::builtin().unwrap();
        let (mut n, st) = combined();
        // 引き込み線は x = 890〜1290、y = −4 の辺り
        let all = sites(vec![
            site(1, 1100.0, -90.0, Some(80.0)),
            site(2, 1100.0, -300.0, Some(150.0)),
            site(3, 1100.0, -500.0, Some(200.0)),
            site(4, 1100.0, 150.0, None),
        ]);
        let v = view(&n, &cat, &all, st).unwrap();
        let sp = &v.spots[0];
        let near: Vec<_> = sp.near.iter().map(|s| (s.id, s.distance_m.round())).collect();
        assert_eq!(near, [(1, 6.0), (2, 146.0), (4, 154.0)]);
        assert_eq!(sp.site.as_ref().unwrap().id, 1);
        assert!(sp.issues.is_empty());
        // 敷地の中なら 0 m
        assert_eq!(
            distance_m(&site(9, 1100.0, 0.0, Some(50.0)), &[ll(1100.0, -4.0)]),
            0.0
        );

        // 結び付ける拠点を選べる。遠い拠点は選べない
        let mut i = SpotInput {
            id: Some(sp.id),
            station: st,
            name: "製紙工場の専用線".into(),
            span: sp.span,
            site: Some(2),
        };
        save_spot(&mut n, &all, &i).unwrap();
        let v = view(&n, &cat, &all, st).unwrap();
        assert_eq!(v.spots[0].site.as_ref().unwrap().id, 2);
        i.site = Some(3);
        let e = save_spot(&mut n, &all, &i).unwrap_err();
        assert!(e.code == "E-STN-422" && e.message_ja.contains("200 m"), "{e:?}");
        // 選んだ拠点がなくなれば、近い拠点へ。拠点がなければ知らせる
        let v = view(&n, &cat, &sites(vec![site(1, 1100.0, -90.0, Some(80.0))]), st).unwrap();
        assert_eq!(v.spots[0].site.as_ref().unwrap().id, 1);
        assert_eq!(v.spots[0].issues.len(), 1);
        let v = view(&n, &cat, &Sites::default(), st).unwrap();
        assert!(v.spots[0].site.is_none() && !v.spots[0].issues.is_empty());
    }

    /// コンテナ駅は工場に隣接していなくてよい：集配圏の中の拠点と結ばれる（TC-FSTN-008）
    #[test]
    fn container_station_needs_no_adjacent_site() {
        let cat = Catalog::builtin().unwrap();
        let (mut n, st) = line_with_station(3000.0, 1, 800.0, 2200.0);
        let all = sites(vec![
            site(1, 30_000.0, 0.0, Some(100.0)),
            site(2, 1500.0, 45_000.0, Some(100.0)),
            site(3, 11_500.0, 0.0, Some(100.0)),
        ]);
        // コンテナホームがなければ集配圏もない
        assert!(view(&n, &cat, &all, st).unwrap().catchment.is_empty());
        let z = zone(&n, st, ZoneKind::Container, (100.0, 1200.0), "left", 1, "both");
        add_zone(&mut n, &z).unwrap();
        let v = view(&n, &cat, &all, st).unwrap();
        // 10 km・28.5 km × 1.3 は 50 km 以内、45 km × 1.3 は外
        let got: Vec<_> = v
            .catchment
            .iter()
            .map(|s| (s.id, (s.distance_m / 1000.0).round()))
            .collect();
        assert_eq!(got, [(3, 13.0), (1, 37.0)]);
        assert!(v.docks[0].issues.is_empty());
    }

    /// 引き込み線は駅エリアの外（工場の敷地）まで伸びてよい
    #[test]
    fn siding_may_leave_the_station_area() {
        let cat = Catalog::builtin().unwrap();
        let (mut n, st) = line_with_station(3000.0, 1, 800.0, 2200.0);
        let z = zone(&n, st, ZoneKind::Siding, (900.0, 1380.0), "right", 1, "start");
        let made = add_zone(&mut n, &z).unwrap().1[0];
        // 線路モードで車止めの先の点を動かし、駅エリアの外へ伸ばす
        let mut ips = crate::network::to_input(&n.ips_of(SegmentId::new(made)).unwrap());
        let q = ll(3400.0, -4.0);
        let last = ips.last_mut().unwrap();
        (last.lon, last.lat) = (q[0], q[1]);
        let u = serde_json::from_value(serde_json::json!({
            "segment": made, "ips": ips, "class": "siding", "vips": [
                {"s_m": 0.0, "z_m": 10.0, "rv_m": null},
                {"s_m": 1700.0, "z_m": 10.0, "rv_m": null}
            ],
        }))
        .unwrap();
        crate::netedit::update(&mut n, &u).unwrap();
        let out = made;
        let v = view(&n, &cat, &Sites::default(), st).unwrap();
        let t = v.tracks.iter().find(|t| t.segment == out).unwrap();
        assert!(t.outside);
        let all = sites(vec![site(1, 3300.0, -40.0, Some(60.0))]);
        let usable = t.usable.unwrap();
        // 伸ばした先の 300 m に置き直す
        let i = SpotInput {
            id: Some(1),
            station: st,
            name: "工場の中".into(),
            span: TrackSpan {
                from_m: usable.to_m - 300.0,
                ..usable
            },
            site: Some(1),
        };
        save_spot(&mut n, &all, &i).unwrap();
        let v = view(&n, &cat, &all, st).unwrap();
        let sp = v.spots.iter().find(|s| s.name == "工場の中").unwrap();
        assert_eq!(sp.site.as_ref().unwrap().distance_m, 0.0);
        let siding = v.zones.iter().find(|z| z.kind == ZoneKind::Siding).unwrap();
        assert!(siding.tracks.iter().any(|t| t.segment == out && t.reachable));
        // 本線は側線ではないので、駅の外の本線は選べない
        let far = n
            .graph
            .segments()
            .find(|s| {
                s.attrs.track_class == TrackClass::Main && !v.tracks.iter().any(|t| t.segment == s.id.raw())
            })
            .unwrap()
            .id
            .raw();
        let bad = SpotInput {
            span: TrackSpan {
                segment: far,
                from_m: 10.0,
                to_m: 100.0,
            },
            ..i
        };
        assert_eq!(save_spot(&mut n, &all, &bad).unwrap_err().code, "E-STN-422");
    }

    /// 線路を分ける・消す・駅を消すと、設備もついてくる
    #[test]
    fn facilities_follow_track_edits() {
        let (n0, st) = combined();
        let sp = n0.facilities.spots.values().next().unwrap().clone();
        let s = sp.span.seg();
        // 荷役区間の途中では分けられない。手前で分けると先の線路へ移る
        let mut n = n0.clone();
        let mid = (sp.span.from_m + sp.span.to_m) / 2.0;
        let e = crate::netedit::split_with_geometry(&mut n, s, mid).unwrap_err();
        assert!(
            e.code == "E-STN-404" && e.message_ja.contains("荷役区間"),
            "{e:?}"
        );
        let mut i = SpotInput {
            id: Some(1),
            station: st,
            name: sp.name.clone(),
            span: TrackSpan {
                from_m: 200.0,
                to_m: 300.0,
                ..sp.span
            },
            site: None,
        };
        save_spot(&mut n, &Sites::default(), &i).unwrap();
        crate::netedit::split_with_geometry(&mut n, s, 150.0).unwrap();
        let moved = n.facilities.spots[&1].span;
        assert_ne!(moved.segment, s.raw());
        assert!((moved.from_m - 50.0).abs() < 0.5 && (moved.to_m - 150.0).abs() < 0.5);
        // 重なる範囲・短い範囲・名前なしは置けない
        i.id = None;
        i.span = TrackSpan {
            from_m: 100.0,
            to_m: 160.0,
            ..moved
        };
        for bad in [
            i.clone(),
            SpotInput {
                span: TrackSpan {
                    from_m: 0.0,
                    to_m: 10.0,
                    ..moved
                },
                ..i.clone()
            },
            SpotInput {
                name: " ".into(),
                span: TrackSpan {
                    from_m: 0.0,
                    to_m: 40.0,
                    ..moved
                },
                ..i.clone()
            },
        ] {
            assert_eq!(
                save_spot(&mut n, &Sites::default(), &bad).unwrap_err().code,
                "E-STN-422"
            );
        }
        // 荷役区間を消すと、線路の用途も外れる（線路は残る）
        delete_spot(&mut n, 1).unwrap();
        let uses = &n.roles[&SegmentId::new(moved.segment)].uses;
        assert!(!uses.contains(&TrackUse::Loading));

        // 面する線路を1本消してもホームは残り、2本とも消すとなくなる
        let mut n = n0.clone();
        let d = n.facilities.docks[&1].clone();
        crate::netedit::delete(&mut n, d.tracks[1].seg()).unwrap();
        assert_eq!(n.facilities.docks[&1].tracks.len(), 1);
        crate::netedit::delete(&mut n, d.tracks[0].seg()).unwrap();
        assert!(n.facilities.docks.is_empty());

        let mut n = n0.clone();
        crate::station::delete_station(&mut n, st).unwrap();
        assert_eq!(n.facilities, Facilities::default());
        // 線路の微小な短縮（0.5 m 以内）では荷役区間が線路長に収まり、再保存できる
        let mut n = n0.clone();
        let sp = n.facilities.spots[&1].clone();
        let s = sp.span.seg();
        let len = seg_len(&n, s);
        let at_end = SpotInput {
            id: Some(1),
            station: st,
            name: sp.name.clone(),
            span: TrackSpan {
                from_m: 100.0,
                to_m: len,
                ..sp.span
            },
            site: None,
        };
        save_spot(&mut n, &Sites::default(), &at_end).unwrap();
        let mut ips = crate::network::to_input(&n.ips_of(s).unwrap());
        let h = crate::network::solve_ips(&n.ips_of(s).unwrap()).unwrap();
        let (x, y, _) = h.pose_at(h.total_len - 0.3);
        let q = h.enu.to_lonlat(x, y);
        if let Some(last) = ips.last_mut() {
            (last.lon, last.lat) = (q.lon, q.lat);
        }
        let u = serde_json::from_value(serde_json::json!({
            "segment": s.raw(), "ips": ips, "class": "siding", "vips": [
                {"s_m": 0.0, "z_m": 10.0, "rv_m": null},
                {"s_m": len - 1.0, "z_m": 10.0, "rv_m": null}
            ],
        }))
        .unwrap();
        crate::netedit::update(&mut n, &u).unwrap();
        let clamped = n.facilities.spots[&1].span;
        assert!(clamped.to_m <= seg_len(&n, s) + 1e-6);
        save_spot(
            &mut n,
            &Sites::default(),
            &SpotInput {
                span: clamped,
                ..at_end
            },
        )
        .unwrap();
    }

    /// 置けない区画は、何も変えずに理由を出す
    #[test]
    fn zone_errors() {
        let (n, st) = line_with_station(3000.0, 1, 800.0, 2200.0);
        let base = zone(&n, st, ZoneKind::Siding, (100.0, 500.0), "left", 1, "start");
        let code = |z: ZoneInput| {
            let mut m = n.clone();
            let e = add_zone(&mut m, &z).unwrap_err();
            (e.code, e.message_ja)
        };
        let (c, m) = code(ZoneInput {
            tracks: 5,
            ..base.clone()
        });
        assert!(c == "E-STN-421" && m.contains("1〜4 本"), "{m}");
        let (c, m) = code(ZoneInput {
            to_m: 130.0,
            ..base.clone()
        });
        assert!(c == "E-STN-421" && m.contains("荷役1"), "{m}");
        // 短い範囲に何本も置けない：何本目かを出す
        let (_, m) = code(ZoneInput {
            to_m: 260.0,
            tracks: 4,
            ..base.clone()
        });
        assert!(m.contains("本目"), "{m}");
        assert_eq!(code(ZoneInput { segment: 999, ..base }).0, "E-STN-421");
    }

    /// ほかの線路・ホームと重なる側には置けない。自動なら空いている側に置く
    #[test]
    fn zones_do_not_overlap() {
        let (mut n0, st) = templated("passing");
        n0.platforms.clear();
        // 待避線のある側（左右は雛形しだい）では断り、反対側には置ける
        let base = zone(&n0, st, ZoneKind::Siding, (150.0, 600.0), "left", 1, "start");
        let on = |side: &str| {
            let mut m = n0.clone();
            let z = ZoneInput {
                side: side.into(),
                ..base.clone()
            };
            add_zone(&mut m, &z).map(|r| (m, r.1[0]))
        };
        let (bad, good) = if on("left").is_err() {
            ("left", "right")
        } else {
            ("right", "left")
        };
        let e = on(bad).unwrap_err();
        assert!(
            e.code == "E-STN-421" && e.message_ja.contains("重なります"),
            "{e:?}"
        );
        let (a, _) = on(good).unwrap();
        let (b, id) = on("auto").unwrap();
        let pts = |m: &Network, s: i64| {
            let t = TrackSpan {
                segment: s,
                from_m: 200.0,
                to_m: 210.0,
            };
            span_points(m, &t).unwrap()[0]
        };
        let d = geom::to_plane(pts(&a, id), pts(&b, id));
        assert!(d[0].hypot(d[1]) < 0.01, "{d:?}");

        // 引き込み線の側に、もう1つは重ねられない。両側ともふさがっていれば両方の理由が出る
        let mut n = b;
        let rest = main_of(&n, st);
        let e = add_zone(
            &mut n,
            &ZoneInput {
                segment: rest,
                from_m: 20.0,
                to_m: 300.0,
                side: "auto".into(),
                ..base.clone()
            },
        )
        .unwrap_err();
        assert!(
            e.message_ja.contains("左：") && e.message_ja.contains("右："),
            "{e:?}"
        );

        // 空いている側にホームがあれば、ホームの範囲には置けない
        let mut n = n0.clone();
        n.platforms.insert(
            1,
            rail_station::PlatformFace {
                station: st,
                segment: SegmentId::new(base.segment),
                from_m: 200.0,
                to_m: 400.0,
                side: if good == "left" { Side::Left } else { Side::Right },
                group: String::new(),
                effective_len_m: 190.0,
            },
        );
        let z = ZoneInput {
            side: good.into(),
            from_m: 30.0,
            to_m: 180.0,
            ..base.clone()
        };
        add_zone(&mut n.clone(), &z).unwrap();
        let e = add_zone(
            &mut n,
            &ZoneInput {
                from_m: 30.0,
                to_m: 300.0,
                ..z
            },
        )
        .unwrap_err();
        assert!(e.message_ja.contains("のホーム（200〜400 m）"), "{e:?}");
    }

    /// 待避線の外側に、片側だけつないだ2本のコンテナホームを置ける
    #[test]
    fn container_zone_outside_a_loop() {
        let (n, st) = templated("passing");
        let loop_ = n
            .graph
            .segments()
            .filter(|s| s.attrs.track_class == TrackClass::SubMain)
            .max_by(|a, b| a.length_m.total_cmp(&b.length_m))
            .unwrap()
            .id;
        let on = |side: &str, from: f64| {
            let z = ZoneInput {
                segment: loop_.raw(),
                ..zone(
                    &n,
                    st,
                    ZoneKind::Container,
                    (from, from + 280.0),
                    side,
                    2,
                    "start",
                )
            };
            add_zone(&mut n.clone(), &z)
        };
        assert_eq!(on("left", 80.0).unwrap().1.len(), 2);
        assert_eq!(on("auto", 80.0).unwrap().1.len(), 2);
        // 内側は1番線、外側の 370 m の辺りからはホーム（駅エリアの端の丸めで、環境により数 m 変わる）
        let f = n.platforms.values().find(|f| f.segment == loop_).unwrap();
        let face = format!("「2番線」のホーム（{:.0}〜{:.0} m）", f.from_m, f.to_m);
        let e = on("right", 80.0).unwrap_err();
        assert!(e.message_ja.contains("「1番線」と重なります"), "{e:?}");
        let e = on("left", 100.0).unwrap_err();
        assert!(e.message_ja.contains(&face), "{e:?}");
    }

    /// 続けて足すと番号が続く。用途から区画が決まる
    #[test]
    fn numbering_and_zone_of_uses() {
        let (mut n, st) = line_with_station(3000.0, 1, 800.0, 2200.0);
        let z = zone(&n, st, ZoneKind::Siding, (100.0, 400.0), "left", 2, "start");
        add_zone(&mut n, &z).unwrap();
        let z = zone(&n, st, ZoneKind::Siding, (500.0, 900.0), "left", 1, "end");
        add_zone(&mut n, &z).unwrap();
        let names: Vec<_> = n.facilities.spots.values().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["荷役1", "荷役2", "荷役3"]);
        let freight = TrackUse::ALL.into_iter().filter(|u| u.is_freight());
        assert!(freight.clone().all(|u| ZoneKind::of(u).is_some()));
        assert!(TrackUse::ALL
            .into_iter()
            .all(|u| u.is_freight() == ZoneKind::of(u).is_some()));
    }

    /// 貨物駅のテンプレートは、荷役区間・コンテナホームも置く
    #[test]
    fn templates_are_equipped() {
        let (n, _) = templated("small_siding");
        assert_eq!(n.facilities.spots.len(), 1);
        let (n, st) = templated("container_es");
        let cat = Catalog::builtin().unwrap();
        let v = view(&n, &cat, &Sites::default(), st).unwrap();
        assert!(v.docks.len() == 1 && v.docks[0].es, "{:?}", v.docks);
        assert!(templated("flat_yard_small").0.facilities.spots.is_empty());
    }

    /// 2本の荷役線にはさまれたコンテナホームの本体には新しい区画を重ねられない
    #[test]
    fn zone_cannot_overlap_container_platform_body() {
        let (mut n, st) = line_with_station(3000.0, 1, 800.0, 2200.0);
        let z = zone(&n, st, ZoneKind::Container, (100.0, 1200.0), "left", 2, "both");
        let made = add_zone(&mut n, &z).unwrap().1;
        // ホームの手前（120 m）から分岐できるよう、ホーム範囲を 200〜450 m にそろえる
        save_dock(
            &mut n,
            &DockInput {
                id: Some(1),
                station: st,
                name: "ホーム1".into(),
                tracks: vec![
                    TrackSpan {
                        segment: made[0],
                        from_m: 200.0,
                        to_m: 450.0,
                    },
                    TrackSpan {
                        segment: made[1],
                        from_m: 200.0,
                        to_m: 450.0,
                    },
                ],
            },
        )
        .unwrap();
        // 1本目（コンテナ1）の左側は2本目（コンテナ2）との間のホーム本体 → 重なりで拒否
        let inner = ZoneInput {
            station: st,
            kind: ZoneKind::Siding,
            segment: made[0],
            from_m: 120.0,
            to_m: 450.0,
            side: "left".into(),
            tracks: 1,
            ends: "start".into(),
            prefix: String::new(),
        };
        let e = add_zone(&mut n.clone(), &inner).unwrap_err();
        assert!(
            e.code == "E-STN-421" && e.message_ja.contains("コンテナホーム「ホーム1」"),
            "{e:?}"
        );
        // 2本目（コンテナ2）の外側（左）には置ける
        let outer = ZoneInput {
            segment: made[1],
            ..inner
        };
        assert_eq!(add_zone(&mut n, &outer).unwrap().1.len(), 1);
    }
}
