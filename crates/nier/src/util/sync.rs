use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

static POISON_LOGGED: AtomicBool = AtomicBool::new(false);

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| {
        if !POISON_LOGGED.swap(true, Ordering::Relaxed) {
            tracing::error!("a mutex was poisoned by a panic in another thread; continuing with its last value");
        }
        poisoned.into_inner()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn lock_gives_the_value_and_survives_a_poisoned_mutex() {
        let m = Arc::new(Mutex::new(5));
        assert_eq!(*lock(&m), 5);
        let m2 = m.clone();
        let _ = std::thread::spawn(move || {
            let _g = m2.lock().unwrap();
            panic!("poison");
        })
        .join();
        assert!(m.lock().is_err());
        *lock(&m) += 1;
        assert_eq!(*lock(&m), 6);
    }
}
