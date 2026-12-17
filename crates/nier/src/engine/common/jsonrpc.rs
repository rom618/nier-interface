pub const FOLLOWED: &str = "followed";
pub const FIRST_ID: i64 = 3;
pub const INITIALIZE_ID: i64 = 1;
pub const START_ID: i64 = 2;
pub const ERR_LOG_TAIL: usize = 600;

/// First request id of a runtime: the clock, so ids never repeat across reattaches of one session (echo uuids are built from them).
pub fn first_id() -> i64 {
    FIRST_ID.max(crate::util::time::now_ms())
}
