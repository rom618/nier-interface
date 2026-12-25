/// Seconds and nanoseconds since 1970, as `st_mtime` and `st_mtime_nsec` give them.
pub fn unix_parts(t: std::time::SystemTime) -> (i64, i64) {
    let nanos = t.duration_since(std::time::UNIX_EPOCH).map_or_else(|e| -(e.duration().as_nanos() as i128), |d| d.as_nanos() as i128);
    (nanos.div_euclid(1_000_000_000) as i64, nanos.rem_euclid(1_000_000_000) as i64)
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}
