//! 競合検出（DES-06 §4.1、T-502 のエンジン部分）。
//!
//! 資源ごとに占有時間の帯を開始時刻の順に並べ、掃引して重なりを探す。単線区間の方向
//! （[`Resource::SingleTrackDir`]）は逆向きどうしの重なりだけが競合。同じ2列車・同じ種類で
//! 時間がつながる競合は1件にまとめる。結果は資源・時刻・列車の順で決まる（決定論）。
//!
//! trace: T-502

use crate::blocking::{Occupation, Resource};
use crate::time::TimeMs;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 競合の種類（DES-06 §4.2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    /// 続行（追突）：後続が先行の閉塞に入る
    Following,
    /// 対向：単線で上下が同じ駅間に
    Opposing,
    /// 進路：駅構内で進路が交差
    Route,
    /// 番線：同じ番線に2列車
    Platform,
}

impl ConflictKind {
    pub fn label_ja(self) -> &'static str {
        match self {
            ConflictKind::Following => "続行競合",
            ConflictKind::Opposing => "対向競合",
            ConflictKind::Route => "進路競合",
            ConflictKind::Platform => "番線競合",
        }
    }
}

/// 競合（まとめた後）。`first` は先に資源を使い始めた列車。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Conflict {
    pub kind: ConflictKind,
    pub first: i64,
    pub second: i64,
    /// 関係する資源（現れた順、重複なし）
    pub resources: Vec<Resource>,
    /// 重なりの始まりと終わり（まとめた範囲全体）
    pub start: TimeMs,
    pub end: TimeMs,
    /// 1つの資源での重なりの最大 [ms]
    pub overlap_ms: TimeMs,
}

fn kind_of(res: &Resource, a: &Occupation, b: &Occupation) -> Option<ConflictKind> {
    match res {
        Resource::SingleTrackDir(_) => match (a.down, b.down) {
            (Some(x), Some(y)) if x == y => None,
            _ => Some(ConflictKind::Opposing),
        },
        Resource::Token(_) => Some(ConflictKind::Opposing),
        Resource::Block(_) => Some(match (a.down, b.down) {
            (Some(x), Some(y)) if x != y => ConflictKind::Opposing,
            _ => ConflictKind::Following,
        }),
        Resource::RouteElement(_) => Some(ConflictKind::Route),
        Resource::Platform(_) => Some(ConflictKind::Platform),
    }
}

/// 1件ずつの（まとめる前の）競合。
fn raw_conflicts(occs: &[Occupation]) -> Vec<Conflict> {
    let mut by_res: BTreeMap<Resource, Vec<&Occupation>> = BTreeMap::new();
    for o in occs {
        by_res.entry(o.res).or_default().push(o);
    }
    let mut out = Vec::new();
    for (res, mut ivs) in by_res {
        ivs.sort_by_key(|o| (o.s, o.e, o.train));
        let mut active: Vec<&Occupation> = Vec::new();
        for o in ivs {
            active.retain(|a| a.e > o.s);
            for a in &active {
                if a.train == o.train {
                    continue;
                }
                let Some(kind) = kind_of(&res, a, o) else { continue };
                let (start, end) = (o.s.max(a.s), o.e.min(a.e));
                if end > start {
                    out.push(Conflict {
                        kind,
                        first: a.train,
                        second: o.train,
                        resources: vec![res],
                        start,
                        end,
                        overlap_ms: end - start,
                    });
                }
            }
            active.push(o);
        }
    }
    out
}

/// 同じ2列車の競合をまとめる時間の隙間の既定 [ms]。続く閉塞区間での重なりは、閉塞を進む時間の
/// 分だけ途切れて見えるため、この間隔以内なら同じ原因として1件にする。
pub const MERGE_GAP_MS: TimeMs = 60_000;

/// 占有時間の帯から競合を探す（まとめる隙間は [`MERGE_GAP_MS`]）。
pub fn detect_conflicts(occs: &[Occupation]) -> Vec<Conflict> {
    detect_conflicts_with(occs, MERGE_GAP_MS)
}

