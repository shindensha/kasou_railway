//! # rail-net
//!
//! 外部通信の許可リスト（02章 §8.1 の1層目）。本アプリが接続してよいのは
//! **国土地理院のタイル配信（`https://cyberjapandata.gsi.go.jp/xyz/…`）だけ** である。
//!
//! すべての HTTP 取得は、接続前と **リダイレクトのたび** に [`NetPolicy::check`] を通す。
//! 地図タイルはキャッシュしない（創造鉄路 OI-02）。取得は [`client::NetClient`]。
//!
//! trace: T-009, T-101

pub mod client;

pub use client::{FetchError, Fetched, NetClient};
use rail_core::{DomainError, ErrorCode};
use url::Url;

/// 許可する接続先の1件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowRule {
    pub host: &'static str,
    pub path_prefix: &'static str,
}

/// 通信の許可方針。
#[derive(Debug, Clone)]
pub struct NetPolicy {
    rules: Vec<AllowRule>,
}

/// 拒否の理由。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Blocked {
    #[error("URL として解釈できません")]
    Malformed,
    #[error("https 以外の通信は許可されていません（{0}）")]
    Scheme(String),
    #[error("URL に利用者情報（user:pass@）を含めることはできません")]
    UserInfo,
    #[error("既定以外のポートは許可されていません（{0}）")]
    Port(u16),
    #[error("許可されていない接続先です（{0}）")]
    Host(String),
    #[error("許可されていないパスです（{0}）")]
    Path(String),
}

impl Blocked {
    pub fn to_domain(&self, url: &str) -> DomainError {
        DomainError::new(ErrorCode::new("NET", 1), "許可されていない通信を遮断しました")
            .with_detail(format!("{self}: {url}"))
    }
}

impl Default for NetPolicy {
    fn default() -> Self {
        Self::gsi_only()
    }
}

impl NetPolicy {
    /// 国土地理院タイルのみ（本アプリの既定、変更不可）。
    pub fn gsi_only() -> Self {
        Self {
            rules: vec![AllowRule {
                host: "cyberjapandata.gsi.go.jp",
                path_prefix: "/xyz/",
            }],
        }
    }

    /// 接続してよいかを判定する。許可なら正規化した URL を返す。
    pub fn check(&self, raw: &str) -> Result<Url, Blocked> {
        let u = Url::parse(raw).map_err(|_| Blocked::Malformed)?;
        if u.scheme() != "https" {
            return Err(Blocked::Scheme(u.scheme().to_string()));
        }
        if !u.username().is_empty() || u.password().is_some() {
            return Err(Blocked::UserInfo);
        }
        if let Some(p) = u.port() {
            return Err(Blocked::Port(p));
        }
        let host = match u.host() {
            Some(url::Host::Domain(d)) => d.to_ascii_lowercase(),
            Some(h) => return Err(Blocked::Host(h.to_string())),
            None => return Err(Blocked::Host(String::new())),
        };
        // 末尾のドット（FQDN 表記）も別ホストとして扱わない
        let host = host.strip_suffix('.').unwrap_or(&host).to_string();
        let Some(rule) = self.rules.iter().find(|r| r.host == host) else {
            return Err(Blocked::Host(host));
        };
        // url クレートが `..` やパーセントエンコードを正規化した後のパスで判定する
        let path = u.path();
        if !path.starts_with(rule.path_prefix) || path.contains("%2e") || path.contains("%2E") {
            return Err(Blocked::Path(path.to_string()));
        }
        Ok(u)
    }

    /// リダイレクト先の判定（許可先の中だけ追従する）。
    pub fn check_redirect(&self, from: &Url, location: &str) -> Result<Url, Blocked> {
        let next = from.join(location).map_err(|_| Blocked::Malformed)?;
        self.check(next.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = "https://cyberjapandata.gsi.go.jp/xyz/dem_png/14/14552/6451.png";

    #[test]
    fn allows_gsi_tiles() {
        let p = NetPolicy::default();
        assert!(p.check(OK).is_ok());
        assert!(p
            .check("https://CyberJapanData.GSI.go.jp/xyz/std/5/28/12.png")
            .is_ok());
        assert!(p
            .check("https://cyberjapandata.gsi.go.jp./xyz/std/5/28/12.png")
            .is_ok());
    }

    #[test]
    fn blocks_everything_else() {
        let p = NetPolicy::default();
        let cases = [
            ("http://cyberjapandata.gsi.go.jp/xyz/std/5/28/12.png", "scheme"),
            ("https://example.com/xyz/a.png", "host"),
            ("https://cyberjapandata.gsi.go.jp.evil.com/xyz/a.png", "host"),
            (
                "https://evil.com/?u=https://cyberjapandata.gsi.go.jp/xyz/",
                "host",
            ),
            ("https://cyberjapandata.gsi.go.jp@evil.com/xyz/a.png", "userinfo"),
            ("https://user:pw@cyberjapandata.gsi.go.jp/xyz/a.png", "userinfo"),
            ("https://cyberjapandata.gsi.go.jp:8443/xyz/a.png", "port"),
            ("https://cyberjapandata.gsi.go.jp/other/a.png", "path"),
            ("https://cyberjapandata.gsi.go.jp/xyz/../secret", "path"),
            ("https://cyberjapandata.gsi.go.jp/xyz/%2e%2e/secret", "path"),
            ("https://203.0.113.5/xyz/a.png", "host"),
            ("https://[::1]/xyz/a.png", "host"),
            ("file:///C:/Windows/win.ini", "scheme"),
            ("ftp://cyberjapandata.gsi.go.jp/xyz/", "scheme"),
            ("not a url", "malformed"),
            ("https://cyberjapandata.gsi.go.jp../xyz/a.png", "host"),
        ];
        for (u, why) in cases {
            let r = p.check(u);
            assert!(r.is_err(), "{u} は拒否されるべき（{why}）");
        }
        let e = p
            .check("https://example.com/")
            .err()
            .map(|b| b.to_domain("https://example.com/"));
        assert_eq!(e.map(|e| e.code.to_string()), Some("E-NET-001".into()));
    }

    #[test]
    fn redirects_stay_inside() {
        let p = NetPolicy::default();
        let from = p.check(OK).ok();
        let Some(from) = from else {
            panic!("許可されるはず")
        };
        assert!(p.check_redirect(&from, "/xyz/dem_png/14/14552/6452.png").is_ok());
        assert!(p.check_redirect(&from, "https://example.com/x").is_err());
        assert!(p.check_redirect(&from, "//evil.com/xyz/a.png").is_err());
        assert!(p.check_redirect(&from, "/robots.txt").is_err());
    }
}
