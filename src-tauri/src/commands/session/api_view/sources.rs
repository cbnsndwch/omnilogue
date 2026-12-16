//! Which part of a message's text came from where. Claude Code folds prompts,
//! CLAUDE.md files, skill listings, hook output and its own notices into one
//! text block; the transcript keeps each piece on its own line.
//!
//! Structure counted in 393 transcripts with 84,725 recorded requests, Claude
//! Code 2.1.327 to 2.1.350 (record types and keys only): an attachment that
//! reached the context carries its text in `rendered`, 17,266 of 17,641 of
//! them inside `<system-reminder>`. `renderedRole` says where it went; system
//! messages carry the text without the tags. Of 3,972 `queued_command` lines,
//! only those with `commandMode: "prompt"` and no `isMeta` came from a person;
//! the rest are task notices and messages from other agents.

use super::composition::ContextKind;
use super::lines::{str_field, ParsedLines};
use super::text::content_text;
use super::ApiRequest;
use serde_json::Value;

const REMINDER_OPEN: &str = "<system-reminder>";
const REMINDER_CLOSE: &str = "</system-reminder>";
/// Shorter pieces turn up by chance inside other text.
const MIN_PIECE_BYTES: usize = 12;

/// The texts of the lines that fed one request, longest first.
pub(super) struct SourceTexts {
    pieces: Vec<(ContextKind, String)>,
}

impl SourceTexts {
    pub fn collect(parsed: &ParsedLines, request: &ApiRequest) -> Self {
        let mut pieces: Vec<(ContextKind, String)> = request
            .inputs
            .iter()
            .filter_map(|input| parsed.get(input.line - 1))
            .flat_map(line_pieces)
            .filter(|(_, text)| text.len() >= MIN_PIECE_BYTES)
            .collect();
        pieces.sort_by_key(|(_, text)| std::cmp::Reverse(text.len()));
        Self { pieces }
    }

    /// The characters of `text` by kind of source. Text no line accounts for
    /// is the user's in a user message, Claude Code's in a system one.
    pub fn split(&self, text: &str, role: &str) -> Vec<(ContextKind, usize)> {
        let mut rest = text.to_string();
        let mut found = Vec::new();
        for (kind, piece) in &self.pieces {
            if let Some(at) = rest.find(piece.as_str()) {
                rest.replace_range(at..at + piece.len(), "");
                found.push((*kind, piece.chars().count()));
            }
        }
        let is_reminder = role == "system" || rest.trim_start().starts_with(REMINDER_OPEN);
        let left = if is_reminder {
            ContextKind::Reminders
        } else {
            ContextKind::UserPrompt
        };
        found.push((left, rest.chars().count()));
        found
    }
}

/// The texts a line put into the context, with the kind of each.
pub(super) fn line_pieces(line: &Value) -> Vec<(ContextKind, String)> {
    match str_field(line, "type") {
        Some("attachment") => {
            let kind = attachment_kind(line.get("attachment").unwrap_or(&Value::Null));
            let rendered = line.get("rendered").and_then(Value::as_array);
            rendered
                .into_iter()
                .flatten()
                .filter_map(|r| r.get("content"))
                .map(|content| (kind, unwrapped(&content_text(content))))
                .collect()
        }
        Some("user") => {
            let flag = |key: &str| line.get(key).and_then(Value::as_bool) == Some(true);
            let kind = if flag("isCompactSummary") {
                ContextKind::Summary
            } else if flag("isMeta") {
                ContextKind::Reminders
            } else {
                ContextKind::UserPrompt
            };
            let content = line.pointer("/message/content").unwrap_or(&Value::Null);
            let blocks = content.as_array().into_iter().flatten();
            blocks
                .filter_map(|b| str_field(b, "text"))
                .chain(content.as_str())
                .map(|text| (kind, unwrapped(text)))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Text without the reminder tags, which are dropped inside system messages.
fn unwrapped(text: &str) -> String {
    let text = text.trim();
    let inner = text
        .strip_prefix(REMINDER_OPEN)
        .and_then(|t| t.strip_suffix(REMINDER_CLOSE));
    inner.unwrap_or(text).trim().to_string()
}

fn attachment_kind(attachment: &Value) -> ContextKind {
    match str_field(attachment, "type").unwrap_or_default() {
        "instructions" | "nested_memory" => ContextKind::Instructions,
        "skill_listing" | "invoked_skills" => ContextKind::Skills,
        "agent_listing_delta" => ContextKind::Agents,
        "mcp_instructions_delta" => ContextKind::McpInstructions,
        "deferred_tools_delta" => ContextKind::Tools,
        "file" | "edited_text_file" | "compact_file_reference" | "at_mention_reference" => {
            ContextKind::Files
        }
        // Queued task notices and messages from other agents are not the user's.
        "queued_command"
            if str_field(attachment, "commandMode") == Some("prompt")
                && attachment.get("isMeta").and_then(Value::as_bool) != Some(true) =>
        {
            ContextKind::UserPrompt
        }
        kind if kind.starts_with("hook_") => ContextKind::Hooks,
        _ => ContextKind::Reminders,
    }
}
