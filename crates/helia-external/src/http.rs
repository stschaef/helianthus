//! The one HTTP client of helia-external: rustls (no OpenSSL), a proper
//! `User-Agent`, a per-host rate limit, an optional `robots.txt` check, a
//! size limit, and URL rewrites (mirrors, and the mock servers of tests).
//!
//! Nothing in this module is reachable from a build: [`crate::Resolver`]
//! (the build-time service) holds no client. Only `refresh` and the
//! reference importer construct one.

use std::collections::HashMap;
use std::io::Read;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use helia_core::config::ExternalSection;

/// Options of an [`HttpClient`].
#[derive(Clone, Debug)]
pub struct HttpOpts {
    pub user_agent: String,
    pub rate_limit: Duration,
    pub timeout: Duration,
    pub respect_robots: bool,
    pub max_bytes: u64,
    /// `(prefix, replacement)`: a request URL starting with `prefix` is sent
    /// to `replacement + rest` instead. The *logical* URL (what snapshots
    /// are keyed by and what pages link to) is unchanged.
    pub rewrites: Vec<(String, String)>,
    /// Refuse every address on this machine or the local network (see
    /// [`forbidden`]), checked on the addresses connected to, every redirect
    /// hop included, with no proxy. The reference importer's client.
    pub guard: bool,
}

impl HttpOpts {
    /// Options from `[external]`, plus rewrites from `HELIA_HTTP_REWRITE`
    /// (`prefix=replacement` pairs separated by `;` or newlines).
    pub fn from_config(cfg: &ExternalSection) -> Self {
        HttpOpts {
            user_agent: cfg.user_agent.clone().unwrap_or_else(default_user_agent),
            rate_limit: Duration::from_millis(cfg.rate_limit_ms),
            timeout: Duration::from_secs(cfg.timeout_secs.max(1)),
            respect_robots: cfg.respect_robots,
            max_bytes: cfg.max_bytes.max(1024),
            rewrites: env_rewrites(),
            guard: false,
        }
    }
}

impl Default for HttpOpts {
    fn default() -> Self {
        Self::from_config(&ExternalSection::default())
    }
}

/// `helia/<version> (+https://github.com/..; Helianthus compiler)`.
pub fn default_user_agent() -> String {
    format!("helia/{} (Helianthus compiler; external sources and reference import)", env!("CARGO_PKG_VERSION"))
}

/// Rewrites from `HELIA_HTTP_REWRITE`.
pub fn env_rewrites() -> Vec<(String, String)> {
    parse_rewrites(&helia_core::naming::env_var("HELIA_HTTP_REWRITE").unwrap_or_default())
}

/// Parse `prefix=replacement;prefix2=replacement2`.
pub fn parse_rewrites(s: &str) -> Vec<(String, String)> {
    s.split([';', '\n'])
        .filter_map(|p| {
            let (a, b) = p.trim().split_once('=')?;
            (!a.trim().is_empty()).then(|| (a.trim().to_string(), b.trim().to_string()))
        })
        .collect()
}

/// What a test may let a guarded client reach on this machine:
/// `HELIA_TEST_LOOPBACK_ALLOW`, a list of loopback `ip:port` (each a mock
/// server of a test), separated by `,` or `;`. Anything else in it is
/// ignored, so it can never open a private or link-local address. Only the
/// process environment sets it, never `helia.toml` nor a request's
/// parameters; nothing sets it but tests.
pub const LOOPBACK_ALLOW_ENV: &str = "HELIA_TEST_LOOPBACK_ALLOW";

fn loopback_allowed() -> Vec<std::net::SocketAddr> {
    helia_core::naming::env_var(LOOPBACK_ALLOW_ENV)
        .unwrap_or_default()
        .split([',', ';'])
        .filter_map(|a| a.trim().parse::<std::net::SocketAddr>().ok())
        .filter(|a| a.ip().is_loopback())
        .collect()
}

