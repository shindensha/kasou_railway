//! 縦断・制約・構造物・制限速度の下書き計算（T-106・T-107・T-108・T-110）。
//!
//! 画面から IP の並び（と、編集した VIP）を受け取り、地表の標高を国土地理院から測って、縦断図に描く値と
//! 制約違反・構造物・制限速度を返す。下書きなので保存しない（確定は T-111 と合わせて）。
//!
//! 標高が取れないとき（通信できないなど）は、地表なしで計画高だけを返し、構造物の判定はしない。
//!
//! trace: T-106, T-107, T-108, T-110

use crate::align::{solve, IpInput};
use crate::api::{ApiError, ApiResult};
use crate::network::Network;
use rail_core::ErrorCode;
use rail_geo::constraints::{validate, LineClass, TrackStandard};
use rail_geo::cost::{estimate, CostInput};
use rail_geo::crossing::check_crossings;
use rail_geo::speed::{speed_profile, SpeedReason, SpeedSpec};
use rail_geo::structure::{apply_manual, classify, ramp_length, StructureKind, StructureSpan, StructureSpec};
use rail_geo::vertical::{sample_ground, GroundSample, VerticalIp, VerticalProfile, VerticalSpec};
use rail_terrain::TerrainProvider;
use serde::{Deserialize, Serialize};

/// 縦断を計算する線の長さの上限 [m]（平面線形の「遠い IP」の注意と同じ）
const MAX_LEN_M: f64 = 150_000.0;
/// 地表の測点の数の上限
const MAX_SAMPLES: f64 = 2_000.0;

