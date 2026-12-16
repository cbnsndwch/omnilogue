use super::composition::{Composition, ContextKind};
use super::hashing::message_hash;
use super::{build_api_view, MessageSource};
use serde_json::{json, Value};

fn transcript(lines: &[Value]) -> String {
    lines
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

fn source_lines(source: &MessageSource) -> Vec<usize> {
    match source {
        MessageSource::Blob { line } => vec![*line],
        MessageSource::Lines { lines } => lines.clone(),
        MessageSource::Unresolved { .. } => Vec::new(),
    }
}

#[test]
fn message_hash_matches_claude_code() {
    // Reference: Python json.dumps(sort_keys=True, separators=(",", ":"),
    // ensure_ascii=False) | sha256, which reproduces Claude Code's tail hashes.
    let content = json!([{"type": "text", "text": "привет \"мир\"\n", "n": 1, "cache": null}]);
    assert_eq!(
        message_hash("user", &content),
        "e1c178f781a5c7d3919f075a17081850562e987dd0170a404db150c5ced04d34"
    );
}

fn recorded_transcript() -> String {
    let first = json!([{"type": "text", "text": "hello there friend\n\nhook says something long"}]);
    let turn = json!([
        {"type": "thinking", "thinking": "let me look"},
        {"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {"command": "ls"}}
    ]);
    let result =
        json!([{"type": "tool_result", "tool_use_id": "toolu_1", "content": "file-a file-b"}]);
    let queued = json!([{"type": "text", "text": "queued message long text"}]);
    let h1 = message_hash("user", &first);
    let h2 = message_hash("user", &queued);
    transcript(&[
        json!({"type": "api-request-shape", "shapeHash": "s1", "shape": {"system": []}}),
        json!({"type": "user", "uuid": "u1", "parentUuid": null, "timestamp": "2026-01-01T00:00:00Z",
               "message": {"role": "user", "content": "hello there friend"}}),
        json!({"type": "attachment", "uuid": "a1", "parentUuid": "u1", "timestamp": "2026-01-01T00:00:01Z",
               "attachment": {"type": "hook_success", "hookName": "UserPromptSubmit"},
               "rendered": [{"content": "hook says something long"}]}),
        json!({"type": "api-request-blob", "hash": h1, "message": {"role": "user", "content": first}}),
        json!({"type": "api-request", "id": "R1", "keep": 0, "tail": [h1], "shapeHash": "s1",
               "timestamp": "2026-01-01T00:00:02Z", "params": {"model": "m"}}),
        json!({"type": "assistant", "uuid": "x1", "parentUuid": "a1", "requestRef": "R1", "requestId": "req_1",
               "message": {"id": "msg_1", "role": "assistant", "content": [turn[0]]}}),
        json!({"type": "assistant", "uuid": "x2", "parentUuid": "x1", "requestRef": "R1", "requestId": "req_1",
               "message": {"id": "msg_1", "role": "assistant", "content": [turn[1]], "stop_reason": "tool_use"}}),
        json!({"type": "user", "uuid": "u2", "parentUuid": "x2", "timestamp": "2026-01-01T00:00:05Z",
               "message": {"role": "user", "content": result}}),
        json!({"type": "queue-operation", "operation": "remove", "timestamp": "2026-01-01T00:00:06Z",
               "content": "queued message long text"}),
        json!({"type": "mode", "mode": "default"}),
        json!({"type": "api-request", "id": "R2", "base": "R1", "keep": 1, "timestamp": "2026-01-01T00:00:07Z",
               "tail": [message_hash("assistant", &turn), message_hash("user", &result), h2]}),
        json!({"type": "api-request-blob", "hash": h2, "message": {"role": "user", "content": queued}}),
        json!({"type": "assistant", "uuid": "x3", "parentUuid": "u2", "requestRef": "R2",
               "message": {"id": "msg_2", "role": "assistant", "content": [{"type": "text", "text": "done"}]}}),
        json!({"type": "system", "uuid": "s9", "subtype": "stop_hook_summary", "content": "stop hook ran fine"}),
    ])
}

#[test]
fn recorded_requests_resolve_tail_messages_to_their_lines() {
    let view = build_api_view(&recorded_transcript());
    assert!(view.recorded);
    assert_eq!(view.shapes.len(), 1);
    assert_eq!(view.requests.len(), 2);

    let first = &view.requests[0];
    assert_eq!(first.new_messages.len(), 1);
    assert_eq!(source_lines(&first.new_messages[0].source), vec![4]);

    let second = &view.requests[1];
    assert_eq!((second.keep, second.total_messages), (1, 4));
    let sources: Vec<Vec<usize>> = second
        .new_messages
        .iter()
        .map(|m| source_lines(&m.source))
        .collect();
    assert_eq!(sources, vec![vec![6, 7], vec![8], vec![12]]);
    let indices: Vec<usize> = second.new_messages.iter().map(|m| m.index).collect();
    assert_eq!(indices, vec![1, 2, 3]);
}

#[test]
fn responses_and_inputs_attach_to_their_request() {
    let view = build_api_view(&recorded_transcript());
    let first = &view.requests[0];
    let response = first.response.as_ref().expect("response");
    assert_eq!(response.lines, vec![6, 7]);
    assert_eq!(response.content.len(), 2);
    assert_eq!(response.stop_reason.as_deref(), Some("tool_use"));
    let inputs: Vec<(usize, Option<bool>)> = first
        .inputs
        .iter()
        .map(|s| (s.line, s.in_request))
        .collect();
    assert_eq!(inputs, vec![(2, Some(true)), (3, Some(true))]);
    assert_eq!(first.inputs[1].kind, "attachment:hook_success");
    assert_eq!(first.inputs[1].label.as_deref(), Some("UserPromptSubmit"));

    let second: Vec<(usize, Option<bool>)> = view.requests[1]
        .inputs
        .iter()
        .map(|s| (s.line, s.in_request))
        .collect();
    assert_eq!(second, vec![(8, Some(true)), (9, Some(true))]);
}

#[test]
fn lines_outside_every_request_are_listed() {
    let view = build_api_view(&recorded_transcript());
    let left: Vec<(usize, &str)> = view
        .unattributed
        .iter()
        .map(|s| (s.line, s.kind.as_str()))
        .collect();
    assert_eq!(left, vec![(10, "mode"), (14, "system:stop_hook_summary")]);
}

#[test]
fn unknown_tail_hash_stays_visible_as_unresolved() {
    let text =
        transcript(&[json!({"type": "api-request", "id": "R1", "keep": 0, "tail": ["abc"]})]);
    let view = build_api_view(&text);
    assert!(matches!(
        &view.requests[0].new_messages[0].source,
        MessageSource::Unresolved { hash } if hash == "abc"
    ));
}

/// Request id, send time, input lines, response lines.
type RequestSummary<'a> = (&'a str, Option<&'a str>, Vec<usize>, Vec<usize>);

#[test]
fn requests_are_inferred_from_responses_without_records() {
    let text = transcript(&[
        json!({"type": "user", "uuid": "u1", "timestamp": "2026-01-01T00:00:00Z",
               "message": {"role": "user", "content": "first prompt here"}}),
        json!({"type": "assistant", "uuid": "x1", "parentUuid": "u1", "requestId": "req_1",
               "message": {"id": "msg_1", "role": "assistant", "content": [{"type": "text", "text": "a"}]}}),
        json!({"type": "assistant", "uuid": "x2", "parentUuid": "x1", "requestId": "req_1",
               "message": {"id": "msg_1", "role": "assistant", "content": [{"type": "text", "text": "b"}]}}),
        json!({"type": "user", "uuid": "u2", "parentUuid": "x2", "timestamp": "2026-01-01T00:01:00Z",
               "message": {"role": "user", "content": "second prompt here"}}),
        json!({"type": "assistant", "uuid": "x3", "parentUuid": "u2", "requestId": "req_2",
               "message": {"id": "msg_2", "role": "assistant", "content": [{"type": "text", "text": "c"}]}}),
    ]);
    let view = build_api_view(&text);
    assert!(!view.recorded);
    let summary: Vec<RequestSummary> = view
        .requests
        .iter()
        .map(|r| {
            (
                r.id.as_str(),
                r.timestamp.as_deref(),
                r.inputs.iter().map(|s| s.line).collect(),
                r.response
                    .as_ref()
                    .map(|x| x.lines.clone())
                    .unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            ("req_1", Some("2026-01-01T00:00:00Z"), vec![1], vec![2, 3]),
            ("req_2", Some("2026-01-01T00:01:00Z"), vec![4], vec![5]),
        ]
    );
    assert!(view.requests[0].inputs[0].in_request.is_none());
    assert!(view.unattributed.is_empty());
}

#[test]
fn resumed_session_infers_requests_for_responses_written_before_recording() {
    let prompt = json!([{"type": "text", "text": "new prompt"}]);
    let h = message_hash("user", &prompt);
    let text = transcript(&[
        json!({"type": "user", "uuid": "u1", "timestamp": "2026-01-01T00:00:00Z",
               "message": {"role": "user", "content": "old prompt"}}),
        json!({"type": "assistant", "uuid": "x1", "parentUuid": "u1", "requestId": "req_old",
               "message": {"id": "msg_1", "role": "assistant", "content": [{"type": "text", "text": "a"}]}}),
        json!({"type": "assistant", "uuid": "x2", "parentUuid": "x1",
               "message": {"id": "msg_err", "model": "<synthetic>", "role": "assistant",
                           "content": [{"type": "text", "text": "API Error"}]}}),
        json!({"type": "api-request-blob", "hash": h, "message": {"role": "user", "content": prompt}}),
        json!({"type": "api-request", "id": "R1", "keep": 0, "tail": [h],
               "timestamp": "2026-01-02T00:00:00Z"}),
        json!({"type": "assistant", "uuid": "x3", "parentUuid": "x2", "requestRef": "R1",
               "requestId": "req_new",
               "message": {"id": "msg_2", "role": "assistant", "content": [{"type": "text", "text": "b"}]}}),
    ]);
    let view = build_api_view(&text);
    assert!(view.recorded);
    let summary: Vec<(&str, Option<usize>, Vec<usize>)> = view
        .requests
        .iter()
        .map(|r| {
            (
                r.id.as_str(),
                r.line,
                r.response
                    .as_ref()
                    .map(|x| x.lines.clone())
                    .unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![("req_old", None, vec![2]), ("R1", Some(5), vec![6])]
    );
    let left: Vec<usize> = view.unattributed.iter().map(|s| s.line).collect();
    assert_eq!(left, vec![3]);
}

#[test]
fn input_lines_carry_their_full_content_kind_and_message() {
    let view = build_api_view(&recorded_transcript());
    let hook = &view.requests[0].inputs[1];
    assert_eq!(hook.found_in, Some(0));
    assert_eq!(hook.content, json!("hook says something long"));

    let second = &view.requests[1].inputs;
    let result = &second[0];
    assert_eq!(result.kind, "user:tool_result");
    assert_eq!(result.tool_use_id.as_deref(), Some("toolu_1"));
    assert_eq!(result.found_in, Some(2));
    assert_eq!(result.content[0]["content"], json!("file-a file-b"));
    let queued = &second[1];
    assert_eq!(queued.found_in, Some(3));
    assert_eq!(queued.content, json!("queued message long text"));
}

#[test]
fn a_line_with_no_text_shows_its_whole_record() {
    let view = build_api_view(&recorded_transcript());
    let mode = &view.unattributed[0];
    assert!(mode.record);
    assert_eq!(mode.content["mode"], json!("default"));
    assert!(!view.requests[0].inputs[0].record);
}

#[test]
fn results_of_parallel_calls_feed_the_next_request() {
    // Parallel calls are written call, result, call, result: the results
    // sit between the lines of the response that made the calls.
    let call = |id: &str| json!([{"type": "tool_use", "id": id, "name": "Read", "input": {}}]);
    let result = |id: &str| json!([{"type": "tool_result", "tool_use_id": id, "content": "ok"}]);
    let text = transcript(&[
        json!({"type": "user", "uuid": "u1", "timestamp": "2026-01-01T00:00:00Z",
               "message": {"role": "user", "content": "read both files"}}),
        json!({"type": "assistant", "uuid": "x1", "parentUuid": "u1", "requestId": "req_1",
               "message": {"id": "msg_1", "role": "assistant", "content": call("t1")}}),
        json!({"type": "user", "uuid": "r1", "parentUuid": "x1", "timestamp": "2026-01-01T00:00:01Z",
               "message": {"role": "user", "content": result("t1")}}),
        json!({"type": "assistant", "uuid": "x2", "parentUuid": "r1", "requestId": "req_1",
               "message": {"id": "msg_1", "role": "assistant", "content": call("t2")}}),
        json!({"type": "user", "uuid": "r2", "parentUuid": "x2", "timestamp": "2026-01-01T00:00:02Z",
               "message": {"role": "user", "content": result("t2")}}),
        json!({"type": "assistant", "uuid": "x3", "parentUuid": "r2", "requestId": "req_2",
               "message": {"id": "msg_2", "role": "assistant", "content": [{"type": "text", "text": "done"}]}}),
    ]);
    let view = build_api_view(&text);
    let inputs: Vec<Vec<usize>> = view
        .requests
        .iter()
        .map(|r| r.inputs.iter().map(|s| s.line).collect())
        .collect();
    assert_eq!(inputs, vec![vec![1], vec![3, 5]]);
    assert!(view.unattributed.is_empty());
}

#[test]
fn results_written_after_all_parallel_calls_feed_the_next_request() {
    // Both calls first, then both results, each a child of its own call:
    // only the last result is on the chain to the next response.
    let call = |id: &str| json!([{"type": "tool_use", "id": id, "name": "Read", "input": {}}]);
    let result = |id: &str| json!([{"type": "tool_result", "tool_use_id": id, "content": "ok"}]);
    let text = transcript(&[
        json!({"type": "user", "uuid": "u1", "timestamp": "2026-01-01T00:00:00Z",
               "message": {"role": "user", "content": "read both files"}}),
        json!({"type": "assistant", "uuid": "x1", "parentUuid": "u1", "requestId": "req_1",
               "message": {"id": "msg_1", "role": "assistant", "content": call("t1")}}),
        json!({"type": "assistant", "uuid": "x2", "parentUuid": "x1", "requestId": "req_1",
               "message": {"id": "msg_1", "role": "assistant", "content": call("t2")}}),
        json!({"type": "user", "uuid": "r1", "parentUuid": "x1", "timestamp": "2026-01-01T00:00:01Z",
               "message": {"role": "user", "content": result("t1")}}),
        json!({"type": "user", "uuid": "r2", "parentUuid": "x2", "timestamp": "2026-01-01T00:00:02Z",
               "message": {"role": "user", "content": result("t2")}}),
        json!({"type": "assistant", "uuid": "x3", "parentUuid": "r2", "requestId": "req_2",
               "message": {"id": "msg_2", "role": "assistant", "content": [{"type": "text", "text": "done"}]}}),
    ]);
    let view = build_api_view(&text);
    let inputs: Vec<Vec<usize>> = view
        .requests
        .iter()
        .map(|r| r.inputs.iter().map(|s| s.line).collect())
        .collect();
    assert_eq!(inputs, vec![vec![1], vec![4, 5]]);
    assert!(view.unattributed.is_empty());
}

#[test]
fn a_parent_cycle_ends_the_walk() {
    // A broken transcript: an assistant line that is its own parent.
    let text = transcript(&[
        json!({"type": "assistant", "uuid": "x1", "parentUuid": "x1", "requestId": "req_1",
               "message": {"id": "msg_1", "role": "assistant", "content": [{"type": "text", "text": "a"}]}}),
        json!({"type": "user", "uuid": "u2", "parentUuid": "x1", "timestamp": "2026-01-01T00:01:00Z",
               "message": {"role": "user", "content": "second prompt here"}}),
        json!({"type": "assistant", "uuid": "x2", "parentUuid": "u2", "requestId": "req_2",
               "message": {"id": "msg_2", "role": "assistant", "content": [{"type": "text", "text": "b"}]}}),
    ]);
    let view = build_api_view(&text);
    let inputs: Vec<usize> = view.requests[1].inputs.iter().map(|s| s.line).collect();
    assert_eq!(inputs, vec![2]);
}

fn part(composition: &Composition, kind: ContextKind) -> u64 {
    composition
        .parts
        .iter()
        .find(|p| p.kind == kind)
        .map_or(0, |p| p.tokens)
}

/// Two requests: a prompt with CLAUDE.md and a skill listing, then the tool
/// call it led to and that call's result. `result_hash` names the last
/// message, so a test can make it unresolvable.
fn composed_transcript(result_hash: Option<&str>, second_input: u64) -> String {
    let reminder = |text: &str| format!("<system-reminder>\n{text}\n</system-reminder>");
    let memory = "Always run the tests before a commit. ".repeat(10);
    let skills = "deploy: ships the app to production. ".repeat(10);
    let prompt = "please fix the failing build";
    let first = json!([{"type": "text", "text": format!("{}\n{prompt}", reminder(&memory))}]);
    let system = json!([{"type": "text", "text": skills.trim()}]);
    let turn = json!([
        {"type": "thinking", "thinking": "", "signature": "x"},
        {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "make"}}
    ]);
    let result =
        json!([{"type": "tool_result", "tool_use_id": "t1", "content": "error ".repeat(60)}]);
    let (h1, h2) = (
        message_hash("user", &first),
        message_hash("system", &system),
    );
    let h4 = result_hash.map_or_else(|| message_hash("user", &result), str::to_string);
    transcript(&[
        json!({"type": "api-request-shape", "shapeHash": "s1", "shape": {
            "system": [{"type": "text", "text": "You are Claude Code. ".repeat(20)}],
            "tools": [{"name": "Bash", "description": "Runs a command. ".repeat(20)}]}}),
        json!({"type": "user", "uuid": "u1", "timestamp": "2026-01-01T00:00:00Z",
               "message": {"role": "user", "content": prompt}}),
        json!({"type": "attachment", "uuid": "a1", "parentUuid": "u1",
               "attachment": {"type": "instructions"}, "rendered": [{"content": reminder(&memory)}]}),
        json!({"type": "attachment", "uuid": "a2", "parentUuid": "a1",
               "attachment": {"type": "skill_listing"}, "rendered": [{"content": reminder(&skills)}]}),
        json!({"type": "api-request-blob", "hash": h1, "message": {"role": "user", "content": first}}),
        json!({"type": "api-request-blob", "hash": h2, "message": {"role": "system", "content": system}}),
        json!({"type": "api-request", "id": "R1", "keep": 0, "tail": [h1, h2], "shapeHash": "s1",
               "timestamp": "2026-01-01T00:00:02Z"}),
        json!({"type": "assistant", "uuid": "x1", "parentUuid": "a2", "requestRef": "R1",
               "message": {"id": "m1", "role": "assistant", "content": turn, "usage": {
                   "input_tokens": 2, "cache_read_input_tokens": 600, "cache_creation_input_tokens": 98,
                   "output_tokens": 50, "output_tokens_details": {"thinking_tokens": 30}}}}),
        json!({"type": "user", "uuid": "u2", "parentUuid": "x1", "timestamp": "2026-01-01T00:00:05Z",
               "message": {"role": "user", "content": result}}),
        json!({"type": "api-request", "id": "R2", "base": "R1", "keep": 2, "shapeHash": "s1",
               "timestamp": "2026-01-01T00:00:06Z", "tail": [message_hash("assistant", &turn), h4]}),
        json!({"type": "assistant", "uuid": "x2", "parentUuid": "u2", "requestRef": "R2",
               "message": {"id": "m2", "role": "assistant", "content": [{"type": "text", "text": "fixed"}],
                           "usage": {"input_tokens": second_input, "output_tokens": 5}}}),
    ])
}

fn compositions(transcript: &str) -> Vec<Composition> {
    build_api_view(transcript)
        .requests
        .into_iter()
        .filter_map(|r| r.composition)
        .collect()
}

#[test]
fn composition_splits_injected_text_by_its_source() {
    let all = compositions(&composed_transcript(None, 900));
    let first = &all[0];
    assert!(first.measured);
    assert_eq!(first.total, 700);
    assert_eq!(first.parts.iter().map(|p| p.tokens).sum::<u64>(), 700);
    for kind in [
        ContextKind::SystemPrompt,
        ContextKind::Tools,
        ContextKind::Instructions,
        ContextKind::Skills,
        ContextKind::UserPrompt,
    ] {
        assert!(part(first, kind) > 0, "{kind:?} is missing");
    }
    // The prompt is 28 of some 1,600 characters, the reminder tags aside.
    assert!(part(first, ContextKind::UserPrompt) < 40);
    assert_eq!(part(first, ContextKind::ToolResults), 0);
}

#[test]
fn composition_gives_measured_growth_to_what_was_added() {
    let all = compositions(&composed_transcript(None, 900));
    let (first, second) = (&all[0], &all[1]);
    // 900 - 700 carried - 50 reported for the answer.
    assert_eq!(part(second, ContextKind::ToolResults), 150);
    assert_eq!(part(second, ContextKind::Thinking), 30);
    assert_eq!(part(second, ContextKind::ToolCalls), 20);
    let kept = part(second, ContextKind::Instructions);
    assert!(kept.abs_diff(part(first, ContextKind::Instructions)) <= 1);
}

#[test]
fn composition_identifies_an_unresolved_message_by_the_lines_that_fed_it() {
    let all = compositions(&composed_transcript(Some("no-such-hash"), 900));
    assert_eq!(part(&all[1], ContextKind::ToolResults), 150);
    assert_eq!(part(&all[1], ContextKind::Unidentified), 0);
}

#[test]
fn composition_reports_growth_its_lines_cannot_explain_as_unidentified() {
    let all = compositions(&composed_transcript(Some("no-such-hash"), 5000));
    assert_eq!(part(&all[1], ContextKind::Unidentified), 4250);
    assert_eq!(part(&all[1], ContextKind::ToolResults), 0);
    assert_eq!(all[1].total, 5000);
}

#[test]
fn composition_still_adds_up_when_context_shrank() {
    let all = compositions(&composed_transcript(None, 400));
    assert_eq!(all[1].total, 400);
    assert_eq!(all[1].parts.iter().map(|p| p.tokens).sum::<u64>(), 400);
}

#[test]
fn inferred_requests_have_no_composition() {
    let view = build_api_view(&transcript(&[
        json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": "hi"}}),
        json!({"type": "assistant", "uuid": "x1", "parentUuid": "u1", "requestId": "req_1",
               "message": {"id": "m1", "role": "assistant", "content": [{"type": "text", "text": "hello"}]}}),
    ]));
    assert!(!view.recorded);
    assert!(view.requests[0].composition.is_none());
}

#[test]
fn composition_counts_leftover_lines_once_for_several_unresolved_messages() {
    let one = composed_transcript(Some("no-such-hash"), 900);
    let two = one.replace("\"no-such-hash\"", "\"no-such-hash\",\"nor-this-one\"");
    assert_ne!(one, two);
    assert_eq!(compositions(&one)[1].parts, compositions(&two)[1].parts);
}
