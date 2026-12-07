//! エラーコード体系（02章 §7、NFR-006）。
//!
//! コードは `E-<領域>-<番号>`（例：`E-TRK-004`）。領域は英大文字3〜4字。
//! 利用者向けの文は日本語（`message_ja`）、開発者向けの詳細は `detail`。

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ErrorCode {
    pub area: &'static str,
    pub number: u16,
}

impl ErrorCode {
    pub const fn new(area: &'static str, number: u16) -> Self {
        Self { area, number }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "E-{}-{:03}", self.area, self.number)
    }
}

/// よく使う共通コード。
pub mod codes {
    use super::ErrorCode;
    /// 入力値が範囲外・形式不正
    pub const INVALID_INPUT: ErrorCode = ErrorCode::new("GEN", 1);
    /// 対象が見つからない
    pub const NOT_FOUND: ErrorCode = ErrorCode::new("GEN", 2);
    /// 内部不整合（不具合）
    pub const INTERNAL: ErrorCode = ErrorCode::new("GEN", 900);
    /// Undo/Redo できる操作がない
    pub const NOTHING_TO_UNDO: ErrorCode = ErrorCode::new("EDT", 1);
    pub const NOTHING_TO_REDO: ErrorCode = ErrorCode::new("EDT", 2);
}

/// ドメイン層のエラー。app-service で `ApiError` に変換される。
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("[{code}] {message_ja}")]
pub struct DomainError {
    pub code: ErrorCode,
    pub message_ja: String,
    pub detail: Option<String>,
    /// 関係するエンティティ（UIで強調表示する）
    pub entity_ids: Vec<String>,
}

impl DomainError {
    pub fn new(code: ErrorCode, message_ja: impl Into<String>) -> Self {
        Self {
            code,
            message_ja: message_ja.into(),
            detail: None,
            entity_ids: Vec::new(),
        }
    }
    pub fn with_detail(mut self, d: impl Into<String>) -> Self {
        self.detail = Some(d.into());
        self
    }
    pub fn with_entity(mut self, id: impl fmt::Display) -> Self {
        self.entity_ids.push(id.to_string());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_format() {
        assert_eq!(ErrorCode::new("TRK", 4).to_string(), "E-TRK-004");
        let e = DomainError::new(codes::NOT_FOUND, "駅が見つかりません")
            .with_entity("STN#3")
            .with_detail("id=3");
        assert_eq!(e.to_string(), "[E-GEN-002] 駅が見つかりません");
        assert_eq!(e.entity_ids, vec!["STN#3".to_string()]);
    }
}
