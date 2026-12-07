use crate::error::StoreError;

/// スキーマの1版。
#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub version: u32,
    pub name: &'static str,
    pub sql: &'static str,
}

/// スキーマの部品（`shared`、`freight` など）。
#[derive(Debug, Clone, Copy)]
pub struct Component {
    pub name: &'static str,
    /// 版の昇順。v1 から連番。
    pub migrations: &'static [Migration],
}

impl Component {
    pub fn current_version(&self) -> u32 {
        self.migrations.last().map(|m| m.version).unwrap_or(0)
    }
    pub(crate) fn validate(&self) -> Result<(), StoreError> {
        for (i, m) in self.migrations.iter().enumerate() {
            if m.version != i as u32 + 1 {
                return Err(StoreError::Internal(format!(
                    "部品 {} の移行の版が連番ではありません（{} 番目が v{}）",
                    self.name,
                    i + 1,
                    m.version
                )));
            }
        }
        Ok(())
    }
}

/// 製品のファイル形式。
#[derive(Debug, Clone)]
pub struct Profile {
    /// `freight` / `passenger`
    pub product: &'static str,
    /// 4文字のタグ（例 `KRF1`）。`PRAGMA application_id` に入る。
    pub app_tag: &'static str,
    /// 拡張子（ドットなし）
    pub extension: &'static str,
    /// 作成するアプリの版
    pub app_version: &'static str,
    /// 先頭は必ず共通スキーマ `shared`。
    pub components: Vec<Component>,
}

impl Profile {
    pub fn application_id(&self) -> i32 {
        app_id_from_tag(self.app_tag)
    }
    pub(crate) fn validate(&self) -> Result<(), StoreError> {
        if self.components.first().map(|c| c.name) != Some("shared") {
            return Err(StoreError::Internal(
                "先頭の部品は shared でなければなりません".into(),
            ));
        }
        for c in &self.components {
            c.validate()?;
        }
        Ok(())
    }
}

/// `"KRF1"` → `0x4B524631`。
pub fn app_id_from_tag(tag: &str) -> i32 {
    let b = tag.as_bytes();
    let mut v: u32 = 0;
    for i in 0..4 {
        v = (v << 8) | u32::from(*b.get(i).unwrap_or(&b' '));
    }
    v as i32
}

/// `0x4B524631` → `"KRF1"`（表示できない場合は16進）。
pub fn app_id_to_tag(id: i32) -> String {
    let b = (id as u32).to_be_bytes();
    if b.iter().all(|c| c.is_ascii_graphic()) {
        b.iter().map(|&c| c as char).collect()
    } else {
        format!("0x{:08X}", id as u32)
    }
}

/// 既知の application_id の説明（誤ったファイルを開いたときの案内用）。
pub fn known_file_kind(id: i32) -> Option<&'static str> {
    match app_id_to_tag(id).as_str() {
        "KRW1" => Some("創造鉄路のプロジェクト"),
        "KRF1" => Some("創造貨物鉄路のプロジェクト"),
        "KRFU" => Some("創造貨物鉄路の下絵データ"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags() {
        assert_eq!(app_id_from_tag("KRW1"), 0x4B52_5731);
        assert_eq!(app_id_from_tag("KRF1"), 0x4B52_4631);
        assert_eq!(app_id_to_tag(0x4B52_4631), "KRF1");
        assert_eq!(app_id_to_tag(0), "0x00000000");
        assert_eq!(
            known_file_kind(app_id_from_tag("KRW1")),
            Some("創造鉄路のプロジェクト")
        );
        assert_eq!(known_file_kind(0), None);
    }
}
