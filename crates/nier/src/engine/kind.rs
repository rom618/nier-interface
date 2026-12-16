#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EngineKind {
    ClaudeCode,
    Pi,
    Codex,
    Agy,
}

impl EngineKind {
    pub const ALL: [EngineKind; 4] = [EngineKind::ClaudeCode, EngineKind::Pi, EngineKind::Codex, EngineKind::Agy];
    pub const DEFAULT: EngineKind = EngineKind::ClaudeCode;

    pub const fn id(self) -> &'static str {
        match self {
            EngineKind::ClaudeCode => "claude-code",
            EngineKind::Pi => "pi",
            EngineKind::Codex => "codex",
            EngineKind::Agy => "agy",
        }
    }

    pub fn parse(id: &str) -> Option<EngineKind> {
        EngineKind::ALL.into_iter().find(|k| k.id() == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_and_unknown_is_none() {
        for k in EngineKind::ALL {
            assert_eq!(EngineKind::parse(k.id()), Some(k));
        }
        assert_eq!(EngineKind::parse("unknown"), None);
        assert_eq!(EngineKind::parse(""), None);
        assert_eq!(EngineKind::DEFAULT.id(), "claude-code");
        let ids: Vec<&str> = EngineKind::ALL.iter().map(|k| k.id()).collect();
        assert_eq!(ids, ["claude-code", "pi", "codex", "agy"]);
    }
}
