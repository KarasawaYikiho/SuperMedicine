//! Some gateways stream even without an explicit request. Decode only after
//! the bounded HTTP body is complete, so byte splits cannot corrupt UTF-8 and
//! no draft is ever sent to the client or saved as an accepted turn.
use super::{E, MAX_TEXT, Result, Value, assistant, blocks, json, rejected};

pub(super) fn decode(format: &str, mime: &str, bytes: &[u8]) -> Result<Value> {
    let body = std::str::from_utf8(bytes).map_err(|_| E::Incomplete)?;
    let body = body.strip_prefix('\u{feff}').unwrap_or(body);
    let mime = mime.trim().to_ascii_lowercase();
    let ndjson = matches!(
        mime.as_str(),
        "application/x-ndjson" | "application/ndjson" | "application/jsonl"
    );
    // Keep accepting complete JSON from endpoints with inaccurate headers.
    // A single NDJSON record can itself contain a complete delta or response.
    if let Ok(value) = serde_json::from_str::<Value>(body)
        && !(ndjson && value["choices"][0].get("delta").is_some())
        && !(format == "responses" && value["type"] == "response.completed")
    {
        return Ok(value);
    }
    let sse = mime == "text/event-stream"
        || [":", "data:", "event:", "id:", "retry:"]
            .iter()
            .any(|prefix| body.trim_start().starts_with(prefix));
    // EventSource accepts CR, LF and CRLF within the same stream. Normalize
    // only after joining all byte chunks so a split CRLF is one line ending.
    let normalized;
    let body = if body.contains('\r') {
        normalized = body.replace("\r\n", "\n").replace('\r', "\n");
        normalized.as_str()
    } else {
        body
    };
    let events = Events { body, sse };
    match format {
        "openai" | "openrouter" => events.chat(),
        "ollama" if !sse => events.ollama(),
        "ollama" => Err(E::Incomplete),
        "responses" => events.responses(),
        "anthropic" => events.anthropic(),
        _ => Err(E::Config),
    }
}

struct Events<'a> {
    body: &'a str,
    sse: bool,
}

/// Usage chunks are cumulative snapshots. Preserve omitted fields without
/// adding the same input, output or cache tokens more than once.
fn update_usage(total: &mut Value, usage: &Value) {
    for (key, alias) in [
        ("input_tokens", "prompt_tokens"),
        ("output_tokens", "completion_tokens"),
        ("cache_creation_input_tokens", "cache_creation_input_tokens"),
        ("cache_read_input_tokens", "cache_read_input_tokens"),
    ] {
        if let Some(value) = usage[key].as_u64().or_else(|| usage[alias].as_u64()) {
            total[key] = value.into();
        }
    }
}

fn check_id(id: &mut Option<String>, value: &Value) -> Result<()> {
    if value.is_null() {
        return Ok(());
    }
    let current = value.as_str().ok_or(E::Incomplete)?;
    if id.get_or_insert_with(|| current.to_owned()) != current {
        return Err(E::Incomplete);
    }
    Ok(())
}

