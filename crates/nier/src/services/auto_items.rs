use crate::util::{lang, text::render};
use crate::AppState;
use crate::db::items::{self as items_q, ItemRow, NewItem};
use crate::db::{events as events_q, now_ms, topics as topics_q};
use crate::error::ServiceResult;
use crate::services::items::{self, normalized_text};
use crate::services::pending::Choice;
use crate::services::topics::TopicKind;
use serde::Deserialize;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const MODEL: &str = "haiku";
pub const PREFIX: &str = "nier-autoitem-";
pub const ORIGIN: &str = "auto";
pub const WAIT: Duration = Duration::from_secs(20);
pub const MAX_ITEMS: usize = 3;
pub const MAX_QUESTIONS: usize = 6;
const REPLY_CHARS: usize = 4000;
const MAX_CHOICES: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub text: String,
    pub quote: String,
    pub choices: Vec<String>,
}

pub use crate::services::model::turn::{TurnReply, asks_person};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    items: Vec<RawItem>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawItem {
    kind: String,
    text: String,
    quote: String,
    #[serde(default)]
    choices: Vec<String>,
    #[serde(default)]
    answer: Option<String>,
}

fn answer_fits(answer: Option<&str>, choices: usize) -> bool {
    match answer {
        Some("yes_no") => choices == 2,
        Some("options") => (2..=MAX_CHOICES).contains(&choices),
        Some("open") => choices == 0,
        _ => false,
    }
}

const REQUEST_MARKERS: [&str; 27] = [
    "?",
    "dis-moi",
    "dis moi",
    "tu veux",
    "veux-tu",
    "veux tu",
    "peux-tu",
    "peux tu",
    "est-ce que tu",
    "ton accord",
    "ton avis",
    "confirme",
    "choisis",
    "préfères",
    "tes réponses",
    "ta réponse",
    "your answers",
    "tell me",
    "do you want",
    "would you like",
    "should i",
    "shall i",
    "let me know",
    "your call",
    "your approval",
    "your answer",
    "please confirm",
];

fn has_marker(text: &str) -> bool {
    let text = text.to_lowercase().replace("sans ton accord", "").replace("avant ton accord", "");
    REQUEST_MARKERS.iter().any(|m| text.contains(m))
}

const NOTIFY_WHEN: [&str; 14] = [
    "dis-moi quand",
    "dis moi quand",
    "dis-moi dès que",
    "dis-moi une fois",
    "préviens-moi quand",
    "préviens moi quand",
    "préviens-moi dès que",
    "prévenez-moi quand",
    "let me know when",
    "let me know once",
    "let me know as soon as",
    "tell me when",
    "tell me once",
    "tell me as soon as",
];

fn is_notify_when(quote: &str) -> bool {
    let quote = quote.to_lowercase();
    NOTIFY_WHEN.iter().any(|m| quote.contains(m))
}

fn addresses_person(quote: &str, reply: &str) -> bool {
    if has_marker(quote) {
        return true;
    }
    let (lower_reply, lower_quote) = (reply.to_lowercase(), quote.trim().to_lowercase());
    let Some(at) = lower_reply.find(&lower_quote) else { return false };
    let line_start = lower_reply[..at].rfind('\n').map_or(0, |i| i + 1);
    let item = lower_reply[line_start..].trim_start();
    let in_list = item.starts_with(|c: char| c.is_ascii_digit()) || item.starts_with("- ") || item.starts_with("* ");
    let para_start = lower_reply[..at].rfind("\n\n").map_or(0, |i| i + 2);
    in_list && has_marker(&lower_reply[para_start..at])
}

fn whole_text(text: &str) -> String {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}

fn other_language(text: &str, quote: &str) -> bool {
    matches!((lang::of(text), lang::of(quote)), (Some(a), Some(b)) if a != b)
}

fn yes_no_like(label: String, quote: &str) -> String {
    match (lang::of(quote), label.to_lowercase().as_str()) {
        (Some(lang::Lang::English), "oui") => "Yes".into(),
        (Some(lang::Lang::English), "non") => "No".into(),
        (Some(lang::Lang::French), "yes") => "Oui".into(),
        (Some(lang::Lang::French), "no") => "Non".into(),
        _ => label,
    }
}

fn first_line(text: &str) -> String {
    text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string()
}

fn folded(text: &str) -> String {
    normalized_text(&text.replace(['*', '`'], ""))
}

const TEMPLATE: &str = include_str!("../../prompts/auto_items.txt");

