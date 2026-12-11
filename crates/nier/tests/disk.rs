mod common;
use nier::services::disk::check_once;
use nier::services::stream::StreamMsg;

fn drain(rx: &mut tokio::sync::broadcast::Receiver<StreamMsg>) -> Vec<StreamMsg> {
    let mut out = Vec::new();
    while let Ok(m) = rx.try_recv() {
        if matches!(m, StreamMsg::Disk { .. }) {
            out.push(m);
        }
    }
    out
}

#[tokio::test]
async fn disk_watch_flags_full_and_recovers() {
    let env = common::env().await;
    let mut rx = env.state.bus.subscribe();
    check_once(&env.state).await;
    assert!(!env.state.disk.is_full());
    assert!(drain(&mut rx).is_empty());
    env.disk.set_free(0);
    check_once(&env.state).await;
    assert!(env.state.disk.is_full());
    assert!(env.state.disk.status().since.is_some());
    let msgs = drain(&mut rx);
    assert_eq!(msgs.len(), 1);
    assert!(matches!(&msgs[0], StreamMsg::Disk { full: true, low: true, free_bytes: 0, .. }));
    check_once(&env.state).await;
    assert!(drain(&mut rx).is_empty());
    env.disk.set_free(10 << 30);
    check_once(&env.state).await;
    assert!(!env.state.disk.is_full());
    assert!(env.state.disk.status().since.is_none());
    let msgs = drain(&mut rx);
    assert_eq!(msgs.len(), 1);
    assert!(matches!(&msgs[0], StreamMsg::Disk { full: false, low: false, .. }));
}

#[tokio::test]
async fn disk_watch_takes_worst_filesystem() {
    let env = common::env().await;
    let c = &env.state.config;
    std::fs::create_dir_all(&c.scratch_dir).unwrap();
    env.disk.set_path(&c.topics_dir, 1, 50 << 30);
    env.disk.set_path(&c.scratch_dir, 2, 1 << 30);
    check_once(&env.state).await;
    let s = env.state.disk.status();
    assert_eq!(s.free_bytes, 1 << 30);
    assert_eq!(s.path, c.scratch_dir.display().to_string());
    assert!(s.low && !s.full);
}
