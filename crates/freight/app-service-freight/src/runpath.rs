//! 確定した線路網から走行計算の経路を作り、計算する（T-304、M3）。
//!
//! 路線（[`rail_track::Route`]）の線路を順にたどり、線路ごとに
//! 縦断（VIP の計画高）・曲率（平面線形の要素）・制限速度（T-110 の自動計算と手動の制限・分岐側）・
//! トンネル（保存した構造物）・電化と軌間をつなぐ。逆向きに通る線路は距離を反転する。
//!
//! 駅（M3 の T-201）ができるまでは、停車位置は路線の起点からの距離で指定する。
//!
//! trace: T-304

use crate::api::ApiResult;
use crate::netedit::{profile_of, seg_vips, switch_zones};
use crate::network::{solve_ips, Network};
use crate::stock::err;
use rail_geo::horizontal::ElementKind;
use rail_geo::speed::{speed_profile, ManualLimit, SpeedSpec, SwitchZone};
use rail_geo::structure::StructureKind;
use rail_runcalc::{PowerSpan, RunPath, SpeedLimit};
use rail_track::Dir;

/// 縦断を測る間隔 [m]
const Z_STEP_M: f64 = 20.0;

/// 路線 `line_id` を走る経路（`reverse` なら終点から起点へ）。
pub fn line_path(net: &Network, line_id: i64, reverse: bool) -> ApiResult<RunPath> {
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
    let mut path = RunPath {
        length_m: 0.0,
        elevation: vec![],
        curvature: vec![],
        limits: vec![],
        tunnels: vec![],
        power: vec![],
    };
    let mut off = 0.0;
    for t in &steps {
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
    /// 途中の停車（経路の始点からの距離）
    #[serde(default)]
    pub stops: Vec<rail_runcalc::StopSpec>,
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
    let path = line_path(net, input.line_id, input.reverse)?;
    let req = rail_runcalc::RunRequest {
        path,
        stops: input.stops.clone(),
        options: rail_runcalc::RunOptions::default(),
    };
    let result = rail_runcalc::compute_run(&train, &req).map_err(|e| err(306, e.to_string()))?;
    Ok(RunView {
        warnings: result.warnings.iter().map(|w| w.message_ja()).collect(),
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
    use rail_runcalc::{Phase, StopSpec};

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

    fn samples() -> StockData {
        let mut d = StockData::default();
        crate::stock_presets::add_samples(&mut d).unwrap();
        d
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
                stops: vec![],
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
                stops: vec![],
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
                stops: vec![StopSpec {
                    at_m: 2000.0,
                    dwell_s: 60.0,
                }],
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
                stops: vec![StopSpec {
                    at_m: -5.0,
                    dwell_s: 0.0,
                }],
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
                    stops: vec![]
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
                    stops: vec![]
                }
            )
            .unwrap_err()
            .code,
            "E-VEH-303"
        );
    }
}