fn example_questions() -> &'static [String] {
    static EXAMPLES: OnceLock<Vec<String>> = OnceLock::new();
    EXAMPLES.get_or_init(|| {
        let mut found = Vec::new();
        let mut rest = TEMPLATE;
        while let Some(open) = rest.find('"') {
            let Some(len) = rest[open + 1..].find('"') else { break };
            let span = &rest[open + 1..open + 1 + len];
            if span.ends_with('?') {
                found.push(normalized_text(span));
            }
            rest = &rest[open + len + 2..];
        }
        found
    })
}

pub fn prompt(reply: &str, open: &[(i64, String, String)], topic: &str) -> String {
    let reply: String = reply.trim().chars().take(REPLY_CHARS).collect();
    let mut list = String::new();
    for (id, kind, text) in open {
        list.push_str(&format!("- #{id} [{kind}] {text}\n"));
    }
    if list.is_empty() {
        list.push_str("(none)\n");
    }
    render(TEMPLATE, &[("topic", topic), ("max_choices", &MAX_CHOICES.to_string()), ("max_questions", &MAX_QUESTIONS.to_string()), ("max_items", &MAX_ITEMS.to_string()), ("reply", &reply), ("list", &list)])
}

/// The kinds the classifier may name besides a question. They are never items: what a reply tells the person to do stays in the reply (30 days of them: 62 made, 1 closed by the person).
const NEVER_ITEMS: [&str; 2] = ["todo", "check"];

/// Checks the classifier's answer: a malformed answer is an error; an item whose quote is not in the reply is dropped; at most `MAX_QUESTIONS`.
pub fn validate(thread_id: i64, answer: &str, reply: &str) -> Result<Vec<Found>, String> {
    let (start, end) = (answer.find('{').ok_or("no JSON object")?, answer.rfind('}').ok_or("no JSON object")?);
    let a: Answer = serde_json::from_str(answer.get(start..=end).ok_or("no JSON object")?).map_err(|e| e.to_string())?;
    let raw_reply = reply;
    let reply = folded(reply);
    let mut out: Vec<Found> = Vec::new();
    for raw in a.items {
        if NEVER_ITEMS.contains(&raw.kind.trim()) {
            continue;
        }
        if raw.kind.trim() != "question" {
            return Err(format!("unknown kind {:?}", raw.kind));
        }
        let text = whole_text(&raw.text);
        if text.is_empty() {
            return Err("empty text".into());
        }
        let quote = raw.quote.trim().to_string();
        if quote.is_empty() || !reply.contains(&folded(&quote)) {
            continue;
        }
        if is_notify_when(&quote) {
            continue;
        }
        let mut choices: Vec<String> = Vec::new();
        for c in raw.choices.iter().map(|c| yes_no_like(first_line(c), &quote)).filter(|c| !c.is_empty()) {
            if !choices.iter().any(|x| x.eq_ignore_ascii_case(&c)) {
                choices.push(c);
            }
        }
        if !addresses_person(&quote, raw_reply) {
            tracing::debug!(thread_id, kind = %raw.kind, quote = %quote, "item dropped: its quote asks nothing of the person");
            continue;
        }
        if example_questions().contains(&normalized_text(&text)) && !reply.contains(&normalized_text(&text)) {
            tracing::debug!(thread_id, kind = %raw.kind, "item dropped: its text is an example from the prompt");
            continue;
        }
        if !answer_fits(raw.answer.as_deref(), choices.len()) {
            tracing::warn!(thread_id, kind = %raw.kind, answer = ?raw.answer, choices = choices.len(), "question kept as open: its answer type and its choices do not fit");
            choices.clear();
        }
        let text = if other_language(&text, &quote) {
            tracing::info!(thread_id, "question written in another language than the reply: its own sentence is shown");
            whole_text(&quote.replace(['*', '`'], ""))
        } else {
            text
        };
        if out.iter().any(|f| normalized_text(&f.text) == normalized_text(&text) || folded(&f.quote) == folded(&quote)) {
            continue;
        }
        out.push(Found { text, quote, choices });
    }
    out.truncate(MAX_QUESTIONS);
    Ok(out)
}

/// An open item of the thread already covers it: same text, or made from the same sentence.
pub fn already_open(f: &Found, open: &[ItemRow]) -> bool {
    let (text, quote) = (normalized_text(&f.text), folded(&f.quote));
    open.iter().any(|r| normalized_text(&r.text) == text || r.body.as_deref().is_some_and(|b| folded(b) == quote))
}

