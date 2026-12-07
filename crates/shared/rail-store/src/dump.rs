//! DB 内容の正規化ハッシュ（Undo 全戻しの検査、決定論の検査に使う）。

use rusqlite::types::ValueRef;
use rusqlite::Connection;
use sha2::{Digest, Sha256};

/// 全ユーザーテーブルの内容の SHA-256（16進）。
///
/// テーブル名順・全列で整列した行を、型タグ付きで連結してハッシュする。
/// `exclude` に挙げたテーブル（保存時刻など揮発する情報）は除く。
pub fn content_hash(conn: &Connection, exclude: &[&str]) -> rusqlite::Result<String> {
    let mut h = Sha256::new();
    let mut tables: Vec<String> = {
        let mut st = conn.prepare(
            "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    tables.retain(|t| !exclude.contains(&t.as_str()));
    for t in tables {
        let quoted = format!("\"{}\"", t.replace('"', "\"\""));
        let ncols: usize = conn
            .prepare(&format!("SELECT * FROM {quoted} LIMIT 0"))?
            .column_count();
        let order: Vec<String> = (1..=ncols).map(|i| i.to_string()).collect();
        let sql = if ncols == 0 {
            format!("SELECT * FROM {quoted}")
        } else {
            format!("SELECT * FROM {quoted} ORDER BY {}", order.join(","))
        };
        h.update(b"T");
        h.update(t.as_bytes());
        h.update([0]);
        let mut st = conn.prepare(&sql)?;
        let mut rows = st.query([])?;
        while let Some(row) = rows.next()? {
            h.update(b"R");
            for i in 0..ncols {
                match row.get_ref(i)? {
                    ValueRef::Null => h.update(b"n"),
                    ValueRef::Integer(v) => {
                        h.update(b"i");
                        h.update(v.to_le_bytes());
                    }
                    ValueRef::Real(v) => {
                        h.update(b"r");
                        h.update(v.to_bits().to_le_bytes());
                    }
                    ValueRef::Text(s) => {
                        h.update(b"t");
                        h.update((s.len() as u64).to_le_bytes());
                        h.update(s);
                    }
                    ValueRef::Blob(b) => {
                        h.update(b"b");
                        h.update((b.len() as u64).to_le_bytes());
                        h.update(b);
                    }
                }
            }
        }
    }
    Ok(hex::encode(h.finalize()))
}
