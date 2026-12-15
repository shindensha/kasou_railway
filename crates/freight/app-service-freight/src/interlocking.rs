//! 進路・競合表・連動（04章 §6・§7、T-209・T-210）：画面に出す形と、連動を試す操作。
//!
//! 進路は信号機から毎回求める（保存しない。信号機・継目・分岐器が変われば進路も変わる）。
//! 連動の状態（どの進路が設定されているか）は運行の段階（指令・シミュレーション）で持つ。ここでは
//! 「この組の進路を連動で設定するとどうなるか」を新しい連動装置で試す。
//!
//! エラー：E-SIG-411（進路の番号が範囲外）、412（自己点検の手数が範囲外）、413（連動の不変条件の違反）
//!
//! trace: T-209, T-210

use crate::api::ApiResult;
use crate::network::Network;
use crate::signalling::{err, station_map, tvd_map, DEFAULT_LINE_KMH};
use crate::station::switch_info;
use rail_interlock::fuzz::{fuzz, FuzzStats};
use rail_interlock::interlock::THROW_MS;
use rail_interlock::{
    conflict_table, routes, Interlocking, Route, RouteInput, RouteKind, Signal, SignalKind, SwitchPos, TvdMap,
};
use rail_track::{Dir, NodeKind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 線路網の進路（軌道回路・生きている信号機と一緒に）。
pub struct Built {
    pub tvds: TvdMap,
    pub signals: Vec<(i64, Signal)>,
    pub routes: Vec<Route>,
    /// 駅間区間（T-211）
    pub sections: Vec<rail_interlock::Section>,
    /// 進路 → （駅間区間、順方向か、駅間に入る進路か）
    pub route_sections: Vec<Option<(usize, bool, bool)>>,
}

/// 進路を作る。
pub fn build(net: &Network) -> Built {
    let tvds = tvd_map(net);
    let signals: Vec<(i64, Signal)> = net
        .signals
        .iter()
        .filter(|(_, s)| s.origin.is_live())
        .map(|(k, v)| (*k, v.clone()))
        .collect();
    let rs = routes(&RouteInput {
        graph: &net.graph,
        tvds: &tvds,
        signals: &signals,
        diverge_kmh: &|n| switch_info(net, n).map_or(f64::INFINITY, |i| i.speed_kmh()),
        line_speed_kmh: &|s| {
            net.graph
                .segment(s)
                .and_then(|x| x.attrs.max_speed_kmh)
                .map(f64::from)
                .unwrap_or(DEFAULT_LINE_KMH)
        },
    });
    let sections = rail_interlock::find_sections(&net.graph, &crate::signalling::station_map(net), &tvds);
    let route_sections = rail_interlock::route_sections(&rs, &sections);
    Built {
        tvds,
        signals,
        routes: rs,
        sections,
        route_sections,
    }
}

/// 連動装置（分岐器はすべて定位から）。
pub fn interlocking(net: &Network, b: &Built) -> Interlocking {
    let sw: Vec<_> = net
        .graph
        .nodes()
        .filter(|n| matches!(n.kind, NodeKind::Switch(_)))
        .map(|n| (n.id, b.tvds.of_node(n.id)))
        .collect();
    let mut il = Interlocking::new(b.routes.clone(), b.tvds.tvds.len(), &sw);
    let setups = b
        .sections
        .iter()
        .map(|s| crate::blocks::setup_of(net, s))
        .collect();
    il.set_blocks(setups, b.route_sections.clone());
    il
}

/// 駅間区間の名前（「A駅〜B駅」）
fn section_name(net: &Network, b: &Built, s: usize) -> String {
    let name = |id: Option<i64>| match id.and_then(|i| net.stations.get(&i)) {
        Some(x) => x.name.clone(),
        None => "線路の端".to_string(),
    };
    match b.sections.get(s) {
        Some(x) => format!("{}〜{}", name(x.ends[0]), name(x.ends[1])),
        None => (s + 1).to_string(),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SpanView {
    pub segment: i64,
    pub from_m: f64,
    pub to_m: f64,
    pub dir: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PointView {
    pub node: i64,
    /// "normal"（定位）か "reverse"（反位）
    pub pos: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConflictView {
    pub route: usize,
    /// 理由（軌道回路の共有・分岐器の向き・側面防護・対向）
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RouteView {
    pub index: usize,
    pub name: String,
    pub entry: i64,
    pub exit: Option<i64>,
    /// "main"（列車進路）か "shunt"（入換進路）
    pub kind: String,
    pub length_m: f64,
    pub speed_kmh: f64,
    pub diverging: bool,
    pub short_overlap: bool,
    pub path: Vec<SpanView>,
    pub overlap: Vec<SpanView>,
    pub points: Vec<PointView>,
    pub flank: Vec<PointView>,
    pub tvds: Vec<String>,
    pub overlap_tvds: Vec<String>,
    /// 進路が通る駅
    pub stations: Vec<i64>,
    pub conflicts: Vec<ConflictView>,
    /// 通る駅間区間（「A駅〜B駅（単線自動閉塞）」）
    pub block: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RoutesView {
    pub routes: Vec<RouteView>,
}

fn spans(v: &[rail_interlock::Span]) -> Vec<SpanView> {
    v.iter()
        .map(|s| SpanView {
            segment: s.seg.raw(),
            from_m: s.from_m,
            to_m: s.to_m,
            dir: match s.dir {
                Dir::AtoB => "ab".into(),
                Dir::BtoA => "ba".into(),
            },
        })
        .collect()
}

fn points(v: &[(rail_track::NodeId, SwitchPos)]) -> Vec<PointView> {
    v.iter()
        .map(|(n, p)| PointView {
            node: n.raw(),
            pos: match p {
                SwitchPos::Normal => "normal".into(),
                SwitchPos::Reverse => "reverse".into(),
            },
        })
        .collect()
}

/// 進路の一覧と競合表。
pub fn view(net: &Network) -> RoutesView {
    let b = build(net);
    let name_of: BTreeMap<i64, &str> = b.signals.iter().map(|(k, s)| (*k, s.name.as_str())).collect();
    let station_of = station_map(net);
    let table = conflict_table(&b.routes);
    let routes = b
        .routes
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let entry = name_of.get(&r.entry).copied().unwrap_or("?");
            let exit = match r.exit {
                Some(x) => name_of.get(&x).copied().unwrap_or("?").to_string(),
                None => "車止め".into(),
            };
            let stations: BTreeSet<i64> = r
                .path
                .iter()
                .filter_map(|s| station_of.get(&s.seg).copied())
                .collect();
            RouteView {
                index: i,
                name: format!("{entry} → {exit}"),
                entry: r.entry,
                exit: r.exit,
                kind: match r.kind {
                    RouteKind::Main => "main".into(),
                    RouteKind::Shunt => "shunt".into(),
                },
                length_m: r.length_m,
                speed_kmh: r.speed_kmh,
                diverging: r.diverging(),
                short_overlap: r.short_overlap,
                path: spans(&r.path),
                overlap: spans(&r.overlap),
                points: points(&r.points),
                flank: points(&r.flank),
                tvds: r.tvds.iter().map(|t| b.tvds.tvds[*t].name.clone()).collect(),
                overlap_tvds: r
                    .overlap_tvds
                    .iter()
                    .map(|t| b.tvds.tvds[*t].name.clone())
                    .collect(),
                stations: stations.into_iter().collect(),
                conflicts: table[i]
                    .iter()
                    .map(|(j, ks)| ConflictView {
                        route: *j,
                        reasons: ks.iter().map(|k| k.label_ja().to_string()).collect(),
                    })
                    .collect(),
                block: b.route_sections[i].map(|(s, _, _)| {
                    let m = crate::blocks::setup_of(net, &b.sections[s]).method;
                    format!("{}（{}）", section_name(net, &b, s), m.label_ja())
                }),
            }
        })
        .collect();
    RoutesView { routes }
}

#[derive(Debug, Clone, Deserialize)]
pub struct TryInput {
    /// 設定してみる進路の番号（この順に要求する）
    pub routes: Vec<usize>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TryResult {
    pub route: usize,
    pub ok: bool,
    /// 転換が終わった後の状態（待機・鎖錠・開通…）
    pub state: String,
    /// 始端信号が進行を示すか
    pub proceed: bool,
    pub message: String,
}

/// 新しい連動装置で、進路をこの順に設定してみる（分岐器の転換が終わるまで時間を進める）。
pub fn try_set(net: &Network, input: &TryInput) -> ApiResult<Vec<TryResult>> {
    let b = build(net);
    if let Some(bad) = input.routes.iter().find(|r| **r >= b.routes.len()) {
        return Err(err(
            411,
            format!("進路 {bad} がありません（{} 本）", b.routes.len()),
        ));
    }
    let mut il = interlocking(net, &b);
    let mut outcomes: Vec<Option<String>> = Vec::with_capacity(input.routes.len());
    for r in &input.routes {
        let msg = match il.request(*r) {
            Ok(()) => None,
            Err(e) => Some(match e {
                rail_interlock::Refusal::Conflict { route } => {
                    format!("競合する進路（{}）が設定されています", route_name(&b, route))
                }
                rail_interlock::Refusal::BlockDirection { section } => format!(
                    "駅間 {} の向きが違います（逆向きの進路か列車があります）",
                    section_name(net, &b, section)
                ),
                rail_interlock::Refusal::BlockOccupied { section } => format!(
                    "駅間 {} に列車がいます（駅間に1列車）",
                    section_name(net, &b, section)
                ),
                rail_interlock::Refusal::NoToken { section } => format!(
                    "駅間 {} の通票がこちらの駅にありません",
                    section_name(net, &b, section)
                ),
                other => other.message_ja(),
            }),
        };
        outcomes.push(msg);
    }
    il.tick(THROW_MS);
    il.check().map_err(|e| err(413, e))?;
    Ok(input
        .routes
        .iter()
        .zip(outcomes)
        .map(|(r, msg)| {
            let st = il.state(*r);
            TryResult {
                route: *r,
                ok: msg.is_none(),
                state: st.label_ja().into(),
                proceed: il.signal_proceed(*r),
                message: msg.unwrap_or_default(),
            }
        })
        .collect())
}

fn route_name(b: &Built, r: usize) -> String {
    let name = |id: i64| {
        b.signals
            .iter()
            .find(|s| s.0 == id)
            .map(|s| s.1.name.clone())
            .unwrap_or_default()
    };
    match b.routes.get(r) {
        Some(x) => format!(
            "{} → {}",
            name(x.entry),
            x.exit.map(name).unwrap_or_else(|| "車止め".into())
        ),
        None => r.to_string(),
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SelfCheck {
    pub routes: usize,
    pub steps: usize,
    pub entries: usize,
    pub completions: usize,
    pub requests_ok: usize,
    pub requests_refused: usize,
}

/// 連動の自己点検：この線路網の進路で、ランダムな操作と列車の移動を `steps` 手続け、安全不変条件を確かめる。
pub fn self_check(net: &Network, steps: usize, seed: u64) -> ApiResult<SelfCheck> {
    if !(100..=200_000).contains(&steps) {
        return Err(err(412, "自己点検の手数は 100〜200000 です"));
    }
    let b = build(net);
    if b.routes.is_empty() {
        return Err(err(411, "進路がありません（信号を置いてください）"));
    }
    let mut il = interlocking(net, &b);
    let st: FuzzStats =
        fuzz(&mut il, seed, steps).map_err(|e| err(413, format!("連動の不変条件の違反：{e}")))?;
    Ok(SelfCheck {
        routes: b.routes.len(),
        steps: st.steps,
        entries: st.entries,
        completions: st.completions,
        requests_ok: st.requests_ok,
        requests_refused: st.requests_refused,
    })
}

/// 進路の始端信号の種別（入換進路の数を数えるなど）。
pub fn entry_kind(b: &Built, r: usize) -> Option<SignalKind> {
    let id = b.routes.get(r)?.entry;
    b.signals.iter().find(|s| s.0 == id).map(|s| s.1.kind)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::signalling::{generate_into, GenerateInput};
    use crate::template::tests::{line_with_station, templated};

    /// 進路の短い名前：場内は「W→1」（西から1番線へ）、出発は「1E」（1番線から東へ）
    fn labels(net: &Network, b: &Built) -> Vec<Option<String>> {
        let v = crate::signalling::view(net);
        let sig = |id: i64| v.signals.iter().find(|s| s.id == id).unwrap();
        let track = |id: i64| {
            let s = sig(id);
            net.roles
                .get(&rail_track::SegmentId::new(s.segment))
                .map(|r| r.number.trim_end_matches("番線").to_string())
                .unwrap_or_default()
        };
        let east = |id: i64| (sig(id).bearing_deg - 90.0).abs() < 45.0;
        b.routes
            .iter()
            .map(|r| {
                let e = sig(r.entry);
                e.station?;
                Some(match e.kind.as_str() {
                    "home" => format!(
                        "{}→{}",
                        if east(r.entry) { "W" } else { "E" },
                        track(r.exit.unwrap())
                    ),
                    _ => format!("{}{}", track(r.entry), if east(r.entry) { "E" } else { "W" }),
                })
            })
            .collect()
    }

    /// AC-04-4（T-209）：2面3線の進路数と競合表が期待表と一致
    #[test]
    fn three_track_routes_and_conflicts() {
        let (mut n, _) = templated("three_track");
        generate_into(&mut n, &GenerateInput { aspects: None }).unwrap();
        let b = build(&n);
        let lab = labels(&n, &b);
        let station: Vec<(usize, String)> = lab
            .iter()
            .enumerate()
            .filter_map(|(i, l)| l.clone().map(|l| (i, l)))
            .collect();
        let mut names: Vec<&str> = station.iter().map(|x| x.1.as_str()).collect();
        names.sort_unstable();
        // 場内 2 × 3 番線、出発 3 番線 × 2 方向
        assert_eq!(
            names,
            vec!["1E", "1W", "2E", "2W", "3E", "3W", "E→1", "E→2", "E→3", "W→1", "W→2", "W→3"]
        );
        // 同時に設定できる組（手で導いた期待表。残りの 47 組は競合）
        let expected: BTreeSet<(&str, &str)> = [
            // 続けて設定する（到着 → そのまま出発）
            ("W→1", "1E"),
            ("W→2", "2E"),
            ("W→3", "3E"),
            ("E→1", "1W"),
            ("E→2", "2W"),
            ("E→3", "3W"),
            // 片側から到着、反対側の別の番線から出発
            ("W→1", "2E"),
            ("W→3", "2E"),
            ("E→1", "2W"),
            ("E→3", "2W"),
            // 東西の出発どうし
            ("1W", "1E"),
            ("1W", "2E"),
            ("1W", "3E"),
            ("2W", "1E"),
            ("2W", "2E"),
            ("2W", "3E"),
            ("3W", "1E"),
            ("3W", "2E"),
            ("3W", "3E"),
        ]
        .into_iter()
        .collect();
        let key = |a: &str, b: &str| -> (String, String) {
            if a < b {
                (a.to_string(), b.to_string())
            } else {
                (b.to_string(), a.to_string())
            }
        };
        let expected: BTreeSet<(String, String)> = expected.iter().map(|(a, b)| key(a, b)).collect();
        let table = conflict_table(&b.routes);
        let mut got: BTreeSet<(String, String)> = BTreeSet::new();
        for (x, (i, a)) in station.iter().enumerate() {
            for (j, bb) in station.iter().skip(x + 1) {
                let conflict = table[*i].iter().any(|(k, _)| k == j);
                if !conflict {
                    got.insert(key(a, bb));
                }
            }
        }
        assert_eq!(got, expected);
        assert_eq!(station.len() * (station.len() - 1) / 2 - got.len(), 47);
        // 副本線（2・3番線）への場内は分岐器の反位で、制限速度（10番の既定）
        let v = view(&n);
        for (i, l) in &station {
            if l == "W→2" || l == "W→3" || l == "E→2" || l == "E→3" {
                assert!(v.routes[*i].diverging);
                assert!(v.routes[*i].speed_kmh < DEFAULT_LINE_KMH);
            }
            if l == "W→1" {
                assert!(!v.routes[*i].diverging);
                assert_eq!(v.routes[*i].tvds.len(), 5, "{:?}", v.routes[*i].tvds);
            }
        }
    }

    #[test]
    fn try_set_uses_the_interlocking() {
        let (mut n, _) = templated("three_track");
        generate_into(&mut n, &GenerateInput { aspects: None }).unwrap();
        let b = build(&n);
        let lab = labels(&n, &b);
        let idx = |name: &str| lab.iter().position(|l| l.as_deref() == Some(name)).unwrap();
        // 西から1番線へ到着、2番線から東へ出発：両方開通
        let r = try_set(
            &n,
            &TryInput {
                routes: vec![idx("W→1"), idx("2E")],
            },
        )
        .unwrap();
        assert!(r.iter().all(|x| x.ok && x.proceed), "{r:?}");
        // 西から1番線と、西から3番線：後のものは競合で断られる
        let r = try_set(
            &n,
            &TryInput {
                routes: vec![idx("W→1"), idx("W→3")],
            },
        )
        .unwrap();
        assert!(r[0].ok && !r[1].ok);
        assert!(
            r[1].message.contains("競合") && r[1].message.contains("→"),
            "{}",
            r[1].message
        );
        assert_eq!(r[1].state, "待機");
        // 3番線への到着は分岐器を転換してから開通
        let r = try_set(
            &n,
            &TryInput {
                routes: vec![idx("W→3")],
            },
        )
        .unwrap();
        assert!(r[0].proceed && r[0].state == "開通");
        // 同じ進路を2回要求すると、1回目は開通し2回目だけ断られる
        let dup = try_set(
            &n,
            &TryInput {
                routes: vec![idx("W→1"), idx("W→1")],
            },
        )
        .unwrap();
        assert!(dup[0].ok && !dup[1].ok);
        assert_eq!(
            try_set(&n, &TryInput { routes: vec![99_999] }).unwrap_err().code,
            "E-SIG-411"
        );
    }

    /// 連動の自己点検：テンプレートの駅（入換信号のある車両基地・操車場も）で不変条件の違反 0
    #[test]
    fn self_check_on_templates() {
        for id in [
            "three_track",
            "passing_safety",
            "flat_yard_small",
            "depot",
            "terminal",
        ] {
            let (mut n, _) = templated(id);
            generate_into(&mut n, &GenerateInput { aspects: None }).unwrap();
            let b = build(&n);
            assert!(!b.routes.is_empty(), "{id}");
            let r = self_check(&n, 20_000, 7).unwrap_or_else(|e| panic!("{id}: {}", e.message_ja));
            assert_eq!(r.steps, 20_000);
            assert!(r.entries > 50, "{id}: {r:?}");
        }
        // 入換進路（車両基地の留置線から）
        let (mut n, _) = templated("depot");
        generate_into(&mut n, &GenerateInput { aspects: None }).unwrap();
        let b = build(&n);
        assert!(b.routes.iter().any(|r| r.kind == RouteKind::Shunt));
        assert!((0..b.routes.len()).any(|r| entry_kind(&b, r) == Some(SignalKind::Shunt)));
        let (n2, _) = line_with_station(3000.0, 1, 800.0, 2200.0);
        assert_eq!(self_check(&n2, 1000, 1).unwrap_err().code, "E-SIG-411");
        assert_eq!(self_check(&n, 10, 1).unwrap_err().code, "E-SIG-412");
    }

    /// AC（T-211）：単線の駅間で、両側の駅から出る進路は同時に開かない（連動で試す）
    #[test]
    fn single_track_opposing_departures() {
        let mut n = crate::blocks::tests::two_stations();
        let b = build(&n);
        let mid = b
            .sections
            .iter()
            .position(|s| s.ends.iter().all(Option::is_some))
            .unwrap();
        let dep = |fwd: bool| {
            (0..b.routes.len())
                .find(|r| b.route_sections[*r] == Some((mid, fwd, true)))
                .unwrap()
        };
        let (east, west) = (dep(true), dep(false));
        // 競合表では競合しない（軌道回路を共有しない）が、閉塞方式が断る
        assert!(!view(&n).routes[east].conflicts.iter().any(|c| c.route == west));
        let r = try_set(
            &n,
            &TryInput {
                routes: vec![east, west],
            },
        )
        .unwrap();
        assert!(r[0].ok && r[0].proceed);
        assert!(!r[1].ok);
        assert!(
            r[1].message.contains("試験駅〜B駅") && r[1].message.contains("向き"),
            "{}",
            r[1].message
        );
        // 逆の順でも同じ
        let r = try_set(
            &n,
            &TryInput {
                routes: vec![west, east],
            },
        )
        .unwrap();
        assert!(r[0].ok && !r[1].ok);
        // 進路の一覧に区間と方式が出る
        assert_eq!(
            view(&n).routes[east].block.as_deref(),
            Some("試験駅〜B駅（単線自動閉塞）")
        );
        // 票券：通票は区間の始まりの側の駅。反対側からは入れない
        let key = b.sections[mid].key.raw();
        crate::blocks::set(
            &mut n,
            &crate::blocks::SetBlockInput {
                key,
                method: Some("token".into()),
                exchange_s: None,
            },
        )
        .unwrap();
        let r = try_set(&n, &TryInput { routes: vec![west] }).unwrap();
        assert!(!r[0].ok && r[0].message.contains("通票"), "{}", r[0].message);
        assert!(try_set(&n, &TryInput { routes: vec![east] }).unwrap()[0].ok);
        // 方式ごとの自己点検（単線自動・駅間1閉塞・票券・移動閉塞）で違反 0
        for m in ["single_auto", "single_one", "token", "moving"] {
            crate::blocks::set(
                &mut n,
                &crate::blocks::SetBlockInput {
                    key,
                    method: Some(m.into()),
                    exchange_s: None,
                },
            )
            .unwrap();
            let c = self_check(&n, 20_000, 3).unwrap_or_else(|e| panic!("{m}: {}", e.message_ja));
            assert!(c.entries > 50, "{m}: {c:?}");
        }
    }
}
