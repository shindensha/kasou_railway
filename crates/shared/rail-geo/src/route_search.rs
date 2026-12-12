//! 自動ルート候補の探索（03章 §8、T-113）。
//!
//! 標高の格子（コストグリッド）の上で、状態 =（格子点, 進行方位 16 方向, 直前の曲がりからの直進距離）の A* を行う。
//! 方位を1段（約 22.5°）変えるには、最小半径 R に対応する直進距離 `R·Δθ` を走っている必要があるので、
//! 探索の結果はそのまま半径の制約を満たす折れ線になる。
//!
//! 勾配は状態に持たず、コスト（地表の高低差・許容勾配を超える分）で扱う（実装計画の段階①）。
//! 勾配の制約は、候補を作った後の自動縦断（許容勾配で切り盛り・構造物にする）で満たす。
//!
//! ```text
//! cost = w_len·距離 + w_grade·|Δz| + w_earth·(許容勾配を超える高低差＋凹凸)
//!      + w_struct·(許容勾配の2倍を超える高低差) + w_curve·Δθ + 水域（橋梁）
//! ```
//!
//! trace: T-113

use serde::Serialize;
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

/// 標高の格子。セル (i, j) の中心は局所平面の `(x0 + i·cell, y0 + j·cell)`。
#[derive(Debug, Clone, PartialEq)]
pub struct ElevGrid {
    pub x0: f64,
    pub y0: f64,
    pub cell_m: f64,
    pub nx: usize,
    pub ny: usize,
    /// 行優先（j·nx + i）。None は水域・欠測
    pub z: Vec<Option<f64>>,
    /// 通れないセル（2段階探索の回廊の外）。空なら全部通れる
    pub blocked: Vec<bool>,
    /// セルに入るときの追加のコスト（距離 1m あたり、既存の線路の近くなど）。空ならなし
    pub extra: Vec<f32>,
}

impl ElevGrid {
    /// 通れないセルか
    pub fn is_blocked(&self, i: usize, j: usize) -> bool {
        self.blocked.get(j * self.nx + i).copied().unwrap_or(false)
    }
    fn extra_at(&self, i: usize, j: usize) -> f64 {
        f64::from(self.extra.get(j * self.nx + i).copied().unwrap_or(0.0))
    }
    pub fn at(&self, i: usize, j: usize) -> Option<f64> {
        self.z.get(j * self.nx + i).copied().flatten()
    }
    pub fn center(&self, i: usize, j: usize) -> (f64, f64) {
        (self.x0 + i as f64 * self.cell_m, self.y0 + j as f64 * self.cell_m)
    }
    /// 局所平面の点に最も近いセル（範囲外なら None）。
    pub fn cell_of(&self, x: f64, y: f64) -> Option<(usize, usize)> {
        let i = ((x - self.x0) / self.cell_m).round();
        let j = ((y - self.y0) / self.cell_m).round();
        (i >= 0.0 && j >= 0.0 && (i as usize) < self.nx && (j as usize) < self.ny)
            .then_some((i as usize, j as usize))
    }
}

/// 格子の範囲：通る点をすべて含む矩形に、余白（対角の 20%、少なくとも幅の 30%）を付ける。
pub fn grid_extent(points: &[(f64, f64)], cell_m: f64) -> (f64, f64, usize, usize) {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in points {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let diag = (x1 - x0).hypot(y1 - y0);
    let m = (diag * 0.2).max(diag * 0.3 / 2.0).max(cell_m * 4.0);
    let (x0, y0, x1, y1) = (x0 - m, y0 - m, x1 + m, y1 + m);
    let nx = ((x1 - x0) / cell_m).ceil() as usize + 1;
    let ny = ((y1 - y0) / cell_m).ceil() as usize + 1;
    (x0, y0, nx, ny)
}

/// 候補ごとの重み（§8.1 の表）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Weights {
    pub len: f64,
    pub grade: f64,
    pub earth: f64,
    pub structure: f64,
    pub curve: f64,
}

