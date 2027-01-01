//! Turning what was typed in the address bar into a URL, and tracker blocking.

use url::{Host, Url};

pub fn resolve(input: &str, search_url: &str) -> Option<Url> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    if input.starts_with('/')
        && let Ok(url) = Url::from_file_path(input)
    {
        return Some(url);
    }
    if input.starts_with("http://") || input.starts_with("https://") {
        if let Ok(url) = Url::parse(input) {
            return Some(url);
        }
    }
    if !input.contains(char::is_whitespace) {
        if let Ok(url) = Url::parse(input)
            && matches!(url.scheme(), "http" | "https" | "file" | "about" | "data")
        {
            return Some(url);
        }
        let host = input.split(['/', '?', '#']).next().unwrap_or_default();
        let name = host.rsplit_once(':').map_or(host, |(name, port)| {
            if port.parse::<u16>().is_ok() { name } else { host }
        });
        let local = name == "localhost" || name.ends_with(".localhost");
        let is_ip = name.parse::<std::net::Ipv4Addr>().is_ok() || name.starts_with('[');
        let is_domain = name.rsplit_once('.').is_some_and(|(rest, tld)| {
            !rest.is_empty() && tld.chars().count() >= 2 && !tld.chars().all(|c| c.is_ascii_digit())
        });
        if local || is_ip || is_domain {
            let scheme = if local || is_ip { "http" } else { "https" };
            if let Ok(url) = Url::parse(&format!("{scheme}://{input}")) {
                return Some(url);
            }
        }
    }
    let query: String = url::form_urlencoded::byte_serialize(input.as_bytes()).collect();
    Url::parse(&search_url.replace("%s", &query)).ok()
}

/// Common third-party ad and analytics hosts. Skipping them is the cheapest way
/// to make pages load faster.
const BLOCKED: &[&str] = &[
    "2mdn.net",
    "adform.net",
    "adnxs.com",
    "adsafeprotected.com",
    "adsrvr.org",
    "amazon-adsystem.com",
    "bat.bing.com",
    "bluekai.com",
    "casalemedia.com",
    "chartbeat.com",
    "chartbeat.net",
    "clarity.ms",
    "connect.facebook.net",
    "criteo.com",
    "criteo.net",
    "demdex.net",
    "doubleclick.net",
    "fullstory.com",
    "google-analytics.com",
    "googleadservices.com",
    "googlesyndication.com",
    "googletagmanager.com",
    "googletagservices.com",
    "hotjar.com",
    "krxd.net",
    "moatads.com",
    "mixpanel.com",
    "openx.net",
    "outbrain.com",
    "pubmatic.com",
    "quantserve.com",
    "rubiconproject.com",
    "scorecardresearch.com",
    "segment.io",
    "taboola.com",
    "yieldmo.com",
];

pub fn is_tracker(url: &Url) -> bool {
    let Some(Host::Domain(host)) = url.host() else {
        return false;
    };
    BLOCKED.iter().any(|blocked| {
        host.strip_suffix(blocked)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    })
}

/// Sites whose players need Media Source Extensions, which Servo lacks.
const VIDEO_SITES: &[&str] = &[
    "bilibili.com",
    "dailymotion.com",
    "nicovideo.jp",
    "twitch.tv",
    "vimeo.com",
    "youtu.be",
    "youtube.com",
];

pub fn is_video_site(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.domain().is_some_and(|host| {
                VIDEO_SITES.iter().any(|site| {
                    host.strip_suffix(site)
                        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
                })
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(input: &str) -> String {
        resolve(input, "https://s.test/?q=%s").unwrap().to_string()
    }

    #[test]
    fn urls_and_hosts() {
        assert_eq!(go("https://servo.org/a b"), "https://servo.org/a%20b");
        assert_eq!(go(" servo.org "), "https://servo.org/");
        assert_eq!(go("servo.org/x?y=1"), "https://servo.org/x?y=1");
        assert_eq!(go("localhost:8000/a"), "http://localhost:8000/a");
        assert_eq!(go("192.168.1.1"), "http://192.168.1.1/");
        assert_eq!(go("example.com:8443"), "https://example.com:8443/");
        assert_eq!(go("/etc/hostname"), "file:///etc/hostname");
        assert!(resolve("  ", "https://s.test/?q=%s").is_none());
    }

    #[test]
    fn searches() {
        assert_eq!(go("rust browser"), "https://s.test/?q=rust+browser");
        assert_eq!(go("firefox"), "https://s.test/?q=firefox");
        assert_eq!(go("3.14"), "https://s.test/?q=3.14");
        assert_eq!(go("javascript:alert(1)"), "https://s.test/?q=javascript%3Aalert%281%29");
        assert_eq!(go("c++ & c"), "https://s.test/?q=c%2B%2B+%26+c");
    }

    #[test]
    fn video_sites() {
        assert!(is_video_site("https://www.youtube.com/watch?v=x"));
        assert!(is_video_site("https://www.nicovideo.jp/watch/sm9"));
        assert!(!is_video_site("https://notyoutube.com/"));
        assert!(!is_video_site("file:///youtube.com"));
    }

    #[test]
    fn trackers() {
        let t = |u: &str| is_tracker(&Url::parse(u).unwrap());
        assert!(t("https://www.google-analytics.com/a.js"));
        assert!(t("https://doubleclick.net/"));
        assert!(!t("https://notdoubleclick.net/"));
        assert!(!t("https://www.google.com/"));
    }
}
