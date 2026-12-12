//! 線形の下書きの計算（T-105）。画面から IP の並びを受け取り、地図に描く線と曲線の諸元・問題を返す。
//!
//! 下書きは計算だけで保存しない。線路網（rail-track）への確定と Undo は、線路を引く操作（T-105 の後半・T-111）で行う。
//!
//! trace: T-105

use crate::api::{ApiError, ApiResult};
use rail_core::geo::LonLat;
use rail_core::ErrorCode;
use rail_geo::{AlignSpec, HorizontalAlignment, IntersectionPoint, RadiusMode, Solved, Transition};
use serde::{Deserialize, Serialize};

/// 起点からこれより遠い IP があれば注意を出す [m]
const FAR_LIMIT_M: f64 = 150_000.0;

/// 画面から受け取る IP。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IpInput {
    pub lon: f64,
    pub lat: f64,
    /// 手動の半径 [m]。None なら自動
    pub radius_m: Option<f64>,
    /// 緩和曲線を入れるか（既定 true＝設計速度から自動）
    #[serde(default = "yes")]
    pub transition: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CurveView {
    pub ip: usize,
    /// 交角 [度]（左が正）
    pub deflection_deg: f64,
    pub radius_m: f64,
    pub auto: bool,
    pub transition_m: f64,
    pub tangent_len_m: f64,
    pub curve_len_m: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IssueView {
    pub error: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AlignView {
    pub valid: bool,
    pub total_len_m: f64,
    pub curves: Vec<CurveView>,
    pub issues: Vec<IssueView>,
    /// 地図に描く折れ線 [[経度, 緯度], …]
    pub line: Vec<[f64; 2]>,
}

/// IP の並びから平面線形を解く（在来線・本線の規格）。
pub fn solve(ips: &[IpInput]) -> ApiResult<Solved> {
    if ips.len() > 500 {
        return Err(ApiError::new(
            ErrorCode::new("TRK", 201),
            "IP が多すぎます（500 点まで）",
        ));
    }
    if ips
        .iter()
        .any(|p| p.radius_m.is_some_and(|r| !(r.is_finite() && r > 0.0)))
    {
        return Err(ApiError::new(
            ErrorCode::new("TRK", 202),
            "半径は正の数で指定してください",
        ));
    }
    let spec = AlignSpec::narrow_main();
    let points: Vec<IntersectionPoint> = ips
        .iter()
        .map(|p| IntersectionPoint {
            p: LonLat::new(p.lon, p.lat),
            radius_m: p.radius_m,
            mode: if p.radius_m.is_some() {
                RadiusMode::Manual
            } else {
                RadiusMode::Auto
            },
            transition: if p.transition {
                Transition::Auto
            } else {
                Transition::None
            },
        })
        .collect();
    HorizontalAlignment::new(points)
        .solve(&spec)
        .map_err(|e| ApiError::new(ErrorCode::new("TRK", 202), e.to_string()))
}

/// 線形の下書きを計算する（在来線・本線の規格）。
pub fn compute(ips: &[IpInput]) -> ApiResult<AlignView> {
    let solved = solve(ips)?;
    let round = |v: f64, d: f64| (v * d).round() / d;
    let mut issues: Vec<IssueView> = solved
        .issues
        .iter()
        .map(|i| IssueView {
            error: i.is_error(),
            message: i.message_ja(),
        })
        .collect();
    // 線形は起点の接平面で計算するので、遠く離れた IP ほど地図上の位置がずれる
    let far = ips.iter().any(|p| {
        let (e, n) = solved.enu.to_local(LonLat::new(p.lon, p.lat));
        e.hypot(n) > FAR_LIMIT_M
    });
    if far {
        issues.push(IssueView {
            error: false,
            message: format!(
                "起点から {} km 以上離れた IP があります。遠いほど地図上の位置がずれるので、線路を分けて引いてください",
                FAR_LIMIT_M / 1000.0
            ),
        });
    }
    Ok(AlignView {
        valid: solved.is_valid(),
        total_len_m: round(solved.total_len, 100.0),
        curves: solved
            .curves
            .iter()
            .map(|c| CurveView {
                ip: c.ip,
                deflection_deg: round(c.deflection.to_degrees(), 100.0),
                radius_m: c.radius_m,
                auto: ips.get(c.ip).is_some_and(|p| p.radius_m.is_none()),
                transition_m: c.transition_m,
                tangent_len_m: round(c.tangent_len, 100.0),
                curve_len_m: round(c.total_len, 100.0),
            })
            .collect(),
        issues,
        line: solved
            .polyline(10.0)
            .into_iter()
            .map(|p| [p.lon, p.lat])
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(lon: f64, lat: f64, r: Option<f64>) -> IpInput {
        IpInput {
            lon,
            lat,
            radius_m: r,
            transition: true,
        }
    }

    #[test]
    fn computes_view() {
        let v = compute(&[
            ip(139.70, 35.68, None),
            ip(139.73, 35.68, None),
            ip(139.75, 35.70, None),
        ]);
        let Ok(v) = v else { panic!("{v:?}") };
        assert!(v.valid);
        assert_eq!(v.curves.len(), 1);
        assert!(v.curves[0].auto && v.curves[0].radius_m >= 400.0);
        assert!(v.curves[0].deflection_deg > 0.0, "左曲がり");
        assert!(v.line.len() > 3 && v.total_len_m > 4000.0);
        // 手動で小さすぎる半径はエラー
        let bad = compute(&[
            ip(139.70, 35.68, None),
            ip(139.73, 35.68, Some(200.0)),
            ip(139.75, 35.70, None),
        ]);
        let Ok(bad) = bad else { panic!() };
        assert!(
            !bad.valid
                && bad
                    .issues
                    .iter()
                    .any(|i| i.error && i.message.contains("最小半径"))
        );
        // 遠すぎる IP は注意（エラーではない）
        let far = compute(&[
            ip(135.0, 35.0, None),
            ip(137.0, 35.0, None),
            ip(139.0, 36.0, None),
        ]);
        let Ok(far) = far else { panic!() };
        assert!(
            far.issues
                .iter()
                .any(|i| !i.error && i.message.contains("150 km")),
            "{:?}",
            far.issues
        );
        assert!(!v.issues.iter().any(|i| i.message.contains("150 km")));
        // 入力の誤り
        assert_eq!(
            compute(&[ip(139.7, 35.6, None)]).err().map(|e| e.code),
            Some("E-TRK-202".into())
        );
        for bad_r in [0.0, -100.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                compute(&[
                    ip(139.70, 35.68, None),
                    ip(139.73, 35.68, Some(bad_r)),
                    ip(139.75, 35.70, None),
                ])
                .err()
                .map(|e| e.code),
                Some("E-TRK-202".into())
            );
        }
    }
}
