//! 駅間区間と閉塞方式（04章 §8、T-211）：区間の一覧と、区間ごとの方式の設定。
//!
//! 駅間区間は線路網から毎回求める。方式の設定は区間の目印（区間の線路のうち最も小さい ID）に付けて保存し、
//! 設定のない区間は既定（複線＝自動閉塞、単線＝単線自動閉塞。シンプル設定 SIM-019）。
//!
//! エラー：E-SIG-421（区間がない）、422（その区間では選べない方式）、423（授受時間が範囲外）
//!
//! trace: T-211

use crate::api::ApiResult;
use crate::network::{BlockCfg, Network};
use crate::signalling::{err, station_map, tvd_map};
use rail_interlock::block::DEFAULT_EXCHANGE_S;
use rail_interlock::{find_sections, BlockMethod, BlockSetup, Section};
use rail_track::SegmentId;
use serde::{Deserialize, Serialize};

/// 線路網の駅間区間。
pub fn sections(net: &Network) -> Vec<Section> {
    find_sections(&net.graph, &station_map(net), &tvd_map(net))
}

/// 区間の連動への設定（保存した方式か既定）。
pub fn setup_of(net: &Network, s: &Section) -> BlockSetup {
    BlockSetup::of(s, net.block_cfg.get(&s.key).map(|c| c.method))
}

#[derive(Debug, Clone, Serialize)]
pub struct MethodOption {
    pub code: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SectionView {
    pub index: usize,
    /// 区間の目印（方式の設定に使う）
    pub key: i64,
    /// 「A駅〜B駅」
    pub name: String,
    pub stations: Vec<i64>,
    pub length_m: f64,
    pub double: bool,
    /// 複線の線の向き（「A駅 → B駅」）
    pub direction: Option<String>,
    /// 使う方式（設定か既定）
    pub method: String,
    pub method_label: String,
    /// 方式を設定しているか（していなければ既定）
    pub configured: bool,
    pub default_method: String,
    pub exchange_s: f64,
    /// 占有時間の計算での扱い
    pub headway: String,
    /// この区間で選べる方式
    pub options: Vec<MethodOption>,
    pub segments: Vec<i64>,
}

/// 駅間区間の一覧。
pub fn view(net: &Network) -> Vec<SectionView> {
    let name = |id: Option<i64>| match id.and_then(|i| net.stations.get(&i)) {
        Some(s) => s.name.clone(),
        None => "線路の端".to_string(),
    };
    sections(net)
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let setup = setup_of(net, s);
            let cfg = net.block_cfg.get(&s.key).filter(|c| s.allows(c.method));
            let (a, b) = (name(s.ends[0]), name(s.ends[1]));
            SectionView {
                index: i,
                key: s.key.raw(),
                name: format!("{a}〜{b}"),
                stations: s.ends.iter().flatten().copied().collect(),
                length_m: s.length_m(),
                double: s.double,
                direction: s.fixed_forward.map(|f| {
                    if f {
                        format!("{a} → {b}")
                    } else {
                        format!("{b} → {a}")
                    }
                }),
                method: setup.method.code().into(),
                method_label: setup.method.label_ja().into(),
                configured: cfg.is_some(),
                default_method: s.default_method().code().into(),
                exchange_s: cfg.map(|c| c.exchange_s).unwrap_or(DEFAULT_EXCHANGE_S),
                headway: setup.method.headway_model().label_ja().into(),
                options: BlockMethod::ALL
                    .into_iter()
                    .filter(|m| s.allows(*m))
                    .map(|m| MethodOption {
                        code: m.code().into(),
                        label: m.label_ja().into(),
                    })
                    .collect(),
                segments: s.segments().map(SegmentId::raw).collect(),
            }
        })
        .collect()
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetBlockInput {
    /// 区間の目印
    pub key: i64,
    /// 方式（None なら既定に戻す）
    #[serde(default)]
    pub method: Option<String>,
    /// 票券閉塞の授受時間 [s]（既定 30）
    #[serde(default)]
    pub exchange_s: Option<f64>,
}

