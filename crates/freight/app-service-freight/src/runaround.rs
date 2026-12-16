//! 機回し（FT-009）：終端の駅で機関車を列車の反対側へ付け替える手順と所要時間。
//!
//! 到着線 T と機回し線 R が両端で同じ分岐器につながる「機回し線」の配線を前提にする。
//! 列車は T に、先頭（機関車）を出口側の分岐器の手前 [`FOULING_M`] に止めて到着している。
//!
//! 1. 開放（[`UNCOUPLE_S`]）
//! 2. 進路を作る（出口側の引上げへ）→ 単機で前進し、出口側の分岐器を [`CLEAR_M`] 越える
//! 3. 進路を作る（R を通って入口側へ）→ 単機で後退し、R を通って入口側の分岐器を越える
//! 4. 進路を作る（T へ）→ 単機で前進し、T の列車の後部に着く
//! 5. 連結（[`COUPLE_S`]）・ブレーキ試験（[`BRAKE_TEST_S`]）
//!
//! 単機の移動は入換の速度 [`SHUNT_KMH`] を上限に、機関車だけの走行計算（rail_runcalc）で求める。
//! 引上げ線・機回し線に機関車が入れるか（建築限界・軸重・電化など）も照査する。
//!
//! エラーコード：E-STN-411 配線が機回しにならない、E-STN-412 編成が機回しに合わない、
//! E-STN-413 長さが足りない、E-STN-414 機関車が入れない線路がある（建築限界・軸重など）。
//! 線路がない・編成がないときは E-STN-407・E-VEH-303。
//!
//! trace: FT-009

use crate::api::ApiResult;
use crate::network::Network;
use crate::station::err;
use rail_runcalc::{PowerSpan, RunPath, SpeedLimit};
use rail_track::{Dir, NodeId, NodeKind, SegmentId, TrackAttrs, Travel};

/// 入換の速度の上限 [km/h]
pub const SHUNT_KMH: f64 = 25.0;
/// 到着した列車の先頭と、出口側の分岐器（車両接触限界）との余裕 [m]
pub const FOULING_M: f64 = 20.0;
/// 単機が分岐器を越えて止まる余裕 [m]
pub const CLEAR_M: f64 = 10.0;
/// 開放 [s]
pub const UNCOUPLE_S: f64 = 60.0;
/// 進路を作る（1回）[s]
pub const ROUTE_S: f64 = 30.0;
/// 連結 [s]
pub const COUPLE_S: f64 = 120.0;
/// ブレーキ試験 [s]
pub const BRAKE_TEST_S: f64 = 300.0;
/// 引上げ線の長さをたどる上限 [m]
const HEADSHUNT_MAX_M: f64 = 5000.0;

/// 機回しの計算の入力（画面から）。
#[derive(Debug, Clone, serde::Deserialize)]
pub struct RunaroundInput {
    pub consist_id: i64,
    /// 到着線（列車が止まっている線路）
    pub arrival: i64,
    /// 機回し線
    pub runaround: i64,
    /// 到着した向き（true：a 端から b 端へ進んで到着）
    pub a_to_b: bool,
}

/// 手順の1つ。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct RunaroundStep {
    /// 手順の名前（日本語）
    pub label: String,
    /// "work"（作業）| "route"（進路）| "move"（単機の移動）
    pub kind: &'static str,
    pub time_s: f64,
    /// 単機の移動の距離 [m]（作業・進路は 0）
    pub distance_m: f64,
}

/// 機回しの結果（画面へ）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct RunaroundView {
    pub steps: Vec<RunaroundStep>,
    pub total_s: f64,
    pub loco_length_m: f64,
    pub cars_length_m: f64,
    pub warnings: Vec<String>,
}

fn seg_name(net: &Network, s: SegmentId) -> String {
    net.roles
        .get(&s)
        .map(|r| r.number.clone())
        .filter(|x| !x.is_empty())
        .unwrap_or_else(|| format!("線路 {}", s.raw()))
}

