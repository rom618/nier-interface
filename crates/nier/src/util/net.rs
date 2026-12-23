use std::path::Path;

/// True when the machine has network hardware and none of it has a link. Virtual interfaces (VPN, bridges) stay up without one, so only those backed by a device count; without any (a container) the answer is false.
pub fn offline(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    let states: Vec<String> = entries.flatten().map(|e| e.path()).filter(|p| p.join("device").exists()).map(|p| std::fs::read_to_string(p.join("operstate")).unwrap_or_default().trim().to_string()).collect();
    !states.is_empty() && states.iter().all(|s| matches!(s.as_str(), "down" | "dormant" | "lowerlayerdown" | "notpresent"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface(dir: &Path, name: &str, physical: bool, state: &str) {
        let i = dir.join(name);
        std::fs::create_dir_all(&i).unwrap();
        if physical {
            std::fs::create_dir_all(i.join("device")).unwrap();
        }
        std::fs::write(i.join("operstate"), format!("{state}\n")).unwrap();
    }

    #[test]
    fn a_machine_is_offline_when_no_hardware_interface_has_a_link() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!offline(&dir.path().join("none")));
        interface(dir.path(), "docker0", false, "down");
        assert!(!offline(dir.path()), "no hardware to judge by");
        interface(dir.path(), "wg0", false, "unknown");
        interface(dir.path(), "wlo1", true, "down");
        assert!(offline(dir.path()), "a VPN interface that is still up does not count");
        interface(dir.path(), "usb0", true, "unknown");
        assert!(!offline(dir.path()));
        std::fs::remove_dir_all(dir.path().join("usb0")).unwrap();
        interface(dir.path(), "wlo1", true, "up");
        assert!(!offline(dir.path()));
    }
}