impl crate::services::ports::TurnHooks for AppState {
    fn after_turn(&self, thread_id: i64, reply: TurnReply) {
        after_turn(self, thread_id, reply)
    }
}

/// Called at the end of a worker turn: classifies the final reply in the background when the turn made no item for the person.
fn after_turn(state: &AppState, thread_id: i64, reply: TurnReply) {
    if !state.config.auto_items || reply.asked || reply.text.trim().is_empty() {
        return;
    }
    let Some(event_id) = reply.event_id else { return };
    let state = state.clone();
    tokio::spawn(async move {
        let Err(e) = run(&state, thread_id, &reply.text, event_id, reply.started).await else { return };
        tracing::warn!(thread_id, error = %e, "items from the reply not made");
        if !matches!(e, crate::error::ServiceError::Timeout(_)) {
            return;
        }
        let delay = Duration::from_millis(state.config.auto_items_retry_ms);
        tracing::info!(thread_id, retry_in_ms = delay.as_millis() as u64, "classifying the reply again after a timeout");
        tokio::time::sleep(delay).await;
        match items_q::assistant_text_after(&state.pool, thread_id, event_id).await {
            Ok(false) => {}
            Ok(true) => return tracing::info!(thread_id, "no retry: a newer reply exists"),
            Err(e) => return tracing::warn!(thread_id, error = %e, "no retry: the newer replies could not be read"),
        }
        match run(&state, thread_id, &reply.text, event_id, reply.started).await {
            Ok(made) => tracing::info!(thread_id, made = made.len(), "the retry classified the reply"),
            Err(e) => tracing::warn!(thread_id, error = %e, "items from the reply not made after the retry"),
        }
    });
}

pub async fn run(state: &AppState, thread_id: i64, reply: &str, event_id: i64, turn_started: i64) -> ServiceResult<Vec<i64>> {
    let Some(thread) = topics_q::get_thread(&state.pool, thread_id).await? else { return Ok(Vec::new()) };
    let Some(topic) = topics_q::get_topic(&state.pool, thread.topic_id).await? else { return Ok(Vec::new()) };
    if topic.kind == TopicKind::Chat.as_str() || crate::services::run_topic::is_run_topic(state, topic.id).await || !items_q::auto_items_on(&state.pool, topic.id).await? {
        return Ok(Vec::new());
    }
    if !items_q::made_for_person_since(&state.pool, topic.id, thread_id, turn_started).await?.is_empty() {
        return Ok(Vec::new());
    }
    let open = items_q::open_of_topic_for_person(&state.pool, topic.id).await?;
    let listed: Vec<(i64, String, String)> = open.iter().map(|r| (r.id, r.kind.clone(), r.text.clone())).collect();
    let started = Instant::now();
    let answer = crate::services::side::throwaway(state, format!("{PREFIX}{thread_id}-{}", now_ms()), MODEL, crate::services::laposte::worker_env(), &crate::engine::from_app(&prompt(reply, &listed, &topic.name)), WAIT).await?;
    let found = validate(thread_id, &answer, reply).map_err(|e| crate::error::ServiceError::Internal(format!("the classifier's answer was not usable: {e}")))?;
    tracing::info!(thread_id, ms = started.elapsed().as_millis() as u64, found = found.len(), "reply classified for items");
    if found.is_empty() || events_q::last_text_kind(&state.pool, thread_id).await?.as_deref() == Some("user_text") {
        return Ok(Vec::new());
    }
    if !items_q::made_for_person_since(&state.pool, topic.id, thread_id, turn_started).await?.is_empty() {
        return Ok(Vec::new());
    }
    let open = items_q::open_of_topic_for_person(&state.pool, topic.id).await?;
    let mut made = Vec::new();
    for f in found {
        if already_open(&f, &open) {
            continue;
        }
        let choices: Vec<Choice> = f.choices.iter().map(|c| Choice { id: c.clone(), label: c.clone() }).collect();
        let n = NewItem {
            kind: "question".into(),
            short: items::short_of(&f.text),
            text: f.text.clone(),
            topic_id: Some(topic.id),
            thread_id: Some(thread_id),
            blocking: true,
            choices_json: (!choices.is_empty()).then(|| serde_json::to_string(&choices).unwrap_or_default()),
            allow_other: true,
            body: Some(f.quote.clone()),
            origin: Some(ORIGIN.into()),
            event_id: Some(event_id),
            owner: crate::db::items::Owner::Person,
            ..Default::default()
        };
        if items::find_open_same(state, &n, "").await?.is_some() {
            continue;
        }
        made.push(items::create(state, n).await?.id);
    }
    Ok(made)
}