/// 到着線の端 `n` で、到着線から出ていく先の線路（引上げ側）。機回し線 `r` も同じ端から出られること。
fn lead_at(net: &Network, t: SegmentId, r: SegmentId, n: NodeId) -> ApiResult<Travel> {
    let g = &net.graph;
    let ts = g.segment(t).ok_or_else(|| err(407, "到着線がありません"))?;
    let rs = g.segment(r).ok_or_else(|| err(407, "機回し線がありません"))?;
    let (Some(td), Some(rd)) = (ts.dir_from(n), rs.dir_from(n)) else {
        return Err(err(411, "到着線と機回し線が両端で同じ分岐器につながっていません"));
    };
    if !matches!(g.node(n).map(|x| &x.kind), Some(NodeKind::Switch(_))) {
        return Err(err(411, "到着線と機回し線の分かれる所が分岐器ではありません"));
    }
    // 到着線から n を越えて出る線路（機回し線ではないもの）
    let out_t: Vec<Travel> = g
        .next(Travel {
            seg: t,
            dir: td.reversed(),
        })
        .into_iter()
        .filter(|x| x.seg != r)
        .collect();
    let out_r: Vec<Travel> = g
        .next(Travel {
            seg: r,
            dir: rd.reversed(),
        })
        .into_iter()
        .filter(|x| x.seg != t)
        .collect();
    out_t.into_iter().find(|x| out_r.contains(x)).ok_or_else(|| {
        err(
            411,
            "分岐器の先に、到着線と機回し線の両方から入れる線路（引上げ線）がありません",
        )
    })
}

/// `start` から先へ、普通の接続点だけを通ってたどった線路と長さ（分岐器・車止めで止まる）。
fn headshunt(net: &Network, start: Travel) -> (Vec<SegmentId>, f64) {
    let g = &net.graph;
    let mut segs = vec![start.seg];
    let mut len = g.segment(start.seg).map_or(0.0, |s| s.length_m);
    let mut cur = start;
    while len < HEADSHUNT_MAX_M {
        let Some(seg) = g.segment(cur.seg) else { break };
        let at = seg.exit(cur.dir);
        if !matches!(g.node(at).map(|x| &x.kind), Some(NodeKind::Plain)) {
            break;
        }
        let nx = g.next(cur);
        let [n] = nx.as_slice() else { break };
        if segs.contains(&n.seg) {
            break;
        }
        segs.push(n.seg);
        len += g.segment(n.seg).map_or(0.0, |s| s.length_m);
        cur = *n;
    }
    (segs, len)
}

/// 単機の移動：平坦・直線で、入換の速度以下、止まって発車し止まる。
fn loco_move(loco: &rail_runcalc::TrainDyn, d: f64, attrs: &TrackAttrs) -> ApiResult<f64> {
    let path = RunPath {
        length_m: d,
        elevation: vec![(0.0, 0.0), (d, 0.0)],
        curvature: vec![],
        limits: vec![SpeedLimit {
            from_m: 0.0,
            to_m: d,
            v_kmh: SHUNT_KMH,
        }],
        tunnels: vec![],
        power: vec![PowerSpan {
            from_m: 0.0,
            to_m: d,
            electrification: attrs.electrification,
            gauges: attrs.gauges,
            dead: None,
        }],
    };
    let req = rail_runcalc::RunRequest {
        path,
        stops: vec![],
        options: rail_runcalc::RunOptions::default(),
    };
    let r = rail_runcalc::compute_run(loco, &req).map_err(|e| crate::stock::err(306, e.to_string()))?;
    r.total_ms.map(|ms| ms as f64 / 1000.0).ok_or_else(|| {
        crate::stock::err(
            306,
            "機関車の単機の移動を計算できません（電化・力行の設定を確かめてください）",
        )
    })
}

