//! 路線とキロ程（03章 §10、T-116）。
//!
//! 路線は線路網の上の「名前付き経路」：向きの付いた線路の列と起点のキロ程。キロ程は線路の実長から毎回計算するので、
//! 線形を変えて線路の長さが変わっても整合する。手動の「キロ程の飛び」は線路上の位置（線路 ID と a からの距離）に
//! 付けるので、線形の変更に追従する。
//!
//! 列車の経路探索は路線の境界をまたいで行う（[`crate::TrackGraph::route_for`]、§7 の直通）。
//!
//! trace: T-116

use crate::graph::{Dir, TrackGraph, Travel};
use crate::SegmentId;
use serde::{Deserialize, Serialize};

/// キロ程の飛び：この位置からキロ程を `km_m` に置き換える。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct KmBreak {
    pub seg: SegmentId,
    /// 線路の a 端からの距離 [m]
    pub offset_m: f64,
    /// この位置のキロ程 [m]
    pub km_m: f64,
}

/// 路線。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Route {
    pub name: String,
    pub steps: Vec<Travel>,
    /// 起点のキロ程 [m]
    #[serde(default)]
    pub start_km_m: f64,
    #[serde(default)]
    pub breaks: Vec<KmBreak>,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RouteError {
    #[error("路線に線路がありません")]
    Empty,
    #[error("路線の線路 {0} が線路網にありません")]
    MissingSegment(SegmentId),
    #[error("路線の {index} 番目と次の線路がつながっていません（{from} → {to}）")]
    Discontinuous {
        index: usize,
        from: SegmentId,
        to: SegmentId,
    },
    #[error("キロ程の飛びの位置が路線の上にありません（線路 {0}）")]
    BreakOffRoute(SegmentId),
}

/// 路線上の線路ごとのキロ程。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct KmSpan {
    pub step: Travel,
    /// 路線の起点からの距離 [m]
    pub from_m: f64,
    pub to_m: f64,
    /// 線路の始め（進む向きの入口）と終わりのキロ程 [m]
    pub km_from_m: f64,
    pub km_to_m: f64,
}

impl Route {
    pub fn new(name: impl Into<String>, steps: Vec<Travel>) -> Self {
        Self {
            name: name.into(),
            steps,
            start_km_m: 0.0,
            breaks: Vec::new(),
        }
    }

    /// 線路網の上で途切れずにつながっているか。
    pub fn validate(&self, g: &TrackGraph) -> Result<(), RouteError> {
        if self.steps.is_empty() {
            return Err(RouteError::Empty);
        }
        for t in &self.steps {
            if g.segment(t.seg).is_none() {
                return Err(RouteError::MissingSegment(t.seg));
            }
        }
        for (i, w) in self.steps.windows(2).enumerate() {
            if !g.next(w[0]).contains(&w[1]) {
                return Err(RouteError::Discontinuous {
                    index: i,
                    from: w[0].seg,
                    to: w[1].seg,
                });
            }
        }
        for b in &self.breaks {
            if !self.steps.iter().any(|t| t.seg == b.seg) {
                return Err(RouteError::BreakOffRoute(b.seg));
            }
        }
        Ok(())
    }

    /// 路線の長さ [m]。
    pub fn length(&self, g: &TrackGraph) -> f64 {
        self.steps
            .iter()
            .filter_map(|t| g.segment(t.seg))
            .map(|s| s.length_m)
            .sum()
    }

    /// 線路 `seg` の a 端から `offset_m` の点の、路線の起点からの距離。路線に含まれなければ None。
    pub fn distance_of(&self, g: &TrackGraph, seg: SegmentId, offset_m: f64) -> Option<f64> {
        let mut d = 0.0;
        for t in &self.steps {
            let len = g.segment(t.seg)?.length_m;
            if t.seg == seg {
                let o = offset_m.clamp(0.0, len);
                return Some(d + if t.dir == Dir::AtoB { o } else { len - o });
            }
            d += len;
        }
        None
    }

    /// 起点からの距離 `d` のキロ程 [m]。
    pub fn km_at_distance(&self, g: &TrackGraph, d: f64) -> f64 {
        let mut best: Option<(f64, f64)> = None; // （飛びの位置, その位置のキロ程）
        for b in &self.breaks {
            if let Some(db) = self.distance_of(g, b.seg, b.offset_m) {
                if db <= d + 1e-9 && best.is_none_or(|(x, _)| db >= x) {
                    best = Some((db, b.km_m));
                }
            }
        }
        match best {
            Some((db, km)) => km + (d - db),
            None => self.start_km_m + d,
        }
    }

    /// 線路上の点のキロ程。路線に含まれなければ None。
    pub fn km_at(&self, g: &TrackGraph, seg: SegmentId, offset_m: f64) -> Option<f64> {
        self.distance_of(g, seg, offset_m)
            .map(|d| self.km_at_distance(g, d))
    }