pub async fn set(state: &AppState, thread_id: i64, arg: &str) -> ServiceResult<String> {
    let thread = topics_q::get_thread(&state.pool, thread_id).await?.ok_or(crate::error::ServiceError::NotFound)?;
    match arg.trim() {
        "on" => items_q::set_auto_items(&state.pool, thread.topic_id, true).await?,
        "off" => items_q::set_auto_items(&state.pool, thread.topic_id, false).await?,
        "" => {}
        other => return Err(crate::error::ServiceError::BadRequest(format!("/auto-items takes on or off, not {other}"))),
    }
    Ok(if items_q::auto_items_on(&state.pool, thread.topic_id).await? {
        "Questions left in replies become items in this topic. Use /auto-items off to stop".into()
    } else {
        "Questions left in replies stay in the replies in this topic. Use /auto-items on to turn it back on".into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const REPLY: &str = "J'ai corrigé le bug d'export.\n\nTu veux que je **déploie** en prod maintenant ? Options : A) oui, B) non, C) demain.\nIl te reste à prévenir Mathieu.";

    #[test]
    fn the_prompt_quotes_the_reply_and_the_open_items() {
        let p = prompt(&format!("{REPLY}\n{}", "x".repeat(5000)), &[(93, "later".into(), "Renouveler le certificat".into())], "nier-interface");
        assert!(p.contains("Reply:\n<<<\nJ'ai corrigé le bug d'export.\n"), "{p}");
        assert!(!p.contains(&"x".repeat(REPLY_CHARS)), "the reply is cut");
        assert!(p.contains("Open items of this conversation:\n- #93 [later] Renouveler le certificat\n"), "{p}");
        assert!(p.contains("\"kind\": \"question\" | \"todo\"") && p.contains("\"quote\"") && p.contains("\"choices\"") && p.contains("At most 3 items"));
        assert!(prompt("hi", &[], "t").contains("Open items of this conversation:\n(none)\n"));
    }

    #[test]
    fn the_prompt_defines_the_two_kinds_and_offers_no_check() {
        let p = prompt("hi", &[], "t");
        assert!(p.contains("\"question\": the person must answer in words or pick between options"), "{p}");
        assert!(!p.contains("\"check\": ") && !p.contains("| \"check\""), "{p}");
        assert!(p.contains("\"todo\": an action only the person can do, with nothing to report back"), "{p}");
        assert!(p.contains("[\"Yes\", \"No\"]"), "{p}");
    }

    const RADIS_REPLY: &str = "Le formulaire n'a pas pu s'afficher, alors voici les questions ici. Ma recommandation est entre parenthèses :\n1. Un « oui » donné par un admin compte-t-il comme une « aide » dans les indicateurs de RADIS ? (Non. C'est déjà le comportement du code.)\n2. Le texte de l'admin qui dit oui est-il obligatoire ? (Non, facultatif.)\n3. L'admin peut-il aussi dire « continuer sans essai » quand la copie d'essai est en panne ? (Non, pour l'instant.)\n4. Peut-on écrire « oui pour Mathieu » directement dans Chat ? (Non, l'app suffit.)\n5. Faut-il prévenir le demandeur dès que son « oui » tombe, et pas seulement avec le nouveau lien d'essai ? (Non.)\n\nRéponds simplement « ok » si mes recommandations te vont.";

    #[test]
    fn the_prompt_names_the_topic_splits_numbered_questions_and_skips_another_topics_item() {
        let p = prompt("Pour radis maintenant, tu peux répondre « ok » dans l'élément si les 5 recommandations te vont.", &[], "nier-interface");
        assert!(p.contains("An assistant working in the conversation \"nier-interface\""), "{p}");
        assert!(p.contains("make one \"question\" item per numbered question, up to 6, never one item for the whole list"), "{p}");
        assert!(p.contains("the recommended answer first, marked like \"No (recommended)\""), "{p}");
        assert!(p.contains("Ignore a sentence that sends the person to a question, item or form of another conversation, topic, project or session, or advises about it"), "{p}");
        assert!(p.contains("At most 3 items, or up to 6 for a list of numbered questions"), "{p}");
        assert!(p.contains("Ignore what the assistant asked, sent or will send to someone else"), "{p}");
    }

    #[test]
    fn the_prompt_keeps_announcements_progress_and_the_assistants_own_steps_out_of_the_items() {
        let p = prompt("hi", &[], "t");
        for rule in [
            "Make an item only when the quoted sentence itself asks the person a question or tells them to do something now.",
            "The quote must be that asking sentence, not its context.",
            "if the quote asks nothing of the person, there is no item. When in doubt, no item.",
            "announcements of what the assistant will show, present, send or ask later",
            "work in progress, already done or already authorised",
            "the assistant's or a sub-agent's own next steps and waits",
            "plans, reviews, tests and findings internal to the assistant's work",
            "a line that restates an open item, by its text or by \"item #N\"",
            "never the assistant's own step",
        ] {
            assert!(p.contains(rule), "{rule}\n{p}");
        }
        assert!(p.contains("Je te présente son plan avant de coder, avec ce qu'il aura trouvé sur le serveur de test :") && p.contains("gives {\"items\": []}: it announces a plan and asks nothing."), "{p}");
    }

    #[test]
    fn the_prompt_makes_nothing_of_a_request_to_verify_or_of_a_statement_recast_as_a_question() {
        let p = prompt("hi", &[], "t");
        for rule in [
            "A request to verify, look at, try or test something is not a question either: it makes no item at all, whatever its wording.",
            "Never turn a statement into a question: a question item needs a quote that itself asks the person something",
            "even if you could reword it as \"should we ...?\"",
            "A reply that reports a finished dry run, its findings and two caveats, then ends \"L'étape 3 est en cours : publier le script avec chaque version.\" gives {\"items\": []}.",
            "\"Essaie le lien et dis-moi si ça marche.\" gives {\"items\": []}.",
            "Before answering, remove every item whose quote is not itself addressed to the person as a question or a thing to do",
        ] {
            assert!(p.contains(rule), "{rule}\n{p}");
        }
    }

    #[test]
    fn a_question_in_another_language_than_the_reply_shows_the_replys_own_sentence() {
        let run = |text: &str, quote: &str, choices: [&str; 2]| {
            let answer = json!({"items": [{"kind": "question", "text": text, "quote": quote, "answer": "yes_no", "choices": choices}]}).to_string();
            validate(1, &answer, &format!("Done.\n\n{quote}")).unwrap().remove(0)
        };
        let english = "Want me to write **that script** and the recovery page?";
        let found = run("Veux-tu que j'écrive le script et la page de récupération ?", english, ["Oui", "Non"]);
        assert_eq!((found.text.as_str(), found.choices), ("Want me to write that script and the recovery page?", vec!["Yes".to_string(), "No".to_string()]));
        let found = run("Do you want me to run the test on the server?", "Tu veux que je lance le test sur le serveur ?", ["Yes", "No"]);
        assert_eq!((found.text.as_str(), found.choices), ("Tu veux que je lance le test sur le serveur ?", vec!["Oui".to_string(), "Non".to_string()]));
        let reworded = "Do you want me to write the backup script and the recovery page?";
        assert_eq!(run(reworded, english, ["Yes", "No"]).text, reworded);
    }

    #[test]
    fn a_question_copied_from_the_prompts_examples_is_dropped_unless_the_reply_has_it() {
        let ex = "Je fusionne <A> puis <B> ?";
        let run = |reply: &str| {
            let answer = json!({"items": [{"kind": "question", "text": ex, "quote": "Je lance la fusion ?", "answer": "yes_no", "choices": ["Oui", "Non"]}]}).to_string();
            validate(1, &answer, reply).unwrap().len()
        };
        assert_eq!(run("Je lance la fusion ?"), 0);
        assert_eq!(run(&format!("{ex} Je lance la fusion ?")), 1);
    }

    #[test]
    fn a_sentence_saying_the_assistant_did_not_act_without_the_accord_is_no_request() {
        let text = "MySQL garde ces journaux 30 jours.";
        let quote = "**À décider :** MySQL garde ces journaux 30 jours, et ils se rempliront de nouveau. Je propose de passer à 3 jours dans la configuration de la pile vertige. Je n'ai pas touché ce réglage sans ton accord.";
        let answer = json!({"items": [{"kind": "question", "text": "Pour le tableau de bord, je le dépose dans le gestionnaire de tickets ou on laisse ?", "quote": quote, "answer": "yes_no", "choices": ["Oui", "Non"]}]}).to_string();
        assert!(validate(1, &answer, quote).unwrap().is_empty());
        let answer = json!({"items": [{"kind": "question", "text": text, "quote": quote, "answer": "yes_no", "choices": ["Oui", "Non"]}]}).to_string();
        assert!(validate(1, &answer, quote).unwrap().is_empty());
        assert!(!has_marker("Je n'ai pas touché ce réglage sans ton accord."));
        assert!(!has_marker("Rien avant ton accord."));
        assert!(has_marker("Je le fais si tu es d'accord ?"));
        assert!(has_marker("Je te demande ton accord pour lancer l'installateur."));
    }

    #[test]
    fn a_question_is_kept_only_when_its_quote_asks_or_addresses_the_person() {
        let ask = |quote: &str| {
            let answer = json!({"items": [{"kind": "question", "text": "Q", "quote": quote, "answer": "open"}]}).to_string();
            validate(1, &answer, quote).unwrap().len() == 1
        };
        for kept in [
            "Tu veux que je déploie ?",
            "Dis-moi si tu la préfères.",
            "Je te demande ton accord pour lancer l'installateur.",
            "Confirme que je peux fusionner.",
            "Choisis l'une des deux options.",
            "Let me know which one you prefer.",
            "Do you want me to merge it",
            "Should I deploy now",
            "Tell me what to do",
            "It is your call.",
        ] {
            assert!(ask(kept), "{kept}");
        }
        for dropped in [
            "L'étape 3 est en cours : publier le script avec chaque version.",
            "Le sous-agent n'a pas encore rendu son rapport.",
            "Un sous-agent crée l'état demandé. Tu l'avais autorisé ;",
            "The merge is running and will finish soon.",
        ] {
            assert!(!ask(dropped), "{dropped}");
        }
    }

    #[test]
    fn what_a_reply_tells_the_person_to_do_is_no_item() {
        let found = |kind: &str, quote: &str| {
            let answer = json!({"items": [{"kind": kind, "text": "T", "quote": quote, "answer": "yes_no", "choices": ["Yes", "No"]}]}).to_string();
            validate(1, &answer, quote).unwrap().len()
        };
        for quote in ["Il te reste à prévenir Mathieu.", "Please tick the rest here.", "Can you merge the PR when ready?", "If it's lit, turn it off."] {
            assert_eq!((found("todo", quote), found("check", quote)), (0, 0), "{quote}");
        }
        for quote in ["Dis-moi quand tu as fini avec la page de test.", "Préviens-moi dès que c'est terminé.", "Let me know when you are done.", "Tell me once the server can be stopped."] {
            assert_eq!(found("question", quote), 0, "{quote}");
        }
        assert_eq!(found("question", "Dis-moi si tu la préfères."), 1);
    }

    #[test]
    fn the_prompt_keeps_tell_me_when_sentences_out_of_questions_and_steps_out_of_items() {
        let p = prompt("hi", &[], "t");
        assert!(p.contains("\"Dis-moi quand tu as fini\", \"let me know when\""), "{p}");
        assert!(p.contains("is never a question: it is no item when it closes a step of the exchange in progress"), "{p}");
        assert!(p.contains("a conditional instruction (") && p.contains("advice, tips and optional extras"), "{p}");
        assert!(p.contains("stays a \"question\" even inside an exchange in progress"), "{p}");
    }

    #[test]
    fn a_list_item_is_kept_when_the_paragraph_above_it_asks_for_answers() {
        let ask = |reply: &str, quote: &str| {
            let answer = json!({"items": [{"kind": "question", "text": "Q", "quote": quote, "answer": "yes_no", "choices": ["Oui", "Non"]}]}).to_string();
            validate(1, &answer, reply).unwrap().len() == 1
        };
        let asking = "Il me manque encore tes réponses :\n1. `synchronous=NORMAL` : les écritures n'attendent plus le disque ;\n2. lancer `fstrim`.";
        assert!(ask(asking, "`synchronous=NORMAL` : les écritures n'attendent plus le disque ;"));
        let steps = "Ensuite :\n1. Je fusionne la première MR,\n2. je lance la phase 2.";
        assert!(!ask(steps, "Je fusionne la première MR,"));
        assert!(!ask("Il me manque tes réponses.\n\nJe lance la phase 2 maintenant.", "Je lance la phase 2 maintenant."));
    }

    #[test]
    fn a_list_of_five_numbered_questions_makes_five_questions_with_the_recommendation_first() {
        let lines: Vec<&str> = RADIS_REPLY.lines().filter(|l| l.starts_with(char::is_numeric)).collect();
        let items: Vec<_> = lines.iter().map(|l| json!({"kind": "question", "text": &l[3..l.find(" (").unwrap()], "quote": &l[3..], "answer": "yes_no", "choices": ["Non (recommandé)", "Oui"]})).collect();
        let found = validate(1, &json!({"items": items}).to_string(), RADIS_REPLY).unwrap();
        assert_eq!(found.len(), 5);
        assert!(found.iter().all(|f| f.choices == ["Non (recommandé)", "Oui"]), "{found:?}");
        assert_eq!(found[1].text, "Le texte de l'admin qui dit oui est-il obligatoire ?");
        let seven: Vec<_> = (1..=7).map(|i| json!({"kind": "question", "text": format!("Q{i} ?"), "quote": format!("Q{i} ?"), "answer": "yes_no", "choices": ["Oui (recommandé)", "Non"]})).collect();
        let reply = (1..=7).map(|i| format!("{i}. Q{i} ?")).collect::<Vec<_>>().join("\n");
        assert_eq!(validate(1, &json!({"items": seven}).to_string(), &reply).unwrap().len(), MAX_QUESTIONS);
    }

    #[test]
    fn a_yes_no_question_keeps_its_two_choices() {
        let reply = "Tu veux que je deploie ?";
        let answer = r#"{"items": [{"kind": "question", "text": "Deployer ?", "quote": "Tu veux que je deploie ?", "answer": "yes_no", "choices": ["Oui", "Non"]}]}"#;
        let found = validate(1, answer, reply).unwrap();
        assert_eq!(found[0].choices, vec!["Oui".to_string(), "Non".to_string()]);
    }

    #[test]
    fn the_answer_keeps_the_questions_quoted_from_the_reply() {
        let answer = json!({"items": [
            {"kind": "question", "text": "Déployer en prod maintenant ?\n  \nsecond line", "quote": "Tu veux que je déploie en prod maintenant ?", "answer": "options", "choices": ["Oui", "Non", "Demain", "oui"]},
            {"kind": "todo", "text": "Prévenir Mathieu", "quote": "Il te reste à prévenir Mathieu.", "choices": ["x", "y"]},
        ]})
        .to_string();
        let found = validate(1, &format!("```json\n{answer}\n```"), REPLY).unwrap();
        assert_eq!(
            found,
            vec![
                Found { text: "Déployer en prod maintenant ? second line".into(), quote: "Tu veux que je déploie en prod maintenant ?".into(), choices: vec!["Oui".into(), "Non".into(), "Demain".into()] },
            ]
        );
        assert_eq!(validate(1, r#"{"items": []}"#, REPLY).unwrap(), vec![]);
    }

    #[test]
    fn a_question_whose_answer_type_does_not_fit_its_choices_is_kept_as_an_open_question() {
        let item = |answer: Option<&str>, choices: &[&str]| {
            let mut v = json!({"kind": "question", "text": "Déployer ?", "quote": "Tu veux que je déploie en prod maintenant ?", "choices": choices});
            if let Some(a) = answer {
                v["answer"] = json!(a);
            }
            json!({"items": [v]}).to_string()
        };
        let kept = |answer: Option<&str>, choices: &[&str]| validate(1, &item(answer, choices), REPLY).unwrap()[0].choices.len() == choices.len();
        assert!(kept(Some("yes_no"), &["Oui", "Non"]));
        assert!(kept(Some("options"), &["A", "B", "C"]));
        assert!(kept(Some("open"), &[]));
        for (answer, choices) in [(Some("yes_no"), vec![]), (Some("yes_no"), vec!["Oui", "Non", "Peut-être"]), (Some("options"), vec!["A"]), (Some("open"), vec!["Oui", "Non"]), (None, vec!["Oui", "Non"]), (Some("maybe"), vec!["Oui", "Non"])] {
            let found = validate(1, &item(answer, &choices), REPLY).unwrap();
            assert_eq!(found.len(), 1, "{answer:?} {choices:?}");
            assert!(found[0].choices.is_empty(), "{answer:?} {choices:?}");
        }
    }

    #[test]
    fn the_prompt_asks_for_an_answer_type_with_its_rules() {
        let p = prompt("hi", &[], "t");
        assert!(p.contains("\"answer\": \"yes_no\" | \"options\" | \"open\""), "{p}");
        assert!(p.contains("is \"yes_no\" with exactly two labels"), "{p}");
        assert!(p.contains("is \"options\" with their short labels"), "{p}");
        assert!(p.contains("\"open\" only when no list of answers fits"), "{p}");
    }

    #[test]
    fn a_long_text_and_a_long_choice_come_back_whole() {
        let (text, choice) = ("T".repeat(200), "C".repeat(70));
        let reply = "Tu veux que je déploie ?";
        let answer = json!({"items": [{"kind": "question", "text": &text, "quote": reply, "answer": "yes_no", "choices": [&choice, "Non"]}]}).to_string();
        let found = validate(1, &answer, reply).unwrap();
        assert_eq!((found[0].text.as_str(), found[0].choices[0].as_str()), (text.as_str(), choice.as_str()));
        assert!(!found[0].text.contains('…'));
    }

    #[test]
    fn invented_quotes_are_dropped_and_bad_answers_refused() {
        let invented = validate(1, r#"{"items": [{"kind": "question", "text": "Relire la PR ?", "quote": "Tu relis la PR ?"}]}"#, REPLY).unwrap();
        assert!(invented.is_empty());
        for bad in [
            "nothing to see",
            r#"{"items": [{"kind": "wish", "text": "t", "quote": "Il te reste à prévenir Mathieu."}]}"#,
            r#"{"items": [{"kind": "question", "text": "  ", "quote": "Il te reste à prévenir Mathieu."}]}"#,
            r#"{"items": [{"kind": "todo", "text": "t", "quote": "q", "extra": 1}]}"#,
            r#"{"found": []}"#,
            r#"{"items": [{"kind": "todo", "text": "t"}]}"#,
        ] {
            assert!(validate(1, bad, REPLY).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_same_question_is_kept_once() {
        let twice = json!({"items": [{"kind": "question", "text": "A ?", "quote": "On fait A ?", "answer": "open"}, {"kind": "question", "text": "a  ?", "quote": "On fait B ?", "answer": "open"}]});
        assert_eq!(validate(1, &twice.to_string(), "On fait A ? On fait B ?").unwrap().len(), 1);
    }

    #[test]
    fn an_open_item_with_the_same_text_or_sentence_covers_it() {
        let f = Found { text: "Prévenir Mathieu".into(), quote: "Il te reste à prévenir Mathieu.".into(), choices: vec![] };
        let row = |text: &str, body: Option<&str>| ItemRow {
            id: 1,
            kind: "later".into(),
            text: text.into(),
            short: text.into(),
            topic_id: Some(1),
            thread_id: Some(1),
            blocking: false,
            state: "open".into(),
            choice: None,
            note: None,
            choices_json: None,
            allow_other: true,
            pending_id: None,
            cmd: None,
            name: None,
            what: None,
            sudo: false,
            body: body.map(String::from),
            source_file: None,
            source_line: None,
            source_text: None,
            run_state: None,
            exit_code: None,
            log_path: None,
            closed_line: None,
            closed_fail: false,
            result_json: None,
            target_topic_id: None,
            lane: None,
            laposte_mid: None,
            owner: "person".into(),
            closed_by: None,
            origin: None,
            event_id: None,
            not_before: None,
            after_item: None,
            woken_at: None,
            created: 0,
            updated: 0,
        };
        assert!(already_open(&f, &[row("prévenir  mathieu", None)]));
        assert!(already_open(&f, &[row("Dire à Mathieu", Some("Il te reste à  prévenir Mathieu."))]));
        assert!(!already_open(&f, &[row("Renouveler le certificat", None)]));
    }

    #[test]
    fn a_turn_that_pressed_an_item_button_or_asked_in_a_dialog_is_left_alone() {
        let mut r = TurnReply::default();
        r.said("Je regarde.");
        r.tool("Bash", &json!({"command": "ls"}));
        assert_eq!(r.text, "");
        r.said("Voilà.");
        r.said("  ");
        r.said("Tu valides ?");
        assert_eq!((r.text.as_str(), r.asked), ("Voilà.\n\nTu valides ?", false));
        r.tool("mcp__nier__signal", &json!({"verb": "status", "text": "x"}));
        assert!(!r.asked, "a status line is no item");
        for (name, input) in [
            ("mcp__nier__signal", json!({"verb": "todo-for-you"})),
            ("mcp__nier__signal", json!({"verb": "question"})),
            ("mcp__nier__signal", json!({"verb": "propose-topic"})),
            ("AskUserQuestion", json!({})),
        ] {
            assert!(asks_person(name, &input), "{name} {input}");
        }
        r.tool("mcp__nier__signal", &json!({"verb": "check-this"}));
        assert!(r.asked);
        r.user_text();
        assert!(r.asked, "a message during the turn keeps what the turn already did");
        r.start(7);
        assert_eq!(r, TurnReply { started: 7, ..TurnReply::default() });
    }
}
