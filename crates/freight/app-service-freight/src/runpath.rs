//! 確定した線路網から走行計算の経路を作り、計算する（T-304、M3）。
//!
//! 路線（[`rail_track::Route`]）の線路を順にたどり、線路ごとに
//! 縦断（VIP の計画高）・曲率（平面線形の要素）・制限速度（T-110 の自動計算と手動の制限・分岐側）・
//! トンネル（保存した構造物）・電化と軌間をつなぐ。逆向きに通る線路は距離を反転する。
//!
//! 経由する線路（駅の番線など）を指定すると、車両が入れる線路だけを通る経路でつなぐ（T-201）。
//! 停車は距離か、ホーム（停止位置は進行方向側のホームの端）で指定する。ホームの停車は
//! 編成長＋停止余裕が有効長に収まるかを調べる（T-202、E-STN-406）。
//!
//! trace: T-304, T-201, T-202

use crate::api::ApiResult;
use crate::netedit::{profile_of, seg_vips, switch_zones};
use crate::network::{solve_ips, Network};
use crate::stock::err;
use rail_geo::horizontal::ElementKind;
use rail_geo::speed::{speed_profile, ManualLimit, SpeedSpec, SwitchZone};
use rail_geo::structure::StructureKind;
use rail_runcalc::{PowerSpan, RunPath, SpeedLimit};
use rail_track::{Dir, SegmentId, Travel};

/// 縦断を測る間隔 [m]
const Z_STEP_M: f64 = 20.0;

/// 路線 `line_id` の線路の並び（`reverse` なら終点から起点へ）。
pub fn line_steps(net: &Network, line_id: i64, reverse: bool) -> ApiResult<Vec<Travel>> {
    let route = net
        .lines
        .get(&line_id)
        .ok_or_else(|| err(303, format!("路線 {line_id} がありません")))?;
    let mut steps = route.steps.clone();
    if reverse {
        steps.reverse();
        for t in &mut steps {
            t.dir = match t.dir {
                Dir::AtoB => Dir::BtoA,
                Dir::BtoA => Dir::AtoB,
            };
        }
    }
    Ok(steps)
}

/// 路線 `line_id` を走る経路（`reverse` なら終点から起点へ）。
pub fn line_path(net: &Network, line_id: i64, reverse: bool) -> ApiResult<RunPath> {
    steps_path(net, &line_steps(net, line_id, reverse)?)
}

/// 路線の始点から、経由する線路 `via` を順に通って、路線の終点の線路まで行く線路の並び。
/// 車両が入れない線路（軌間・電化・デッドセクション・建築限界・軸重）は通らない。
pub fn via_steps(
    net: &Network,
    steps: &[Travel],
    via: &[i64],
    compat: &rail_track::VehicleCompat,
) -> ApiResult<Vec<Travel>> {
    via_steps_inner(net, steps, via, Some(compat))
}

/// 路線の始点から、経由する線路 `via` を順に通って、路線の終点の線路まで行く線路の並び。
/// 車両の適合（電化・建築限界・軸重など）を見ず、線路のつながりだけでたどる。
pub(crate) fn via_steps_any(net: &Network, steps: &[Travel], via: &[i64]) -> ApiResult<Vec<Travel>> {
    via_steps_inner(net, steps, via, None)
}

