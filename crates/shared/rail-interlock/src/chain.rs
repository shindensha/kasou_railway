//! 分岐器のない一続きの線路（普通の接続点だけでつながった線路の並び）。駅間の閉塞信号の配置と、
//! 信号間隔の検査で使う。
//!
//! trace: T-207, T-208

use crate::model::Loc;
use rail_track::{Dir, NodeKind, SegmentId, TrackGraph, Travel};
use std::collections::BTreeSet;

/// 一続きの線路。`steps` の向きを「順方向」とする。
#[derive(Debug, Clone)]
pub struct Chain {
    pub steps: Vec<Travel>,
    /// 各 step の始まりの距離（順方向）
    pub start_m: Vec<f64>,
    pub lens: Vec<f64>,
    pub length_m: f64,
}

/// 普通の接続点を越えた次の線路（分岐器・車止め・平面交差なら None）。
pub fn plain_next(g: &TrackGraph, t: Travel) -> Option<Travel> {
    let n = g.segment(t.seg)?.exit(t.dir);
    if !matches!(g.node(n)?.kind, NodeKind::Plain) {
        return None;
    }
    let other = g.segments_at(n).into_iter().find(|s| *s != t.seg)?;
    let dir = g.segment(other)?.dir_from(n)?;
    Some(Travel { seg: other, dir })
}

fn rev(t: Travel) -> Travel {
    Travel {
        seg: t.seg,
        dir: t.dir.reversed(),
    }
}

impl Chain {
    /// 線路網をすべて一続きの線路に分ける（各線路はちょうど1つに入る）。
    pub fn all(g: &TrackGraph) -> Vec<Chain> {
        let mut seen: BTreeSet<SegmentId> = BTreeSet::new();
        let mut out = Vec::new();
        let limit = g.segments().count() + 1;
        for s in g.segments() {
            if seen.contains(&s.id) {
                continue;
            }
            // 逆向きにたどって始まりを探す
            let mut back = Travel {
                seg: s.id,
                dir: Dir::BtoA,
            };
            for _ in 0..limit {
                match plain_next(g, back) {
                    Some(nx) if nx.seg != s.id => back = nx,
                    _ => break,
                }
            }
            let mut t = rev(back);
            let mut steps = vec![t];
            seen.insert(t.seg);
            for _ in 0..limit {
                match plain_next(g, t) {
                    Some(nx) if !seen.contains(&nx.seg) => {
                        seen.insert(nx.seg);
                        steps.push(nx);
                        t = nx;
                    }
                    _ => break,
                }
            }
            let lens: Vec<f64> = steps
                .iter()
                .map(|t| g.segment(t.seg).map(|x| x.length_m).unwrap_or(0.0))
                .collect();
            let mut start_m = Vec::with_capacity(lens.len());
            let mut acc = 0.0;
            for l in &lens {
                start_m.push(acc);
                acc += l;
            }
            out.push(Chain {
                steps,
                start_m,
                lens,
                length_m: acc,
            });
        }
        out
    }

    /// 位置の順方向の距離（この並びの線路でなければ None）。
    pub fn pos_of(&self, loc: Loc) -> Option<f64> {
        let i = self.steps.iter().position(|t| t.seg == loc.seg)?;
        let x = match self.steps[i].dir {
            Dir::AtoB => loc.at_m,
            Dir::BtoA => self.lens[i] - loc.at_m,
        };
        Some(self.start_m[i] + x.clamp(0.0, self.lens[i]))
    }

    /// 線路の向き `dir` が順方向か。
    pub fn is_forward(&self, seg: SegmentId, dir: Dir) -> Option<bool> {
        self.steps.iter().find(|t| t.seg == seg).map(|t| t.dir == dir)
    }

    /// 順方向の距離 `x` の位置と、その所で順方向（forward=true）または逆方向に進む向き。
    pub fn loc_at(&self, x: f64, forward: bool) -> Option<(Loc, Dir)> {
        let x = x.clamp(0.0, self.length_m);
        let i = (0..self.steps.len())
            .rev()
            .find(|i| self.start_m[*i] <= x + 1e-9)?;
        let t = self.steps[i];
        let into = (x - self.start_m[i]).clamp(0.0, self.lens[i]);
        let at_m = match t.dir {
            Dir::AtoB => into,
            Dir::BtoA => self.lens[i] - into,
        };
        let dir = if forward { t.dir } else { t.dir.reversed() };
        Some((Loc { seg: t.seg, at_m }, dir))
    }

    /// 順方向の距離の区間 [a, b] に重なる線路の部分（線路、a 端からの from・to）。
    pub fn spans(&self, a: f64, b: f64) -> Vec<(SegmentId, f64, f64)> {
        let mut out = Vec::new();
        for (i, t) in self.steps.iter().enumerate() {
            let (s0, s1) = (self.start_m[i], self.start_m[i] + self.lens[i]);
            let (lo, hi) = (a.max(s0), b.min(s1));
            if hi <= lo {
                continue;
            }
            let (f, to) = match t.dir {
                Dir::AtoB => (lo - s0, hi - s0),
                Dir::BtoA => (s1 - hi, s1 - lo),
            };
            out.push((t.seg, f, to));
        }
        out
    }
}
