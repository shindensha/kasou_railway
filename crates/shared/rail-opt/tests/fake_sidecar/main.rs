//! サイドカーの代わり（tests/cpsat.rs）：引数で決めた壊れ方をする。
//! trace: T-506
use std::io::{Read, Write};

fn frame(i: &mut impl Read) -> Option<Vec<u8>> {
    let mut n = [0u8; 4];
    i.read_exact(&mut n).ok()?;
    let mut b = vec![0u8; u32::from_le_bytes(n) as usize];
    i.read_exact(&mut b).ok()?;
    Some(b)
}

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    let mut out = std::io::stdout();
    let mut input = std::io::stdin();
    let hang = || loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
    };
    match mode.as_str() {
        "silent" => hang(),
        "exit" => return,
        "old" => {
            let _ = out.write_all(b"KCPS\x63\0\0\0");
        }
        _ => {
            let _ = out.write_all(b"KCPS\x01\0\0\0");
        }
    }
    let _ = out.flush();
    while let (Some(_), Some(_)) = (frame(&mut input), frame(&mut input)) {
        match mode.as_str() {
            "hang" => hang(),
            "crash" => std::process::exit(3),
            "garbage" => {
                let _ = out.write_all(b"\x03\0\0\0\xff\xff\xff");
            }
            // 解なし（status = INFEASIBLE）と答える
            _ => {
                let _ = out.write_all(b"\x02\0\0\0\x08\x03");
            }
        }
        let _ = out.flush();
    }
}
