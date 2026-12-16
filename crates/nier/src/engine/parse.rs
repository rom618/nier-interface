use super::EngineEvent;

pub trait LineParser {
    fn parse_line(&mut self, line: &str) -> Vec<EngineEvent>;

    fn settle(&mut self) -> Vec<EngineEvent> {
        Vec::new()
    }
}