/// 機回しの手順と所要時間を計算する（読み取りだけ）。
pub fn compute(
    stock: &crate::stock::StockData,
    net: &Network,
    input: &RunaroundInput,
) -> ApiResult<RunaroundView> {
    let c = stock
        .consists
        .get(&input.consist_id)
        .ok_or_else(|| crate::stock::err(303, format!("編成 {} がありません", input.consist_id)))?;
    let vt = stock.vehicle_types();
    let st = rail_runcalc::Stock {
        types: &vt,
        units: &stock.units,
    };
    let first = c
        .consist
        .slots
        .first()
        .ok_or_else(|| crate::stock::err(304, "編成に車両がありません"))?;
    let lt = st
        .type_of(first.unit)
        .ok_or_else(|| crate::stock::err(304, "先頭の車両の形式がありません"))?;
    if lt.category != rail_runcalc::Category::Loco || lt.traction.is_none() || c.consist.slots.len() < 2 {
        return Err(err(
            412,
            "機回しには、先頭が機関車で、後ろに車両がつながった編成が必要です",
        ));
    }
    if c.consist
        .slots
        .iter()
        .skip(1)
        .any(|s| st.type_of(s.unit).is_some_and(|t| t.traction.is_some()))
    {
        return Err(err(
            412,
            "先頭の機関車のほかに動力のある車両があります（機回しは機関車1両で計算します）",
        ));
    }
    let to_err = |is: Vec<rail_runcalc::ConsistIssue>| {
        crate::stock::err(
            304,
            is.iter().map(ToString::to_string).collect::<Vec<_>>().join("。"),
        )
    };
    let train = rail_runcalc::TrainDyn::new(&c.consist, &st).map_err(to_err)?;
    let loco_consist = rail_runcalc::Consist { slots: vec![*first] };
    let loco = rail_runcalc::TrainDyn::new(&loco_consist, &st).map_err(to_err)?;
    let l_loco = loco.length_m;
    let l_cars = (train.length_m - l_loco).max(0.0);

    let t = SegmentId::new(input.arrival);
    let r = SegmentId::new(input.runaround);
    if t == r {
        return Err(err(411, "到着線と機回し線が同じ線路です"));
    }
    let ts = net
        .graph
        .segment(t)
        .ok_or_else(|| err(407, format!("到着線 {} がありません", input.arrival)))?;
    let rs = net
        .graph
        .segment(r)
        .ok_or_else(|| err(407, format!("機回し線 {} がありません", input.runaround)))?;
    let dir = if input.a_to_b { Dir::AtoB } else { Dir::BtoA };
    let front_node = ts.exit(dir);
    let rear_node = ts.entry(dir);
    let lead_front = lead_at(net, t, r, front_node)?;
    let lead_rear = lead_at(net, t, r, rear_node)?;
    let len_t = ts.length_m;
    let len_r = rs.length_m;

    // 到着線に列車が収まるか
    let rear_of_cars = len_t - FOULING_M - l_loco - l_cars;
    if rear_of_cars < 0.0 {
        return Err(err(
            413,
            format!(
                "{} の長さ {:.0} m に列車（{:.0} m）と余裕 {FOULING_M:.0} m が収まりません",
                seg_name(net, t),
                len_t,
                l_loco + l_cars
            ),
        ));
    }
    // 機回し線・引上げ線に機関車が収まるか
    let need = l_loco + CLEAR_M;
    if len_r < l_loco {
        return Err(err(
            413,
            format!(
                "機回し線 {} が機関車（{l_loco:.0} m）より短いです",
                seg_name(net, r)
            ),
        ));
    }
    let compat = loco.compat();
    let mut check_segs: Vec<(SegmentId, &str)> = vec![(r, "機回し線")];
    for (lead, side) in [(lead_front, "出口側"), (lead_rear, "入口側")] {
        let (segs, len) = headshunt(net, lead);
        if len < need {
            return Err(err(
                413,
                format!(
                    "{side}の分岐器の先（{}）が {len:.0} m しかなく、機関車が分岐器を越えて止まれません（{need:.0} m 必要）",
                    seg_name(net, lead.seg)
                ),
            ));
        }
        // 機関車が止まる所までの線路
        let mut acc = 0.0;
        for s in segs {
            check_segs.push((
                s,
                if side == "出口側" {
                    "出口側の引上げ"
                } else {
                    "入口側の引上げ"
                },
            ));
            acc += net.graph.segment(s).map_or(0.0, |x| x.length_m);
            if acc >= need {
                break;
            }
        }
    }
    for (s, what) in &check_segs {
        if let Some(a) = net.effective_attrs(*s) {
            if let Err(e) = a.check(&compat) {
                return Err(err(
                    414,
                    format!(
                        "機関車が{what}（{}）に入れません：{}",
                        seg_name(net, *s),
                        e.message_ja()
                    ),
                ));
            }
        }
    }

    let attrs = |s: SegmentId| net.effective_attrs(s).unwrap_or_default();
    let d1 = FOULING_M + CLEAR_M + l_loco;
    let d2 = CLEAR_M + len_r + CLEAR_M + l_loco;
    let d3 = CLEAR_M + rear_of_cars;
    let route = |label: &str| RunaroundStep {
        label: label.into(),
        kind: "route",
        time_s: ROUTE_S,
        distance_m: 0.0,
    };
    let work = |label: &str, s: f64| RunaroundStep {
        label: label.into(),
        kind: "work",
        time_s: s,
        distance_m: 0.0,
    };
    let steps = vec![
        work("開放", UNCOUPLE_S),
        route("進路：出口側の引上げへ"),
        RunaroundStep {
            label: "単機で前進し、出口側の分岐器を越える".into(),
            kind: "move",
            time_s: loco_move(&loco, d1, &attrs(lead_front.seg))?,
            distance_m: d1,
        },
        route("進路：機回し線を通って入口側へ"),
        RunaroundStep {
            label: format!(
                "単機で後退し、{} を通って入口側の分岐器を越える",
                seg_name(net, r)
            ),
            kind: "move",
            time_s: loco_move(&loco, d2, &attrs(r))?,
            distance_m: d2,
        },
        route("進路：到着線へ"),
        RunaroundStep {
            label: "単機で前進し、列車の後部に着く".into(),
            kind: "move",
            time_s: loco_move(&loco, d3.max(1.0), &attrs(t))?,
            distance_m: d3,
        },
        work("連結", COUPLE_S),
        work("ブレーキ試験", BRAKE_TEST_S),
    ];
    let total_s = steps.iter().map(|s| s.time_s).sum();
    let warnings = if rear_of_cars < FOULING_M {
        vec!["列車の後部が入口側の分岐器のすぐ近くにあります".to_string()]
    } else {
        vec![]
    };
    Ok(RunaroundView {
        steps,
        total_s,
        loco_length_m: l_loco,
        cars_length_m: l_cars,
        warnings,
    })
}

