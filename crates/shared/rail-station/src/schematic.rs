//! 配線図（模式図）の自動配置（04章 §2.2、STN-016、T-201）。
//!
//! 駅の線路を、駅の軸（最も長い本線の向き）に沿った距離 `x` [m] と、線間（既定 4.0 m）単位の
//! 段 `lane`（左が正）に直す。線路ごとに、段が同じ部分は水平線、段が変わる所は斜めの線になる。
//! 配線図は線路網と同じ線路を表示するだけで、独自の線路を持たない。
//!
//! trace: T-201

use crate::Pt;
use serde::Serialize;

/// 配線図の入力の線路。
#[derive(Debug, Clone)]
pub struct SchematicInput {
    pub id: i64,
    /// 局所座標の折れ線（数 m 間隔に細かく）
    pub line: Vec<Pt>,
    /// 本線（軸を決めるのに使う）
    pub main: bool,
}

/// 配線図の線路：`(x, lane)` の頂点列（a 端から b 端の順）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SchematicSeg {
    pub id: i64,
    pub points: Vec<(f64, i32)>,
}

/// 配線図の分岐器・交差などの点。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SchematicSwitch {
    pub id: i64,
    pub x: f64,
    pub lane: i32,
}

/// 配線図。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SchematicLayout {
    pub segs: Vec<SchematicSeg>,
    pub switches: Vec<SchematicSwitch>,
    pub x_min: f64,
    pub x_max: f64,
    pub lane_min: i32,
    pub lane_max: i32,
}

fn len_of(l: &[Pt]) -> f64 {
    l.windows(2)
        .map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt())
        .sum()
}

/// 配線図を作る。`nodes` は分岐器などの点（ID と局所座標）、`spacing` は1段の線間 [m]。
pub fn layout(segs: &[SchematicInput], nodes: &[(i64, Pt)], spacing: f64) -> SchematicLayout {
    // 軸：最も長い本線（なければ最も長い線路）の始点→終点
    let axis_src = segs
        .iter()
        .filter(|s| s.main)
        .max_by(|a, b| len_of(&a.line).total_cmp(&len_of(&b.line)))
        .or_else(|| {
            segs.iter()
                .max_by(|a, b| len_of(&a.line).total_cmp(&len_of(&b.line)))
        });
    let (origin, dir) = match axis_src.and_then(|s| Some((*s.line.first()?, *s.line.last()?))) {
        Some((a, b)) => {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l = (dx * dx + dy * dy).sqrt();
            if l > 1e-9 {
                (a, (dx / l, dy / l))
            } else {
                (a, (1.0, 0.0))
            }
        }
        None => ((0.0, 0.0), (1.0, 0.0)),
    };
    let to_xy = |p: Pt| {
        let (dx, dy) = (p.0 - origin.0, p.1 - origin.1);
        (dx * dir.0 + dy * dir.1, -dx * dir.1 + dy * dir.0)
    };
    let sp = if spacing > 0.1 { spacing } else { 4.0 };
    let lane_of = |y: f64| (y / sp).round() as i32;
    let mut out = Vec::new();
    let (mut x_min, mut x_max) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut l_min, mut l_max) = (0, 0);
    for s in segs {
        let pts: Vec<(f64, i32)> = s
            .line
            .iter()
            .map(|p| {
                let (x, y) = to_xy(*p);
                (x, lane_of(y))
            })
            .collect();
        // 段が同じ点の連なりは、その最初と最後だけ残す
        let mut v: Vec<(f64, i32)> = Vec::new();
        for (i, p) in pts.iter().enumerate() {
            let prev_same = i > 0 && pts[i - 1].1 == p.1;
            let next_same = i + 1 < pts.len() && pts[i + 1].1 == p.1;
            if !(prev_same && next_same) {
                v.push(*p);
            }
        }
        for p in &v {
            x_min = x_min.min(p.0);
            x_max = x_max.max(p.0);
            l_min = l_min.min(p.1);
            l_max = l_max.max(p.1);
        }
        out.push(SchematicSeg { id: s.id, points: v });
    }
    let switches = nodes
        .iter()
        .map(|(id, p)| {
            let (x, y) = to_xy(*p);
            let lane = lane_of(y);
            x_min = x_min.min(x);
            x_max = x_max.max(x);
            l_min = l_min.min(lane);
            l_max = l_max.max(lane);
            SchematicSwitch { id: *id, x, lane }
        })
        .collect();
    if !x_min.is_finite() {
        (x_min, x_max) = (0.0, 0.0);
    }
    SchematicLayout {
        segs: out,
        switches,
        x_min,
        x_max,
        lane_min: l_min,
        lane_max: l_max,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn dense(pts: &[Pt]) -> Vec<Pt> {
        let mut out = vec![pts[0]];
        for w in pts.windows(2) {
            for i in 1..=20 {
                let t = i as f64 / 20.0;
                out.push((w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t));
            }
        }
        out
    }

    #[test]
    fn station_track_becomes_upper_lane() {
        // 北東向きの本線と、左（北西）側 4m に分かれて戻る番線
        let r = |x: f64, y: f64| {
            let a = 0.5f64;
            (x * a.cos() - y * a.sin(), x * a.sin() + y * a.cos())
        };
        let main = SchematicInput {
            id: 1,
            line: dense(&[r(0.0, 0.0), r(600.0, 0.0)]),
            main: true,
        };
        let side = SchematicInput {
            id: 2,
            line: dense(&[r(100.0, 0.0), r(140.0, 4.0), r(460.0, 4.0), r(500.0, 0.0)]),
            main: false,
        };
        let l = layout(&[main, side], &[(10, r(100.0, 0.0)), (11, r(500.0, 0.0))], 4.0);
        assert_eq!(l.segs[0].points.len(), 2);
        assert!(l.segs[0].points.iter().all(|p| p.1 == 0));
        let s = &l.segs[1].points;
        assert_eq!(s.first().unwrap().1, 0);
        assert_eq!(s.last().unwrap().1, 0);
        assert!(s.iter().any(|p| p.1 == 1));
        // 段 1 の水平部分はおよそ 120〜480 m
        let up: Vec<_> = s.iter().filter(|p| p.1 == 1).collect();
        assert!(
            up.first().unwrap().0 < 125.0 && up.last().unwrap().0 > 475.0,
            "{s:?}"
        );
        assert_eq!((l.lane_min, l.lane_max), (0, 1));
        assert!((l.x_min - 0.0).abs() < 1e-6 && (l.x_max - 600.0).abs() < 1e-6);
        assert!((l.switches[1].x - 500.0).abs() < 1e-6 && l.switches[1].lane == 0);
        // 右側（南東）なら負の段
        let right = SchematicInput {
            id: 3,
            line: dense(&[(100.0, 0.0), (140.0, -8.0), (460.0, -8.0)]),
            main: false,
        };
        let l2 = layout(&[l_main(), right], &[], 4.0);
        assert_eq!(l2.lane_min, -2);
    }

    fn l_main() -> SchematicInput {
        SchematicInput {
            id: 1,
            line: dense(&[(0.0, 0.0), (600.0, 0.0)]),
            main: true,
        }
    }

    #[test]
    fn empty_layout() {
        let l = layout(&[], &[], 4.0);
        assert!(l.segs.is_empty());
        assert_eq!((l.x_min, l.x_max), (0.0, 0.0));
    }
}