fn via_steps_inner(
    net: &Network,
    steps: &[Travel],
    via: &[i64],
    compat: Option<&rail_track::VehicleCompat>,
) -> ApiResult<Vec<Travel>> {
    let (Some(first), Some(last)) = (steps.first(), steps.last()) else {
        return Err(err(303, "路線に線路がありません"));
    };
    if via.is_empty() {
        return Ok(steps.to_vec());
    }
    // 建築限界・軸重はトンネルの既定（狭小）も含めて照査する（FT-009）
    let eff = compat.map(|_| net.effective_graph());
    let mut out = vec![*first];
    let targets: Vec<SegmentId> = via.iter().map(|v| SegmentId::new(*v)).chain([last.seg]).collect();
    for (k, to) in targets.iter().enumerate() {
        if net.graph.segment(*to).is_none() {
            return Err(crate::station::err(
                407,
                format!("経由する線路 {} がありません", to.raw()),
            ));
        }
        let cur = *out.last().unwrap_or(first);
        if cur.seg == *to && k + 1 < targets.len() {
            continue;
        }
        let route = match (compat, &eff) {
            (Some(c), Some(g)) => g.route_for(cur, *to, c),
            _ => net.graph.route(cur, *to),
        };
        let r = route.ok_or_else(|| {
            crate::station::err(
                407,
                if k + 1 < targets.len() {
                    if compat.is_some() {
                        format!(
                            "線路 {} を経由する経路がありません（分岐の向き・車両の対応・建築限界・軸重を確かめてください）",
                            to.raw()
                        )
                    } else {
                        format!(
                            "線路 {} を経由する経路がありません（分岐の向きを確かめてください）",
                            to.raw()
                        )
                    }
                } else {
                    format!(
                        "経由した後、路線の終点（線路 {}）へ戻る経路がありません",
                        to.raw()
                    )
                },
            )
        })?;
        out.extend(r.into_iter().skip(1));
    }
    Ok(out)
}

/// 線路の並びに沿った経路。
pub fn steps_path(net: &Network, steps: &[Travel]) -> ApiResult<RunPath> {
    let mut path = RunPath {
        length_m: 0.0,
        elevation: vec![],
        curvature: vec![],
        limits: vec![],
        tunnels: vec![],
        power: vec![],
    };
    let mut off = 0.0;
    for t in steps {
        let seg = net
            .graph
            .segment(t.seg)
            .ok_or_else(|| err(303, format!("路線の線路 {} がありません", t.seg)))?;
        let len = seg.length_m;
        let fwd = t.dir == Dir::AtoB;
        // 線路の a 端からの距離 x → 経路の距離
        let map = |x: f64| off + if fwd { x } else { len - x };
        let h = solve_ips(&net.ips_of(t.seg)?)?;
        let vp = profile_of(&seg_vips(net, t.seg));
        // 縦断
        let n = (len / Z_STEP_M).ceil().max(1.0) as usize;
        let mut zs: Vec<(f64, f64)> = (0..=n)
            .map(|i| {
                let x = (i as f64 * Z_STEP_M).min(len);
                (map(x), vp.z_at(x).unwrap_or(0.0))
            })
            .collect();
        if !fwd {
            zs.reverse();
        }
        // 継ぎ目の点は前の線路と重なるので最初を除く
        let skip = usize::from(!path.elevation.is_empty());
        path.elevation.extend(zs.into_iter().skip(skip));
        // 曲率
        let mut ks: Vec<(f64, f64)> = Vec::new();
        for e in &h.elements {
            let (k0, k1) = match e.kind {
                ElementKind::Line => (0.0, 0.0),
                ElementKind::Arc { k } => (k.abs(), k.abs()),
                ElementKind::Clothoid { k0, k1 } => (k0.abs(), k1.abs()),
            };
            let (a, b) = (e.s0.clamp(0.0, len), (e.s0 + e.len).clamp(0.0, len));
            ks.push((map(a), k0));
            ks.push((map(b), k1));
        }
        if !fwd {
            ks.reverse();
        }
        path.curvature.extend(ks);
        // 制限速度
        let mut spec = SpeedSpec::narrow();
        if let Some(v) = seg.attrs.max_speed_kmh {
            spec.line_max_kmh = f64::from(v);
            spec.design_speed_kmh = f64::from(v);
        }
        let zones: Vec<SwitchZone> = switch_zones(net, t.seg)
            .into_iter()
            .map(|z| SwitchZone {
                speed_kmh: z.speed_kmh,
                from_m: z.from_m,
                to_m: z.to_m,
                number: z.number,
            })
            .collect();
        let manual: Vec<ManualLimit> = net
            .speeds
            .get(&t.seg)
            .map(|v| v.iter().map(|(_, m)| *m).collect())
            .unwrap_or_default();
        let has_vips = !vp.vips.is_empty();
        for sp in speed_profile(&h, has_vips.then_some(&vp), &spec, &zones, &manual, fwd) {
            let (a, b) = (map(sp.from_m.clamp(0.0, len)), map(sp.to_m.clamp(0.0, len)));
            path.limits.push(SpeedLimit {
                from_m: a.min(b),
                to_m: a.max(b),
                v_kmh: sp.v_kmh,
            });
        }
        // トンネル
        if let Some(st) = net.structures.get(&t.seg) {
            for (_, s) in st.iter().filter(|(_, s)| s.kind == StructureKind::Tunnel) {
                let (a, b) = (map(s.from_m.clamp(0.0, len)), map(s.to_m.clamp(0.0, len)));
                path.tunnels.push((a.min(b), a.max(b)));
            }
        }
        // 電化・軌間
        path.power.push(PowerSpan {
            from_m: off,
            to_m: off + len,
            electrification: seg.attrs.electrification,
            gauges: seg.attrs.gauges,
            dead: seg.attrs.dead_section,
        });
        off += len;
    }
    path.length_m = off;
    if off <= 0.0 {
        return Err(err(303, "路線に線路がありません"));
    }
    Ok(path)
}

