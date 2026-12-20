//! Domain set with suffix lookup, and the adlist parser (hosts, plain domains, `||x^`).

use std::collections::HashSet;
use std::net::IpAddr;

#[derive(Default)]
pub struct DomainSet {
    names: HashSet<Box<str>>,
}

/// Names that hosts files list but that must never be blocked as suffixes.
const HOSTS_SKIP: &[&str] = &["localhost", "localhost.localdomain", "local", "broadcasthost", "ip6-localhost", "ip6-loopback"];

pub fn normalize(d: &str) -> Option<String> {
    let d = d.trim().trim_end_matches('.').to_ascii_lowercase();
    let ok = !d.is_empty()
        && d.split('.').all(|l| !l.is_empty() && l.len() <= 63)
        && d.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.');
    ok.then_some(d)
}

impl DomainSet {
    pub fn insert(&mut self, d: &str) {
        if let Some(n) = normalize(d) {
            self.names.insert(n.into());
        }
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// True if `name` or any parent of it is in the set.
    pub fn matches(&self, name: &str) -> bool {
        if self.names.is_empty() {
            return false;
        }
        let name = name.trim_end_matches('.').to_ascii_lowercase();
        let mut s = name.as_str();
        loop {
            if self.names.contains(s) {
                return true;
            }
            match s.find('.') {
                Some(i) => s = &s[i + 1..],
                None => return false,
            }
        }
    }

    /// Add every domain from a list in hosts, plain-domain or `||x^` format.
    pub fn add_list(&mut self, text: &str) {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
                continue;
            }
            // shortcut: `@@` exceptions and rules with modifiers other than $important are skipped, add if users ask
            if let Some(rest) = line.strip_prefix("||") {
                if let Some(end) = rest.find('^') {
                    let tail = &rest[end + 1..];
                    if tail.is_empty() || tail == "$important" {
                        self.add_listed(&rest[..end]);
                    }
                }
                continue;
            }
            let line = line.split('#').next().unwrap_or("");
            let mut it = line.split_whitespace();
            let Some(first) = it.next() else { continue };
            if first.parse::<IpAddr>().is_ok() {
                it.for_each(|d| self.add_listed(d));
            } else if it.next().is_none() {
                self.add_listed(first);
            }
        }
    }

    fn add_listed(&mut self, d: &str) {
        // A bare label from a list would block a whole TLD; never accept one.
        if d.contains('.') && !HOSTS_SKIP.contains(&d) && d.parse::<IpAddr>().is_err() {
            self.insert(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_suffix() {
        let mut s = DomainSet::default();
        s.add_list(
            "# comment\n! adblock comment\n0.0.0.0 ads.example.com\n127.0.0.1 localhost\n0.0.0.0 0.0.0.0\n\
             ::1 ip6-localhost\ntracker.net # inline\n||Bad.Org^\n||opt.org^$third-party\n||imp.org^$important\n\
             @@||allowed.org^\nlocal\n0.0.0.0 a.one b.two\n",
        );
        assert!(s.matches("ads.example.com"));
        assert!(s.matches("x.ads.example.com."));
        assert!(!s.matches("example.com"));
        assert!(s.matches("tracker.net"));
        assert!(s.matches("www.bad.org"));
        assert!(!s.matches("opt.org"));
        assert!(s.matches("imp.org"));
        assert!(!s.matches("allowed.org"));
        assert!(!s.matches("localhost"));
        assert!(!s.matches("printer.local"));
        assert!(s.matches("a.one") && s.matches("b.two"));
        assert_eq!(s.len(), 6);
    }

    #[test]
    fn user_rules_and_normalize() {
        let mut s = DomainSet::default();
        s.insert("Example.COM.");
        s.insert("bad domain");
        assert!(s.matches("WWW.example.com"));
        assert!(!s.matches("notexample.com"));
        assert_eq!(s.len(), 1);
        assert_eq!(normalize(""), None);
        assert_eq!(normalize("a..b"), None);
    }
}