/// Whether `ip` is on this machine or the local network, or no address to
/// fetch from: unspecified, loopback, link-local, private (RFC 1918, and
/// ULA `fc00::/7`), shared (CGNAT `100.64.0.0/10`), multicast, broadcast,
/// documentation and reserved ranges, and the IPv4-mapped, -compatible and
/// NAT64 forms of those.
pub fn forbidden(ip: std::net::IpAddr) -> bool {
    use std::net::{IpAddr, Ipv4Addr};
    fn v4(ip: Ipv4Addr) -> bool {
        let [a, b, ..] = ip.octets();
        ip.is_unspecified()
            || ip.is_loopback()
            || ip.is_private()
            || ip.is_link_local()
            || ip.is_multicast()
            || ip.is_broadcast()
            || ip.is_documentation()
            || a == 0
            || (a == 100 && (64..128).contains(&b))
            || (a == 192 && b == 0 && ip.octets()[2] == 0)
            || (a == 198 && (b == 18 || b == 19))
            || a >= 240
    }
    match ip {
        IpAddr::V4(ip) => v4(ip),
        IpAddr::V6(ip) => {
            let seg = ip.segments();
            if let Some(m) = ip.to_ipv4_mapped() {
                return v4(m);
            }
            // IPv4-compatible (::a.b.c.d) and NAT64 (64:ff9b::/96) forms.
            if seg[..6] == [0, 0, 0, 0, 0, 0] || seg[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                let o = ip.octets();
                if v4(Ipv4Addr::new(o[12], o[13], o[14], o[15])) {
                    return true;
                }
            }
            ip.is_unspecified()
                || ip.is_loopback()
                || ip.is_multicast()
                || (seg[0] & 0xfe00) == 0xfc00
                || (seg[0] & 0xffc0) == 0xfe80
                || (seg[0] & 0xffc0) == 0xfec0
                || seg[0] == 0x2001 && seg[1] == 0x0db8
        }
    }
}

/// The resolver of a guarded client: the addresses a name resolves to, once,
/// less those [`forbidden`]; the connection is made to what it returns, so
/// a name cannot resolve to a public address when checked and a private one
/// when connected. A name left with none is refused.
#[derive(Debug)]
struct Guarded<R> {
    inner: R,
    allow: Vec<std::net::SocketAddr>,
}

impl<R: ureq::unversioned::resolver::Resolver> ureq::unversioned::resolver::Resolver for Guarded<R> {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let all = self.inner.resolve(uri, config, timeout)?;
        let mut out = self.empty();
        for a in all.iter() {
            if !forbidden(a.ip()) || self.allow.contains(a) {
                out.push(*a);
            }
        }
        if out.is_empty() {
            let host = uri.host().unwrap_or("");
            return Err(ureq::Error::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("{host} is on this machine or the local network: not fetched"),
            )));
        }
        Ok(out)
    }
}

/// A fetched response.
#[derive(Clone, Debug)]
pub struct Fetched {
    pub status: u16,
    /// The logical URL requested.
    pub url: String,
    /// The URL after redirects (logical form when a rewrite applied).
    pub final_url: String,
    pub content_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub body: Vec<u8>,
}

impl Fetched {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    /// Whether the body is a PDF (by magic bytes, whatever the header says).
    pub fn is_pdf(&self) -> bool {
        self.body.starts_with(b"%PDF-")
    }
}

/// Error of a request (network, TLS, size limit, robots).
#[derive(Clone, Debug)]
pub struct HttpError(pub String);

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A polite HTTP client.
pub struct HttpClient {
    agent: ureq::Agent,
    opts: HttpOpts,
    last: Mutex<HashMap<String, Instant>>,
    robots: Mutex<HashMap<String, Vec<String>>>,
    /// Requests sent (after rewriting), for tests and reports.
    pub sent: Mutex<Vec<String>>,
}

impl HttpClient {
    pub fn new(opts: HttpOpts) -> Self {
        let mut config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(8)
            .save_redirect_history(true)
            .user_agent(opts.user_agent.as_str())
            .timeout_global(Some(opts.timeout));
        if opts.guard {
            // A proxy would be resolved instead of the host asked for.
            config = config.proxy(None);
        }
        let config = config.build();
        let agent = if opts.guard {
            Self::guarded_agent(config, ureq::unversioned::resolver::DefaultResolver::default(), loopback_allowed())
        } else {
            ureq::Agent::new_with_config(config)
        };
        HttpClient {
            agent,
            opts,
            last: Mutex::new(HashMap::new()),
            robots: Mutex::new(HashMap::new()),
            sent: Mutex::new(Vec::new()),
        }
    }

