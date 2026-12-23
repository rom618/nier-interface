use super::uclient::{InternalCaller, encode_query};
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

pub fn tools() -> Value {
    json!([
        {
            "name": "signal",
            "description": "Press a Nier interface button so the user's screen shows your state. verb: status, done, question, blocked, problem, and the other registered verbs. text: one short line for the user. To ask the user questions with options, use AskUserQuestion as usual: Nier shows it as the same form. What waits for the user lives as an item (question, run-script): never restate open items in your replies, at most one line \"N open items\"; close an item of this topic with item-done as soon as it is done, even one another thread or an earlier session created (it cannot close imported TODO lines still open in their file, La Poste messages, items of another topic or a question the user created); use item-done with the reason for a question or check of yours that became obsolete: it is withdrawn, and nothing changes if the user already answered. Withdraw the same way a script item you no longer need that never ran, and keep a script's file while its item is open (a script that ran is closed by the user, not by you). todo-for-you is only for a step the user asked to be reminded of, or put off with nothing else left to do: by default work with a step only he can do stays yours, you do the rest and ask for that step in the chat while he is there. Your own next steps (to test, to finish, to propose) go in your task list when you have one, or with todo-for-me when they must outlive this session, shown with the topic's tasks and not in the user's Later list. A to-do of yours that must wait gets data.not_before (a date) or data.after_item (an item id; items can form a chain): Nier marks it due and starts you when that comes; change it with todo-wait. Without one, nothing brings it back. propose-split data: {parts: [{name, goal?, threads?: [ids of this topic's threads that move whole], range?: {thread_id, from_event, to_event?}}]}, a range moves the messages of one thread from that event id to to_event or to the end into a new thread of the part. propose-kind data: {kind: area or task, topic?: id or exact name of another topic (topic_list), default this topic}; the card names the target topic and nothing changes before the user accepts. task-add (text: the task in the user's words; data {status?, progress? 0 to 5, note?}) and task-update (data {id: the task number, status? todo|run|done|removed, progress?, note?, text?}) keep the task list the user sees, for engines without task tools; the answer gives the task number.",
            "inputSchema": {"type": "object", "properties": {"verb": {"type": "string"}, "text": {"type": "string"}, "data": {"type": "object"}}, "required": ["verb", "text"]},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}
        },
        {
            "name": "history_search",
            "description": "Search the earlier conversation of this topic. Returns the matching messages in time order, each as #<event id> (seq <seq>, <UTC time>, <kind>) followed by its full text (clipped at 2000 characters and ending in ... when longer). Quote from it directly. Use history_event with the event id to read one message in full (up to 8000 characters).",
            "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}, "limit": {"type": "integer"}}, "required": ["query"]},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        },
        {
            "name": "history_event",
            "description": "Read one message of this topic's conversation in full (up to 8000 characters) by the event id that history_search printed after the #.",
            "inputSchema": {"type": "object", "properties": {"id": {"type": "integer"}}, "required": ["id"]},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        },
        {
            "name": "topic_items",
            "description": "List the open later and check items of this topic (id, kind, text; \"yours\" marks your own to-dos, the others are the user's). Close one, whichever thread or session created it, once finished, with signal verb item-done, data {\"id\": <id>}. Do not restate them in your replies: at most one line \"N open items\".",
            "inputSchema": {"type": "object", "properties": {}},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        },
        {
            "name": "topic_list",
            "description": "List the user's active topics (id, name, slot, kind, goal) so you can find the one a request names, by name or by its slot number. Used in the Chat conversation with signal verb propose-route; from a topic, talk to another topic with message_topic.",
            "inputSchema": {"type": "object", "properties": {}},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        },
        {
            "name": "message_topic",
            "description": "Send a message to the agent of another topic, now: \"tell the <name> topic\", \"ask the session in slot N\", \"send it to slot N\". Give topic (id or exact name, from topic_list) or slot (1 to 20), optionally thread (an id of that topic; default its most recently active open thread), and text. The message lands in that conversation at once (the person sees it there, marked as from you), its agent is started if asleep and reads it, and it can answer you the same way. Answers arrive as a new message in your conversation. Do not answer a plain acknowledgement; 10 agent messages per thread per 10 minutes at most. Use a later item there (nier skill, items.add, owner agent) only for work that should wait until that topic next runs on its own.",
            "inputSchema": {"type": "object", "properties": {"topic": {"type": ["string", "integer"]}, "slot": {"type": "integer"}, "thread": {"type": "integer"}, "text": {"type": "string"}}, "required": ["text"]},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false}
        },
        {
            "name": "search_all",
            "description": "Search every topic's conversations at once (private topics excepted) when you do not know which topic holds something: \"where is the conversation about X\". Each word matches as a word prefix. Returns topics whose name and goal hold every word, then sessions whose title or first messages hold them, then matching messages by relevance then date, one per line: topic › thread, UTC date, [archived] when archived, the snippet with matched words in brackets, and #<event id>. Answer with the topic and thread names; history_event only reads messages of this topic.",
            "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}, "limit": {"type": "integer"}}, "required": ["query"]},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        }
    ])
}

