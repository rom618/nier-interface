use crate::AppState;
use crate::db::topics as tq;
use crate::error::ServiceResult;
use crate::services::model::item::SimilarTopic;
use crate::services::topics::TopicKind;
use std::collections::HashSet;

const STOP_WORDS: &[&str] = &["about", "also", "could", "from", "have", "into", "just", "like", "make", "more", "need", "only", "over", "should", "some", "than", "that", "their", "them", "then", "there", "they", "this", "topic", "what", "when", "will", "with", "would", "your"];

fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric()).map(str::to_lowercase).filter(|w| w.chars().count() >= 4 && !STOP_WORDS.contains(&w.as_str())).collect()
}

fn name_parts(name: &str) -> Vec<String> {
    normalized_name(name).split(|c: char| !c.is_alphanumeric()).filter(|p| p.chars().count() >= 3).map(str::to_string).collect()
}

fn score(name: &str, text: &str, topic_name: &str, goal: &str) -> usize {
    if names_close(name, topic_name) {
        return 100;
    }
    let (a, b) = (name_parts(name), name_parts(topic_name));
    let (short, long) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
    if !short.is_empty() && short.iter().any(|p| p.chars().count() >= 4) && short.iter().all(|p| long.contains(p)) {
        return 50;
    }
    let (wa, wb) = (words(&format!("{name} {text}")), words(&format!("{topic_name} {goal}")));
    let shared = wa.intersection(&wb).count();
    if shared >= 2 && shared * 2 >= wa.len().min(wb.len()) { shared.min(49) } else { 0 }
}

pub fn similar_topic(name: &str, text: &str, topics: &[(i64, String, String)]) -> Option<SimilarTopic> {
    let mut best: Option<(usize, &(i64, String, String))> = None;
    for t in topics {
        let s = score(name, text, &t.1, &t.2);
        if s > 0 && best.is_none_or(|(b, _)| s > b) {
            best = Some((s, t));
        }
    }
    best.map(|(_, t)| SimilarTopic { topic_id: t.0, name: t.1.clone() })
}

pub async fn similar_for(state: &AppState, name: &str, text: &str) -> ServiceResult<Option<SimilarTopic>> {
    let topics: Vec<(i64, String, String)> = tq::list_topics(&state.pool)
        .await?
        .into_iter()
        .filter(|t| t.state == "active" && t.kind != TopicKind::Chat.as_str() && !t.name.starts_with("sort-"))
        .map(|t| (t.id, t.name, t.goal.unwrap_or_default()))
        .collect();
    Ok(similar_topic(name, text, &topics))
}

pub fn normalized_name(name: &str) -> String {
    let mut n = name.to_lowercase().replace('_', "-");
    loop {
        let before = n.clone();
        for suffix in ["-old", "-new", "-copy", "-wip", "-tmp", "-backup"] {
            if let Some(s) = n.strip_suffix(suffix) {
                n = s.to_string();
            }
        }
        let digits = n.trim_end_matches(|c: char| c.is_ascii_digit());
        if digits.len() < n.len() {
            let t = digits.trim_end_matches(['-', 'v']);
            n = t.to_string();
        }
        if n == before {
            return n.trim_matches('-').to_string();
        }
    }
}

pub fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push((prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

pub fn names_close(a: &str, b: &str) -> bool {
    let (na, nb) = (normalized_name(a), normalized_name(b));
    if na.len() < 4 || nb.len() < 4 {
        return false;
    }
    na == nb || (na.len() >= 7 && nb.len() >= 7 && edit_distance(&na, &nb) <= 1)
}