/// 縦断の計算の入力。
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct ProfileInput {
    pub ips: Vec<IpInput>,
    /// 画面で編集した VIP。None なら地表から自動で作る
    #[serde(default)]
    pub vips: Option<Vec<VipInput>>,
    /// 手動で指定した構造物
    #[serde(default)]
    pub manual_structures: Vec<ManualStructure>,
    /// "main" | "submain" | "siding"
    #[serde(default = "main")]
    pub class: String,
    /// 制約無視モード
    #[serde(default)]
    pub relaxed: bool,
    /// 線数（建設費の計算に使う）
    #[serde(default = "one")]
    pub track_count: u8,
    /// 建設費モード（プロジェクト設定）
    #[serde(default)]
    pub cost_mode: bool,
    /// 平面交差（ダイヤモンドクロッシング）にする相手の線路（T-109）
    #[serde(default)]
    pub level_crossings: Vec<i64>,
    /// 手動の速度制限（T-110）
    #[serde(default)]
    pub manual_speeds: Vec<crate::netedit::RangeInput>,
    /// 分岐器の区間（自分の線路の端の分岐器、T-110）
    #[serde(default)]
    pub switch_zones: Vec<SwitchZoneInput>,
    /// 立体交差の必要離隔（プロジェクト設定。None なら既定）
    #[serde(default)]
    pub clearance: Option<rail_geo::crossing::ClearanceSpec>,
    /// 建設費の単価（プロジェクト設定。None なら既定）
    #[serde(default)]
    pub unit_costs: Option<rail_geo::cost::UnitCosts>,
    /// 確定した線路を編集しているとき、その線路（と並行線）を交差の判定から除く
    #[serde(default)]
    pub exclude_segment: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SwitchZoneInput {
    pub from_m: f64,
    pub to_m: f64,
    pub number: u8,
    /// 制限速度の上書き [km/h]（T-203）
    #[serde(default)]
    pub speed_kmh: Option<f64>,
}

impl ProfileInput {
    /// 手動の構造物を区間の形にする（確定・更新で保存する）。
    pub fn manual_structures_ranges(&self) -> Vec<crate::netedit::RangeInput> {
        self.manual_structures
            .iter()
            .map(|m| crate::netedit::RangeInput {
                from_m: m.from_m,
                to_m: m.to_m,
                kind: Some(m.kind.clone()),
                v_kmh: None,
            })
            .collect()
    }
}

fn one() -> u8 {
    1
}

fn main() -> String {
    "main".into()
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VipInput {
    pub s_m: f64,
    pub z_m: f64,
    pub rv_m: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ManualStructure {
    /// "tunnel" | "bridge" | "viaduct" | "embankment" | "cut" | "at_grade"
    pub kind: String,
    pub from_m: f64,
    pub to_m: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GradeView {
    pub from_m: f64,
    pub to_m: f64,
    pub permil: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StructureView {
    pub kind: &'static str,
    pub label: &'static str,
    pub from_m: f64,
    pub to_m: f64,
    pub manual: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SpeedView {
    pub from_m: f64,
    pub to_m: f64,
    pub v_kmh: f64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ViolationView {
    pub error: bool,
    pub from_m: f64,
    pub to_m: f64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProfileView {
    pub total_len_m: f64,
    /// 地表が取れたか
    pub ground_available: bool,
    /// 地表 [[距離, 標高 or null], …]
    pub ground: Vec<(f64, Option<f64>)>,
    pub vips: Vec<VipInput>,
    /// 計画高 [[距離, 高さ], …]（縦曲線が見える間隔）
    pub rail: Vec<(f64, f64)>,
    pub grades: Vec<GradeView>,
    pub structures: Vec<StructureView>,
    /// a→b 向きの制限速度
    pub speed: Vec<SpeedView>,
    pub violations: Vec<ViolationView>,
    pub can_commit: bool,
    /// 画面に出す注意（標高が取れない、など）
    pub notes: Vec<String>,
    /// 確定した線路との交差（T-109）
    pub crossings: Vec<CrossingView>,
    /// 建設費（建設費モードのときだけ、T-114）
    pub cost: Option<CostView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CrossingView {
    pub s_m: f64,
    /// 相手の線路の a 端からの距離
    pub s_other: f64,
    /// 相手の線路
    pub segment: i64,
    /// 何本目の線路か（0 から）
    pub track: usize,
    /// 平面交差にする
    pub level: bool,
    /// 直すための自分の施工基面の高さ（足りないとき）
    pub fix_z: Option<f64>,
    pub z_self: f64,
    pub z_other: f64,
    pub dz: f64,
    pub required: f64,
    pub ok: bool,
    pub above: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CostView {
    pub items: Vec<rail_geo::cost::CostItem>,
    pub total: f64,
}

fn class_of(s: &str) -> ApiResult<LineClass> {
    match s {
        "main" => Ok(LineClass::Main),
        "submain" => Ok(LineClass::SubMain),
        "siding" => Ok(LineClass::Siding),
        _ => Err(ApiError::new(
            ErrorCode::new("TRK", 203),
            "線種が正しくありません",
        )),
    }
}

fn structure_kind(s: &str) -> ApiResult<StructureKind> {
    Ok(match s {
        "tunnel" => StructureKind::Tunnel,
        "bridge" => StructureKind::Bridge,
        "viaduct" => StructureKind::Viaduct,
        "embankment" => StructureKind::Embankment,
        "cut" => StructureKind::Cut,
        "at_grade" => StructureKind::AtGrade,
        _ => {
            return Err(ApiError::new(
                ErrorCode::new("TRK", 204),
                "構造物の種類が正しくありません",
            ))
        }
    })
}

fn structure_id(k: StructureKind) -> &'static str {
    match k {
        StructureKind::AtGrade => "at_grade",
        StructureKind::Embankment => "embankment",
        StructureKind::Cut => "cut",
        StructureKind::Viaduct => "viaduct",
        StructureKind::Tunnel => "tunnel",
        StructureKind::Bridge => "bridge",
        StructureKind::Slope => "slope",
    }
}

fn reason_ja(r: SpeedReason) -> String {
    match r {
        SpeedReason::Line => "線路の最高速度".into(),
        SpeedReason::Curve { radius_m } => format!("曲線 R{radius_m:.0}"),
        SpeedReason::Switch { number } => format!("分岐器 {number}番"),
        SpeedReason::Downhill => "下り勾配".into(),
        SpeedReason::Manual => "手動".into(),
    }
}

/// 縦断の下書きを計算する（確定した線路との交差は見ない）。
pub fn compute(input: &ProfileInput, terrain: &dyn TerrainProvider) -> ApiResult<ProfileView> {
    compute_with(input, terrain, &Network::default())
}

/// 縦断の下書きを計算し、確定した線路網 `net` との立体交差も調べる。
pub fn compute_with(
    input: &ProfileInput,
    terrain: &dyn TerrainProvider,
    net: &Network,
) -> ApiResult<ProfileView> {
    let class = class_of(&input.class)?;
    let h = solve(&input.ips)?;
    if h.total_len > MAX_LEN_M {
        return Err(ApiError::new(
            ErrorCode::new("TRK", 206),
            format!(
                "縦断は {} km までの線で計算します。線路を分けて引いてください",
                MAX_LEN_M / 1000.0
            ),
        ));
    }
    let vspec = VerticalSpec::narrow_main();
    // 測点は多くても MAX_SAMPLES 点（標高タイルの取得と計算の量を抑える）
    let step = vspec.sample_step_m.max(h.total_len / MAX_SAMPLES);
    let mut notes = Vec::new();

    // 地表：最初に取得に失敗したら打ち切る（通信できない環境で何百回も待たないため）
    let ground = match sample_ground(&h, step, |p| terrain.elevation_at(p)) {
        Ok(g) => Some(g),
        Err(e) => {
            tracing::warn!(error = %e, "縦断の地表標高を取得できません");
            notes.push(format!(
                "地表の標高を取得できません（{e}）。計画高だけを表示し、構造物は判定しません"
            ));
            None
        }
    };
    let ground_available = ground.is_some();
    let ground = ground.unwrap_or_else(|| {
        // 地表なしでも計画高を描けるよう、始点と終点だけ置く
        vec![
            GroundSample { s_m: 0.0, z_m: None },
            GroundSample {
                s_m: h.total_len,
                z_m: None,
            },
        ]
    });

    let profile = match &input.vips {
        Some(v) => {
            if v.iter().any(|x| !(x.s_m.is_finite() && x.z_m.is_finite())) {
                return Err(ApiError::new(
                    ErrorCode::new("TRK", 205),
                    "VIP の位置・高さは数で指定してください",
                ));
            }
            VerticalProfile {
                ground,
                vips: v
                    .iter()
                    .map(|x| VerticalIp {
                        s_m: x.s_m,
                        z_m: x.z_m,
                        rv_m: x.rv_m,
                        locked: false,
                    })
                    .collect(),
            }
        }
        None => {
            let mut p = VerticalProfile::auto(ground, &vspec, &[]);
            if !ground_available {
                // 地表がなければ高さ 0 の水平で始める
                for v in &mut p.vips {
                    v.z_m = 0.0;
                }
            }
            p
        }
    };
    let mut violations: Vec<ViolationView> = profile
        .issues()
        .iter()
        .map(|i| ViolationView {
            error: true,
            from_m: 0.0,
            to_m: 0.0,
            message: i.message_ja(),
        })
        .collect();
    let shape_ok = violations.is_empty();

    let report = validate(
        &h,
        shape_ok.then_some(&profile),
        &TrackStandard::narrow(),
        class,
        &[],
        input.relaxed,
    );
    violations.extend(report.violations.iter().map(|v| ViolationView {
        error: v.error,
        from_m: v.from_m,
        to_m: v.to_m,
        message: v.message_ja(),
    }));
    // 平面線形の問題（接線の重なりなど）も確定を止める
    violations.extend(h.issues.iter().filter(|i| i.is_error()).map(|i| ViolationView {
        error: true,
        from_m: 0.0,
        to_m: 0.0,
        message: i.message_ja(),
    }));
    // 立体交差（T-109）：確定した線路と交わる所で、施工基面の差が必要離隔に足りるか。
    // 複線・複々線は線路ごとに調べる。平面交差にすると決めた相手は、高さがそろっているかを調べる
    let mut crossings = Vec::new();
    if shape_ok {
        let electrified = rail_track::TrackAttrs::default().electrification.is_electrified();
        let clearance = input.clearance.clone().unwrap_or_default();
        let center_ips = crate::network::center_ips(&input.ips);
        let mut tracks: Vec<(usize, rail_geo::Solved)> = Vec::new();
        for (k, off) in
            rail_geo::offset::track_offsets(input.track_count.max(1), rail_geo::offset::TRACK_SPACING_M)
                .iter()
                .enumerate()
        {
            if *off == 0.0 {
                tracks.push((k, h.clone()));
            } else if let Ok(t) = rail_geo::offset::parallel_ips(&h, &center_ips, *off)
                .map_err(|e| e.to_string())
                .and_then(|ips| crate::network::solve_ips(&ips).map_err(|e| e.message_ja))
            {
                tracks.push((k, t));
            }
        }
        let others = crate::network::committed_traces(net, &h.enu);
        for (k, t) in &tracks {
            let draft = crate::network::trace_of(t);
            let scale = if t.total_len > 0.0 {
                h.total_len / t.total_len
            } else {
                1.0
            };
            for other in &others {
                let level = input.level_crossings.contains(&other.id.raw());
                let checks = check_crossings(
                    &draft,
                    &other.trace,
                    |x| profile.z_at(x * scale),
                    |x| other.profile.z_at(x),
                    electrified,
                    other.electrified,
                    &clearance,
                );
                for c in checks {
                    let s_m = c.at.s_a * scale;
                    let ok = if level { c.dz <= 0.5 } else { c.ok };
                    if !ok {
                        let msg = if level {
                            format!(
                                "{s_m:.0}m：線路 {} と平面交差にするには、高さを {:.1}m にそろえてください（いまは {:.1}m）",
                                other.id.raw(),
                                c.z_b,
                                c.z_a
                            )
                        } else {
                            let fix = c.fix_z_a.map(|z| {
                                format!(
                                    "この位置の施工基面を {z:.1}m {}にすると交差できます",
                                    if c.a_above { "以上" } else { "以下" }
                                )
                            });
                            format!(
                                "{s_m:.0}m：{}線路 {} との立体交差の離隔 {:.1}m が必要な {:.1}m に足りません。{}",
                                if tracks.len() > 1 { format!("{}本目と", k + 1) } else { String::new() },
                                other.id.raw(),
                                c.dz,
                                c.required,
                                fix.unwrap_or_default()
                            )
                        };
                        violations.push(ViolationView {
                            error: true,
                            from_m: (s_m - 5.0).max(0.0),
                            to_m: (s_m + 5.0).min(h.total_len),
                            message: msg,
                        });
                    }
                    crossings.push(CrossingView {
                        s_m,
                        s_other: c.at.s_b,
                        segment: other.id.raw(),
                        track: *k,
                        z_self: c.z_a,
                        z_other: c.z_b,
                        dz: c.dz,
                        required: if level { 0.0 } else { c.required },
                        ok,
                        above: c.a_above,
                        level,
                        fix_z: if level { Some(c.z_b) } else { c.fix_z_a },
                    });
                }
            }
        }
    }
    crossings.sort_by(|a, b| a.s_m.total_cmp(&b.s_m).then(a.segment.cmp(&b.segment)));
    let can_commit = input.relaxed || !violations.iter().any(|v| v.error);

    let manual: Vec<StructureSpan> = input
        .manual_structures
        .iter()
        .map(|m| {
            Ok(StructureSpan {
                kind: structure_kind(&m.kind)?,
                from_m: m.from_m,
                to_m: m.to_m,
                manual: true,
            })
        })
        .collect::<ApiResult<_>>()?;
    let structures = if ground_available && shape_ok {
        apply_manual(&classify(&profile, &StructureSpec::default()), &manual)
    } else {
        manual
    };
    // 取付け区間の必要長のガイド（地下・高架から地平まで）
    let max_grade = TrackStandard::narrow().max_grade(class);
    if structures
        .iter()
        .any(|s| matches!(s.kind, StructureKind::Tunnel | StructureKind::Viaduct))
    {
        notes.push(format!(
            "地平から 10m 上げ下げするには、{:.0}‰ で {:.0}m の取付け区間が要ります",
            max_grade * 1000.0,
            ramp_length(10.0, max_grade)
        ));
    }

    let cost = input.cost_mode.then(|| {
        let c = estimate(
            &CostInput {
                structures: &structures,
                profile: (ground_available && shape_ok).then_some(&profile),
                track_count: input.track_count,
                track_spacing_m: rail_geo::offset::TRACK_SPACING_M,
                electrified: rail_track::TrackAttrs::default().electrification.is_electrified(),
                switches: 0,
            },
            &input.unit_costs.clone().unwrap_or_default(),
        );
        CostView {
            items: c.items,
            total: (c.total * 100.0).round() / 100.0,
        }
    });

    let manual_speeds: Vec<rail_geo::speed::ManualLimit> = input
        .manual_speeds
        .iter()
        .filter_map(|r| {
            r.v_kmh
                .filter(|v| *v > 0.0)
                .map(|v| rail_geo::speed::ManualLimit {
                    from_m: r.from_m,
                    to_m: r.to_m,
                    v_kmh: v,
                })
        })
        .collect();
    let switch_zones: Vec<rail_geo::speed::SwitchZone> = input
        .switch_zones
        .iter()
        .map(|z| rail_geo::speed::SwitchZone {
            speed_kmh: z.speed_kmh,
            from_m: z.from_m,
            to_m: z.to_m,
            number: z.number,
        })
        .collect();
    let speed = speed_profile(
        &h,
        shape_ok.then_some(&profile),
        &SpeedSpec::narrow(),
        &switch_zones,
        &manual_speeds,
        true,
    );

    let step = (h.total_len / MAX_SAMPLES).max(10.0);
    let n = (h.total_len / step).ceil().max(1.0) as usize;
    let rail = if shape_ok {
        (0..=n)
            .filter_map(|i| {
                let s = (i as f64 * step).min(h.total_len);
                profile.z_at(s).map(|z| (s, z))
            })
            .collect()
    } else {
        vec![]
    };
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    Ok(ProfileView {
        total_len_m: r2(h.total_len),
        ground_available,
        ground: profile
            .ground
            .iter()
            .map(|g| (r2(g.s_m), g.z_m.map(r2)))
            .collect(),
        vips: profile
            .vips
            .iter()
            .map(|v| VipInput {
                s_m: r2(v.s_m),
                z_m: r2(v.z_m),
                rv_m: v.rv_m,
            })
            .collect(),
        rail: rail.into_iter().map(|(s, z)| (r2(s), r2(z))).collect(),
        grades: profile
            .grades()
            .iter()
            .map(|g| GradeView {
                from_m: r2(g.from_m),
                to_m: r2(g.to_m),
                permil: (g.permil() * 10.0).round() / 10.0,
            })
            .collect(),
        structures: structures
            .iter()
            .map(|s| StructureView {
                kind: structure_id(s.kind),
                label: s.kind.label_ja(),
                from_m: r2(s.from_m),
                to_m: r2(s.to_m),
                manual: s.manual,
            })
            .collect(),
        speed: speed
            .iter()
            .map(|s| SpeedView {
                from_m: r2(s.from_m),
                to_m: r2(s.to_m),
                v_kmh: s.v_kmh,
                reason: reason_ja(s.reason),
            })
            .collect(),
        violations,
        can_commit,
        notes,
        crossings,
        cost,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_core::geo::LonLat;
    use rail_terrain::{Attribution, Coverage, LayerId, TerrainError, TileBytes};

    /// 東へ行くほど高くなる地形（1km で 60m）。経度 139.75 より東は海。
    struct Slope;
    impl TerrainProvider for Slope {
        fn id(&self) -> &'static str {
            "test"
        }
        fn coverage(&self) -> Coverage {
            Coverage {
                min: LonLat::new(120.0, 20.0),
                max: LonLat::new(150.0, 46.0),
            }
        }
        fn attribution(&self) -> Attribution {
            Attribution {
                text: "",
                url: "",
                processed_note: "",
            }
        }
        fn elevation_at(&self, p: LonLat) -> Result<Option<f64>, TerrainError> {
            if p.lon > 139.75 {
                return Ok(None);
            }
            Ok(Some((p.lon - 139.70) / 0.011 * 60.0))
        }
        fn raster_tile(&self, _: LayerId, _: u8, _: u32, _: u32) -> Result<TileBytes, TerrainError> {
            Ok(TileBytes::Missing)
        }
    }

    /// 通信できない
    struct Offline;
    impl TerrainProvider for Offline {
        fn id(&self) -> &'static str {
            "offline"
        }
        fn coverage(&self) -> Coverage {
            Slope.coverage()
        }
        fn attribution(&self) -> Attribution {
            Slope.attribution()
        }
        fn elevation_at(&self, _: LonLat) -> Result<Option<f64>, TerrainError> {
            Err(TerrainError::Decode("通信できません".into()))
        }
        fn raster_tile(&self, _: LayerId, _: u8, _: u32, _: u32) -> Result<TileBytes, TerrainError> {
            Ok(TileBytes::Missing)
        }
    }

    fn ip(lon: f64, lat: f64) -> IpInput {
        IpInput {
            lon,
            lat,
            radius_m: None,
            transition: true,
        }
    }

    fn input(ips: Vec<IpInput>) -> ProfileInput {
        ProfileInput {
            ips,
            vips: None,
            manual_structures: vec![],
            class: "main".into(),
            relaxed: false,
            track_count: 1,
            cost_mode: false,
            ..Default::default()
        }
    }

    #[test]
    fn auto_profile_on_steep_ground() {
        // 約 5.5km 東へ。60‰ の地形を 25‰ 以内に収め、途中から海（橋梁）
        let v = compute(&input(vec![ip(139.70, 35.6), ip(139.76, 35.6)]), &Slope)
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert!(v.ground_available && v.notes.iter().all(|n| !n.contains("取得できません")));
        assert!(
            v.grades.iter().all(|g| g.permil.abs() <= 25.0 + 0.05),
            "{:?}",
            v.grades
        );
        assert!(v.can_commit, "{:?}", v.violations);
        let kinds: Vec<&str> = v.structures.iter().map(|s| s.kind).collect();
        assert!(kinds.contains(&"bridge"), "{kinds:?}");
        assert!(kinds.iter().any(|k| *k == "cut" || *k == "tunnel"), "{kinds:?}");
        assert!(!v.rail.is_empty() && v.speed.iter().all(|s| s.v_kmh <= 100.0));
    }

    #[test]
    fn edited_vips_are_checked() {
        let mut inp = input(vec![ip(139.70, 35.6), ip(139.74, 35.6)]);
        inp.vips = Some(vec![
            VipInput {
                s_m: 0.0,
                z_m: 0.0,
                rv_m: None,
            },
            VipInput {
                s_m: 1000.0,
                z_m: 40.0,
                rv_m: None,
            }, // 40‰
            VipInput {
                s_m: 3600.0,
                z_m: 40.0,
                rv_m: None,
            },
        ]);
        let v = compute(&inp, &Slope).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(!v.can_commit);
        assert!(
            v.violations
                .iter()
                .any(|x| x.error && x.message.contains("40.0‰")),
            "{:?}",
            v.violations
        );
        assert_eq!(v.grades[0].permil, 40.0);
        // 制約無視モードなら確定できる
        inp.relaxed = true;
        assert!(compute(&inp, &Slope).map(|v| v.can_commit).unwrap_or(false));
        // 手動の構造物は残る
        inp.manual_structures = vec![ManualStructure {
            kind: "viaduct".into(),
            from_m: 100.0,
            to_m: 300.0,
        }];
        let v = compute(&inp, &Slope).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(v
            .structures
            .iter()
            .any(|s| s.manual && s.kind == "viaduct" && s.from_m == 100.0));
        // 入力の誤り
        inp.class = "x".into();
        assert_eq!(
            compute(&inp, &Slope).err().map(|e| e.code),
            Some("E-TRK-203".into())
        );
    }

    #[test]
    fn too_long_is_rejected() {
        let v = compute(&input(vec![ip(135.0, 35.0), ip(137.0, 35.0)]), &Slope);
        assert_eq!(v.err().map(|e| e.code), Some("E-TRK-206".into()));
    }

    #[test]
    fn offline_still_returns_rail() {
        let v = compute(&input(vec![ip(139.70, 35.6), ip(139.72, 35.6)]), &Offline)
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert!(!v.ground_available);
        assert!(v.notes.iter().any(|n| n.contains("取得できません")));
        assert!(v.structures.is_empty() && v.rail.len() > 10);
        assert!(v.rail.iter().all(|(_, z)| *z == 0.0));
    }
}
