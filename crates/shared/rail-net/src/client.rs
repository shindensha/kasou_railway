//! 許可先だけに接続する HTTP 取得（02章 §8.1 の1層目、03章 §2.5 の負荷配慮）。
//!
//! - 接続前とリダイレクトのたびに [`NetPolicy::check`] を通す（自動リダイレクトは使わない）
//! - 同時接続数の上限（既定4）と、毎秒の要求数の上限（既定20）
//! - `User-Agent: kasou_railway/<版>`、失敗時は指数バックオフで再試行
//! - 応答の大きさの上限（既定 4MB）
//! - **保存はしない**（地図タイルはキャッシュしない：創造鉄路 OI-02）
//!
//! trace: T-101, T-103

use crate::{Blocked, NetPolicy};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use url::Url;

/// 取得の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    /// 200 OK
    Ok {
        body: Vec<u8>,
        content_type: Option<String>,
    },
    /// 404（タイルが存在しない範囲。海上などで普通に起きる）
    NotFound,
}

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("通信を遮断しました：{0}")]
    Blocked(#[from] Blocked),
    #[error("リダイレクトが多すぎます")]
    TooManyRedirects,
    #[error("サーバーの応答が異常です（HTTP {0}）")]
    Status(u16),
    #[error("応答が大きすぎます")]
    TooLarge,
    #[error("通信に失敗しました：{0}")]
    Transport(String),
}

impl FetchError {
    pub fn to_domain(&self) -> rail_core::DomainError {
        let (n, msg) = match self {
            FetchError::Blocked(_) => (1, "許可されていない通信を遮断しました"),
            FetchError::TooManyRedirects | FetchError::Status(_) | FetchError::TooLarge => {
                (2, "地図データの取得に失敗しました（サーバーの応答が異常です）")
            }
            FetchError::Transport(_) => (
                3,
                "地図データを取得できません。インターネット接続を確認してください",
            ),
        };
        rail_core::DomainError::new(rail_core::ErrorCode::new("NET", n), msg).with_detail(self.to_string())
    }
}

/// 低レベルの HTTP 応答（テストで差し替えるための形）。
#[derive(Debug, Clone)]
pub struct RawResponse {
    pub status: u16,
    pub location: Option<String>,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// 実際の通信手段。本番は [`UreqTransport`]、テストでは偽物を使う。
pub trait Transport: Send + Sync {
    /// リダイレクトを追わずに1回だけ GET する。
    fn get(&self, url: &Url, max_bytes: u64) -> Result<RawResponse, String>;
}

/// ureq による実装（TLS は rustls）。
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl UreqTransport {
    pub fn new(user_agent: &str, timeout: Duration) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .user_agent(user_agent)
            .build()
            .into();
        Self { agent }
    }
}

impl Transport for UreqTransport {
    fn get(&self, url: &Url, max_bytes: u64) -> Result<RawResponse, String> {
        let mut resp = self.agent.get(url.as_str()).call().map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let header = |name: &str| {
            resp.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let location = header("location");
        let content_type = header("content-type");
        let body = if status == 200 {
            resp.body_mut()
                .with_config()
                .limit(max_bytes.saturating_add(1))
                .read_to_vec()
                .map_err(|e| e.to_string())?
        } else {
            Vec::new()
        };
        Ok(RawResponse {
            status,
            location,
            content_type,
            body,
        })
    }
}

/// 取得の設定。
#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub max_concurrent: usize,
    pub max_per_second: u32,
    pub retries: u32,
    pub backoff_base: Duration,
    pub max_redirects: u32,
    pub max_bytes: u64,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            max_concurrent: 4,
            max_per_second: 20,
            retries: 3,
            backoff_base: Duration::from_millis(500),
            max_redirects: 3,
            max_bytes: 4 * 1024 * 1024,
        }
    }
}

/// 同時接続数の上限（簡易セマフォ）。
struct Slots {
    free: Mutex<usize>,
    cv: Condvar,
}

/// 毎秒の要求数の上限（直近1秒の要求時刻を数える）。
struct Rate {
    recent: Mutex<std::collections::VecDeque<Instant>>,
    per_second: u32,
}

impl Rate {
    fn wait_turn(&self) {
        loop {
            let wait = {
                let mut q = match self.recent.lock() {
                    Ok(q) => q,
                    Err(p) => p.into_inner(),
                };
                let now = Instant::now();
                while q
                    .front()
                    .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(1))
                {
                    q.pop_front();
                }
                if (q.len() as u32) < self.per_second.max(1) {
                    q.push_back(now);
                    None
                } else {
                    q.front()
                        .map(|t| Duration::from_secs(1).saturating_sub(now.duration_since(*t)))
                }
            };
            match wait {
                None => return,
                Some(d) => std::thread::sleep(d.max(Duration::from_millis(1))),
            }
        }
    }
}