    fn guarded_agent(
        config: ureq::config::Config,
        resolver: impl ureq::unversioned::resolver::Resolver,
        allow: Vec<std::net::SocketAddr>,
    ) -> ureq::Agent {
        let allow = allow.into_iter().filter(|a| a.ip().is_loopback()).collect();
        let resolver = Guarded { inner: resolver, allow };
        ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::default(), resolver)
    }

    /// A guarded client whose names resolve through `resolver`, letting it
    /// reach the loopback addresses `allow` (tests only: a mock server, a
    /// name that resolves to a private address).
    #[doc(hidden)]
    pub fn guarded_for_tests(
        opts: HttpOpts,
        resolver: impl ureq::unversioned::resolver::Resolver,
        allow: Vec<std::net::SocketAddr>,
    ) -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(8)
            .proxy(None)
            .timeout_global(Some(opts.timeout))
            .build();
        HttpClient {
            agent: Self::guarded_agent(config, resolver, allow),
            opts: HttpOpts { guard: true, ..opts },
            last: Mutex::new(HashMap::new()),
            robots: Mutex::new(HashMap::new()),
            sent: Mutex::new(Vec::new()),
        }
    }

    pub fn opts(&self) -> &HttpOpts {
        &self.opts
    }

    /// The physical URL a logical URL is sent to.
    pub fn physical(&self, url: &str) -> String {
        for (p, r) in &self.opts.rewrites {
            if let Some(rest) = url.strip_prefix(p.as_str()) {
                return format!("{r}{rest}");
            }
        }
        url.to_string()
    }

    /// Map a physical URL back to its logical form.
    fn logical(&self, url: &str) -> String {
        for (p, r) in &self.opts.rewrites {
            if let Some(rest) = url.strip_prefix(r.as_str()) {
                return format!("{p}{rest}");
            }
        }
        url.to_string()
    }

    /// `GET url` with extra headers (e.g. `Accept`).
    pub fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Fetched, HttpError> {
        self.get_robots(url, headers, true)
    }

    /// `get`, checking `robots.txt` only when `robots` (and the client's
    /// `respect_robots`) is set: sources that are documented APIs (the
    /// Wikipedia REST API) declare `robots: false`.
    pub fn get_robots(&self, url: &str, headers: &[(&str, &str)], robots: bool) -> Result<Fetched, HttpError> {
        self.get_with(url, headers, robots, self.opts.max_bytes, self.opts.timeout)
    }

    /// `get` held to `max_bytes` and to `timeout` for the whole exchange,
    /// redirects included (below the client's own bounds when smaller).
    pub fn get_bounded(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        max_bytes: u64,
        timeout: Duration,
    ) -> Result<Fetched, HttpError> {
        self.get_with(url, headers, true, max_bytes.min(self.opts.max_bytes), timeout.min(self.opts.timeout))
    }

    fn get_with(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        robots: bool,
        limit: u64,
        timeout: Duration,
    ) -> Result<Fetched, HttpError> {
        let physical = self.physical(url);
        let parsed = url::Url::parse(&physical).map_err(|e| HttpError(format!("bad URL {url}: {e}")))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(HttpError(format!("refusing to fetch non-HTTP URL {url}")));
        }
        let host = format!("{}://{}", parsed.scheme(), parsed.host_str().unwrap_or(""))
            + &parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
        if robots && self.opts.respect_robots && !self.robots_allow(&host, parsed.path()) {
            return Err(HttpError(format!("{url} is disallowed by {host}/robots.txt")));
        }
        self.wait_turn(&host);
        self.sent.lock().unwrap().push(physical.clone());
        let mut req = self.agent.get(&physical).config().timeout_global(Some(timeout)).build();
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let mut resp = req.call().map_err(|e| HttpError(format!("GET {url}: {e}")))?;
        let final_url = {
            use ureq::ResponseExt;
            self.logical(&resp.get_uri().to_string())
        };
        let header = |n: &str| resp.headers().get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
        let content_type = header("content-type");
        let etag = header("etag");
        let last_modified = header("last-modified");
        let status = resp.status().as_u16();
        let mut body = Vec::new();
        resp.body_mut()
            .with_config()
            .limit(limit + 1)
            .reader()
            .take(limit + 1)
            .read_to_end(&mut body)
            .map_err(|e| HttpError(format!("GET {url}: reading body: {e}")))?;
        if body.len() as u64 > limit {
            return Err(HttpError(format!("GET {url}: response larger than {limit} bytes")));
        }
        Ok(Fetched { status, url: url.to_string(), final_url, content_type, etag, last_modified, body })
    }

    fn wait_turn(&self, host: &str) {
        let wait = {
            let mut last = self.last.lock().unwrap();
            let now = Instant::now();
            // arXiv asks API clients for 3 s between requests.
            let gap = if host.ends_with("arxiv.org") {
                self.opts.rate_limit.max(Duration::from_secs(3))
            } else {
                self.opts.rate_limit
            };
            let next = last.get(host).map(|t| *t + gap).unwrap_or(now);
            let start = next.max(now);
            last.insert(host.to_string(), start);
            start.saturating_duration_since(now)
        };
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }

    /// Whether `robots.txt` of `host` allows `path` for our user agent.
    fn robots_allow(&self, host: &str, path: &str) -> bool {
        let rules = {
            let cached = self.robots.lock().unwrap().get(host).cloned();
            match cached {
                Some(r) => r,
                None => {
                    self.wait_turn(host);
                    let url = format!("{host}/robots.txt");
                    self.sent.lock().unwrap().push(url.clone());
                    let text = self
                        .agent
                        .get(&url)
                        .call()
                        .ok()
                        .filter(|r| r.status().is_success())
                        .and_then(|mut r| r.body_mut().with_config().limit(512 * 1024).read_to_string().ok())
                        .unwrap_or_default();
                    let r = robots_disallows(&text, &self.opts.user_agent);
                    self.robots.lock().unwrap().insert(host.to_string(), r.clone());
                    r
                }
            }
        };
        !rules.iter().any(|d| !d.is_empty() && path.starts_with(d.as_str()))
    }
}