/// 走行計算の入力（画面から）。
#[derive(Debug, Clone, serde::Deserialize)]
pub struct RunInput {
    pub consist_id: i64,
    pub line_id: i64,
    /// 終点から起点へ走る
    #[serde(default)]
    pub reverse: bool,
    /// 途中の停車（経路の始点からの距離、またはホーム）
    #[serde(default)]
    pub stops: Vec<StopInput>,
    /// 経由する線路（駅の番線など、通る順）
    #[serde(default)]
    pub via: Vec<i64>,
    /// 推進運転（機関車が最後部で押す。全区間 [`PROPEL_KMH`] 以下、FT-009）
    #[serde(default)]
    pub propelling: bool,
}

/// 推進運転の制限速度 [km/h]（FT-009）
pub const PROPEL_KMH: f64 = 15.0;

/// 経路の線路のうち、車両が入れないもの（建築限界・軸重・軌間・電化など、FT-009）。
/// 同じ線路は1回だけ挙げる。
pub fn restrictions(net: &Network, steps: &[Travel], compat: &rail_track::VehicleCompat) -> Vec<Restriction> {
    let mut out: Vec<Restriction> = Vec::new();
    for t in steps {
        if out.iter().any(|r| r.segment == t.seg.raw()) {
            continue;
        }
        let Some(a) = net.effective_attrs(t.seg) else {
            continue;
        };
        if let Err(e) = a.check(compat) {
            let name = net
                .roles
                .get(&t.seg)
                .map(|r| r.number.clone())
                .filter(|x| !x.is_empty())
                .unwrap_or_else(|| format!("線路 {}", t.seg.raw()));
            out.push(Restriction {
                segment: t.seg.raw(),
                message: format!("{name}：{}", e.message_ja()),
            });
        }
    }
    out
}

/// 車両が入れない線路（走行計算の警告、FT-009）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Restriction {
    pub segment: i64,
    pub message: String,
}

/// 停車の指定：`platform` があればそのホーム（停止位置は進行方向側の端）、なければ距離 `at_m`。
#[derive(Debug, Clone, serde::Deserialize)]
pub struct StopInput {
    #[serde(default)]
    pub at_m: Option<f64>,
    #[serde(default)]
    pub platform: Option<i64>,
    pub dwell_s: f64,
}

/// 線路の並びの中で、線路 `seg` の a 端からの距離 `o` が経路の始点から何 m か（最初に通る所）。
fn distance_on(net: &Network, steps: &[Travel], seg: SegmentId, o: f64) -> Option<f64> {
    let mut off = 0.0;
    for t in steps {
        let len = net.graph.segment(t.seg)?.length_m;
        if t.seg == seg {
            return Some(off + if t.dir == Dir::AtoB { o } else { len - o });
        }
        off += len;
    }
    None
}

