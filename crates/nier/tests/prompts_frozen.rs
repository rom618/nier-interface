#[test]
fn the_auto_items_prompt_is_byte_identical_to_the_frozen_copy() {
    let reply = "J'ai corrig\u{e9} le bug {list} {reply}.\n\nTu veux que je **d\u{e9}ploie** ? A) oui, B) non.\nIl te reste \u{e0} pr\u{e9}venir Mathieu.";
    let open = vec![(93, "later".to_string(), "Renouveler le certificat".to_string()), (94, "question".to_string(), "Quoi {topic} ?".to_string())];
    let p = nier::services::auto_items::prompt(reply, &open, "nier-interface {max_items}");
    assert_eq!(p, include_str!("fixtures/auto_items_prompt.txt"));
}

#[cfg(unix)]
#[test]
fn the_linux_worker_texts_are_byte_identical_to_the_frozen_copy() {
    use nier::services::bootstrap::{layout_paragraph, tool_notes};
    let text = format!("{}\n{}\n{}\n", layout_paragraph("/t/topics/12", "/c/scratch/12", "/c/repos"), tool_notes(true), tool_notes(false));
    assert_eq!(text, include_str!("fixtures/bootstrap_texts.txt"));
}
