use super::types::DecodedArt;
use base64::Engine;

pub(super) fn eval_unit_conversion(q: &str) -> Option<String> {
    let parts: Vec<&str> = q.split_whitespace().collect();
    if parts.len() != 4 {
        return None;
    }
    let sep = parts[2].to_lowercase();
    if sep != "to" && sep != "->" && sep != "→" {
        return None;
    }
    let n: f64 = parts[0].replace(',', ".").parse().ok()?;
    let a = parts[1].to_lowercase();
    let b = parts[3].to_lowercase();
    let out = match (a.as_str(), b.as_str()) {
        ("km", "mi") => format!("{:.2} mi", n * 0.621371),
        ("mi", "km") => format!("{:.2} km", n / 0.621371),
        ("m", "ft") => format!("{:.2} ft", n * 3.28084),
        ("ft", "m") => format!("{:.2} m", n / 3.28084),
        ("kg", "lb") => format!("{:.2} lb", n * 2.20462),
        ("lb", "kg") => format!("{:.2} kg", n / 2.20462),
        ("c", "f") => format!("{:.1} °F", n * 9.0 / 5.0 + 32.0),
        ("f", "c") => format!("{:.1} °C", (n - 32.0) * 5.0 / 9.0),
        _ => return None,
    };
    Some(format!("{n} {} = {out}", a.to_uppercase()))
}

pub(super) fn eval_math_expr(expr: &str) -> Option<f64> {
    let cleaned: String = expr.replace(',', ".").chars().filter(|c| !c.is_whitespace()).collect();
    if cleaned.is_empty() || !cleaned.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    if !cleaned.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '+' | '-' | '*' | '/' | '(' | ')' | '%' | '^')) {
        return None;
    }
    let bytes = cleaned.as_bytes();
    let mut pos = 0usize;

    fn parse_expr(b: &[u8], i: &mut usize) -> Option<f64> {
        let mut v = parse_term(b, i)?;
        while *i < b.len() && (b[*i] == b'+' || b[*i] == b'-') {
            let op = b[*i];
            *i += 1;
            let r = parse_term(b, i)?;
            v = if op == b'+' { v + r } else { v - r };
        }
        Some(v)
    }
    fn parse_term(b: &[u8], i: &mut usize) -> Option<f64> {
        let mut v = parse_pow(b, i)?;
        while *i < b.len() && matches!(b[*i], b'*' | b'/' | b'%') {
            let op = b[*i];
            *i += 1;
            let r = parse_pow(b, i)?;
            v = match op {
                b'*' => v * r,
                b'/' => v / r,
                _ => v % r,
            };
        }
        Some(v)
    }
    fn parse_pow(b: &[u8], i: &mut usize) -> Option<f64> {
        let mut v = parse_unary(b, i)?;
        if *i < b.len() && b[*i] == b'^' {
            *i += 1;
            v = v.powf(parse_pow(b, i)?);
        }
        Some(v)
    }
    fn parse_unary(b: &[u8], i: &mut usize) -> Option<f64> {
        if *i < b.len() && b[*i] == b'-' { *i += 1; return Some(-parse_unary(b, i)?); }
        if *i < b.len() && b[*i] == b'+' { *i += 1; return parse_unary(b, i); }
        if *i < b.len() && b[*i] == b'(' {
            *i += 1;
            let v = parse_expr(b, i)?;
            if *i < b.len() && b[*i] == b')' { *i += 1; } else { return None; }
            return Some(v);
        }
        let start = *i;
        while *i < b.len() && (b[*i].is_ascii_digit() || b[*i] == b'.') { *i += 1; }
        if *i == start { return None; }
        std::str::from_utf8(&b[start..*i]).ok()?.parse::<f64>().ok()
    }

    let val = parse_expr(bytes, &mut pos)?;
    if pos == bytes.len() && val.is_finite() { Some(val) } else { None }
}

pub(super) fn simple_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 1469598103934665603;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}

pub(super) fn decode_data_url_image(data_url: &str) -> Option<DecodedArt> {
    let comma = data_url.find(',')?;
    let b64 = &data_url[comma + 1..];
    let raw = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let img = image::load_from_memory(&raw).ok()?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(DecodedArt {
        width,
        height,
        rgba: rgba.into_raw(),
    })
}
