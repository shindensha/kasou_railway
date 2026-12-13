//! 進路の既定優先度（04章 §2.2、STN-005・STN-006、T-204）。小さいほど優先する。
//!
//! 進路（T-209）・番線の自動割当（T-212）が、同じ条件の候補から選ぶときの既定の順。
//! 本線 → 副本線 → 側線 → 車両基地の順で、通過線は優先、待避線・留置線などは後回し。
//!
//! trace: T-204

use crate::model::TrackUse;
use rail_track::TrackClass;

/// 線路の種別と用途から、進路の既定優先度（0〜99、小さいほど優先）。
pub fn default_route_priority(class: TrackClass, uses: &[TrackUse]) -> u8 {
    let base: i32 = match class {
        TrackClass::Main => 10,
        TrackClass::SubMain => 30,
        TrackClass::Siding => 60,
        TrackClass::Depot => 80,
    };
    let adj: i32 = uses
        .iter()
        .map(|u| match u {
            TrackUse::Through => -5,
            TrackUse::ArrivalDeparture | TrackUse::Departure => -2,
            TrackUse::Refuge | TrackUse::Turnback => 5,
            TrackUse::Stabling
            | TrackUse::Classification
            | TrackUse::Loading
            | TrackUse::ContainerPlatform => 10,
            TrackUse::Headshunt | TrackUse::Runaround | TrackUse::Hump | TrackUse::DepotAccess => 15,
        })
        .sum();
    (base + adj).clamp(0, 99) as u8
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn class_changes_default_priority() {
        // T-204 の受け入れ条件：種別により進路の既定優先度が変わる
        let p = |c, u: &[TrackUse]| default_route_priority(c, u);
        assert!(p(TrackClass::Main, &[]) < p(TrackClass::SubMain, &[]));
        assert!(p(TrackClass::SubMain, &[]) < p(TrackClass::Siding, &[]));
        assert!(p(TrackClass::Siding, &[]) < p(TrackClass::Depot, &[]));
        // 通過線は優先、待避線は後回し
        assert!(p(TrackClass::Main, &[TrackUse::Through]) < p(TrackClass::Main, &[]));
        assert!(p(TrackClass::SubMain, &[TrackUse::Refuge]) > p(TrackClass::SubMain, &[]));
        assert_eq!(p(TrackClass::Main, &[TrackUse::Through]), 5);
        assert_eq!(
            p(TrackClass::Depot, &[TrackUse::Headshunt, TrackUse::Stabling]),
            99
        );
    }
}
