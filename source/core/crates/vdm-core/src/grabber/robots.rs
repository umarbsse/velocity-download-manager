//! robots.txt (RFC 9309): groups by user agent, `Allow`/`Disallow` with `*`
//! and `$`, longest match wins, `Allow` wins a tie. `Crawl-delay` is read too.

/// Product token the grabber identifies itself with in robots.txt.
pub const AGENT: &str = "velocity";

#[derive(Debug, Clone, Default)]
pub struct Robots {
    /// (allow, pattern)
    rules: Vec<(bool, String)>,
    /// Everything is disallowed (robots.txt could not be read: server error).
    deny_all: bool,
    pub crawl_delay: Option<f64>,
}

impl Robots {
    /// No restrictions (robots.txt missing).
    pub fn allow_all() -> Robots {
        Robots::default()
    }

    /// robots.txt unreachable (5xx): RFC 9309 says assume full disallow.
    pub fn deny_all() -> Robots {
        Robots {
            deny_all: true,
            ..Robots::default()
        }
    }

    pub fn parse(text: &str) -> Robots {
        struct Group {
            agents: Vec<String>,
            rules: Vec<(bool, String)>,
            delay: Option<f64>,
        }
        let mut groups: Vec<Group> = Vec::new();
        let mut in_agents = false;
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim();
            match key.as_str() {
                "user-agent" => {
                    if !in_agents {
                        groups.push(Group {
                            agents: Vec::new(),
                            rules: Vec::new(),
                            delay: None,
                        });
                        in_agents = true;
                    }
                    if let Some(g) = groups.last_mut() {
                        g.agents.push(value.to_ascii_lowercase());
                    }
                }
                "allow" | "disallow" => {
                    in_agents = false;
                    if let Some(g) = groups.last_mut() {
                        // An empty Disallow means "nothing is disallowed".
                        if !value.is_empty() {
                            g.rules.push((key == "allow", value.to_owned()));
                        }
                    }
                }
                "crawl-delay" => {
                    in_agents = false;
                    if let Some(g) = groups.last_mut() {
                        g.delay = value
                            .parse::<f64>()
                            .ok()
                            .filter(|d| d.is_finite() && *d >= 0.0);
                    }
                }
                _ => {}
            }
        }
        let ours = |a: &str| {
            let a = a.trim_end_matches('*');
            !a.is_empty() && AGENT.starts_with(a)
        };
        let specific: Vec<&Group> = groups
            .iter()
            .filter(|g| g.agents.iter().any(|a| ours(a)))
            .collect();
        let chosen: Vec<&Group> = if specific.is_empty() {
            groups
                .iter()
                .filter(|g| g.agents.iter().any(|a| a == "*"))
                .collect()
        } else {
            specific
        };
        Robots {
            rules: chosen.iter().flat_map(|g| g.rules.clone()).collect(),
            deny_all: false,
            crawl_delay: chosen.iter().filter_map(|g| g.delay).reduce(f64::max),
        }
    }

    /// May `path` (path plus query, starting with `/`) be fetched?
    pub fn allowed(&self, path: &str) -> bool {
        if path == "/robots.txt" {
            return true;
        }
        if self.deny_all {
            return false;
        }
        let mut best: Option<(usize, bool)> = None;
        for (allow, pat) in &self.rules {
            if matches(pat, path) {
                let len = pat.chars().count();
                best = match best {
                    Some((l, a)) if l > len || (l == len && a) => Some((l, a)),
                    _ => Some((len, *allow)),
                };
            }
        }
        best.is_none_or(|(_, allow)| allow)
    }
}

/// Prefix match with `*` (any run) and a trailing `$` (end of path).
fn matches(pattern: &str, path: &str) -> bool {
    let (pat, anchored) = match pattern.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let parts: Vec<&str> = pat.split('*').collect();
    let mut pos = 0;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            if !path.starts_with(part) {
                return false;
            }
            pos = part.len();
            continue;
        }
        let last = i == parts.len() - 1;
        if last && anchored {
            return path.len() >= pos + part.len() && path.ends_with(part);
        }
        match path[pos..].find(part) {
            Some(at) => pos += at + part.len(),
            None => return false,
        }
    }
    !anchored || pos == path.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_longest_match_and_wildcards() {
        let r = Robots::parse(
            "# comment\nUser-agent: *\nDisallow: /private\nAllow: /private/open\nDisallow: /*.pdf$\nDisallow: /tmp*/x\nCrawl-delay: 2\n\nUser-agent: OtherBot\nDisallow: /\n",
        );
        assert!(r.allowed("/"));
        assert!(r.allowed("/page.html"));
        assert!(!r.allowed("/private/a.jpg"));
        assert!(r.allowed("/private/open/a.jpg"));
        assert!(!r.allowed("/docs/a.pdf"));
        assert!(r.allowed("/docs/a.pdf?x=1"));
        assert!(!r.allowed("/tmp123/x/y"));
        assert!(r.allowed("/robots.txt"));
        assert_eq!(r.crawl_delay, Some(2.0));
    }

    #[test]
    fn specific_group_replaces_the_wildcard_group() {
        let text = "User-agent: *\nDisallow: /\n\nUser-agent: Velocity\nUser-agent: other\nDisallow: /no\n";
        let r = Robots::parse(text);
        assert!(r.allowed("/yes"));
        assert!(!r.allowed("/no/x"));
        // Allow wins a tie of equal length; empty Disallow allows everything.
        let r = Robots::parse("User-agent: *\nDisallow: /a\nAllow: /a\n");
        assert!(r.allowed("/a"));
        let r = Robots::parse("User-agent: *\nDisallow:\n");
        assert!(r.allowed("/anything"));
    }

    #[test]
    fn missing_and_unreachable() {
        assert!(Robots::allow_all().allowed("/x"));
        assert!(!Robots::deny_all().allowed("/x"));
        assert!(Robots::deny_all().allowed("/robots.txt"));
    }
}
