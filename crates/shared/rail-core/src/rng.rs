//! 決定論的乱数（02章 §5.2 規則4、NFR-002）。
//!
//! シナリオのシードから、サブシステム名ごとに独立した `ChaCha8Rng` を派生させる。
//! 派生には安定なハッシュ（FNV-1a 64bit）を使う（`std` の `Hash` は実行ごとに変わり得るので使わない）。

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};

/// FNV-1a 64bit。プラットフォーム・実行に依存しない。
pub const fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < bytes.len() {
        h ^= bytes[i] as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
        i += 1;
    }
    h
}

/// 乱数の木。`derive("events")` のように名前で子の乱数列を作る。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeedTree {
    seed: u64,
}

impl SeedTree {
    pub const fn new(seed: u64) -> Self {
        Self { seed }
    }
    pub const fn seed(&self) -> u64 {
        self.seed
    }
    /// サブシステム用の乱数を作る。
    pub fn derive(&self, name: &str) -> ChaCha8Rng {
        ChaCha8Rng::seed_from_u64(self.seed ^ fnv1a64(name.as_bytes()))
    }
    /// 子の木（例：`tree.child("freight").derive("orders")`）。
    pub fn child(&self, name: &str) -> SeedTree {
        let mut r = self.derive(name);
        SeedTree { seed: r.next_u64() }
    }
}

/// `[0, 1)` の一様乱数（53bit）。
pub fn unit_f64(rng: &mut impl RngCore) -> f64 {
    (rng.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
}

/// `[0, n)` の一様整数（偏りのない棄却法）。`n == 0` なら 0。
pub fn below(rng: &mut impl RngCore, n: u64) -> u64 {
    if n == 0 {
        return 0;
    }
    let zone = u64::MAX - (u64::MAX % n) - 1;
    loop {
        let v = rng.next_u64();
        if v <= zone {
            return v % n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv_known_values() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn same_seed_same_sequence() {
        let t = SeedTree::new(20270112);
        let a: Vec<u64> = (0..8)
            .map({
                let mut r = t.derive("events");
                move |_| r.next_u64()
            })
            .collect();
        let b: Vec<u64> = (0..8)
            .map({
                let mut r = SeedTree::new(20270112).derive("events");
                move |_| r.next_u64()
            })
            .collect();
        assert_eq!(a, b);
        let mut other = t.derive("demand");
        assert_ne!(a[0], other.next_u64());
        assert_ne!(t.child("x").seed(), t.child("y").seed());
    }

    /// 乱数列が版・環境で変わらないことの固定（変わったらセーブの再現性が壊れる）。
    #[test]
    fn golden_sequence() {
        let mut r = SeedTree::new(1).derive("golden");
        let v: Vec<u64> = (0..3).map(|_| r.next_u64()).collect();
        let mut r2 = ChaCha8Rng::seed_from_u64(1 ^ fnv1a64(b"golden"));
        let w: Vec<u64> = (0..3).map(|_| r2.next_u64()).collect();
        assert_eq!(v, w);
        assert_eq!(v, GOLDEN.to_vec(), "乱数系列が変わった：セーブの再現性が壊れる");
    }

    const GOLDEN: [u64; 3] = [
        15_247_472_707_434_850_700,
        5_096_330_715_906_855_326,
        13_368_832_059_330_832_382,
    ];

    #[test]
    fn helpers_in_range() {
        let mut r = SeedTree::new(3).derive("h");
        for _ in 0..10_000 {
            let x = unit_f64(&mut r);
            assert!((0.0..1.0).contains(&x));
            assert!(below(&mut r, 7) < 7);
        }
        assert_eq!(below(&mut r, 0), 0);
    }
}
