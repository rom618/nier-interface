use crate::error::{ServiceError, ServiceResult};
use crate::services::conversation::MAX_MESSAGE_BYTES;

/// One message for the agent: the person's own words first, as a plain line the company judge reads as theirs, then Nier's notes under the app label. Typed, never pasted, so it stays plain in the transcript.
pub fn message_parts(own: &str, answers: Option<&str>, notes: &[&str]) -> String {
    let person = match answers {
        Some(a) => format!("{own}\n\n{a}"),
        None => own.to_string(),
    };
    if notes.is_empty() {
        person
    } else {
        format!("{person}\n\n{}", crate::engine::from_app(&notes.join("\n\n")))
    }
}

pub fn validate_message(text: &str) -> ServiceResult<()> {
    if text.trim().is_empty() {
        return Err(ServiceError::BadRequest("text is empty".into()));
    }
    if text.len() > MAX_MESSAGE_BYTES {
        return Err(ServiceError::BadRequest("text is longer than 100000 bytes".into()));
    }
    crate::services::commands::check_message(text)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Person,
    App,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::APP_LABEL;

    #[test]
    fn the_persons_words_come_first_then_nier_notes_under_the_label_in_one_message() {
        assert_eq!(message_parts("go on", None, &[]), "go on");
        let sent = message_parts("Answer to question #4: Oui", Some("My answers in Nier:\n- Item #2: Done"), &["Question #4 was: \"Delete it?\"", "The items the person's answers refer to:\n- Item #2"]);
        assert_eq!(sent, format!("Answer to question #4: Oui\n\nMy answers in Nier:\n- Item #2: Done\n\n{APP_LABEL}\nQuestion #4 was: \"Delete it?\"\n\nThe items the person's answers refer to:\n- Item #2"));
        assert!(crate::engine::claude_code::adapter::typed(&sent));
    }
}
