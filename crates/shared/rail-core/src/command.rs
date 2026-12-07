//! コマンドパターンと Undo/Redo（T-011、SIM-007）。
//!
//! 編集・指令はすべてコマンドとして実行する（02章 §4.1）。コマンドは適用時に **逆操作** を返し、
//! [`History`] がそれを積む。Undo は逆操作の適用、Redo は逆操作の逆操作の適用である。
//!
//! 規約：`apply` がエラーを返すとき、世界（`W`）を変更してはならない（原子性）。
//! 複数の変更をまとめる場合は [`Batch`] を使う。途中で失敗したら適用済み分を巻き戻す。

use crate::error::{codes, DomainError};
use std::collections::VecDeque;

pub type BoxedCommand<W> = Box<dyn Command<W>>;

pub trait Command<W>: Send {
    /// 種類（ログ・リプレイ用の識別子。例 `"track.add_segment"`）。
    fn kind(&self) -> &'static str;
    /// 利用者向けの名前（「線路の追加」など）。Undo メニューに出す。
    fn label_ja(&self) -> String;
    /// 適用し、逆操作を返す。
    fn apply(&self, world: &mut W) -> Result<BoxedCommand<W>, DomainError>;
    /// 履歴保存用の表現。
    fn serialize(&self) -> serde_json::Value;
}

/// 複数コマンドを1操作として扱う（ドラッグ中の連続変更など）。
pub struct Batch<W> {
    label: String,
    items: Vec<BoxedCommand<W>>,
}

impl<W> Batch<W> {
    pub fn new(label: impl Into<String>, items: Vec<BoxedCommand<W>>) -> Self {
        Self {
            label: label.into(),
            items,
        }
    }
}

impl<W: 'static> Command<W> for Batch<W> {
    fn kind(&self) -> &'static str {
        "batch"
    }
    fn label_ja(&self) -> String {
        self.label.clone()
    }
    fn apply(&self, world: &mut W) -> Result<BoxedCommand<W>, DomainError> {
        let mut inverses: Vec<BoxedCommand<W>> = Vec::with_capacity(self.items.len());
        for c in &self.items {
            match c.apply(world) {
                Ok(inv) => inverses.push(inv),
                Err(e) => {
                    // 適用済みの分を逆順に戻す。戻しの失敗は不整合（不具合）として報告する。
                    while let Some(inv) = inverses.pop() {
                        if let Err(e2) = inv.apply(world) {
                            return Err(DomainError::new(
                                codes::INTERNAL,
                                "一括操作の巻き戻しに失敗しました",
                            )
                            .with_detail(format!("元のエラー: {e}; 巻き戻しのエラー: {e2}")));
                        }
                    }
                    return Err(e);
                }
            }
        }
        inverses.reverse();
        Ok(Box::new(Batch {
            label: self.label.clone(),
            items: inverses,
        }))
    }
    fn serialize(&self) -> serde_json::Value {
        serde_json::json!({
            "kind": "batch",
            "label": self.label,
            "items": self.items.iter().map(|c| c.serialize()).collect::<Vec<_>>(),
        })
    }
}

struct Entry<W> {
    label: String,
    op: BoxedCommand<W>,
}

/// Undo/Redo の履歴。
pub struct History<W> {
    undo: VecDeque<Entry<W>>,
    redo: Vec<Entry<W>>,
    limit: usize,
}

impl<W> Default for History<W> {
    fn default() -> Self {
        Self::with_limit(1000)
    }
}