/// `Disallow` prefixes of `robots.txt` that apply to `user_agent`: the
/// group naming our product token if any, else the `*` group. `Allow`
/// lines are not modelled (conservative).
pub fn robots_disallows(text: &str, user_agent: &str) -> Vec<String> {
    let token = user_agent.split(['/', ' ']).next().unwrap_or("").to_ascii_lowercase();
    let mut groups: Vec<(Vec<String>, Vec<String>)> = Vec::new();
    let mut in_agents = false;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((k, v)) = line.split_once(':') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().to_string());
        match k.as_str() {
            "user-agent" => {
                if !in_agents {
                    groups.push((Vec::new(), Vec::new()));
                    in_agents = true;
                }
                groups.last_mut().unwrap().0.push(v.to_ascii_lowercase());
            }
            "disallow" => {
                in_agents = false;
                if let Some(g) = groups.last_mut() {
                    g.1.push(v);
                }
            }
            _ => in_agents = false,
        }
    }
    let mine = groups.iter().find(|(a, _)| !token.is_empty() && a.iter().any(|x| x == &token));
    let star = groups.iter().find(|(a, _)| a.iter().any(|x| x == "*"));
    mine.or(star).map(|(_, d)| d.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::Route;

    #[test]
    fn robots() {
        let t = "User-agent: *\nDisallow: /private\n\nUser-agent: helia\nDisallow: /nofx\n";
        assert_eq!(robots_disallows(t, "helia/0.1 (x)"), vec!["/nofx"]);
        assert_eq!(robots_disallows(t, "other/1"), vec!["/private"]);
        assert!(robots_disallows("", "x").is_empty());
    }

    #[test]
    fn this_machine_and_the_local_network_are_forbidden() {
        for a in [
            "127.0.0.1",
            "127.9.9.9",
            "0.0.0.0",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.5",
            "169.254.169.254",
            "100.64.0.1",
            "100.127.255.254",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:169.254.169.254",
            "::127.0.0.1",
            "64:ff9b::a00:1",
        ] {
            assert!(forbidden(a.parse().unwrap()), "{a}");
        }
        for a in ["93.184.216.34", "8.8.8.8", "100.63.0.1", "100.128.0.1", "172.32.0.1", "2606:4700::1111"] {
            assert!(!forbidden(a.parse().unwrap()), "{a}");
        }
    }

    /// A name that resolves to the addresses given.
    #[derive(Debug)]
    struct Names(Vec<std::net::SocketAddr>);

    impl ureq::unversioned::resolver::Resolver for Names {
        fn resolve(
            &self,
            _: &ureq::http::Uri,
            _: &ureq::config::Config,
            _: ureq::unversioned::transport::NextTimeout,
        ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
            let mut out = self.empty();
            for a in &self.0 {
                out.push(*a);
            }
            Ok(out)
        }
    }

    #[test]
    fn a_guarded_client_refuses_names_and_redirects_into_the_local_network() {
        let m = crate::mock::MockServer::start();
        m.route("/pdf", Route::ok("application/pdf", b"%PDF-1.4".to_vec()));
        let other = crate::mock::MockServer::start();
        other.route("/pdf", Route::ok("application/pdf", b"%PDF-1.4".to_vec()));
        m.route("/away", Route::redirect(&format!("{}/pdf", other.url())));
        let addr: std::net::SocketAddr = m.url().trim_start_matches("http://").parse().unwrap();
        let opts = || HttpOpts { rate_limit: Duration::ZERO, respect_robots: false, ..HttpOpts::default() };
        let ok =
            HttpClient::guarded_for_tests(opts(), ureq::unversioned::resolver::DefaultResolver::default(), vec![addr]);
        // The mock this test allows answers.
        assert_eq!(ok.get(&format!("{}/pdf", m.url()), &[]).unwrap().status, 200);
        // A redirect to another port of this machine is not followed.
        let e = ok.get(&format!("{}/away", m.url()), &[]).unwrap_err();
        assert!(e.0.contains("local network"), "{e}");
        assert_eq!(other.connections(), 0);
        // IP literals, of every form.
        for url in [
            "http://10.0.0.1/p.pdf",
            "http://169.254.169.254/",
            "http://[::ffff:127.0.0.1]:9/",
            "http://localhost:8080/p.pdf",
        ] {
            let e = ok.get(url, &[]).unwrap_err();
            assert!(e.0.contains("local network"), "{url}: {e}");
        }
        // A name that resolves to a private address, and one that resolves to
        // both: only the public one would be connected to.
        for names in [vec!["192.168.1.5:80"], vec!["10.0.0.7:80", "100.64.1.1:80"]] {
            let names = Names(names.into_iter().map(|a| a.parse().unwrap()).collect());
            let c = HttpClient::guarded_for_tests(opts(), names, vec![]);
            let e = c.get("http://paper.example.org/p.pdf", &[]).unwrap_err();
            assert!(e.0.contains("local network"), "{e}");
        }
        // Without the allowance this machine is refused too.
        let c = HttpClient::guarded_for_tests(opts(), ureq::unversioned::resolver::DefaultResolver::default(), vec![]);
        assert!(c.get(&format!("{}/pdf", m.url()), &[]).is_err());
        assert_eq!(m.paths(), ["/pdf", "/away"]);
    }

    #[test]
    fn rewrites() {
        let r = parse_rewrites("https://a.org=http://127.0.0.1:1; https://b.org=http://127.0.0.1:2");
        assert_eq!(r.len(), 2);
        let c = HttpClient::new(HttpOpts { rewrites: r, ..HttpOpts::default() });
        assert_eq!(c.physical("https://a.org/x"), "http://127.0.0.1:1/x");
        assert_eq!(c.logical("http://127.0.0.1:2/y"), "https://b.org/y");
    }
}
