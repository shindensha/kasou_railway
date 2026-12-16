use rail_core::DomainError;
use serde::Serialize;

/// UI に返すエラー（02章 §4.2）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, thiserror::Error)]
#[error("[{code}] {message_ja}")]
pub struct ApiError {
    pub code: String,
    pub message_ja: String,
    pub detail: Option<String>,
    pub entity_ids: Vec<String>,
}

pub type ApiResult<T> = Result<T, ApiError>;

impl From<DomainError> for ApiError {
    fn from(e: DomainError) -> Self {
        Self {
            code: e.code.to_string(),
            message_ja: e.message_ja,
            detail: e.detail,
            entity_ids: e.entity_ids,
        }
    }
}

impl From<rail_store::StoreError> for ApiError {
    fn from(e: rail_store::StoreError) -> Self {
        e.to_domain().into()
    }
}

impl ApiError {
    pub fn new(code: rail_core::ErrorCode, message_ja: impl Into<String>) -> Self {
        DomainError::new(code, message_ja).into()
    }
    /// 詳細（ログ・開発者向け）を付ける。
    pub fn with_entity_ids(mut self, ids: Vec<String>) -> Self {
        self.entity_ids = ids;
        self
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn internal(detail: impl Into<String>) -> Self {
        DomainError::new(rail_core::error::codes::INTERNAL, "内部エラーが発生しました")
            .with_detail(detail)
            .into()
    }
}
