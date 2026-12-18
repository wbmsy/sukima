//! Minimal `application/x-www-form-urlencoded` encoding and decoding.

use std::collections::BTreeMap;
use std::fmt::Write;

/// Percent-encodes everything except RFC 3986 unreserved characters.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// `k1=v1&k2=v2` with both sides encoded.
pub fn encode_pairs(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Decodes `%XX` and `+`. Invalid escapes are kept as-is.
pub fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parses the query of a URL or a bare query string into a map.
pub fn parse_query(url_or_query: &str) -> BTreeMap<String, String> {
    let query = match url_or_query.split_once('?') {
        Some((_, q)) => q,
        None if url_or_query.contains("://") => "",
        None => url_or_query,
    };
    let query = query.split('#').next().unwrap_or("");
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for s in ["", "abc", "a b&c=d/é", "4/0AbCd-_.~", "%zz"] {
            assert_eq!(decode(&encode(s)), s);
        }
    }

    #[test]
    fn encodes_reserved_characters() {
        assert_eq!(encode("a b/c:d"), "a%20b%2Fc%3Ad");
    }

    #[test]
    fn parses_redirect_urls() {
        let q = parse_query("http://127.0.0.1:1234/?state=xyz&code=4%2F0Ab+c&scope=a%20b#frag");
        assert_eq!(q["code"], "4/0Ab c");
        assert_eq!(q["state"], "xyz");
        assert_eq!(q["scope"], "a b");
        assert!(parse_query("http://127.0.0.1/").is_empty());
    }

    #[test]
    fn keeps_invalid_escapes() {
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%4"), "%4");
        assert_eq!(decode("%zz"), "%zz");
    }
}