fn hit_text(h: &Value) -> String {
    format!("#{} (seq {}, {}, {})\n{}", h["event_id"], h["seq"], h["when"].as_str().unwrap_or(""), h["kind"].as_str().unwrap_or(""), h["text"].as_str().unwrap_or(""))
}

fn all_hit_text(h: &Value) -> String {
    let place = match h["thread_title"].as_str() {
        Some(t) => format!("{} › {}", h["topic_name"].as_str().unwrap_or(""), t),
        None => format!("topic {}", h["topic_name"].as_str().unwrap_or("")),
    };
    let when = h["ts"].as_i64().map(crate::services::conversation::format_utc).unwrap_or_default();
    let archived = if h["archived"] == true { " [archived]" } else { "" };
    let what = match h["kind"].as_str().unwrap_or("") {
        "message" => format!("#{}", h["event_id"]),
        "session" => format!("session {}", h["transcript_id"]),
        _ => format!("topic id {}", h["topic_id"]),
    };
    format!("{place} ({when}){archived} {what}: {}", h["snippet"].as_str().unwrap_or("").replace('\n', " "))
}

fn signal_reply(v: &Value) -> String {
    if let Some(n) = v.get("task_id").and_then(Value::as_i64) {
        return format!("task #{n}");
    }
    match (v.get("item_id").and_then(Value::as_i64), v.get("wait").and_then(Value::as_str)) {
        (Some(id), Some(wait)) => format!("shown to the user; item #{id}: {wait}"),
        _ => "shown to the user".into(),
    }
}

fn text_result(text: String, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

pub async fn call_tool(name: &str, args: &Value, caller: &dyn InternalCaller) -> Value {
    match name {
        "signal" => {
            let body = json!({"verb": args.get("verb"), "text": args.get("text"), "data": args.get("data")});
            match caller.call("POST", "/internal/button", Some(body)).await {
                Ok((200, v)) => text_result(signal_reply(&v), false),
                Ok((status, v)) => text_result(format!("not accepted ({status}): {}", v.get("error").and_then(Value::as_str).unwrap_or("")), true),
                Err(e) => text_result(format!("nier is not reachable: {e}"), true),
            }
        }
        "history_search" => {
            let query = args.get("query").and_then(Value::as_str).unwrap_or("");
            let mut path = format!("/internal/history?q={}", encode_query(query));
            if let Some(limit) = args.get("limit").and_then(Value::as_i64) {
                path.push_str(&format!("&limit={limit}"));
            }
            match caller.call("GET", &path, None).await {
                Ok((200, v)) => {
                    let lines: Vec<String> = v["hits"].as_array().map(|hits| hits.iter().map(hit_text).collect()).unwrap_or_default();
                    text_result(if lines.is_empty() { "no matches".into() } else { lines.join("\n\n") }, false)
                }
                Ok((status, _)) => text_result(format!("search failed ({status})"), true),
                Err(e) => text_result(format!("nier is not reachable: {e}"), true),
            }
        }
        "search_all" => {
            let query = args.get("query").and_then(Value::as_str).unwrap_or("");
            let mut path = format!("/internal/search-all?q={}", encode_query(query));
            if let Some(limit) = args.get("limit").and_then(Value::as_i64) {
                path.push_str(&format!("&limit={limit}"));
            }
            match caller.call("GET", &path, None).await {
                Ok((200, v)) => {
                    let lines: Vec<String> = v["hits"].as_array().map(|hits| hits.iter().map(all_hit_text).collect()).unwrap_or_default();
                    text_result(if lines.is_empty() { "no matches".into() } else { lines.join("\n") }, false)
                }
                Ok((status, _)) => text_result(format!("search failed ({status})"), true),
                Err(e) => text_result(format!("nier is not reachable: {e}"), true),
            }
        }
        "history_event" => {
            let Some(id) = args.get("id").and_then(Value::as_i64) else { return text_result("id is required".into(), true) };
            match caller.call("GET", &format!("/internal/history/event?id={id}"), None).await {
                Ok((200, v)) => text_result(hit_text(&v["event"]), false),
                Ok((404, _)) => text_result("no such message in this topic".into(), true),
                Ok((status, _)) => text_result(format!("read failed ({status})"), true),
                Err(e) => text_result(format!("nier is not reachable: {e}"), true),
            }
        }
        "topic_items" => match caller.call("GET", "/internal/items", None).await {
            Ok((200, v)) => {
                let lines: Vec<String> = v["items"].as_array().map(|items| items.iter().map(|i| format!("#{} [{}{}{}] {}", i["id"], i["kind"].as_str().unwrap_or(""), if i["owner"] == "agent" { ", yours" } else { "" }, i["wait"].as_str().map(|w| format!(", {w}")).unwrap_or_default(), i["text"].as_str().unwrap_or(""))).collect()).unwrap_or_default();
                text_result(if lines.is_empty() { "no open items".into() } else { lines.join("\n") }, false)
            }
            Ok((status, _)) => text_result(format!("listing failed ({status})"), true),
            Err(e) => text_result(format!("nier is not reachable: {e}"), true),
        },
        "topic_list" => match caller.call("GET", "/internal/topics", None).await {
            Ok((200, v)) => {
                let lines: Vec<String> = v["topics"]
                    .as_array()
                    .map(|ts| ts.iter().map(|t| format!("#{} {}{} [{}]{}", t["id"], t["name"].as_str().unwrap_or(""), t["slot"].as_i64().map(|s| format!(" (slot {s})")).unwrap_or_default(), t["kind"].as_str().unwrap_or(""), t["goal"].as_str().filter(|g| !g.is_empty()).map(|g| format!(": {g}")).unwrap_or_default())).collect())
                    .unwrap_or_default();
                text_result(if lines.is_empty() { "no topics".into() } else { lines.join("\n") }, false)
            }
            Ok((status, _)) => text_result(format!("listing failed ({status})"), true),
            Err(e) => text_result(format!("nier is not reachable: {e}"), true),
        },
        "message_topic" => {
            let body = json!({"topic": args.get("topic"), "slot": args.get("slot"), "thread": args.get("thread"), "text": args.get("text").and_then(Value::as_str).unwrap_or("")});
            match caller.call("POST", "/internal/message", Some(body)).await {
                Ok((200, v)) => text_result(
                    format!("sent to {} > {} (topic {}, thread {}, message #{}); its agent reads it now, and an answer comes back here as a message", v["topic_name"].as_str().unwrap_or(""), v["thread_title"].as_str().unwrap_or(""), v["topic_id"], v["thread_id"], v["event_id"]),
                    false,
                ),
                Ok((status, v)) => text_result(format!("not sent ({status}): {}", v.get("error").and_then(Value::as_str).unwrap_or("")), true),
                Err(e) => text_result(format!("nier is not reachable: {e}"), true),
            }
        }
        other => text_result(format!("unknown tool {other}"), true),
    }
}

pub async fn handle(msg: &Value, caller: &dyn InternalCaller) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let reply = |result: Value| id.clone().map(|id| json!({"jsonrpc": "2.0", "id": id, "result": result}));
    match method {
        "initialize" => reply(json!({
            "protocolVersion": msg.pointer("/params/protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "nier", "version": env!("CARGO_PKG_VERSION")}
        })),
        "tools/list" => reply(json!({"tools": tools()})),
        "tools/call" => {
            let name = msg.pointer("/params/name").and_then(Value::as_str).unwrap_or("");
            let args = msg.pointer("/params/arguments").cloned().unwrap_or(Value::Null);
            reply(call_tool(name, &args, caller).await)
        }
        _ => id.map(|id| json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "unknown method"}})),
    }
}

