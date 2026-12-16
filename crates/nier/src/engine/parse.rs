use super::EngineEvent;

pub trait LineParser {
    fn parse_line(&mut self, line: &str) -> Vec<EngineEvent>;

    fn settle(&mut self) -> Vec<EngineEvent> {
        Vec::new()
    }
}

impl<P: LineParser + ?Sized> LineParser for Box<P> {
    fn parse_line(&mut self, line: &str) -> Vec<EngineEvent> {
        (**self).parse_line(line)
    }

    fn settle(&mut self) -> Vec<EngineEvent> {
        (**self).settle()
    }
}