/// 停車の指定を距離に直す。ホームの停車は有効長を調べる（T-202）。
fn resolve_stops(
    net: &Network,
    steps: &[Travel],
    stops: &[StopInput],
    train_len_m: f64,
) -> ApiResult<Vec<rail_runcalc::StopSpec>> {
    let mut out = Vec::new();
    for st in stops {
        let at_m = match (st.platform, st.at_m) {
            (Some(pid), _) => {
                let f = net
                    .platforms
                    .get(&pid)
                    .ok_or_else(|| crate::station::err(403, format!("ホーム {pid} がありません")))?;
                let t = steps.iter().find(|t| t.seg == f.segment).ok_or_else(|| {
                    crate::station::err(
                        407,
                        format!(
                            "ホーム {pid} の線路 {} を通りません。経由する線路に入れてください",
                            f.segment.raw()
                        ),
                    )
                })?;
                rail_station::check_stop(train_len_m, f.effective_len_m).map_err(|e| {
                    let name = net
                        .roles
                        .get(&f.segment)
                        .map(|r| r.number.clone())
                        .filter(|x| !x.is_empty())
                        .unwrap_or_else(|| format!("線路 {}", f.segment.raw()));
                    crate::station::err(406, format!("{name} に停車できません：{e}"))
                })?;
                // 進行方向側のホームの端に先頭を止める
                let end = if t.dir == Dir::AtoB { f.to_m } else { f.from_m };
                distance_on(net, steps, f.segment, end).unwrap_or(0.0)
            }
            (None, Some(a)) => a,
            (None, None) => return Err(err(306, "停車の位置（距離かホーム）がありません")),
        };
        out.push(rail_runcalc::StopSpec {
            at_m,
            dwell_s: st.dwell_s,
        });
    }
    Ok(out)
}

/// 走行計算の結果（画面へ）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct RunView {
    pub result: rail_runcalc::RunResult,
    pub summary: rail_runcalc::dynamics::TrainSummary,
    /// 警告の文（日本語）
    pub warnings: Vec<String>,
    pub consist_name: String,
    pub line_name: String,
    /// 車両が入れない線路（建築限界・軸重など、FT-009）
    pub restrictions: Vec<Restriction>,
    /// 推進運転で計算した
    pub propelling: bool,
}

/// 編成・線路網を読んで走行計算をする（読み取りだけ、元に戻す操作は作らない）。
pub fn compute(stock: &crate::stock::StockData, net: &Network, input: &RunInput) -> ApiResult<RunView> {
    let c = stock
        .consists
        .get(&input.consist_id)
        .ok_or_else(|| err(303, format!("編成 {} がありません", input.consist_id)))?;
    let vt = stock.vehicle_types();
    let train = rail_runcalc::TrainDyn::new(
        &c.consist,
        &rail_runcalc::Stock {
            types: &vt,
            units: &stock.units,
        },
    )
    .map_err(|is| {
        err(
            304,
            is.iter().map(ToString::to_string).collect::<Vec<_>>().join("。"),
        )
    })?;
    // 積んだコンテナの高さも含める（FT-307）
    let compat = crate::containers::consist_compat(stock, &c.consist, &train);
    let steps = via_steps(
        net,
        &line_steps(net, input.line_id, input.reverse)?,
        &input.via,
        &compat,
    )?;
    let restrictions = restrictions(net, &steps, &compat);
    let mut path = steps_path(net, &steps)?;
    if input.propelling {
        path.limits.push(SpeedLimit {
            from_m: 0.0,
            to_m: path.length_m,
            v_kmh: PROPEL_KMH,
        });
    }
    let stops = resolve_stops(net, &steps, &input.stops, train.length_m)?;
    let req = rail_runcalc::RunRequest {
        path,
        stops,
        options: rail_runcalc::RunOptions::default(),
    };
    let result = rail_runcalc::compute_run(&train, &req).map_err(|e| err(306, e.to_string()))?;
    let mut warnings: Vec<String> = restrictions
        .iter()
        .map(|r| format!("車両が入れない線路を通ります（{}）", r.message))
        .collect();
    warnings.extend(result.warnings.iter().map(|w| w.message_ja()));
    Ok(RunView {
        restrictions,
        propelling: input.propelling,
        warnings,
        summary: train.summary(),
        result,
        consist_name: c.name.clone(),
        line_name: net
            .lines
            .get(&input.line_id)
            .map(|r| r.name.clone())
            .unwrap_or_default(),
    })
}