/// 占有時間の帯から競合を探す。同じ2列車・同じ種類で、前の競合の終わりから `merge_gap_ms` 以内に
/// 始まるものは1件にまとめる（0 なら時間が重なるかつながるものだけ）。
pub fn detect_conflicts_with(occs: &[Occupation], merge_gap_ms: TimeMs) -> Vec<Conflict> {
    let mut raw = raw_conflicts(occs);
    raw.sort_by(|x, y| {
        (
            x.kind,
            x.first.min(x.second),
            x.first.max(x.second),
            x.start,
            x.resources[0],
        )
            .cmp(&(
                y.kind,
                y.first.min(y.second),
                y.first.max(y.second),
                y.start,
                y.resources[0],
            ))
    });
    let mut out: Vec<Conflict> = Vec::new();
    for c in raw {
        if let Some(last) = out.last_mut() {
            let same_pair = last.first.min(last.second) == c.first.min(c.second)
                && last.first.max(last.second) == c.first.max(c.second);
            let gap = merge_gap_ms.max(0);
            if last.kind == c.kind && same_pair && c.start <= last.end.saturating_add(gap) {
                last.end = last.end.max(c.end);
                last.overlap_ms = last.overlap_ms.max(c.overlap_ms);
                for r in c.resources {
                    if !last.resources.contains(&r) {
                        last.resources.push(r);
                    }
                }
                continue;
            }
        }
        out.push(c);
    }
    out.sort_by_key(|c| (c.start, c.first, c.second, c.kind));
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::blocking::{blocking_times, line_uses, BlockingParams, Motion, ResourceUse, Setup};
    use crate::time::{parse_hms, MINUTE, SECOND};

    fn t(s: &str) -> TimeMs {
        parse_hms(s).unwrap()
    }

    /// 単線の駅間 `sections`（各 6km）を、下りは 0 から、上りは逆順に、270 秒ずつで走る列車の占有。
    /// 例題1・2・5（DES-06 §8）の簡略化：駅間1閉塞、準備時間なし。
    fn single_line(train: i64, down: bool, dep: &str, sections: &[i64]) -> Vec<Occupation> {
        let n = sections.len() as f64;
        let m = Motion::constant(0.0, 6000.0 * n, t(dep), 6000.0 / 270.0);
        let order: Vec<i64> = if down {
            sections.to_vec()
        } else {
            sections.iter().rev().copied().collect()
        };
        let uses: Vec<ResourceUse> = order
            .iter()
            .enumerate()
            .map(|(i, id)| ResourceUse {
                res: Resource::SingleTrackDir(*id),
                enter_m: 6000.0 * i as f64,
                exit_m: 6000.0 * (i + 1) as f64,
                sight_m: 6000.0 * i as f64,
                overlap_m: 0.0,
                setup: Setup::None,
                down: Some(down),
            })
            .collect();
        blocking_times(train, &m, 0.0, &uses, &BlockingParams::ZERO)
    }

    #[test]
    fn example1_crossing() {
        // A─(1)─B─(2)─C。101 下り A 10:00 発、102 上り C 10:02 発
        let mut occ = single_line(101, true, "10:00:00", &[1, 2]);
        occ.extend(single_line(102, false, "10:02:00", &[1, 2]));
        let c = detect_conflicts(&occ);
        assert_eq!(c.len(), 1, "{c:?}");
        assert_eq!(c[0].kind, ConflictKind::Opposing);
        assert_eq!(c[0].resources, vec![Resource::SingleTrackDir(2)]);
        assert_eq!((c[0].start, c[0].end), (t("10:04:30"), t("10:06:30")));
        assert_eq!((c[0].first, c[0].second), (102, 101));
    }

    #[test]
    fn example2_chain_initial_conflicts() {
        // A─(1)─B─(2)─C─(3)─D
        let s = [1, 2, 3];
        let mut occ = single_line(101, true, "10:00:00", &s);
        occ.extend(single_line(103, true, "10:12:00", &s));
        occ.extend(single_line(102, false, "10:05:00", &s));
        occ.extend(single_line(104, false, "10:12:00", &s));
        let c = detect_conflicts(&occ);
        let mut got: Vec<(i64, i64, Resource)> = c
            .iter()
            .map(|c| (c.first.min(c.second), c.first.max(c.second), c.resources[0]))
            .collect();
        got.sort();
        assert_eq!(
            got,
            vec![
                (101, 102, Resource::SingleTrackDir(3)),
                (101, 104, Resource::SingleTrackDir(3)),
                (102, 103, Resource::SingleTrackDir(1)),
                (103, 104, Resource::SingleTrackDir(2)),
            ]
        );
        assert!(c.iter().all(|c| c.kind == ConflictKind::Opposing));
        // 時刻順：最早は C–D の 101×102
        assert_eq!((c[0].first.min(c[0].second), c[0].start), (101, t("10:09:00")));
        // 同じ向きの続行は単線の方向資源では競合にならない（101 と 103）
        assert!(!c
            .iter()
            .any(|c| c.first.min(c.second) == 101 && c.first.max(c.second) == 103));
    }

    #[test]
    fn example3_following_on_double_track() {
        // Q─R 15km を 1.5km の閉塞 10 区間（3現示、見通し 200m、過走余裕 50m）
        let bounds: Vec<f64> = (0..=10).map(|i| 1500.0 * i as f64).collect();
        let ids: Vec<i64> = (1..=10).collect();
        let uses = line_uses(&bounds, &ids, 3, 200.0, 50.0);
        let p = BlockingParams::default();
        // 201 普通：Q 10:04:30 発 → R 10:14:30 着（10分）。1001 急行：Q 10:07:00 通過 → R 10:14:00（7分）
        let slow = Motion::constant(0.0, 15_000.0, t("10:04:30"), 15_000.0 / 600.0);
        let fast = Motion::constant(0.0, 15_000.0, t("10:07:00"), 15_000.0 / 420.0);
        let mut occ = blocking_times(201, &slow, 200.0, &uses, &p);
        occ.extend(blocking_times(1001, &fast, 200.0, &uses, &p));
        let c = detect_conflicts(&occ);
        assert_eq!(c.len(), 1, "{c:?}");
        // まとめなければ閉塞区間ごとに途切れて複数件
        assert!(detect_conflicts_with(&occ, 0).len() > 1);
        assert_eq!(c[0].kind, ConflictKind::Following);
        assert_eq!((c[0].first, c[0].second), (201, 1001));
        // 追いつきは Q から先の区間（最初の数区間は間隔が足りている）
        assert!(!c[0].resources.contains(&Resource::Block(1)));
        assert!(c[0].resources.contains(&Resource::Block(10)));
        // 1001 を 10 分繰り下げれば競合なし
        let later = Motion::constant(0.0, 15_000.0, t("10:17:00"), 15_000.0 / 420.0);
        let mut occ = blocking_times(201, &slow, 200.0, &uses, &p);
        occ.extend(blocking_times(1001, &later, 200.0, &uses, &p));
        assert!(detect_conflicts(&occ).is_empty());
    }

    #[test]
    fn example4_route_conflict_and_platform_change() {
        let x = Resource::RouteElement(1);
        let occ = |res: Resource, train, s: &str, e: &str| Occupation {
            res,
            train,
            s: t(s),
            e: t(e),
            down: None,
        };
        // 301 到着進路が X を [10:18:50, 10:20:15]、302 出発進路が X を [10:20:10, 10:21:00]
        let base = vec![
            occ(x, 301, "10:18:50", "10:20:15"),
            occ(Resource::Platform(2), 301, "10:20:00", "10:40:00"),
            occ(x, 302, "10:20:10", "10:21:00"),
            occ(Resource::Platform(1), 302, "10:00:00", "10:21:00"),
        ];
        let c = detect_conflicts(&base);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].kind, ConflictKind::Route);
        assert_eq!(c[0].overlap_ms, 5 * SECOND);
        // ① 301 を 3 番線へ（X を通らない）→ 競合なし
        let moved = vec![
            occ(Resource::Platform(3), 301, "10:20:00", "10:40:00"),
            occ(x, 302, "10:20:10", "10:21:00"),
            occ(Resource::Platform(1), 302, "10:00:00", "10:21:00"),
        ];
        assert!(detect_conflicts(&moved).is_empty());
        // 同じ番線に2列車
        let both = vec![
            occ(Resource::Platform(1), 1, "10:00:00", "10:05:00"),
            occ(Resource::Platform(1), 2, "10:04:00", "10:06:00"),
        ];
        assert_eq!(detect_conflicts(&both)[0].kind, ConflictKind::Platform);
    }

    #[test]
    fn example5_unsolvable_detected() {
        // 単線 A─(1)─B、401 下り A 10:00 発、402 上り B 10:02 発（どちらも時刻固定）
        let mut occ = single_line(401, true, "10:00:00", &[1]);
        occ.extend(single_line(402, false, "10:02:00", &[1]));
        let c = detect_conflicts(&occ);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].kind, ConflictKind::Opposing);
        assert_eq!(c[0].overlap_ms, 2 * MINUTE + 30 * SECOND);
    }

    #[test]
    fn reversal_time_separates_opposite_moves() {
        // 逆向きの列車が、前の列車が抜けた直後に入ると方向転換時間（5s）分だけ重なる
        let use_ = |down| ResourceUse {
            res: Resource::SingleTrackDir(9),
            enter_m: 0.0,
            exit_m: 1000.0,
            sight_m: 0.0,
            overlap_m: 0.0,
            setup: Setup::None,
            down: Some(down),
        };
        let p = BlockingParams {
            reversal_ms: 5000,
            ..BlockingParams::ZERO
        };
        let a = blocking_times(1, &Motion::constant(0.0, 1000.0, 0, 10.0), 0.0, &[use_(true)], &p);
        let b = blocking_times(
            2,
            &Motion::constant(0.0, 1000.0, 102_000, 10.0),
            0.0,
            &[use_(false)],
            &p,
        );
        let c = detect_conflicts(&[a.clone(), b].concat());
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].overlap_ms, 3000);
        let b2 = blocking_times(
            2,
            &Motion::constant(0.0, 1000.0, 105_000, 10.0),
            0.0,
            &[use_(false)],
            &p,
        );
        assert!(detect_conflicts(&[a, b2].concat()).is_empty());
    }

    /// 5,000 列車 × 40 資源で 2 秒以内（DES-06 §4.1、リリースビルドの目安。テストでは余裕を見る）
    #[test]
    fn many_trains_fast() {
        let mut occ = Vec::new();
        for k in 0..5000i64 {
            for j in 0..40i64 {
                let s = k * 120_000 + j * 30_000;
                occ.push(Occupation {
                    res: Resource::Block(j + (k % 50) * 40),
                    train: k,
                    s,
                    e: s + 60_000,
                    down: None,
                });
            }
        }
        let t0 = std::time::Instant::now();
        let c = detect_conflicts(&occ);
        assert!(c.is_empty(), "{}", c.len());
        assert!(t0.elapsed().as_secs_f64() < 20.0);
    }
}
