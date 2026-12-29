//! Certificate hashes as people copy them: the SHA-256 that dev clients pin
//! through `serverCertificateHashes` (see docs/guides/dev-certs.md).

/// Hex of a certificate hash, colon-separated (as Chrome's
/// `serverCertificateHashes` docs and `openssl x509 -fingerprint` print it).
pub fn hash_hex(h: &[u8; 32]) -> String {
    h.iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Parses [`hash_hex`] output (colons optional).
pub fn parse_hash(s: &str) -> Option<[u8; 32]> {
    let hex: String = s.chars().filter(|c| *c != ':').collect();
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_print_and_parse() {
        let h = [0xAB; 32];
        let s = hash_hex(&h);
        assert_eq!(s.len(), 32 * 3 - 1);
        assert_eq!(parse_hash(&s), Some(h));
        assert_eq!(parse_hash(&s.replace(':', "")), Some(h));
        assert_eq!(parse_hash("12"), None);
    }
}