/// 書き込みスレッドで読み込んで計算する。
pub fn run(w: &crate::Writer, input: RunInput) -> ApiResult<RunView> {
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
    use crate::align::{solve, IpInput};
    use crate::network::CommitInput;
    use crate::profile::{ProfileInput, VipInput};
    use crate::stock::StockData;
    use rail_core::geo::LonLat;
    use rail_geo::Enu;
    use rail_runcalc::Phase;

    fn ip(x: f64, y: f64) -> IpInput {
        let p = Enu::new(LonLat::new(139.70, 35.60)).to_lonlat(x, y);
        IpInput {
            lon: p.lon,
            lat: p.lat,
            radius_m: None,
            transition: true,
        }
    }

    /// 6km の線路：途中に曲線、前半を 10‰ で 30m 上る
    fn net() -> Network {
        let mut mid = ip(3000.0, 0.0);
        mid.radius_m = Some(400.0);
        let ips = vec![ip(0.0, 0.0), mid, ip(5500.0, 1500.0)];
        let len = solve(&ips).unwrap().total_len;
        let mut n = Network::default();
        let input = CommitInput {
            profile: ProfileInput {
                ips,
                vips: Some(vec![
                    VipInput {
                        s_m: 0.0,
                        z_m: 0.0,
                        rv_m: None,
                    },
                    VipInput {
                        s_m: 3000.0,
                        z_m: 30.0,
                        rv_m: None,
                    },
                    VipInput {
                        s_m: len,
                        z_m: 30.0,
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
        crate::netedit::commit_into(&mut n, &input).unwrap();
        n
    }

    /// E2E 試験用のプロジェクト（`apps/freight/e2e/fixtures/e2e-run.krf`）を作る。6 km の確定した路線（A駅・B駅）と、
    /// 車両の見本（電気機関車＋コキ 10 両の編成）。作り直すとき：
    /// `E2E_FIXTURE_OUT=apps/freight/e2e/fixtures/e2e-run.krf cargo test -p app-service-freight make_e2e_fixture -- --ignored`
    #[test]
    #[ignore]
    fn make_e2e_fixture() {
        use crate::netmodel::{diff, to_rows};
        use rail_core::command::History;
        use rail_store::edit::RowEdit;
        let Some(out) = std::env::var_os("E2E_FIXTURE_OUT") else {
            return;
        };
        let out = std::path::PathBuf::from(out);
        let _ = std::fs::remove_file(&out);
        let mut s = rail_store::Store::create(
            &out,
            freight_world::freight_profile(),
            rail_store::NewProject {
                name: "E2E 試験線".into(),
                seed: 1,
                now_ms: 1_765_000_000_000,
                uuid: "e2e-run".into(),
            },
        )
        .unwrap();
        let mut h: History<rail_store::Store> = History::default();
        // ダイヤの E2E 用に、起点側の A駅と、単線行違いの B駅（1.3〜2.7 km）を置く（M5）
        let mut n = net();
        crate::template::tests::add_station(&mut n, "A駅", -50.0, 500.0);
        let b = crate::template::tests::add_station(&mut n, "B駅", 1300.0, 2700.0);
        crate::template::apply(
            &mut n,
            &crate::template::ApplyTemplateInput {
                station: b,
                template: "passing".into(),
            },
        )
        .unwrap();
        let d = samples();
        h.execute(
            &mut s,
            Box::new(RowEdit::new(
                "線路",
                diff(&to_rows(&Network::default()), &to_rows(&n)),
            )),
        )
        .unwrap();
        h.execute(
            &mut s,
            Box::new(crate::stock::changes("車両", &StockData::default(), &d)),
        )
        .unwrap();
        drop(s);
        // 読み直して、走行計算ができること
        let (s, _) =
            rail_store::Store::open(&out, freight_world::freight_profile(), 1_765_000_000_000, None).unwrap();
        let net = crate::network::load(s.conn()).unwrap();
        let stock = crate::stock::load(s.conn()).unwrap();
        let (&line, _) = net.lines.iter().next().unwrap();
        let (&cid, _) = stock.consists.iter().next().unwrap();
        let r = compute(
            &stock,
            &net,
            &RunInput {
                consist_id: cid,
                line_id: line,
                reverse: false,
                via: vec![],
                stops: vec![],
                propelling: false,
            },
        )
        .unwrap();
        assert!(r.result.total_ms.is_some());
    }

    fn samples() -> StockData {
        let mut d = StockData::default();
        crate::stock_presets::add_samples(&mut d).unwrap();
        d
    }

    #[test]
    fn propelling_caps_speed_and_restrictions_are_listed() {
        // FT-009：推進運転は全区間 15 km/h 以下。建築限界・軸重の合わない線路は警告に挙がる
        let mut n = net();
        let mut d = samples();
        let (&line, _) = n.lines.iter().next().unwrap();
        let (&cid, _) = d.consists.iter().next().unwrap();
        let inp = |propelling| RunInput {
            consist_id: cid,
            line_id: line,
            reverse: false,
            via: vec![],
            stops: vec![],
            propelling,
        };
        let normal = compute(&d, &n, &inp(false)).unwrap();
        let push = compute(&d, &n, &inp(true)).unwrap();
        assert!(push.propelling && !normal.propelling);
        assert!(push.result.profile.iter().all(|p| p.v_kmh <= PROPEL_KMH + 1e-6));
        assert!(normal.result.profile.iter().any(|p| p.v_kmh > PROPEL_KMH));
        assert!(push.result.total_ms.unwrap() > normal.result.total_ms.unwrap());
        assert!(normal.restrictions.is_empty());
        // 路線の最初の線路にトンネル（狭小とみなす）、機関車の高さ 4.0 m
        let first = line_steps(&n, line, false).unwrap()[0].seg;
        n.structures.insert(
            first,
            vec![(
                1,
                rail_geo::structure::StructureSpan {
                    kind: StructureKind::Tunnel,
                    from_m: 0.0,
                    to_m: 50.0,
                    manual: true,
                },
            )],
        );
        assert!(compute(&d, &n, &inp(false)).unwrap().restrictions.is_empty());
        d.types
            .values_mut()
            .find(|x| x.name.starts_with("EF-A"))
            .unwrap()
            .height_m = 4.0;
        let r = compute(&d, &n, &inp(false)).unwrap();
        assert_eq!(r.restrictions.len(), 1);
        assert_eq!(r.restrictions[0].segment, first.raw());
        assert!(
            r.restrictions[0].message.contains("建築限界"),
            "{}",
            r.restrictions[0].message
        );
        assert!(r.warnings.iter().any(|w| w.contains("車両が入れない線路")));
        // 実効の線路網でも狭小、保存する属性は変えない
        let g = n.effective_graph();
        assert_eq!(
            g.segment(first).unwrap().attrs.clearance,
            Some(rail_track::Clearance::Reduced)
        );
        assert_eq!(n.graph.segment(first).unwrap().attrs.clearance, None);
    }

    #[test]
    fn path_follows_line_both_ways() {
        let n = net();
        let (&line, _) = n.lines.iter().next().unwrap();
        let f = line_path(&n, line, false).unwrap();
        let r = line_path(&n, line, true).unwrap();
        f.validate().unwrap();
        r.validate().unwrap();
        assert!((f.length_m - r.length_m).abs() < 1e-9);
        let z = |p: &RunPath, s: f64| crate::runpath::tests::interp(&p.elevation, s);
        assert!((z(&f, 0.0) - 0.0).abs() < 1e-6 && (z(&f, 3000.0) - 30.0).abs() < 0.5);
        assert!((z(&r, 0.0) - 30.0).abs() < 1e-6);
        assert!((z(&r, f.length_m - 3000.0) - 30.0).abs() < 0.5);
        // 曲線の制限（線路の最高速度 100 より低い）と曲率がある
        assert!(f.limits.iter().any(|l| l.v_kmh < 100.0));
        assert!(f.curvature.iter().any(|c| c.1 > 0.0));
        assert_eq!(f.power.len(), 1);
    }

    fn interp(p: &[(f64, f64)], x: f64) -> f64 {
        let i = p.partition_point(|q| q.0 <= x).clamp(1, p.len() - 1);
        let (a, b) = (p[i - 1], p[i]);
        a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0).max(1e-12)
    }

    #[test]
    fn freight_train_runs_on_line_with_stop() {
        let n = net();
        let d = samples();
        let (&line, _) = n.lines.iter().next().unwrap();
        let (&cid, _) = d.consists.iter().next().unwrap();
        let up = compute(
            &d,
            &n,
            &RunInput {
                consist_id: cid,
                line_id: line,
                reverse: false,
                via: vec![],
                stops: vec![],
                propelling: false,
            },
        )
        .unwrap();
        let down = compute(
            &d,
            &n,
            &RunInput {
                consist_id: cid,
                line_id: line,
                reverse: true,
                via: vec![],
                stops: vec![],
                propelling: false,
            },
        )
        .unwrap();
        let (tu, td) = (up.result.total_ms.unwrap(), down.result.total_ms.unwrap());
        assert!(tu > td, "上りの方が遅い：{tu} > {td}");
        assert!(up.warnings.is_empty(), "{:?}", up.warnings);
        assert!((up.result.max_grade_permil - 10.0).abs() < 0.5);
        assert!(up.result.profile.iter().any(|p| p.phase == Phase::Brake));
        assert_eq!(up.consist_name, "見本：コンテナ列車");
        let stop = compute(
            &d,
            &n,
            &RunInput {
                consist_id: cid,
                line_id: line,
                reverse: false,
                via: vec![],
                stops: vec![StopInput {
                    at_m: Some(2000.0),
                    platform: None,
                    dwell_s: 60.0,
                }],
                propelling: false,
            },
        )
        .unwrap();
        assert_eq!(stop.result.sections.len(), 2);
        assert!(stop.result.total_ms.unwrap() > tu + 60_000);
        // 停車位置の誤り・ない編成・ない路線
        let e = compute(
            &d,
            &n,
            &RunInput {
                consist_id: cid,
                line_id: line,
                reverse: false,
                via: vec![],
                stops: vec![StopInput {
                    at_m: Some(-5.0),
                    platform: None,
                    dwell_s: 0.0,
                }],
                propelling: false,
            },
        )
        .unwrap_err();
        assert_eq!(e.code, "E-VEH-306");
        assert_eq!(
            compute(
                &d,
                &n,
                &RunInput {
                    consist_id: 99,
                    line_id: line,
                    reverse: false,
                    via: vec![],
                    stops: vec![],
                    propelling: false,
                }
            )
            .unwrap_err()
            .code,
            "E-VEH-303"
        );
        assert_eq!(
            compute(
                &d,
                &n,
                &RunInput {
                    consist_id: cid,
                    line_id: 99,
                    reverse: false,
                    via: vec![],
                    stops: vec![],
                    propelling: false,
                }
            )
            .unwrap_err()
            .code,
            "E-VEH-303"
        );
    }
}