impl Events<'_> {
    /// Return whether a transport-level [DONE] was received. It cannot
    /// substitute for the provider's own successful completion event.
    fn read(&self, mut push: impl FnMut(Value) -> Result<()>) -> Result<bool> {
        let mut done = false;
        let mut emit = |name: &str, data: &str| {
            if done {
                return Err(E::Incomplete);
            }
            if data.trim() == "[DONE]" && matches!(name, "" | "message") {
                done = true;
                return Ok(());
            }
            let event: Value = serde_json::from_str(data).map_err(|_| E::Incomplete)?;
            if !event.is_object()
                || rejected(&event)
                || (!matches!(name, "" | "message")
                    && event["type"] != name
                    && !(name == "chat.completion.chunk" && event["object"] == name))
            {
                return Err(E::Incomplete);
            }
            push(event)
        };
        let mut data = String::new();
        let mut name = "";
        for line in self.body.lines().chain(std::iter::once("")) {
            if !self.sse {
                if !line.trim().is_empty() {
                    emit("", line)?;
                }
            } else if line.is_empty() {
                if !data.is_empty() {
                    emit(name, &data)?;
                    data.clear();
                } else if !name.is_empty() {
                    return Err(E::Incomplete);
                }
                name = "";
            } else if !line.starts_with(':') {
                let (field, value) = line.split_once(':').unwrap_or((line, ""));
                let value = value.strip_prefix(' ').unwrap_or(value);
                match field {
                    "event" if name.is_empty() => name = value,
                    "data" => {
                        data.push_str(value);
                        data.push('\n');
                    }
                    "id" | "retry" => (),
                    _ => return Err(E::Incomplete),
                }
            }
        }
        Ok(done)
    }

    fn ollama(&self) -> Result<Value> {
        let mut text = String::new();
        let mut terminal = None;
        let mut model = None;
        let sentinel = self.read(|mut event| {
            if terminal.is_some() {
                return Err(E::Incomplete);
            }
            check_id(&mut model, &event["model"])?;
            text.push_str(super::ollama_part(&event)?);
            if text.len() > MAX_TEXT {
                return Err(E::Incomplete);
            }
            if event["done"] == true {
                event["message"] = json!({"role":"assistant","content":std::mem::take(&mut text)});
                terminal = Some(event);
            }
            Ok(())
        })?;
        if sentinel {
            return Err(E::Incomplete);
        }
        terminal.ok_or(E::Incomplete)
    }

    fn chat(&self) -> Result<Value> {
        let mut text = String::new();
        let mut stopped = false;
        let mut usage = json!({});
        let mut id = None;
        let mut usage_tail = false;
        let done = self.read(|event| {
            let choices = event["choices"].as_array().ok_or(E::Incomplete)?;
            // Azure can prefix the actual chat with prompt-filter metadata
            // whose id and object are both empty.
            if choices.is_empty()
                && id.is_none()
                && text.is_empty()
                && !stopped
                && event["prompt_filter_results"].is_array()
                && (event["id"].is_null() || event["id"] == "")
            {
                return Ok(());
            }
            if usage_tail
                || ["type", "object"].iter().any(|key| {
                    event
                        .get(*key)
                        .is_some_and(|kind| kind != "chat.completion.chunk")
                })
            {
                return Err(E::Incomplete);
            }
            check_id(&mut id, &event["id"])?;
            update_usage(&mut usage, &event["usage"]);
            if choices.is_empty() && stopped && event["usage"].is_object() {
                usage_tail = true;
                return Ok(());
            }
            let [choice] = choices.as_slice() else {
                return Err(E::Incomplete);
            };
            let delta = &choice["delta"];
            if stopped
                || choice.get("index").is_some_and(|i| i != 0)
                || rejected(choice)
                || !assistant(delta)
                || !choice["message"].is_null()
            {
                return Err(E::Incomplete);
            }
            match &delta["content"] {
                Value::Null => (),
                Value::String(part) => text.push_str(part),
                parts => text.push_str(&blocks(parts, "text")?),
            }
            if text.len() > MAX_TEXT {
                return Err(E::Incomplete);
            }
            if !choice["finish_reason"].is_null() {
                if choice["finish_reason"] != "stop" {
                    return Err(E::Incomplete);
                }
                stopped = true;
            }
            Ok(())
        })?;
        if !stopped || (self.sse && !done) {
            return Err(E::Incomplete);
        }
        Ok(json!({"choices":[{"finish_reason":"stop","message":{"content":text}}],"usage":usage}))
    }

    fn responses(&self) -> Result<Value> {
        // The final object is authoritative. Joining deltas as well would
        // duplicate text or leak an intermediate draft on a failed request.
        let mut response = None;
        let mut id = None;
        let mut sequence = None;
        self.read(|mut event| {
            let envelope = &event["response"];
            if response.is_some()
                || rejected(envelope)
                || !envelope["incomplete_details"].is_null()
                || matches!(
                    envelope["status"].as_str(),
                    Some("failed" | "incomplete" | "cancelled")
                )
                || rejected(&event["item"])
                || rejected(&event["part"])
            {
                return Err(E::Incomplete);
            }
            check_id(&mut id, &envelope["id"])?;
            check_id(&mut id, &event["response_id"])?;
            if let Some(number) = event.get("sequence_number") {
                let current = number.as_u64().ok_or(E::Incomplete)?;
                if sequence
                    .replace(current)
                    .is_some_and(|last| current <= last)
                {
                    return Err(E::Incomplete);
                }
            }
            match event["type"].as_str() {
                Some("response.completed") => response = Some(event["response"].take()),
                Some(
                    "response.created"
                    | "response.in_progress"
                    | "response.queued"
                    | "response.output_text.delta"
                    | "response.output_text.done"
                    | "response.output_text.annotation.added"
                    | "response.reasoning_text.delta"
                    | "response.reasoning_text.done"
                    | "response.reasoning_summary_text.delta"
                    | "response.reasoning_summary_text.done"
                    | "response.reasoning_summary_part.added"
                    | "response.reasoning_summary_part.done",
                ) => (),
                Some("response.output_item.added" | "response.output_item.done")
                    if matches!(
                        event["item"]["type"].as_str(),
                        Some("message" | "reasoning")
                    ) && event["item"].get("role").is_none_or(|r| r == "assistant")
                        && !matches!(
                            event["item"]["status"].as_str(),
                            Some("incomplete" | "failed")
                        )
                        && !event["item"]["content"].as_array().is_some_and(|items| {
                            items
                                .iter()
                                .any(|part| rejected(part) || part["type"] == "refusal")
                        }) => {}
                Some("response.content_part.added" | "response.content_part.done")
                    if matches!(
                        event["part"]["type"].as_str(),
                        Some("output_text" | "reasoning_text")
                    ) => {}
                _ => return Err(E::Incomplete),
            }
            Ok(())
        })?;
        response.ok_or(E::Incomplete)
    }

    fn anthropic(&self) -> Result<Value> {
        let mut text = String::new();
        let mut usage = json!({});
        let mut started = false;
        let mut ended = false;
        let mut stopped = false;
        let mut block = None;
        let mut index = 0u64;
        self.read(|event| {
            if stopped {
                return Err(E::Incomplete);
            }
            let at_index = event["index"].as_u64() == Some(index);
            match event["type"].as_str() {
                Some("ping") => (),
                Some("message_start") if !started => {
                    let message = &event["message"];
                    if message["role"] != "assistant"
                        || rejected(message)
                        || !message["stop_reason"].is_null()
                        || !message["content"].as_array().is_some_and(Vec::is_empty)
                    {
                        return Err(E::Incomplete);
                    }
                    started = true;
                    update_usage(&mut usage, &message["usage"]);
                }
                Some("content_block_start") if started && !ended && block.is_none() && at_index => {
                    let item = &event["content_block"];
                    if rejected(item) {
                        return Err(E::Incomplete);
                    }
                    block = Some(match item["type"].as_str() {
                        Some("text") => {
                            text.push_str(item["text"].as_str().ok_or(E::Incomplete)?);
                            true
                        }
                        Some("thinking" | "redacted_thinking") => false,
                        _ => return Err(E::Incomplete),
                    });
                }
                Some("content_block_delta") if at_index => {
                    let delta = &event["delta"];
                    if rejected(delta) {
                        return Err(E::Incomplete);
                    }
                    match (block, delta["type"].as_str()) {
                        (Some(true), Some("text_delta")) => {
                            text.push_str(delta["text"].as_str().ok_or(E::Incomplete)?)
                        }
                        (Some(false), Some("thinking_delta" | "signature_delta")) => (),
                        (Some(true), Some("citations_delta")) if delta["citation"].is_object() => {}
                        _ => return Err(E::Incomplete),
                    }
                }
                Some("content_block_stop") if at_index && block.take().is_some() => index += 1,
                Some("message_delta") if started && !ended && block.is_none() => {
                    let delta = &event["delta"];
                    if !delta.is_object() || rejected(delta) || !delta["stop_details"].is_null() {
                        return Err(E::Incomplete);
                    }
                    match &delta["stop_reason"] {
                        Value::Null if event["usage"].is_object() => (),
                        reason if reason == "end_turn" => ended = true,
                        _ => return Err(E::Incomplete),
                    }
                    update_usage(&mut usage, &event["usage"]);
                }
                Some("message_stop") if ended => stopped = true,
                _ => return Err(E::Incomplete),
            }
            if text.len() > MAX_TEXT {
                return Err(E::Incomplete);
            }
            Ok(())
        })?;
        if !stopped {
            return Err(E::Incomplete);
        }
        Ok(json!({"stop_reason":"end_turn","content":[{"type":"text","text":text}],"usage":usage}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(format: &str, body: &str) -> Result<String> {
        let data = decode(format, "text/event-stream", body.as_bytes())?;
        super::super::parse(format, &data)
    }

    #[test]
    fn native_ollama_needs_one_unambiguous_completion_and_public_text() {
        let native = |body: &str| {
            let data = decode("ollama", "application/x-ndjson", body.as_bytes())?;
            super::super::parse("ollama", &data)
        };
        let part =
            r#"{"message":{"role":"assistant","content":"public"},"done":false,"model":"a"}"#;
        let end = r#"{"done":true,"done_reason":"stop","model":"a"}"#;
        let legacy = r#"{"done":true,"prompt_eval_count":3,"eval_count":1}"#;
        assert_eq!(native(&format!("{part}\r\n{legacy}")).unwrap(), "public");
        assert_eq!(native(&format!("{part}\n{end}")).unwrap(), "public");
        for invalid in [
            part.to_owned(),
            end.to_owned(),
            format!("{part}\n{end}\n{part}"),
            format!("{part}\n{end}\n{end}"),
            format!("{part}\n[DONE]"),
            format!("{part}\n{end}\n[DONE]"),
            format!("{part}\n{}", end.replace("stop", "length")),
            format!("{part}\n{}", end.replace("stop", "load")),
            format!("{part}\n{}", end.replace("\"a\"", "\"b\"")),
            format!(
                "{part}\n{}",
                legacy.replace("\"eval_count\":1", "\"eval_count\":0")
            ),
            format!("{}\n{end}", part.replace("public", "<think>private")),
            format!("{}\n{end}", part.replace("assistant", "user")),
            format!("{}\n{end}", part.replace("\"a\"", "\"a:cloud\"")),
            format!(
                "{}\n{end}",
                part.replace("\"content\":", "\"tool_calls\":[{}],\"content\":")
            ),
            format!(
                "{}\n{end}",
                part.replace("\"content\":", "\"refusal\":\"no\",\"content\":")
            ),
            format!("{part}\n{{\"done\":true}}"),
            format!("{part}\n{{\"done\":true,\"done_reason\":\"stop\",\"error\":\"private\"}}"),
        ] {
            assert_eq!(native(&invalid), Err(E::Incomplete), "{invalid}");
        }
    }

    #[test]
    fn native_ollama_checks_provenance_on_json_and_every_ndjson_record() {
        let native = |mime: &str, body: &str| {
            let data = decode("ollama", mime, body.as_bytes())?;
            super::super::parse("ollama", &data)
        };
        let mut part = json!({
            "model":"my-cloud-model:latest","cloud":false,"details":{"is_remote":false},
            "message":{"role":"assistant","content":"public"},"done":false
        });
        let end = json!({"done":true,"done_reason":"stop"});
        let mut full = part.clone();
        full["done"] = true.into();
        full["done_reason"] = "stop".into();
        let stream = |first: &Value, last: &Value| {
            native("application/x-ndjson", &format!("{first}\n{last}"))
        };
        assert_eq!(
            native("application/json", &full.to_string()).unwrap(),
            "public"
        );
        assert_eq!(stream(&part, &end).unwrap(), "public");
        for marker in [
            json!({"remote":true}),
            json!({"is_remote":true}),
            json!({"cloud":true}),
            json!({"is_cloud":true}),
            json!({"parent_model":"model:70b-cloud"}),
            json!({"details":{"is_remote":true}}),
            json!({"details":{"remote_host":"private.invalid"}}),
            json!({"details":{"parent_model":"model:cloud"}}),
            json!({"details":{"model":"other:cloud"}}),
        ] {
            let marked = |mut record: Value| {
                record
                    .as_object_mut()
                    .unwrap()
                    .extend(marker.as_object().unwrap().clone());
                record
            };
            assert_eq!(
                native("application/json", &marked(full.clone()).to_string()),
                Err(E::Incomplete)
            );
            assert_eq!(stream(&marked(part.clone()), &end), Err(E::Incomplete));
            assert_eq!(stream(&part, &marked(end.clone())), Err(E::Incomplete));
        }
        part["details"] = json!({"parent_model":"cloud-team/model:latest"});
        assert_eq!(stream(&part, &end).unwrap(), "public");
    }

    #[test]
    fn comments_metadata_and_multiline_data_are_not_model_text() {
        let body = concat!(
            "\u{feff}: keepalive\r\nid: 1\r\nretry: 2000\r\n",
            "data: {\"choices\":[\r\n",
            "data: {\"delta\":{\"reasoning_content\":\"private\",\"content\":\"public\"},\r\n",
            "data: \"finish_reason\":\"stop\"}]}\r\n\r\n",
            "data:[DONE]\r\n\r\n: ignored\r\n",
        );
        assert_eq!(parse("openai", body).unwrap(), "public");
        assert_eq!(
            decode("openai", "text/event-stream", b"data: \xff"),
            Err(E::Incomplete)
        );
    }

    #[test]
    fn chat_needs_both_stop_and_done_and_must_have_one_safe_assistant_choice() {
        let start = "data: {\"choices\":[{\"delta\":{\"content\":\"draft\"}}]}\n\n";
        let stop = "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n";
        let done = "data: [DONE]\n\n";
        for body in [
            format!("{start}{done}"),
            format!("{start}{stop}"),
            format!("{start}{stop}{done}{start}"),
            format!("{start}{stop}{start}{done}"),
            format!("{start}event: error\ndata: {{\"message\":\"private\"}}\n\n{stop}{done}"),
            format!("{start}data: {{\"error\":{{\"message\":\"private\"}}}}\n\n{stop}{done}"),
            format!("{start}data: {{\n\n{stop}{done}"),
            format!("{start}{}{done}", stop.replace("stop", "length")),
            format!("{start}{}{done}", stop.replace("stop", "content_filter")),
            format!(
                "{}{}{stop}{done}",
                start.replace("draft", "<thi"),
                start.replace("draft", "nk>hidden")
            ),
            format!(
                "{}{stop}{done}",
                start.replace("draft", &"x".repeat(MAX_TEXT + 1))
            ),
        ] {
            assert_eq!(parse("openai", &body), Err(E::Incomplete));
        }
        for choices in [
            json!([{"delta":{}},{"delta":{}}]),
            json!([{"index":1,"delta":{}}]),
            json!([{"delta":{"role":"user"}}]),
            json!([{"delta":{"tool_calls":[{}]}}]),
            json!([{"delta":{"function_call":{}}}]),
            json!([{"delta":{"refusal":"no"}}]),
        ] {
            let extra = json!({"choices":choices});
            assert_eq!(
                parse("openai", &format!("{start}data: {extra}\n\n{stop}{done}")),
                Err(E::Incomplete)
            );
        }
    }

    #[test]
    fn responses_must_finish_without_a_refusal_error_or_tool_call() {
        let completed = "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output_text\":\"public\"}}\n\n";
        for event in [
            json!({"type":"response.refusal.delta","delta":"no"}),
            json!({"type":"response.failed"}),
            json!({"type":"response.incomplete"}),
            json!({"type":"response.output_item.added","item":{"type":"function_call"}}),
            json!({"type":"response.content_part.added","part":{"type":"refusal"}}),
            json!({"type":"response.output_item.done","item":{"type":"message","role":"assistant","content":[{"type":"refusal"}]}}),
            json!({"type":"response.created","response":{"status":"incomplete"}}),
            json!({"type":"response.in_progress","response":{"error":{"message":"private"}}}),
        ] {
            assert_eq!(
                parse("responses", &format!("data: {event}\n\n{completed}")),
                Err(E::Incomplete)
            );
        }
        assert_eq!(
            parse(
                "responses",
                r#"data: {"type":"response.output_text.done","text":"draft"}"#
            ),
            Err(E::Incomplete)
        );
    }

    #[test]
    fn responses_reject_spliced_events_reordered_sequences_and_commentary_only() {
        let start = json!({"type":"response.created","sequence_number":4,"response":{"id":"r1","status":"in_progress"}});
        let end = json!({"type":"response.completed","sequence_number":5,"response":{"id":"r1","status":"completed","output_text":"public"}});
        assert_eq!(
            parse("responses", &format!("data: {start}\n\ndata: {end}\n\n")).unwrap(),
            "public"
        );
        for changes in [
            end.to_string().replace("r1","r2"),
            end.to_string().replace(":5",":4"),
            end.to_string().replace(":5",":3"),
            json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"private"}]}]}}).to_string(),
        ] {
            assert_eq!(parse("responses",&format!("data: {start}\n\ndata: {changes}\n\n")),Err(E::Incomplete));
        }
    }

    #[test]
    fn anthropic_requires_ordered_blocks_end_turn_and_message_stop() {
        let body = r#"data: {"type":"message_start","message":{"role":"assistant","content":[]}}

data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":"public"}}

data: {"type":"content_block_stop","index":0}

data: {"type":"message_delta","delta":{"stop_reason":"end_turn"}}

data: {"type":"message_stop"}

"#;
        assert_eq!(parse("anthropic", body).unwrap(), "public");
        for invalid in [
            body.replace("end_turn", "max_tokens"),
            body.replace("message_stop", "ping"),
            body.replace("\"type\":\"text\"", "\"type\":\"tool_use\""),
            body.replace("content_block_stop", "ping"),
            body.replace("\"index\":0", "\"index\":1"),
            body.replace(
                "\"stop_reason\":\"end_turn\"",
                "\"stop_reason\":\"end_turn\",\"stop_details\":{\"type\":\"refusal\"}",
            ),
            body.replace("end_turn", "tool_use"),
            body.replace("end_turn", "refusal"),
        ] {
            assert_eq!(parse("anthropic", &invalid), Err(E::Incomplete));
        }
    }
}
