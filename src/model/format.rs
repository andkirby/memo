//! Byte sizes as shown in tables: `1.5G`, `12.0M`, `3.0K`, `512B`.

pub fn format_size(bytes: u64) -> String {
    const K: f64 = 1024.0;
    const M: f64 = 1024.0 * 1024.0;
    const G: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if bytes >= G as u64 {
        format!("{:.1}G", b / G)
    } else if bytes >= M as u64 {
        format!("{:.1}M", b / M)
    } else if bytes >= K as u64 {
        format!("{:.1}K", b / K)
    } else {
        format!("{}B", bytes)
    }
}

/// Inverse of `format_size` for tool output such as `1024.00M`. Unknown
/// values parse as 0.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_size(size_str: &str) -> u64 {
    let size_str = size_str.trim().to_uppercase();
    let (num_str, multiplier) = if size_str.ends_with('G') {
        (size_str.trim_end_matches('G'), 1024 * 1024 * 1024)
    } else if size_str.ends_with('M') {
        (size_str.trim_end_matches('M'), 1024 * 1024)
    } else if size_str.ends_with('K') {
        (size_str.trim_end_matches('K'), 1024)
    } else {
        (size_str.trim_end_matches('B'), 1)
    };
    let num: f64 = num_str.parse().unwrap_or(0.0);
    (num * multiplier as f64) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_round_trip_through_display_units() {
        assert_eq!(format_size(0), "0B");
        assert_eq!(format_size(1536), "1.5K");
        assert_eq!(format_size(3 * 1024 * 1024), "3.0M");
        assert_eq!(parse_size("1024.00M"), 1024 * 1024 * 1024);
        assert_eq!(parse_size("2K"), 2048);
        assert_eq!(parse_size("junk"), 0);
    }
}