/// 区間の閉塞方式を設定する。
pub fn set(net: &mut Network, i: &SetBlockInput) -> ApiResult<(String, ())> {
    let secs = sections(net);
    let s = secs
        .iter()
        .find(|s| s.key.raw() == i.key)
        .ok_or_else(|| err(421, format!("駅間区間 {} がありません", i.key)))?;
    let key = s.key;
    let Some(code) = i.method.as_deref() else {
        net.block_cfg.remove(&key);
        return Ok(("閉塞方式を既定に戻す".into(), ()));
    };
    let method = BlockMethod::from_code(code).ok_or_else(|| err(422, format!("閉塞方式：{code}")))?;
    if !s.allows(method) {
        return Err(err(422, "自動閉塞は複線の駅間だけで選べます"));
    }
    let exchange_s = i.exchange_s.unwrap_or(DEFAULT_EXCHANGE_S);
    if !(0.0..=600.0).contains(&exchange_s) || !exchange_s.is_finite() {
        return Err(err(423, "通票の授受時間は 0〜600 秒です"));
    }
    net.block_cfg.insert(key, BlockCfg { method, exchange_s });
    Ok((format!("閉塞方式の変更（{}）", method.label_ja()), ()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(crate) mod tests {
    use super::*;
    use crate::netmodel::{diff, to_rows};
    use crate::signalling::{generate_into, GenerateInput};
    use crate::station::{save_station, StationInput};
    use crate::template::tests::{line_with_station, ll};
    use crate::template::{apply, ApplyTemplateInput};
    use rail_core::command::History;
    use rail_store::edit::RowEdit;
    use rail_store::Store;

    /// 10 km の単線に行違いの駅 A・B、信号を自動で置く
    pub(crate) fn two_stations() -> Network {
        let (mut n, a) = line_with_station(10000.0, 1, 800.0, 2200.0);
        apply(
            &mut n,
            &ApplyTemplateInput {
                station: a,
                template: "passing".into(),
            },
        )
        .unwrap();
        let (_, b) = save_station(
            &mut n,
            &StationInput {
                id: None,
                name: "B駅".into(),
                kind: "freight".into(),
                area: vec![
                    ll(7800.0, -40.0),
                    ll(9200.0, -40.0),
                    ll(9200.0, 40.0),
                    ll(7800.0, 40.0),
                ],
            },
        )
        .unwrap();
        apply(
            &mut n,
            &ApplyTemplateInput {
                station: b,
                template: "passing".into(),
            },
        )
        .unwrap();
        generate_into(&mut n, &GenerateInput { aspects: None }).unwrap();
        n
    }

    #[test]
    fn sections_and_settings() {
        let mut n = two_stations();
        let v = view(&n);
        // 駅の外の西・駅間・東の3区間。単線なので既定は単線自動閉塞
        assert_eq!(v.len(), 3);
        let mid = v.iter().find(|s| s.stations.len() == 2).unwrap().clone();
        assert_eq!(mid.name, "試験駅〜B駅");
        assert!(!mid.double && mid.direction.is_none());
        assert_eq!(mid.method, "single_auto");
        assert!(!mid.configured);
        assert!(!mid.options.iter().any(|o| o.code == "auto"));
        // 票券にする（授受時間 45 秒）→ 既定に戻す
        set(
            &mut n,
            &SetBlockInput {
                key: mid.key,
                method: Some("token".into()),
                exchange_s: Some(45.0),
            },
        )
        .unwrap();
        let m2 = view(&n).into_iter().find(|s| s.key == mid.key).unwrap();
        assert_eq!(
            (m2.method.as_str(), m2.configured, m2.exchange_s),
            ("token", true, 45.0)
        );
        assert_eq!(m2.headway, "駅間全体で1列車＋通票の授受時間");
        // 誤り：自動閉塞は単線では選べない、授受時間の範囲、区間がない
        let bad = |m: &str, ex: Option<f64>, key: i64| {
            set(
                &mut n.clone(),
                &SetBlockInput {
                    key,
                    method: Some(m.into()),
                    exchange_s: ex,
                },
            )
            .unwrap_err()
            .code
        };
        assert_eq!(bad("auto", None, mid.key), "E-SIG-422");
        assert_eq!(bad("token", Some(-1.0), mid.key), "E-SIG-423");
        assert_eq!(bad("token", None, 99_999), "E-SIG-421");
        // 保存して読み直しても同じ。線路を分けても目印は変わらない
        let dir = tempfile::tempdir().unwrap();
        let mut s: Store = crate::netmodel::tests::store(&dir);
        let mut h: History<Store> = History::default();
        h.execute(
            &mut s,
            Box::new(RowEdit::new(
                "全部",
                diff(&to_rows(&Network::default()), &to_rows(&n)),
            )),
        )
        .unwrap();
        let back = crate::network::load(s.conn()).unwrap();
        assert_eq!(back.block_cfg, n.block_cfg);
        let key = SegmentId::new(mid.key);
        let len = n.graph.segment(key).unwrap().length_m;
        crate::netedit::split_with_geometry(&mut n, key, len / 2.0).unwrap();
        assert!(view(&n).iter().any(|x| x.key == mid.key && x.method == "token"));
        // 基準の線路を削除したら閉塞設定も同時に消える
        let mut del = n.clone();
        crate::netedit::delete(&mut del, key).unwrap();
        assert!(!del.block_cfg.contains_key(&key));
        set(
            &mut n,
            &SetBlockInput {
                key: mid.key,
                method: None,
                exchange_s: None,
            },
        )
        .unwrap();
        assert!(n.block_cfg.is_empty());
    }
}