pub async fn serve<R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin>(reader: R, mut writer: W, caller: &dyn InternalCaller) -> std::io::Result<()> {
    let mut lines = reader.lines();
    while let Some(line) = lines.next_line().await? {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(out) = handle(&msg, caller).await {
            writer.write_all(format!("{out}\n").as_bytes()).await?;
            writer.flush().await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signal_answer_names_a_task_number_or_says_shown() {
        assert_eq!(signal_reply(&json!({"shown": true, "task_id": 4})), "task #4");
        assert_eq!(signal_reply(&json!({"shown": true})), "shown to the user");
    }

    #[test]
    fn the_tool_notes_say_not_to_restate_open_items() {
        let tools = tools();
        let desc = |i: usize| tools[i]["description"].as_str().unwrap().to_string();
        assert!(desc(0).contains("never restate open items") && desc(0).contains("item-done"));
        assert!(desc(0).contains("another thread or an earlier session created") && desc(0).contains("cannot close imported TODO lines") && desc(0).contains("a script item you no longer need that never ran"));
        assert!(desc(0).contains("threads?: [ids") && desc(0).contains("range?: {thread_id, from_event, to_event?}"));
        assert!(desc(3).contains("at most one line"));
        assert!(desc(0).contains("todo-for-me") && desc(0).contains("not in the user's Later list") && desc(3).contains("\"yours\" marks your own to-dos"));
        assert!(desc(0).contains("propose-kind data: {kind: area or task, topic?: id or exact name of another topic"));
    }

    #[test]
    fn every_tool_declares_its_annotations() {
        for tool in tools().as_array().unwrap() {
            let a = &tool["annotations"];
            assert!(a.is_object(), "{}", tool["name"]);
            if tool["name"] == "signal" || tool["name"] == "message_topic" {
                assert!(
                    a["readOnlyHint"] == false
                        && a["destructiveHint"] == false
                        && a["openWorldHint"] == false
                );
            } else {
                assert!(a["readOnlyHint"] == true, "{}", tool["name"]);
            }
        }
    }

    #[tokio::test]
    async fn without_the_worker_env_the_tools_list_still_answers() {
        let caller = super::super::uclient::MissingEnv("NIER_WORKER_TOKEN is not set".into());
        let list = handle(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            &caller,
        )
        .await
        .unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 7);
        let call = handle(
            &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "topic_items", "arguments": {}}}),
            &caller,
        )
        .await
        .unwrap();
        assert_eq!(call["result"]["isError"], true);
        assert!(
            call["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("NIER_WORKER_TOKEN is not set")
        );
    }
}
