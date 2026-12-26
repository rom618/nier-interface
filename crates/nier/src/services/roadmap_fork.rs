//! A question answered by picking one of several ways: what was taken and what was left.

use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fork {
    /// The place of the choice among those offered, from 1; one past the last for an answer in the person's own words.
    pub n: usize,
    pub chosen: String,
    pub others: Vec<String>,
}

const PLAIN: &[&str] = &["yes", "no", "ok", "approve", "reject", "accept", "refuse", "done", "not now", "dismiss", "send", "cancel", "allow", "deny"];

fn plain(label: &str) -> bool {
    PLAIN.contains(&label.trim().to_lowercase().as_str())
}

/// Each option as (id, label); a bare string is both.
fn options(list: Option<&Value>) -> Vec<(String, String)> {
    let list = list.and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .filter_map(|o| {
            let label = o.as_str().or_else(|| o.get("label").and_then(Value::as_str))?.to_string();
            let id = o.get("id").and_then(Value::as_str).map_or_else(|| label.clone(), str::to_string);
            Some((id, label))
        })
        .collect()
}

fn fork(offered: &[(String, String)], answer: &str) -> Option<Fork> {
    let answer = answer.trim();
    if answer.is_empty() || offered.len() < 2 || offered.iter().all(|(_, label)| plain(label)) {
        return None;
    }
    let picked: Vec<usize> = match offered.iter().position(|(id, label)| id == answer || label == answer) {
        Some(i) => vec![i],
        None => answer.split(", ").filter_map(|part| offered.iter().position(|(_, label)| label == part)).collect(),
    };
    let chosen = match picked.as_slice() {
        [] => answer.to_string(),
        picked => picked.iter().map(|i| offered[*i].1.as_str()).collect::<Vec<_>>().join(", "),
    };
    let others: Vec<String> = offered.iter().enumerate().filter(|(i, _)| !picked.contains(i)).map(|(_, (_, label))| label.clone()).collect();
    if others.is_empty() {
        return None;
    }
    Some(Fork { n: picked.first().map_or(offered.len() + 1, |i| i + 1), chosen, others })
}

fn text_of<'a>(answer: &'a Value, key: &str) -> Option<&'a str> {
    answer.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
}

/// A form (`payload.questions`) forks on its first question with several ways; any other question on its choices.
pub fn fork_of(choices: Option<&Value>, choice: Option<&str>, payload: Option<&Value>, answer: Option<&Value>) -> Option<Fork> {
    if let Some(questions) = payload.and_then(|p| p.get("questions")).and_then(Value::as_array) {
        let answer = answer?;
        return questions.iter().find_map(|q| {
            let asked = q.get("question").and_then(Value::as_str)?;
            let said = answer.get("answers").and_then(|a| a.get(asked)).and_then(Value::as_str).or_else(|| text_of(answer, "text"))?;
            fork(&options(q.get("options")), said)
        });
    }
    let offered = options(choices.or_else(|| payload.and_then(|p| p.get("choices"))));
    let said = choice.or_else(|| answer.and_then(|a| text_of(a, "choice").or_else(|| text_of(a, "text"))))?;
    fork(&offered, said)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn made(n: usize, chosen: &str, others: &[&str]) -> Option<Fork> {
        Some(Fork { n, chosen: chosen.into(), others: others.iter().map(|s| s.to_string()).collect() })
    }

    #[test]
    fn a_choice_among_several_forks() {
        let choices = json!([{"id": "a", "label": "Calendar"}, {"id": "b", "label": "Chains"}, {"id": "c", "label": "Cards"}]);
        assert_eq!(fork_of(Some(&choices), Some("b"), None, None), made(2, "Chains", &["Calendar", "Cards"]));
        assert_eq!(fork_of(Some(&choices), None, None, Some(&json!({"text": "a flowchart"}))), made(4, "a flowchart", &["Calendar", "Chains", "Cards"]));
        assert_eq!(fork_of(Some(&choices), None, None, None), None);
    }

    #[test]
    fn yes_or_no_and_single_choices_do_not_fork() {
        for choices in [json!(["Yes", "No"]), json!([{"id": "done", "label": "Done"}]), json!([{"id": "approve", "label": "Approve"}, {"id": "reject", "label": "Reject"}])] {
            assert_eq!(fork_of(Some(&choices), Some("Yes"), None, None), None, "{choices}");
        }
    }

    #[test]
    fn a_form_forks_on_the_question_answered() {
        let payload = json!({"questions": [{"question": "Sure?", "options": [{"label": "Yes"}, {"label": "No"}]}, {"question": "Which?", "options": [{"label": "Red"}, {"label": "Blue"}, {"label": "Green"}]}]});
        let answer = json!({"answers": {"Sure?": "Yes", "Which?": "Red, Green"}});
        assert_eq!(fork_of(None, None, Some(&payload), Some(&answer)), made(1, "Red, Green", &["Blue"]));
    }
}