/// 許可先だけに接続する HTTP クライアント。
pub struct NetClient {
    policy: NetPolicy,
    transport: Box<dyn Transport>,
    cfg: ClientConfig,
    slots: Slots,
    rate: Rate,
}

impl NetClient {
    /// 本番用（国土地理院のみ、ureq）。
    pub fn gsi(app_version: &str) -> Self {
        let ua = format!("kasou_railway/{app_version}");
        Self::with_transport(
            NetPolicy::gsi_only(),
            Box::new(UreqTransport::new(&ua, Duration::from_secs(15))),
            ClientConfig::default(),
        )
    }

    pub fn with_transport(policy: NetPolicy, transport: Box<dyn Transport>, cfg: ClientConfig) -> Self {
        let slots = Slots {
            free: Mutex::new(cfg.max_concurrent.max(1)),
            cv: Condvar::new(),
        };
        let rate = Rate {
            recent: Mutex::new(Default::default()),
            per_second: cfg.max_per_second,
        };
        Self {
            policy,
            transport,
            cfg,
            slots,
            rate,
        }
    }

    pub fn policy(&self) -> &NetPolicy {
        &self.policy
    }

    /// GET する。404 は [`Fetched::NotFound`]。5xx・429・通信失敗は指数バックオフで再試行する。
    pub fn get(&self, raw_url: &str) -> Result<Fetched, FetchError> {
        let mut url = self.policy.check(raw_url)?;
        let _slot = self.acquire();
        let mut redirects = 0;
        let mut attempt = 0;
        loop {
            self.rate.wait_turn();
            match self.transport.get(&url, self.cfg.max_bytes) {
                Ok(r) => match r.status {
                    200 => {
                        if r.body.len() as u64 > self.cfg.max_bytes {
                            return Err(FetchError::TooLarge);
                        }
                        return Ok(Fetched::Ok {
                            body: r.body,
                            content_type: r.content_type,
                        });
                    }
                    404 => return Ok(Fetched::NotFound),
                    301 | 302 | 303 | 307 | 308 => {
                        redirects += 1;
                        if redirects > self.cfg.max_redirects {
                            return Err(FetchError::TooManyRedirects);
                        }
                        let loc = r.location.ok_or(FetchError::Status(r.status))?;
                        url = self.policy.check_redirect(&url, &loc)?;
                        continue;
                    }
                    429 | 500..=599 if attempt < self.cfg.retries => {}
                    s => return Err(FetchError::Status(s)),
                },
                Err(e) if attempt < self.cfg.retries => {
                    tracing::debug!(url = %url, error = %e, attempt, "取得に失敗、再試行します");
                }
                Err(e) => return Err(FetchError::Transport(e)),
            }
            attempt += 1;
            std::thread::sleep(self.cfg.backoff_base * 2u32.pow(attempt - 1));
        }
    }

    fn acquire(&self) -> SlotGuard<'_> {
        let mut free = match self.slots.free.lock() {
            Ok(f) => f,
            Err(p) => p.into_inner(),
        };
        while *free == 0 {
            free = match self.slots.cv.wait(free) {
                Ok(f) => f,
                Err(p) => p.into_inner(),
            };
        }
        *free -= 1;
        SlotGuard { slots: &self.slots }
    }
}

struct SlotGuard<'a> {
    slots: &'a Slots,
}

