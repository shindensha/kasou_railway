//! # app-service-freight
//!
//! UI（Tauri）・CLI から呼ばれるユースケース層（02章 §5.1 のスレッド構成）。
//!
//! - [`writer`]：`svc-writer` スレッド。プロジェクト（SQLite）への書き込みを1本に直列化する
//! - [`calc`]：重い計算を別スレッドで実行し、進捗を通知、中断できる（T-007）
//! - [`api`]：UI に返すエラー `ApiError{code, message_ja, detail, entity_ids}`（NFR-006）
//!
//! - [`align`]：線形の下書きの計算（地図上の線形エディタ用、T-105）
//! - [`network`]：線路網の保存・読み込みと下書きの確定（T-111・T-112・T-116）
//! - [`route`]：自動ルート候補（T-113）
//! - [`profile`]：縦断・制約・構造物・制限速度の下書きの計算（T-106〜T-110）
//! - [`stock`]：車両の形式・個体・編成の保存と編集（T-301・T-307・FT-002）
//! - [`runpath`]：確定した線路網の路線に沿った走行計算（T-304・FT-005）、推進運転と建築限界・軸重の照査（FT-009）
//! - [`runaround`]：機回しの手順と所要時間（FT-009）
//! - [`station`]：駅・番線・ホーム・分岐器の属性と配線図（T-201〜T-204・FT-003）、配線能力と留置線（T-206・T-213）
//! - [`template`]：配線テンプレート（T-205）
//! - [`signalling`]：軌道回路・信号機の自動配置・手動の編集・検査（T-207・T-208）
//! - [`blocks`]：駅間区間と閉塞方式の設定（T-211）
//! - [`industry`]：品目・種類のカタログとプレイヤーの調整の保存（FT-201・FT-202）
//! - [`ports`]：港の取り込み・調整・詳細（FT-212・FT-213）
//! - [`underlay`]：下絵の表示・分割・一括採用の候補（FT-207・FT-208・FT-210）
//! - [`sites`]：拠点（工場・倉庫・消費地）の配置・編集と詳細（FT-206・FT-209・FT-211）
//! - [`interlocking`]：進路・競合表と、連動で試す操作・自己点検（T-209・T-210）
//!
//! trace: T-007, FT-008, T-301, T-304

pub mod adjust;
pub mod align;
pub mod api;
pub mod blocks;
pub mod calc;
pub mod containers;
pub mod diagnosis;
pub mod facility;
pub mod industry;
pub mod interlocking;
pub mod netedit;
pub mod netmodel;
pub mod network;
pub mod ports;
pub mod profile;
pub mod proposal;
pub mod route;
pub mod runaround;
pub mod runpath;
pub mod signalling;
pub mod sites;
pub mod station;
pub mod stock;
pub mod stock_presets;
pub mod template;
pub mod timetable;
pub mod underlay;
pub mod wagons;
pub mod writer;

pub use api::{ApiError, ApiResult};
pub use calc::{CalcPool, JobId, Progress};
pub use writer::{ProjectInfo, Writer};

/// 現在時刻（UNIX ミリ秒）。ドメイン層は時計を持たず、ここで与える。
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
