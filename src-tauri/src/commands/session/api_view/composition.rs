//! What each request's context was made of, in tokens per kind of content.
//!
//! The total is the input the API reported. Requests build on each other, so
//! the growth from one to the next is the measured size of what was added;
//! only its split between the added pieces is estimated, from their length.
//! Assistant turns use the output and thinking tokens reported for them.

use super::lines::{str_field, ParsedLines};
use super::sources::{line_pieces, SourceTexts};
use super::{ApiRequest, ApiShape, MessageSource};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// Characters per token where nothing was measured: the median over recorded
/// requests, whose content is mostly code, paths and JSON.
const CHARS_PER_TOKEN: f64 = 2.3;
/// An image's tokens follow its pixels, not its encoded length.
const IMAGE_TOKENS: f64 = 1500.0;
/// How far measured growth may be from the estimate before it is taken to
/// mean something else changed (the model, or dropped context).
const PLAUSIBLE_SCALE: std::ops::RangeInclusive<f64> = 0.4..=2.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextKind {
    SystemPrompt,
    Tools,
    McpInstructions,
    /// CLAUDE.md files, rules and memory.
    Instructions,
    Skills,
    Agents,
    Hooks,
    /// Other text Claude Code adds: environment, dates, notices.
    Reminders,
    UserPrompt,
    /// Files attached to a prompt or reported as changed.
    Files,
    ToolResults,
    AssistantText,
    ToolCalls,
    Thinking,
    /// The summary that replaced the conversation in a compaction.
    Summary,
    /// Messages the transcript names but does not contain.
    Unidentified,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ContextPart {
    pub kind: ContextKind,
    pub tokens: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Composition {
    pub total: u64,
    /// `total` is the API's count; otherwise it is the sum of estimates.
    pub measured: bool,
    /// Non-empty parts in `ContextKind` order; they add up to `total`.
    pub parts: Vec<ContextPart>,
}

type Tokens = BTreeMap<ContextKind, f64>;

/// The context a request sent, piece by piece, for the next one to extend.
#[derive(Clone, Default)]
struct Context {
    shape_hash: Option<String>,
    shape: Tokens,
    messages: Vec<Tokens>,
}

impl Context {
    fn pieces_mut(&mut self) -> impl Iterator<Item = &mut Tokens> {
        std::iter::once(&mut self.shape).chain(self.messages.iter_mut())
    }

    fn sums(&self) -> Tokens {
        let mut sums = Tokens::new();
        for piece in std::iter::once(&self.shape).chain(&self.messages) {
            add(&mut sums, piece);
        }
        sums
    }
}

/// Fill in the composition of every recorded request.
pub(super) fn compose(parsed: &ParsedLines, shapes: &[ApiShape], requests: &mut [ApiRequest]) {
    let shape_sizes: HashMap<&str, Tokens> = shapes
        .iter()
        .map(|s| (s.hash.as_str(), shape_tokens(&s.shape)))
        .collect();
    let by_id: HashMap<String, usize> = requests
        .iter()
        .enumerate()
        .map(|(i, r)| (r.id.clone(), i))
        .collect();
    // A context is copied only while a later request still builds on it.
    let mut uses: HashMap<String, usize> = HashMap::new();
    for base in requests.iter().filter_map(|r| r.base.clone()) {
        *uses.entry(base).or_default() += 1;
    }
    let mut contexts: HashMap<String, Context> = HashMap::new();

    for r in 0..requests.len() {
        if requests[r].line.is_none() {
            continue;
        }
        let base = requests[r].base.clone().unwrap_or_default();
        let last_use = uses.get_mut(&base).is_some_and(|n| {
            *n -= 1;
            *n == 0
        });
        let carried = if last_use {
            contexts.remove(&base)
        } else {
            contexts.get(&base).cloned()
        };
        let answer = by_id
            .get(&base)
            .and_then(|&b| reported_output(&requests[b]));
        let (context, composition) = extend(
            parsed,
            &shape_sizes,
            &requests[r],
            carried.unwrap_or_default(),
            answer,
        );
        if uses.contains_key(&requests[r].id) {
            contexts.insert(requests[r].id.clone(), context);
        }
        requests[r].composition = Some(composition);
    }
}

/// `carried` (the base's context) turned into this request's.
fn extend(
    parsed: &ParsedLines,
    shape_sizes: &HashMap<&str, Tokens>,
    request: &ApiRequest,
    mut carried: Context,
    answer: Option<Output>,
) -> (Context, Composition) {
    let is_first = carried.messages.is_empty();
    let follows_base = request.keep == carried.messages.len();
    let lost = request.keep.saturating_sub(carried.messages.len());
    carried.messages.truncate(request.keep);
    // Kept messages whose own request is not in the file.
    carried
        .messages
        .extend(std::iter::repeat_n(Tokens::new(), lost));

    let mut grown_shape = Tokens::new();
    if carried.shape_hash != request.shape_hash {
        let next = request
            .shape_hash
            .as_deref()
            .and_then(|h| shape_sizes.get(h));
        let next = next.cloned().unwrap_or_default();
        for kind in [ContextKind::SystemPrompt, ContextKind::Tools] {
            let was = carried.shape.get(&kind).copied().unwrap_or_default();
            let now = next.get(&kind).copied().unwrap_or_default();
            if now > was {
                grown_shape.insert(kind, now - was);
            } else {
                carried.shape.insert(kind, now);
            }
        }
        carried.shape_hash.clone_from(&request.shape_hash);
    }

    let sources = SourceTexts::collect(parsed, request);
    let mut unresolved = None;
    let mut fixed = 0.0;
    let mut added: Vec<(Tokens, bool)> = Vec::new();
    for (i, message) in request.new_messages.iter().enumerate() {
        // The first unresolved message stands in for all of them: the lines
        // left over cannot be told apart by message.
        if unresolved.is_none() && matches!(message.source, MessageSource::Unresolved { .. }) {
            unresolved = Some(i);
        }
        let mut tokens = if unresolved == Some(i) {
            unsent_inputs(parsed, request, &sources)
        } else {
            content_tokens(&message.content, &message.role, &sources)
        };
        // The first thing a request adds is the answer to its base.
        let reported = answer.filter(|_| i == 0 && follows_base && message.role == "assistant");
        if let Some(output) = reported {
            apply_output(&mut tokens, output);
            fixed += total(&tokens);
        }
        added.push((tokens, reported.is_some()));
    }

    let measured = reported_input(request);
    if let Some(input) = measured {
        let known = total(&carried.sums()) + fixed;
        let growth = input - known;
        let estimate = total(&grown_shape)
            + added
                .iter()
                .filter(|(_, f)| !f)
                .map(|(t, _)| total(t))
                .sum::<f64>();
        let gap = growth - estimate;
        let plausible = estimate > 0.0 && PLAUSIBLE_SCALE.contains(&(growth / estimate));
        if let (Some(i), false) = (unresolved, plausible) {
            let guessed = total(&added[i].0);
            let missing = (gap + guessed).max(0.0);
            added[i].0 = Tokens::from([(ContextKind::Unidentified, missing)]);
        } else if lost > 0 && gap > 0.0 {
            let slot = request.keep - lost;
            carried.messages[slot].insert(ContextKind::Unidentified, gap);
        } else if !is_first && plausible {
            let factor = growth / estimate;
            scale(&mut grown_shape, factor);
            for (tokens, _) in added.iter_mut().filter(|(_, f)| !f) {
                scale(tokens, factor);
            }
        }
    }
    add(&mut carried.shape, &grown_shape);
    carried.messages.extend(added.into_iter().map(|(t, _)| t));

    // Whatever is still off is spread evenly, so the parts add up.
    let sum = total(&carried.sums());
    let input = measured.unwrap_or(sum);
    if sum > 0.0 && (input - sum).abs() > 0.5 {
        let factor = input / sum;
        carried.pieces_mut().for_each(|piece| scale(piece, factor));
    }
    let composition = Composition {
        total: to_count(input),
        measured: measured.is_some(),
        parts: rounded(&carried.sums(), to_count(input)),
    };
    (carried, composition)
}

#[derive(Clone, Copy)]
struct Output {
    tokens: f64,
    thinking: f64,
}

/// The usage of the API call itself: a response that ran server tools
/// reports one entry per call, and the last one saw the whole context.
fn final_usage(request: &ApiRequest) -> Option<&Value> {
    let usage = &request.response.as_ref()?.usage;
    let last = usage.get("iterations").and_then(Value::as_array);
    let last = last.and_then(|all| {
        all.iter()
            .rev()
            .find(|u| str_field(u, "type") == Some("message"))
    });
    last.or(Some(usage)).filter(|u| u.is_object())
}

fn reported_input(request: &ApiRequest) -> Option<f64> {
    let usage = final_usage(request)?;
    let sum = number(usage, "input_tokens")
        + number(usage, "cache_read_input_tokens")
        + number(usage, "cache_creation_input_tokens");
    (sum > 0.0).then_some(sum)
}

fn reported_output(request: &ApiRequest) -> Option<Output> {
    let usage = &request.response.as_ref()?.usage;
    let tokens = number(usage, "output_tokens");
    let thinking = usage
        .pointer("/output_tokens_details/thinking_tokens")
        .and_then(Value::as_f64)
        .unwrap_or_default();
    (tokens > 0.0).then_some(Output {
        tokens,
        thinking: thinking.min(tokens),
    })
}

/// Replace an assistant message's estimate with what the API reported.
fn apply_output(tokens: &mut Tokens, output: Output) {
    tokens.remove(&ContextKind::Thinking);
    let visible = output.tokens - output.thinking;
    let estimate = total(tokens);
    if estimate > 0.0 {
        scale(tokens, visible / estimate);
    } else {
        tokens.insert(ContextKind::AssistantText, visible);
    }
    tokens.insert(ContextKind::Thinking, output.thinking);
}

fn shape_tokens(shape: &Value) -> Tokens {
    let system = shape.get("system").map(text_chars).unwrap_or_default();
    let tools = shape.get("tools").map(json_chars).unwrap_or_default();
    Tokens::from([
        (ContextKind::SystemPrompt, estimate(system)),
        (ContextKind::Tools, estimate(tools)),
    ])
}

/// A message no line hashes to is still made of the lines that fed the
/// request, so those not seen in its other messages stand in for it. The
/// measured growth decides whether their size fits.
fn unsent_inputs(parsed: &ParsedLines, request: &ApiRequest, sources: &SourceTexts) -> Tokens {
    let mut tokens = Tokens::new();
    let unsent = request.inputs.iter().filter(|i| i.in_request != Some(true));
    for line in unsent.filter_map(|input| parsed.get(input.line - 1)) {
        if str_field(line, "type") == Some("user") {
            let content = line.pointer("/message/content").unwrap_or(&Value::Null);
            add(&mut tokens, &content_tokens(content, "user", sources));
        } else {
            for (kind, text) in line_pieces(line) {
                *tokens.entry(kind).or_default() += estimate(text.chars().count());
            }
        }
    }
    tokens
}

fn content_tokens(content: &Value, role: &str, sources: &SourceTexts) -> Tokens {
    let mut tokens = Tokens::new();
    match content {
        Value::String(text) => text_tokens(text, role, sources, &mut tokens),
        Value::Array(blocks) => blocks
            .iter()
            .for_each(|b| block_tokens(b, role, sources, &mut tokens)),
        _ => {}
    }
    tokens
}

fn block_tokens(block: &Value, role: &str, sources: &SourceTexts, out: &mut Tokens) {
    let (kind, tokens) = match str_field(block, "type").unwrap_or_default() {
        "text" => {
            let text = str_field(block, "text").unwrap_or_default();
            return text_tokens(text, role, sources, out);
        }
        "thinking" | "redacted_thinking" => (
            ContextKind::Thinking,
            estimate(text_chars(block.get("thinking").unwrap_or(&Value::Null))),
        ),
        "tool_addition" => (ContextKind::Tools, estimate(json_chars(block))),
        "tool_use" | "server_tool_use" => (ContextKind::ToolCalls, estimate(json_chars(block))),
        "image" | "document" => (ContextKind::Files, IMAGE_TOKENS),
        kind if kind.ends_with("tool_result") => {
            let content = block.get("content").unwrap_or(&Value::Null);
            let images = content.as_array().map_or(0, |blocks| {
                let image = |b: &&Value| str_field(b, "type") == Some("image");
                blocks.iter().filter(image).count()
            });
            let images = f64::from(u32::try_from(images).unwrap_or(u32::MAX));
            (
                ContextKind::ToolResults,
                estimate(text_chars(content)) + images * IMAGE_TOKENS,
            )
        }
        _ => return,
    };
    *out.entry(kind).or_default() += tokens;
}

fn text_tokens(text: &str, role: &str, sources: &SourceTexts, out: &mut Tokens) {
    if role == "assistant" {
        *out.entry(ContextKind::AssistantText).or_default() += estimate(text.chars().count());
        return;
    }
    for (kind, chars) in sources.split(text, role) {
        *out.entry(kind).or_default() += estimate(chars);
    }
}

/// Characters of the text inside a content value, without its JSON.
fn text_chars(value: &Value) -> usize {
    match value {
        Value::String(text) => text.chars().count(),
        Value::Array(items) => items.iter().map(text_chars).sum(),
        Value::Object(map) => map.get("text").map(text_chars).unwrap_or_default(),
        _ => 0,
    }
}

fn json_chars(value: &Value) -> usize {
    value.to_string().chars().count()
}

#[allow(clippy::cast_precision_loss)]
fn estimate(chars: usize) -> f64 {
    chars as f64 / CHARS_PER_TOKEN
}

fn number(usage: &Value, key: &str) -> f64 {
    usage.get(key).and_then(Value::as_f64).unwrap_or_default()
}

fn total(tokens: &Tokens) -> f64 {
    tokens.values().sum()
}

fn scale(tokens: &mut Tokens, factor: f64) {
    for count in tokens.values_mut() {
        *count *= factor;
    }
}

fn add(to: &mut Tokens, from: &Tokens) {
    for (kind, tokens) in from {
        *to.entry(*kind).or_default() += tokens;
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn to_count(tokens: f64) -> u64 {
    tokens.max(0.0).round() as u64
}

/// Whole-number parts that add up to `total`; the largest takes the rounding.
fn rounded(tokens: &Tokens, total: u64) -> Vec<ContextPart> {
    let mut parts: Vec<ContextPart> = tokens
        .iter()
        .map(|(&kind, &tokens)| ContextPart {
            kind,
            tokens: to_count(tokens),
        })
        .filter(|p| p.tokens > 0)
        .collect();
    let sum: u64 = parts.iter().map(|p| p.tokens).sum();
    if let Some(largest) = parts.iter_mut().max_by_key(|p| p.tokens) {
        largest.tokens = (largest.tokens + total).saturating_sub(sum);
    }
    parts
}
