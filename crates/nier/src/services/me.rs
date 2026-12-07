use crate::config::Config;
use crate::services::auth::Person;
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema, Debug, PartialEq)]
pub struct MeView {
    pub read_only: bool,
    pub mirror: bool,
    pub as_of: Option<i64>,
    pub host_label: Option<String>,
}

pub fn view(config: &Config, person: &Person, as_of: i64) -> MeView {
    MeView { read_only: person.read_only, mirror: config.mirror, as_of: config.mirror.then_some(as_of), host_label: config.mirror_host_label.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_follows_the_person_and_mirror_the_config() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::for_dir(dir.path());
        let person = Person { session: "gate".into(), read_only: true };
        assert_eq!(view(&config, &person, 5), MeView { read_only: true, mirror: false, as_of: None, host_label: None });
        config.mirror = true;
        config.mirror_host_label = Some("desk".into());
        let writer = Person { session: "client".into(), read_only: false };
        assert_eq!(view(&config, &writer, 5), MeView { read_only: false, mirror: true, as_of: Some(5), host_label: Some("desk".into()) });
    }
}