/// 書き込みスレッドで読み込んで計算する。
pub fn run(w: &crate::Writer, input: RunaroundInput) -> ApiResult<RunaroundView> {
    w.call(move |st| {
        let s = st.store.as_ref().ok_or_else(crate::writer::no_project)?;
        let stock = crate::stock::load(s.conn())?;
        let net = crate::network::load(s.conn())?;
        compute(&stock, &net, &input)
    })?
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::station::tests::net_with_station;
    use crate::station::{add_track, AddTrackInput};

    /// 東西 2 km の本線の中ほどに、両端で本線につながる番線（機回し線）を足す。
    /// 返り値：線路網、到着線（本線の中間）、機回し線
    fn loop_net(from_m: f64, to_m: f64) -> (Network, i64, i64) {
        let (mut n, _, main) = net_with_station();
        let (_, r) = add_track(
            &mut n,
            &AddTrackInput {
                segment: main.raw(),
                from_m,
                to_m,
                side: "left".into(),
                spacing_m: 4.0,
                number: 10,
                ends: "both".into(),
                class: "submain".into(),
                name: "機回し線".into(),
            },
        )
        .unwrap();
        let rs = n.graph.segment(SegmentId::new(r)).unwrap().clone();
        let t = n
            .graph
            .segments()
            .find(|s| s.id.raw() != r && ((s.a, s.b) == (rs.a, rs.b) || (s.a, s.b) == (rs.b, rs.a)))
            .expect("番線と同じ2つの分岐器を結ぶ本線")
            .id
            .raw();
        (n, t, r)
    }

    fn stock() -> (crate::stock::StockData, i64) {
        let mut d = crate::stock::StockData::default();
        crate::stock_presets::add_samples(&mut d).unwrap();
        let (&cid, _) = d.consists.iter().next().unwrap();
        (d, cid)
    }

    fn input(cid: i64, t: i64, r: i64) -> RunaroundInput {
        RunaroundInput {
            consist_id: cid,
            arrival: t,
            runaround: r,
            a_to_b: true,
        }
    }

    #[test]
    fn runaround_steps_and_time() {
        let (n, t, r) = loop_net(100.0, 900.0);
        let (d, cid) = stock();
        let v = compute(&d, &n, &input(cid, t, r)).unwrap();
        // EF-A（18 m）＋コキA 10両
        assert!((v.loco_length_m - 18.0).abs() < 1.0, "{}", v.loco_length_m);
        assert!(v.cars_length_m > 150.0);
        assert_eq!(v.steps.len(), 9);
        let kinds: Vec<_> = v.steps.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            ["work", "route", "move", "route", "move", "route", "move", "work", "work"]
        );
        let lt = n.graph.segment(SegmentId::new(t)).unwrap().length_m;
        let lr = n.graph.segment(SegmentId::new(r)).unwrap().length_m;
        let l = v.loco_length_m;
        let d1 = FOULING_M + CLEAR_M + l;
        let d2 = CLEAR_M + lr + CLEAR_M + l;
        let d3 = CLEAR_M + lt - FOULING_M - l - v.cars_length_m;
        let moves: Vec<_> = v.steps.iter().filter(|s| s.kind == "move").collect();
        for (s, d) in moves.iter().zip([d1, d2, d3]) {
            assert!((s.distance_m - d).abs() < 1e-6, "{} {}", s.distance_m, d);
            // 入換の速度 25 km/h 以下なので、等速で走るより長くかかる
            let floor = d / (SHUNT_KMH / 3.6);
            assert!(s.time_s > floor, "{}: {} s ≤ {floor} s", s.label, s.time_s);
            assert!(s.time_s < floor + 120.0, "{}: {} s", s.label, s.time_s);
        }
        let fixed = UNCOUPLE_S + 3.0 * ROUTE_S + COUPLE_S + BRAKE_TEST_S;
        let sum: f64 = moves.iter().map(|s| s.time_s).sum();
        assert!((v.total_s - fixed - sum).abs() < 1e-6);
        // 逆向きに到着しても同じ配線で機回しできる（距離は同じ）
        let back = compute(
            &d,
            &n,
            &RunaroundInput {
                a_to_b: false,
                ..input(cid, t, r)
            },
        )
        .unwrap();
        assert!((back.total_s - v.total_s).abs() < 1.0);
    }

    #[test]
    fn runaround_errors() {
        let (n, t, r) = loop_net(100.0, 900.0);
        let (d, cid) = stock();
        let code = |i: RunaroundInput| compute(&d, &n, &i).unwrap_err().code;
        assert_eq!(code(input(cid, t, t)), "E-STN-411");
        assert_eq!(code(input(99, t, r)), "E-VEH-303");
        assert_eq!(code(input(cid, t, 9999)), "E-STN-407");
        // 機回し線ではない線路（本線の外側）を指定した
        let outer = n
            .graph
            .segments()
            .find(|s| s.id.raw() != t && s.id.raw() != r)
            .unwrap()
            .id
            .raw();
        assert_eq!(code(input(cid, t, outer)), "E-STN-411");
        // 機関車だけの編成
        let mut d1 = d.clone();
        d1.consists.get_mut(&cid).unwrap().consist.slots.truncate(1);
        assert_eq!(compute(&d1, &n, &input(cid, t, r)).unwrap_err().code, "E-STN-412");
        // 先頭が機関車でない（電車）編成
        let mut d_emu = d.clone();
        let first_unit = d_emu.consists[&cid].consist.slots[0].unit;
        let first_type = d_emu.units[&first_unit].type_id;
        let emu = d_emu.types.get_mut(&first_type).unwrap();
        emu.category = "emu".into();
        emu.tonnage.clear();
        assert_eq!(
            compute(&d_emu, &n, &input(cid, t, r)).unwrap_err().code,
            "E-STN-412"
        );
        // 到着線が列車より短い
        let (n2, t2, r2) = loop_net(800.0, 950.0);
        let e = compute(&d, &n2, &input(cid, t2, r2)).unwrap_err();
        assert_eq!(e.code, "E-STN-413", "{}", e.message_ja);
        // 到着線がギリギリ（後部の余裕が FOULING_M 未満）なら警告を出す
        let (n3, t3, r3) = loop_net(100.0, 355.0);
        let tight = compute(&d, &n3, &input(cid, t3, r3)).unwrap();
        assert!(
            tight.warnings.iter().any(|w| w.contains("入口側の分岐器")),
            "{:?}",
            tight.warnings
        );
    }

    #[test]
    fn short_headshunt_is_rejected() {
        // 分岐器が本線の端に近く、引上げに機関車が入らない
        let (mut n, t, r) = loop_net(15.0, 900.0);
        // 入口側の分岐器の 15 m 先を車止めにする（その先の本線を外す）
        let rs = n.graph.segment(SegmentId::new(r)).unwrap().clone();
        let lead = lead_at(&n, SegmentId::new(t), SegmentId::new(r), rs.a).unwrap();
        let ls = n.graph.segment(lead.seg).unwrap().clone();
        let far = ls.exit(lead.dir);
        for s in n.graph.segments_at(far) {
            if s != lead.seg {
                n.graph.remove_segment(s).unwrap();
            }
        }
        n.graph.set_kind(far, NodeKind::BufferStop).unwrap();
        assert!((headshunt(&n, lead).1 - 15.0).abs() < 1.0);
        let (d, cid) = stock();
        let e = compute(
            &d,
            &n,
            &RunaroundInput {
                a_to_b: true,
                ..input(cid, t, r)
            },
        );
        // 15 m の位置の分岐器は入口側（a 端）。a→b に到着したなら入口側の引上げが足りない
        let e = e.unwrap_err();
        assert_eq!(e.code, "E-STN-413", "{}", e.message_ja);
        assert!(e.message_ja.contains("入口側"), "{}", e.message_ja);
    }

    #[test]
    fn clearance_and_axle_load_block_the_runaround_track() {
        use rail_geo::structure::{StructureKind, StructureSpan};
        let (mut n, t, r) = loop_net(100.0, 900.0);
        let (mut d, cid) = stock();
        // 機回し線にトンネル：建築限界の指定がなければ狭小（3.90 m）とみなす
        n.structures.insert(
            SegmentId::new(r),
            vec![(
                1,
                StructureSpan {
                    kind: StructureKind::Tunnel,
                    from_m: 100.0,
                    to_m: 200.0,
                    manual: true,
                },
            )],
        );
        assert_eq!(
            n.effective_attrs(SegmentId::new(r)).unwrap().clearance,
            Some(rail_track::Clearance::Reduced)
        );
        assert_eq!(n.graph.segment(SegmentId::new(r)).unwrap().attrs.clearance, None);
        assert!(
            compute(&d, &n, &input(cid, t, r)).is_ok(),
            "高さ 3.8 m なら入れる"
        );
        let ef = d.types.values_mut().find(|x| x.name.starts_with("EF-A")).unwrap();
        ef.height_m = 4.0;
        let e = compute(&d, &n, &input(cid, t, r)).unwrap_err();
        assert_eq!(e.code, "E-STN-414");
        assert!(e.message_ja.contains("機回し線"), "{}", e.message_ja);
        // 建築限界を「大形」と指定すれば入れる
        let mut a = n.graph.segment(SegmentId::new(r)).unwrap().attrs.clone();
        a.clearance = Some(rail_track::Clearance::Large);
        n.graph.set_attrs(SegmentId::new(r), a.clone()).unwrap();
        assert!(compute(&d, &n, &input(cid, t, r)).is_ok());
        // 許容軸重 15 t：EF-A（100 t ÷ 6 軸 ≒ 16.7 t）は入れない
        a.max_axle_load_t = Some(15.0);
        n.graph.set_attrs(SegmentId::new(r), a).unwrap();
        let e = compute(&d, &n, &input(cid, t, r)).unwrap_err();
        assert_eq!(e.code, "E-STN-414");
        assert!(e.message_ja.contains("軸重"), "{}", e.message_ja);
    }

    #[test]
    fn clearance_axle_and_outline_roundtrip_through_database() {
        let (mut n, _, r) = loop_net(100.0, 900.0);
        let (mut d, _) = stock();
        let mut a = n.graph.segment(SegmentId::new(r)).unwrap().attrs.clone();
        a.clearance = Some(rail_track::Clearance::Large);
        a.max_axle_load_t = Some(20.5);
        n.graph.set_attrs(SegmentId::new(r), a.clone()).unwrap();
        let ef = d.types.values_mut().find(|x| x.name.starts_with("EF-A")).unwrap();
        assert_eq!(ef.axles, 6);
        ef.height_m = 4.05;
        ef.width_m = 2.9;
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::netmodel::tests::store(&dir);
        let mut h: rail_core::command::History<rail_store::Store> = rail_core::command::History::default();
        let e = rail_store::edit::RowEdit::new(
            "線路",
            crate::netmodel::diff(
                &crate::netmodel::to_rows(&Network::default()),
                &crate::netmodel::to_rows(&n),
            ),
        );
        h.execute(&mut s, Box::new(e)).unwrap();
        h.execute(
            &mut s,
            Box::new(crate::stock::changes(
                "車両",
                &crate::stock::StockData::default(),
                &d,
            )),
        )
        .unwrap();
        let back = crate::network::load(s.conn()).unwrap();
        assert_eq!(back.graph.segment(SegmentId::new(r)).unwrap().attrs, a);
        let st = crate::stock::load(s.conn()).unwrap();
        assert_eq!(st.types, d.types);
    }
}
