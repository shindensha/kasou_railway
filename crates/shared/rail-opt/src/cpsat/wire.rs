//! protobuf の読み書き。使うのは CP-SAT の3つのメッセージの一部だけなので、生成の道具（protoc）に
//! 頼らずに書く。項目の番号は OR-Tools 9.15 の `cp_model.proto`・`sat_parameters.proto`。

use super::model::CpModel;
use crate::model::SolveLimits;

#[derive(Default)]
struct Enc(Vec<u8>);

impl Enc {
    fn varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.0.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8);
    }
    fn tag(&mut self, field: u32, wire: u64) {
        self.varint(u64::from(field) << 3 | wire);
    }
    /// int32・int64・bool
    fn int(&mut self, field: u32, v: i64) {
        self.tag(field, 0);
        self.varint(v as u64);
    }
    fn double(&mut self, field: u32, v: f64) {
        self.tag(field, 1);
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn bytes(&mut self, field: u32, b: &[u8]) {
        self.tag(field, 2);
        self.varint(b.len() as u64);
        self.0.extend_from_slice(b);
    }
    fn packed(&mut self, field: u32, v: impl IntoIterator<Item = i64>) {
        let mut e = Enc::default();
        for x in v {
            e.varint(x as u64);
        }
        if !e.0.is_empty() {
            self.bytes(field, &e.0);
        }
    }
}

/// `SatParameters`。`fine`：時刻の刻みが 1 ミリ秒のモデル
pub fn encode_params(l: &SolveLimits, fine: bool) -> Vec<u8> {
    let mut e = Enc::default();
    e.int(31, (l.seed % i32::MAX as u64) as i64); // random_seed
    let time_s = l
        .time_limit_s
        .filter(|x| x.is_finite())
        .map_or(super::NO_LIMIT_S, |x| x.clamp(0.0, 86_400.0));
    e.double(36, time_s); // max_time_in_seconds
    if let Some(n) = l.node_limit {
        e.int(37, n.min(i64::MAX as u64) as i64); // max_number_of_conflicts
    }
    // binary_search_num_conflicts：目的関数の値の範囲を二分して探す。既定（少しずつ良くする）だと、
    // 時刻がミリ秒の刻みなので 1 ミリ秒ずつの改善を何万回も続け、10 変数の問題でも終わらないことがある
    e.int(99, 10);
    if fine {
        // 刻みが細かいと、それでも（乱数の種しだいで）終わらない問題がある。短い間隔でやり直す探索
        // （search_branching = PORTFOLIO_WITH_QUICK_RESTART_SEARCH）なら終わる。大きい問題では
        // 既定の探索の方が良い解を出すので、細かいときだけ使う
        e.int(82, 5);
    }
    let gap = if l.mip_rel_gap.is_finite() {
        l.mip_rel_gap.max(0.0)
    } else {
        0.0
    };
    e.double(160, gap); // relative_gap_limit
    e.int(206, l.threads.clamp(1, 64) as i64); // num_workers
    e.0
}

/// `CpModelProto`
pub fn encode_model(m: &CpModel) -> Vec<u8> {
    let mut e = Enc::default();
    for (lb, ub) in &m.vars {
        let mut v = Enc::default();
        v.packed(2, [*lb, *ub]); // IntegerVariableProto.domain
        e.bytes(2, &v.0);
    }
    for r in &m.rows {
        let mut l = Enc::default();
        l.packed(1, r.vars.iter().map(|v| i64::from(*v)));
        l.packed(2, r.coeffs.iter().copied());
        l.packed(3, [r.lb, r.ub]);
        let mut c = Enc::default();
        c.bytes(12, &l.0); // ConstraintProto.linear
        e.bytes(3, &c.0);
    }
    let mut o = Enc::default();
    o.packed(1, m.objective.iter().map(|x| i64::from(x.0)));
    o.double(3, m.scale); // scaling_factor
    o.packed(4, m.objective.iter().map(|x| x.1));
    e.bytes(4, &o.0);
    e.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Unknown,
    Invalid,
    Feasible,
    Infeasible,
    Optimal,
}

#[derive(Debug, PartialEq)]
pub struct Response {
    pub status: Status,
    pub solution: Vec<i64>,
    pub info: String,
}

struct Dec<'a>(&'a [u8]);

enum Value<'a> {
    Int(u64),
    Bytes(&'a [u8]),
    Fixed,
}

impl<'a> Dec<'a> {
    fn varint(&mut self) -> Option<u64> {
        let mut v = 0u64;
        for i in 0..10 {
            let (b, rest) = self.0.split_first()?;
            self.0 = rest;
            if i == 9 && *b > 1 {
                return None;
            }
            v |= u64::from(b & 0x7f) << (7 * i);
            if b & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if n > self.0.len() {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn field(&mut self) -> Option<(u64, Value<'a>)> {
        let t = self.varint()?;
        let id = t >> 3;
        if id == 0 {
            return None;
        }
        let v = match t & 7 {
            0 => Value::Int(self.varint()?),
            1 => self.take(8).map(|_| Value::Fixed)?,
            2 => {
                let n = usize::try_from(self.varint()?).ok()?;
                Value::Bytes(self.take(n)?)
            }
            5 => self.take(4).map(|_| Value::Fixed)?,
            _ => return None,
        };
        Some((id, v))
    }
}

/// `CpSolverResponse`（使わない項目は読み飛ばす）
pub fn decode_response(b: &[u8]) -> Option<Response> {
    let mut d = Dec(b);
    let mut r = Response {
        status: Status::Unknown,
        solution: Vec::new(),
        info: String::new(),
    };
    while !d.0.is_empty() {
        match d.field()? {
            (1, Value::Int(s)) => {
                r.status = match s {
                    0 => Status::Unknown,
                    1 => Status::Invalid,
                    2 => Status::Feasible,
                    3 => Status::Infeasible,
                    4 => Status::Optimal,
                    _ => return None,
                }
            }
            (2, Value::Bytes(p)) => {
                let mut p = Dec(p);
                while !p.0.is_empty() {
                    r.solution.push(p.varint()? as i64);
                }
            }
            (2, Value::Int(v)) => r.solution.push(v as i64),
            (20, Value::Bytes(s)) => r.info = String::from_utf8_lossy(s).into_owned(),
            _ => {}
        }
    }
    Some(r)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn varints_and_response() {
        let mut e = Enc::default();
        e.int(1, 4);
        e.packed(2, [0, 300, -1, i64::MAX, i64::MIN]);
        e.double(3, 1.5);
        e.bytes(20, b"ok");
        e.bytes(28, &[8, 1]);
        let r = decode_response(&e.0).unwrap();
        assert_eq!(r.status, Status::Optimal);
        assert_eq!(r.solution, vec![0, 300, -1, i64::MAX, i64::MIN]);
        assert_eq!(r.info, "ok");
        // 300 は protobuf の仕様書の例（AC 02）
        assert_eq!(&e.0[..6], &[0x08, 0x04, 0x12, 1 + 2 + 10 + 9 + 10, 0x00, 0xac]);
        // 途中で切れた答え・知らない状態・フィールド番号 0・10 バイト溢れはエラー
        assert!(decode_response(&e.0[..e.0.len() - 1]).is_none());
        assert!(decode_response(&[0x08, 9]).is_none());
        assert!(decode_response(&[0x00, 0x00]).is_none());
        let over = [0x08, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x02];
        assert!(decode_response(&over).is_none());
        assert_eq!(decode_response(&[]).unwrap().status, Status::Unknown);
    }
}