impl Weights {
    pub const SHORTEST: Weights = Weights {
        len: 1.0,
        grade: 0.1,
        earth: 0.1,
        structure: 0.1,
        curve: 0.1,
    };
    pub const GENTLE: Weights = Weights {
        len: 0.3,
        grade: 3.0,
        earth: 0.3,
        structure: 0.2,
        curve: 0.3,
    };
    pub const BALANCED: Weights = Weights {
        len: 0.6,
        grade: 1.0,
        earth: 0.6,
        structure: 0.6,
        curve: 0.5,
    };
    pub const COST_FIRST: Weights = Weights {
        len: 0.2,
        grade: 0.3,
        earth: 1.0,
        structure: 1.0,
        curve: 0.2,
    };
}

/// 探索の条件。
#[derive(Debug, Clone, PartialEq)]
pub struct SearchSpec {
    pub min_radius_m: f64,
    pub max_grade: f64,
    /// 状態数の上限（超えるなら格子を粗くしてやり直す）
    pub max_states: usize,
}

impl Default for SearchSpec {
    fn default() -> Self {
        Self {
            min_radius_m: 400.0,
            max_grade: 0.025,
            max_states: 12_000_000,
        }
    }
}

// コストの換算係数（距離 [m] にそろえる）
const GRADE_K: f64 = 10.0; // 高低差 1m ≒ 10m 分
const EARTH_K: f64 = 15.0;
const STRUCT_K: f64 = 30.0;
const CURVE_K: f64 = 300.0; // 1rad の方位変化 ≒ 300m 分
const WATER_K: f64 = 6.0; // 水域は距離の 6 倍（橋梁）

/// 16 方位の1歩（格子の単位）。0 が東、反時計回り。
const DIRS: [(i32, i32); 16] = [
    (1, 0),
    (2, 1),
    (1, 1),
    (1, 2),
    (0, 1),
    (-1, 2),
    (-1, 1),
    (-2, 1),
    (-1, 0),
    (-2, -1),
    (-1, -1),
    (-1, -2),
    (0, -1),
    (1, -2),
    (1, -1),
    (2, -1),
];

#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize)]
pub enum SearchError {
    #[error("始点・終点が探索範囲の外にあります")]
    OutOfGrid,
    #[error("状態数 {0} が上限を超えます（格子を粗くしてください）")]
    TooManyStates(usize),
    #[error("制約を満たす経路が見つかりません")]
    NotFound,
    #[error("取り消しました")]
    Cancelled,
}

