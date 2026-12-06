const B64URL_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub const PAIRING_PREFIX: &str = "clipv-sync-v1:";

pub fn encode_base64url(input: &[u8]) -> String {
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    let mut chunks = input.chunks_exact(3);
    for c in &mut chunks {
        let n = ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | (c[2] as u32);
        out.push(B64URL_ALPHABET[((n >> 18) & 63) as usize] as char);
        out.push(B64URL_ALPHABET[((n >> 12) & 63) as usize] as char);
        out.push(B64URL_ALPHABET[((n >> 6) & 63) as usize] as char);
        out.push(B64URL_ALPHABET[(n & 63) as usize] as char);
    }
    match chunks.remainder() {
        [a] => {
            let n = (*a as u32) << 16;
            out.push(B64URL_ALPHABET[((n >> 18) & 63) as usize] as char);
            out.push(B64URL_ALPHABET[((n >> 12) & 63) as usize] as char);
        }
        [a, b] => {
            let n = ((*a as u32) << 16) | ((*b as u32) << 8);
            out.push(B64URL_ALPHABET[((n >> 18) & 63) as usize] as char);
            out.push(B64URL_ALPHABET[((n >> 12) & 63) as usize] as char);
            out.push(B64URL_ALPHABET[((n >> 6) & 63) as usize] as char);
        }
        _ => {}
    }
    out
}

fn b64url_val(b: u8) -> Option<u32> {
    match b {
        b'A'..=b'Z' => Some((b - b'A') as u32),
        b'a'..=b'z' => Some((b - b'a' + 26) as u32),
        b'0'..=b'9' => Some((b - b'0' + 52) as u32),
        b'-' | b'+' => Some(62),
        b'_' | b'/' => Some(63),
        _ => None,
    }
}

pub fn decode_base64url(s: &str) -> Result<Vec<u8>, String> {
    let bytes = s.trim().trim_end_matches('=').as_bytes();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if bytes.len() % 4 == 1 {
        return Err("invalid base64url length".into());
    }
    let mut out = Vec::with_capacity((bytes.len() * 3) / 4);
    let mut i = 0;
    while i + 4 <= bytes.len() {
        let a = b64url_val(bytes[i]).ok_or_else(|| "invalid base64url character".to_string())?;
        let b = b64url_val(bytes[i + 1]).ok_or_else(|| "invalid base64url character".to_string())?;
        let c = b64url_val(bytes[i + 2]).ok_or_else(|| "invalid base64url character".to_string())?;
        let d = b64url_val(bytes[i + 3]).ok_or_else(|| "invalid base64url character".to_string())?;
        let n = (a << 18) | (b << 12) | (c << 6) | d;
        out.push(((n >> 16) & 0xff) as u8);
        out.push(((n >> 8) & 0xff) as u8);
        out.push((n & 0xff) as u8);
        i += 4;
    }
    match bytes.len() - i {
        2 => {
            let a = b64url_val(bytes[i]).ok_or_else(|| "invalid base64url character".to_string())?;
            let b = b64url_val(bytes[i + 1]).ok_or_else(|| "invalid base64url character".to_string())?;
            let n = (a << 18) | (b << 12);
            out.push(((n >> 16) & 0xff) as u8);
        }
        3 => {
            let a = b64url_val(bytes[i]).ok_or_else(|| "invalid base64url character".to_string())?;
            let b = b64url_val(bytes[i + 1]).ok_or_else(|| "invalid base64url character".to_string())?;
            let c = b64url_val(bytes[i + 2]).ok_or_else(|| "invalid base64url character".to_string())?;
            let n = (a << 18) | (b << 12) | (c << 6);
            out.push(((n >> 16) & 0xff) as u8);
            out.push(((n >> 8) & 0xff) as u8);
        }
        _ => {}
    }
    Ok(out)
}

pub fn format_pairing_code(host: &str, port: u16, key: &[u8; 32]) -> String {
    format!("{PAIRING_PREFIX}{host}:{port}:{}", encode_base64url(key))
}

pub fn parse_pairing_code(raw: &str) -> Result<(String, u16, [u8; 32]), String> {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix(PAIRING_PREFIX)
        .ok_or_else(|| "Pairing code must start with clipv-sync-v1:".to_string())?;
    let mut parts = rest.splitn(3, ':');
    let host = parts
        .next()
        .map(str::trim)
        .filter(|h| !h.is_empty() && !h.chars().any(|c| c.is_whitespace() || c.is_control()))
        .ok_or_else(|| "Pairing code is missing host".to_string())?;
    let port_str = parts
        .next()
        .ok_or_else(|| "Pairing code is missing port".to_string())?;
    let port: u16 = port_str
        .parse()
        .map_err(|_| "Pairing code has an invalid port".to_string())?;
    if port < 1025 {
        return Err("Pairing code port must be >= 1025".into());
    }
    let key_str = parts
        .next()
        .ok_or_else(|| "Pairing code is missing key".to_string())?;
    let key_bytes = decode_base64url(key_str)?;
    let key: [u8; 32] = key_bytes
        .try_into()
        .map_err(|_| "Pairing code key must be 32 bytes".to_string())?;
    Ok((host.to_string(), port, key))
}

#[cfg(test)]
mod tests {
    use super::{decode_base64url, encode_base64url, format_pairing_code, parse_pairing_code};

    #[test]
    fn base64url_roundtrips_arbitrary_lengths() {
        for len in [0usize, 1, 2, 3, 4, 15, 31, 32, 33, 255] {
            let raw: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            let enc = encode_base64url(&raw);
            let dec = decode_base64url(&enc).unwrap();
            assert_eq!(dec, raw, "mismatch at len {len}");
        }
    }

    #[test]
    fn pairing_code_roundtrips_and_rejects_malformed() {
        let key = [42u8; 32];
        let code = format_pairing_code("100.64.12.34", 47891, &key);
        let (host, port, parsed_key) = parse_pairing_code(&format!("  {code}\n")).unwrap();
        assert_eq!(host, "100.64.12.34");
        assert_eq!(port, 47891);
        assert_eq!(parsed_key, key);

        assert!(parse_pairing_code("wrong-prefix:100.64.0.1:47891:abc").is_err());
        assert!(parse_pairing_code("clipv-sync-v1::47891:abc").is_err());
        assert!(parse_pairing_code("clipv-sync-v1:100.64.0.1:80:abc").is_err());
        assert!(parse_pairing_code("clipv-sync-v1:100.64.0.1:47891:short").is_err());
    }
}