    /// 線路ごとのキロ程の表。
    pub fn km_table(&self, g: &TrackGraph) -> Vec<KmSpan> {
        let mut d = 0.0;
        let mut out = Vec::new();
        for t in &self.steps {
            let Some(s) = g.segment(t.seg) else { continue };
            let to = d + s.length_m;
            // 線路の中に飛びがあれば、終わりのキロ程はその後の値
            out.push(KmSpan {
                step: *t,
                from_m: d,
                to_m: to,
                km_from_m: self.km_at_distance(g, d),
                km_to_m: self.km_at_distance(g, to),
            });
            d = to;
        }
        out
    }
}

/// キロ程の表示（例：12k345m → "12k345"）。
pub fn format_km(km_m: f64) -> String {
    let neg = km_m < 0.0;
    let m = km_m.abs().round() as i64;
    format!("{}{}k{:03}", if neg { "-" } else { "" }, m / 1000, m % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::NodeKind;
    use rail_core::geo::LonLat;

    fn p(x: f64) -> LonLat {
        LonLat::new(139.0 + x * 0.001, 35.0)
    }

    /// A ─s1(1000)─ B ─s2(2000)─ C ─s3(500)─ D
    fn chain() -> (TrackGraph, [SegmentId; 3]) {
        let mut g = TrackGraph::new();
        let a = g.add_node(p(0.0), NodeKind::BufferStop);
        let b = g.add_node(p(1.0), NodeKind::Plain);
        let c = g.add_node(p(3.0), NodeKind::Plain);
        let d = g.add_node(p(4.0), NodeKind::BufferStop);
        let s1 = g.add_segment(a, b, 1000.0).unwrap_or_else(|e| panic!("{e}"));
        // s2 は C→B の向きに作る（路線は BtoA で通る）
        let s2 = g.add_segment(c, b, 2000.0).unwrap_or_else(|e| panic!("{e}"));
        let s3 = g.add_segment(c, d, 500.0).unwrap_or_else(|e| panic!("{e}"));
        (g, [s1, s2, s3])
    }

    fn route(s: [SegmentId; 3]) -> Route {
        Route::new(
            "本線",
            vec![
                Travel {
                    seg: s[0],
                    dir: Dir::AtoB,
                },
                Travel {
                    seg: s[1],
                    dir: Dir::BtoA,
                },
                Travel {
                    seg: s[2],
                    dir: Dir::AtoB,
                },
            ],
        )
    }

    #[test]
    fn km_follows_lengths() {
        let (mut g, s) = chain();
        let mut r = route(s);
        r.start_km_m = 10_000.0;
        assert_eq!(r.validate(&g), Ok(()));
        assert_eq!(r.length(&g), 3500.0);
        // s2 は逆向き：a 端（C）から 500m の点は、路線では B から 1500m
        assert_eq!(r.km_at(&g, s[1], 500.0), Some(10_000.0 + 1000.0 + 1500.0));
        assert_eq!(r.km_at(&g, s[2], 500.0), Some(13_500.0));
        // 線形を変えて s1 が 1200m になると、後ろのキロ程が 200m ずれる（整合する）
        g.set_length(s[0], 1200.0).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(r.km_at(&g, s[2], 500.0), Some(13_700.0));
        let t = r.km_table(&g);
        assert_eq!(
            t.iter().map(|x| (x.km_from_m, x.km_to_m)).collect::<Vec<_>>(),
            vec![(10_000.0, 11_200.0), (11_200.0, 13_200.0), (13_200.0, 13_700.0)]
        );
        assert_eq!(r.km_at(&g, SegmentId::new(99), 0.0), None);
    }

    #[test]
    fn km_break_moves_with_alignment() {
        let (mut g, s) = chain();
        let mut r = route(s);
        // s3 の入口（C）で 20k000 に飛ばす
        r.breaks.push(KmBreak {
            seg: s[2],
            offset_m: 0.0,
            km_m: 20_000.0,
        });
        // C の 1m 手前は飛びの前、C そのものは飛びの後
        assert_eq!(r.km_at(&g, s[1], 1.0), Some(2999.0));
        assert_eq!(r.km_at(&g, s[1], 0.0), Some(20_000.0));
        assert_eq!(r.km_at(&g, s[2], 100.0), Some(20_100.0));
        // 手前の線形が変わっても、飛びの後のキロ程は変わらない
        g.set_length(s[1], 2500.0).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(r.km_at(&g, s[2], 100.0), Some(20_100.0));
        assert_eq!(r.km_at(&g, s[1], 1.0), Some(3499.0));
        assert_eq!(r.validate(&g), Ok(()));
    }

    #[test]
    fn validation() {
        let (g, s) = chain();
        let mut r = route(s);
        r.steps.swap(1, 2);
        assert!(matches!(
            r.validate(&g),
            Err(RouteError::Discontinuous { index: 0, .. })
        ));
        assert_eq!(Route::new("x", vec![]).validate(&g), Err(RouteError::Empty));
        let mut r = route(s);
        r.breaks.push(KmBreak {
            seg: SegmentId::new(99),
            offset_m: 0.0,
            km_m: 0.0,
        });
        assert_eq!(r.validate(&g), Err(RouteError::BreakOffRoute(SegmentId::new(99))));
    }

    #[test]
    fn km_format() {
        assert_eq!(format_km(12_345.4), "12k345");
        assert_eq!(format_km(0.0), "0k000");
        assert_eq!(format_km(-250.0), "-0k250");
    }
}