#[derive(Clone, Copy, PartialEq)]
struct Item {
    f: f64,
    state: u32,
}
impl Eq for Item {}
impl Ord for Item {
    fn cmp(&self, o: &Self) -> Ordering {
        // 小さい f が先。同じなら状態番号の小さい方（決定的にする）
        o.f.total_cmp(&self.f).then_with(|| o.state.cmp(&self.state))
    }
}
impl PartialOrd for Item {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// 方位を1段変えるのに要る直進の段数（格子の単位、少なくとも 1）。
pub fn run_steps(spec: &SearchSpec, cell_m: f64) -> usize {
    let dtheta = std::f64::consts::PI / 8.0;
    ((spec.min_radius_m * dtheta / cell_m).ceil() as usize).max(1)
}

/// 格子上で `from` から `to` への最小コストの経路（セルの列）を探す。
pub fn search(
    g: &ElevGrid,
    from: (usize, usize),
    to: (usize, usize),
    w: &Weights,
    spec: &SearchSpec,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<(usize, usize)>, SearchError> {
    if from.0 >= g.nx || from.1 >= g.ny || to.0 >= g.nx || to.1 >= g.ny {
        return Err(SearchError::OutOfGrid);
    }
    let k = run_steps(spec, g.cell_m);
    let runs = k + 1;
    // 通れるセルだけに詰めた番号（2段階探索の回廊なら状態数がずっと少ない）
    let mut compact = vec![u32::MAX; g.nx * g.ny];
    let mut cells = Vec::new();
    for j in 0..g.ny {
        for i in 0..g.nx {
            if !g.is_blocked(i, j) || (i, j) == from || (i, j) == to {
                compact[j * g.nx + i] = cells.len() as u32;
                cells.push((i, j));
            }
        }
    }
    let n_states = cells.len() * 16 * runs;
    if n_states > spec.max_states || n_states > u32::MAX as usize {
        return Err(SearchError::TooManyStates(n_states));
    }
    let idx = |i: usize, j: usize, h: usize, r: usize| {
        ((compact[j * g.nx + i] as usize * 16 + h) * runs + r) as u32
    };
    let unpack = |s: u32| {
        let s = s as usize;
        let r = s % runs;
        let h = (s / runs) % 16;
        let (i, j) = cells[s / runs / 16];
        (i, j, h, r)
    };
    let goal = g.center(to.0, to.1);
    let heur = |i: usize, j: usize| {
        let (x, y) = g.center(i, j);
        w.len * (x - goal.0).hypot(y - goal.1)
    };
    let mut cost = vec![f32::INFINITY; n_states];
    let mut prev = vec![u32::MAX; n_states];
    let mut heap = BinaryHeap::new();
    // 始点では方位は自由で、すぐ曲がれる
    for h in 0..16 {
        let s = idx(from.0, from.1, h, k);
        cost[s as usize] = 0.0;
        heap.push(Item {
            f: heur(from.0, from.1),
            state: s,
        });
    }
    let imax = spec.max_grade;
    let mut found = None;
    let mut pops: u64 = 0;
    while let Some(Item { f, state }) = heap.pop() {
        pops += 1;
        if (pops == 1 || pops % 4096 == 0) && cancel.is_some_and(|c| c.load(AtomicOrdering::Relaxed)) {
            return Err(SearchError::Cancelled);
        }
        let (i, j, h, r) = unpack(state);
        let c0 = cost[state as usize] as f64;
        if f > c0 + heur(i, j) + 1e-3 {
            continue; // 古い項目
        }
        if (i, j) == to {
            found = Some(state);
            break;
        }
        let za = g.at(i, j);
        for dh in [-1i32, 0, 1] {
            if dh != 0 && r < k {
                continue; // まだ曲がれない（半径の制約）
            }
            let nh = ((h as i32 + dh).rem_euclid(16)) as usize;
            let (di, dj) = DIRS[nh];
            let (ni, nj) = (i as i32 + di, j as i32 + dj);
            if ni < 0 || nj < 0 || ni as usize >= g.nx || nj as usize >= g.ny {
                continue;
            }
            let (ni, nj) = (ni as usize, nj as usize);
            if compact[nj * g.nx + ni] == u32::MAX {
                continue; // 回廊の外
            }
            let d = f64::from(di).hypot(f64::from(dj)) * g.cell_m;
            let steps = (di.abs().max(dj.abs())) as usize;
            let nr = if dh != 0 { 0 } else { (r + steps).min(k) };
            // 途中のセル（桂馬飛びの間）も見る
            let zb = g.at(ni, nj);
            let zm = g.at(
                ((i + ni) as f64 / 2.0).round() as usize,
                ((j + nj) as f64 / 2.0).round() as usize,
            );
            let mut step = w.len * d;
            match (za, zb, zm) {
                (Some(a), Some(b), Some(m)) => {
                    let dz = (b - a).abs();
                    let bump = (m - (a + b) / 2.0).abs();
                    step += w.grade * dz * GRADE_K;
                    step += w.earth * ((dz - imax * d).max(0.0) + bump) * EARTH_K;
                    step += w.structure * (dz - 2.0 * imax * d).max(0.0) * STRUCT_K;
                }
                _ => step += w.structure.max(0.2) * d * WATER_K,
            }
            if dh != 0 {
                step += w.curve * (std::f64::consts::PI / 8.0) * CURVE_K;
            }
            step += g.extra_at(ni, nj) * d;
            let ns = idx(ni, nj, nh, nr);
            let nc = c0 + step;
            if nc < cost[ns as usize] as f64 {
                cost[ns as usize] = nc as f32;
                prev[ns as usize] = state;
                heap.push(Item {
                    f: nc + heur(ni, nj),
                    state: ns,
                });
            }
        }
    }
    let Some(mut s) = found else {
        return Err(SearchError::NotFound);
    };
    let mut path = Vec::new();
    loop {
        let (i, j, _, _) = unpack(s);
        if path.last() != Some(&(i, j)) {
            path.push((i, j));
        }
        let p = prev[s as usize];
        if p == u32::MAX {
            break;
        }
        s = p;
    }
    path.reverse();
    Ok(path)
}

/// Douglas–Peucker で折れ線を間引く（端点は残す）。
pub fn simplify(pts: &[(f64, f64)], tol: f64) -> Vec<(f64, f64)> {
    if pts.len() <= 2 {
        return pts.to_vec();
    }
    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    keep[pts.len() - 1] = true;
    dp(pts, 0, pts.len() - 1, tol, &mut keep);
    pts.iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(p, _)| *p)
        .collect()
}

fn dp(p: &[(f64, f64)], a: usize, b: usize, tol: f64, keep: &mut [bool]) {
    if b <= a + 1 {
        return;
    }
    let (ax, ay) = p[a];
    let (bx, by) = p[b];
    let (dx, dy) = (bx - ax, by - ay);
    let l = dx.hypot(dy).max(1e-12);
    let (mut worst, mut at) = (0.0, a);
    for (i, q) in p.iter().enumerate().take(b).skip(a + 1) {
        let d = ((q.0 - ax) * dy - (q.1 - ay) * dx).abs() / l;
        if d > worst {
            worst = d;
            at = i;
        }
    }
    if worst > tol {
        keep[at] = true;
        dp(p, a, at, tol, keep);
        dp(p, at, b, tol, keep);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(n: usize, cell: f64, f: impl Fn(f64, f64) -> Option<f64>) -> ElevGrid {
        let z = (0..n * n)
            .map(|k| f((k % n) as f64 * cell, (k / n) as f64 * cell))
            .collect();
        ElevGrid {
            x0: 0.0,
            y0: 0.0,
            cell_m: cell,
            nx: n,
            ny: n,
            z,
            blocked: vec![],
            extra: vec![],
        }
    }

    fn length(g: &ElevGrid, p: &[(usize, usize)]) -> f64 {
        p.windows(2)
            .map(|w| {
                let (a, b) = (g.center(w[0].0, w[0].1), g.center(w[1].0, w[1].1));
                (a.0 - b.0).hypot(a.1 - b.1)
            })
            .sum()
    }

    #[test]
    fn flat_ground_gives_straight_line() {
        let g = grid(60, 100.0, |_, _| Some(10.0));
        let p = search(
            &g,
            (5, 30),
            (55, 30),
            &Weights::SHORTEST,
            &SearchSpec::default(),
            None,
        )
        .unwrap_or_default();
        assert_eq!(p.first(), Some(&(5, 30)));
        assert_eq!(p.last(), Some(&(55, 30)));
        assert!((length(&g, &p) - 5000.0).abs() < 1e-6, "{}", length(&g, &p));
    }

    #[test]
    fn gentle_route_goes_around_a_hill_and_shortest_does_not() {
        // 中央に高さ 60m の丘（半径 1.5km、斜面 40‰）。最短距離は越え、勾配優先は避けて長くなる
        let hill = |x: f64, y: f64| {
            let d = (x - 3000.0).hypot(y - 3000.0);
            Some(if d < 1500.0 {
                60.0 * (1.0 - d / 1500.0)
            } else {
                0.0
            })
        };
        let g = grid(61, 100.0, hill);
        let spec = SearchSpec::default();
        let short = search(&g, (5, 30), (55, 30), &Weights::SHORTEST, &spec, None).unwrap_or_default();
        let gentle = search(&g, (5, 30), (55, 30), &Weights::GENTLE, &spec, None).unwrap_or_default();
        assert!(
            (length(&g, &short) - 5000.0).abs() < 1e-6,
            "最短距離はまっすぐ {}",
            length(&g, &short)
        );
        assert!(
            length(&g, &gentle) > length(&g, &short) + 300.0,
            "{} {}",
            length(&g, &gentle),
            length(&g, &short)
        );
        let max_z = |p: &[(usize, usize)]| p.iter().filter_map(|c| g.at(c.0, c.1)).fold(0.0, f64::max);
        assert!(max_z(&gentle) < max_z(&short), "勾配優先の方が低い所を通る");
    }

    #[test]
    fn turns_respect_minimum_radius() {
        // 終点が真横：曲がりの間隔が R·Δθ 以上（R=400、格子 50m なら 4 段）
        let g = grid(80, 50.0, |_, _| Some(0.0));
        let spec = SearchSpec::default();
        assert_eq!(run_steps(&spec, 50.0), 4);
        let p = search(&g, (10, 10), (60, 60), &Weights::BALANCED, &spec, None).unwrap_or_default();
        assert!(p.len() > 2);
        // 方向が変わった点どうしの距離
        let mut turns = Vec::new();
        for k in 1..p.len() - 1 {
            let d1 = (
                p[k].0 as i64 - p[k - 1].0 as i64,
                p[k].1 as i64 - p[k - 1].1 as i64,
            );
            let d2 = (
                p[k + 1].0 as i64 - p[k].0 as i64,
                p[k + 1].1 as i64 - p[k].1 as i64,
            );
            if d1 != d2 {
                turns.push(k);
            }
        }
        for w in turns.windows(2) {
            let l = length(&g, &p[w[0]..=w[1]]);
            assert!(l >= 4.0 * 50.0 - 1e-6, "曲がりの間隔 {l}");
        }
    }

    #[test]
    fn water_is_crossed_only_when_needed_and_errors() {
        // 縦に川（幅 300m）。どの経路も渡るしかないが、渡る距離は最短
        let g = grid(40, 100.0, |x, _| {
            if (1800.0..2100.0).contains(&x) {
                None
            } else {
                Some(0.0)
            }
        });
        let p = search(
            &g,
            (5, 20),
            (35, 20),
            &Weights::BALANCED,
            &SearchSpec::default(),
            None,
        )
        .unwrap_or_default();
        let wet = p.iter().filter(|c| g.at(c.0, c.1).is_none()).count();
        assert!(wet <= 3, "{wet}");
        assert_eq!(
            search(
                &g,
                (5, 20),
                (99, 20),
                &Weights::BALANCED,
                &SearchSpec::default(),
                None
            ),
            Err(SearchError::OutOfGrid)
        );
        let small = SearchSpec {
            max_states: 1000,
            ..SearchSpec::default()
        };
        assert!(matches!(
            search(&g, (5, 20), (35, 20), &Weights::BALANCED, &small, None),
            Err(SearchError::TooManyStates(_))
        ));
    }

    #[test]
    fn simplify_and_extent() {
        let pts: Vec<(f64, f64)> = (0..=10)
            .map(|i| (i as f64 * 100.0, if i == 5 { 50.0 } else { 0.0 }))
            .collect();
        assert_eq!(simplify(&pts, 45.0).len(), 3);
        assert_eq!(simplify(&pts, 10.0).len(), 5);
        assert_eq!(simplify(&pts, 100.0).len(), 2);
        let (x0, y0, nx, ny) = grid_extent(&[(0.0, 0.0), (10_000.0, 0.0)], 100.0);
        assert!(
            x0 < -1000.0 && y0 < -1000.0 && nx > 120 && ny > 20,
            "{x0} {y0} {nx} {ny}"
        );
    }

    #[test]
    fn blocked_corridor_extra_cost_and_cancel() {
        // 平地。直線上のセル（j=20）に既存の線路があり、入るのに追加のコストがかかる → 避けて通る
        let mut g = grid(40, 100.0, |_, _| Some(0.0));
        g.extra = (0..40 * 40)
            .map(|k| {
                if k / 40 == 20 && (10..30).contains(&(k % 40)) {
                    50.0
                } else {
                    0.0
                }
            })
            .collect();
        let p = search(
            &g,
            (5, 20),
            (35, 20),
            &Weights::BALANCED,
            &SearchSpec::default(),
            None,
        )
        .unwrap_or_default();
        let on_line = p.iter().filter(|c| c.1 == 20 && (10..30).contains(&c.0)).count();
        assert_eq!(on_line, 0, "{p:?}");
        // 回廊：j=25 の行の近く（±1）しか通れない
        let mut g2 = grid(40, 100.0, |_, _| Some(0.0));
        g2.blocked = (0..40 * 40)
            .map(|k| !((24..=26).contains(&(k / 40)) || k % 40 < 6 || k % 40 > 34))
            .collect();
        let p2 = search(
            &g2,
            (5, 20),
            (35, 20),
            &Weights::SHORTEST,
            &SearchSpec::default(),
            None,
        )
        .unwrap_or_default();
        assert!(
            p2.iter()
                .all(|c| !g2.is_blocked(c.0, c.1) || *c == (5, 20) || *c == (35, 20)),
            "{p2:?}"
        );
        // 取り消し
        let stop = AtomicBool::new(true);
        assert_eq!(
            search(
                &g,
                (5, 20),
                (35, 20),
                &Weights::BALANCED,
                &SearchSpec::default(),
                Some(&stop)
            ),
            Err(SearchError::Cancelled)
        );
    }
}