impl Drop for SlotGuard<'_> {
    fn drop(&mut self) {
        let mut free = match self.slots.free.lock() {
            Ok(f) => f,
            Err(p) => p.into_inner(),
        };
        *free += 1;
        self.slots.cv.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// URL ごとに決まった応答を返す偽の通信手段。呼ばれた URL を記録する。
    #[derive(Default, Clone)]
    struct Fake {
        routes: Arc<Mutex<BTreeMap<String, Vec<RawResponse>>>>,
        calls: Arc<Mutex<Vec<String>>>,
        in_flight: Arc<AtomicUsize>,
        max_in_flight: Arc<AtomicUsize>,
    }

    impl Fake {
        fn on(&self, url: &str, responses: Vec<RawResponse>) {
            self.routes
                .lock()
                .map(|mut r| r.insert(url.to_string(), responses))
                .ok();
        }
        fn calls(&self) -> Vec<String> {
            self.calls.lock().map(|c| c.clone()).unwrap_or_default()
        }
    }

    impl Transport for Fake {
        fn get(&self, url: &Url, _max: u64) -> Result<RawResponse, String> {
            let n = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(n, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(5));
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            self.calls.lock().map(|mut c| c.push(url.to_string())).ok();
            let mut routes = self.routes.lock().map_err(|e| e.to_string())?;
            match routes.get_mut(url.as_str()) {
                Some(v) if v.len() > 1 => Ok(v.remove(0)),
                Some(v) => v.first().cloned().ok_or_else(|| "no response".to_string()),
                None => Err("接続できません".into()),
            }
        }
    }

    fn ok(body: &[u8]) -> RawResponse {
        RawResponse {
            status: 200,
            location: None,
            content_type: Some("image/png".into()),
            body: body.to_vec(),
        }
    }
    fn status(s: u16) -> RawResponse {
        RawResponse {
            status: s,
            location: None,
            content_type: None,
            body: vec![],
        }
    }
    fn redirect(to: &str) -> RawResponse {
        RawResponse {
            status: 302,
            location: Some(to.into()),
            content_type: None,
            body: vec![],
        }
    }

    fn client(f: &Fake) -> NetClient {
        let cfg = ClientConfig {
            backoff_base: Duration::from_millis(1),
            ..Default::default()
        };
        NetClient::with_transport(NetPolicy::gsi_only(), Box::new(f.clone()), cfg)
    }

    const A: &str = "https://cyberjapandata.gsi.go.jp/xyz/dem_png/14/1/1.png";
    const B: &str = "https://cyberjapandata.gsi.go.jp/xyz/dem_png/14/1/2.png";

    #[test]
    fn ok_notfound_and_blocked() {
        let f = Fake::default();
        f.on(A, vec![ok(b"png")]);
        f.on(B, vec![status(404)]);
        let c = client(&f);
        assert!(matches!(c.get(A), Ok(Fetched::Ok { ref body, .. }) if body == b"png"));
        assert_eq!(c.get(B).ok(), Some(Fetched::NotFound));
        assert!(matches!(
            c.get("https://example.com/a.png"),
            Err(FetchError::Blocked(_))
        ));
        // 遮断した URL には接続していない
        assert!(f
            .calls()
            .iter()
            .all(|u| u.starts_with("https://cyberjapandata.gsi.go.jp/")));
    }

    #[test]
    fn redirects_are_checked_each_hop() {
        let f = Fake::default();
        f.on(A, vec![redirect("/xyz/dem_png/14/1/2.png")]);
        f.on(B, vec![ok(b"moved")]);
        let c = client(&f);
        assert!(matches!(c.get(A), Ok(Fetched::Ok { ref body, .. }) if body == b"moved"));

        let g = Fake::default();
        g.on(A, vec![redirect("https://evil.example/xyz/a.png")]);
        assert!(matches!(client(&g).get(A), Err(FetchError::Blocked(_))));
        assert_eq!(g.calls().len(), 1, "許可外のリダイレクト先には接続しない");

        let h = Fake::default();
        h.on(A, vec![redirect(B)]);
        h.on(B, vec![redirect(A)]);
        assert!(matches!(client(&h).get(A), Err(FetchError::TooManyRedirects)));
    }

    #[test]
    fn retries_on_5xx_then_gives_up() {
        let f = Fake::default();
        f.on(A, vec![status(503), status(500), ok(b"x")]);
        assert!(matches!(client(&f).get(A), Ok(Fetched::Ok { .. })));
        let g = Fake::default();
        g.on(A, vec![status(503)]);
        assert!(matches!(client(&g).get(A), Err(FetchError::Status(503))));
        assert_eq!(g.calls().len(), 4, "初回＋再試行3回");
        let e = FetchError::Transport("x".into()).to_domain();
        assert_eq!(e.code.to_string(), "E-NET-003");
    }

    #[test]
    fn concurrency_is_limited() {
        let f = Fake::default();
        for i in 0..16 {
            f.on(
                &format!("https://cyberjapandata.gsi.go.jp/xyz/std/10/{i}/0.png"),
                vec![ok(b"t")],
            );
        }
        let c = Arc::new(client(&f));
        let hs: Vec<_> = (0..16)
            .map(|i| {
                let c = c.clone();
                std::thread::spawn(move || {
                    c.get(&format!("https://cyberjapandata.gsi.go.jp/xyz/std/10/{i}/0.png"))
                })
            })
            .collect();
        for h in hs {
            assert!(matches!(h.join(), Ok(Ok(Fetched::Ok { .. }))));
        }
        assert!(f.max_in_flight.load(Ordering::SeqCst) <= 4);
    }

    #[test]
    fn rate_limit_spreads_requests() {
        let r = Rate {
            recent: Mutex::new(Default::default()),
            per_second: 5,
        };
        let t0 = Instant::now();
        for _ in 0..7 {
            r.wait_turn();
        }
        assert!(t0.elapsed() >= Duration::from_millis(900), "6件目以降は1秒待つ");
    }

    #[test]
    fn respects_max_bytes_limit() {
        let f = Fake::default();
        f.on(A, vec![ok(&[0u8; 16])]);
        f.on(B, vec![ok(&[0u8; 17])]);
        let cfg = ClientConfig {
            max_bytes: 16,
            backoff_base: Duration::from_millis(1),
            ..Default::default()
        };
        let c = NetClient::with_transport(NetPolicy::gsi_only(), Box::new(f), cfg);
        assert!(matches!(c.get(A), Ok(Fetched::Ok { ref body, .. }) if body.len() == 16));
        assert!(matches!(c.get(B), Err(FetchError::TooLarge)));
    }
}