impl<W> History<W> {
    /// `limit`：保持する Undo の最大数（古いものから捨てる）。
    pub fn with_limit(limit: usize) -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            limit: limit.max(1),
        }
    }

    /// コマンドを実行して履歴に積む。Redo 履歴は消える。
    pub fn execute(&mut self, world: &mut W, cmd: BoxedCommand<W>) -> Result<(), DomainError> {
        let label = cmd.label_ja();
        let inv = cmd.apply(world)?;
        self.undo.push_back(Entry { label, op: inv });
        while self.undo.len() > self.limit {
            self.undo.pop_front();
        }
        self.redo.clear();
        Ok(())
    }

    pub fn undo(&mut self, world: &mut W) -> Result<String, DomainError> {
        let Some(e) = self.undo.pop_back() else {
            return Err(DomainError::new(
                codes::NOTHING_TO_UNDO,
                "元に戻せる操作がありません",
            ));
        };
        match e.op.apply(world) {
            Ok(redo_op) => {
                let label = e.label.clone();
                self.redo.push(Entry {
                    label: e.label,
                    op: redo_op,
                });
                Ok(label)
            }
            Err(err) => {
                self.undo.push_back(e);
                Err(err)
            }
        }
    }

    pub fn redo(&mut self, world: &mut W) -> Result<String, DomainError> {
        let Some(e) = self.redo.pop() else {
            return Err(DomainError::new(
                codes::NOTHING_TO_REDO,
                "やり直せる操作がありません",
            ));
        };
        match e.op.apply(world) {
            Ok(inv) => {
                let label = e.label.clone();
                self.undo.push_back(Entry {
                    label: e.label,
                    op: inv,
                });
                Ok(label)
            }
            Err(err) => {
                self.redo.push(e);
                Err(err)
            }
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.back().map(|e| e.label.as_str())
    }
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|e| e.label.as_str())
    }
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;
    use std::collections::BTreeMap;

    type World = BTreeMap<String, i64>;

    /// キーに値を設定（None で削除）。
    struct Set {
        key: String,
        value: Option<i64>,
    }

    impl Command<World> for Set {
        fn kind(&self) -> &'static str {
            "test.set"
        }
        fn label_ja(&self) -> String {
            format!("{} を設定", self.key)
        }
        fn apply(&self, w: &mut World) -> Result<BoxedCommand<World>, DomainError> {
            if self.key == "bad" {
                return Err(DomainError::new(ErrorCode::new("TST", 1), "不正"));
            }
            let old = match self.value {
                Some(v) => w.insert(self.key.clone(), v),
                None => w.remove(&self.key),
            };
            Ok(Box::new(Set {
                key: self.key.clone(),
                value: old,
            }))
        }
        fn serialize(&self) -> serde_json::Value {
            serde_json::json!({"key": self.key, "value": self.value})
        }
    }

    fn set(k: &str, v: Option<i64>) -> BoxedCommand<World> {
        Box::new(Set {
            key: k.into(),
            value: v,
        })
    }

    #[test]
    fn undo_redo_roundtrip() {
        let mut w = World::new();
        let mut h = History::default();
        h.execute(&mut w, set("a", Some(1))).ok();
        h.execute(&mut w, set("a", Some(2))).ok();
        h.execute(&mut w, set("b", Some(5))).ok();
        assert_eq!(w.get("a"), Some(&2));
        assert_eq!(h.undo_label(), Some("b を設定"));
        h.undo(&mut w).ok();
        h.undo(&mut w).ok();
        assert_eq!(w.get("a"), Some(&1));
        assert!(!w.contains_key("b"));
        h.redo(&mut w).ok();
        assert_eq!(w.get("a"), Some(&2));
        h.undo(&mut w).ok();
        h.undo(&mut w).ok();
        assert!(w.is_empty());
        assert!(h.undo(&mut w).is_err());
        // 新しい操作で Redo は消える
        h.execute(&mut w, set("c", Some(9))).ok();
        assert!(!h.can_redo());
    }

    #[test]
    fn batch_rolls_back_on_error() {
        let mut w = World::new();
        w.insert("x".into(), 1);
        let mut h = History::default();
        let b = Batch::new(
            "まとめて",
            vec![set("x", Some(2)), set("y", Some(3)), set("bad", Some(0))],
        );
        assert!(h.execute(&mut w, Box::new(b)).is_err());
        assert_eq!(w.get("x"), Some(&1));
        assert!(!w.contains_key("y"));
        assert!(!h.can_undo());

        let ok = Batch::new(
            "まとめて",
            vec![set("x", Some(2)), set("y", Some(3)), set("x", Some(4))],
        );
        h.execute(&mut w, Box::new(ok)).ok();
        assert_eq!((w.get("x"), w.get("y")), (Some(&4), Some(&3)));
        h.undo(&mut w).ok();
        assert_eq!(w.get("x"), Some(&1));
        assert!(!w.contains_key("y"));
        h.redo(&mut w).ok();
        assert_eq!((w.get("x"), w.get("y")), (Some(&4), Some(&3)));
    }

    #[test]
    fn limit_drops_oldest() {
        let mut w = World::new();
        let mut h = History::with_limit(2);
        for i in 0..5 {
            h.execute(&mut w, set("k", Some(i))).ok();
        }
        assert_eq!(h.undo_len(), 2);
        h.undo(&mut w).ok();
        h.undo(&mut w).ok();
        assert_eq!(w.get("k"), Some(&2));
    }
}
