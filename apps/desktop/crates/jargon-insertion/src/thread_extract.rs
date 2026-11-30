//! Structured reading of a window's accessibility tree for "reply to this".
//!
//! The native walker (`window_context.m`) only linearizes the tree it is allowed to read
//! into an [`AxDump`]: role, subrole, DOM class list and text per node, in document order,
//! with secure fields and protected content already refused. Everything below is pure and
//! deterministic, so it is covered by synthetic fixtures instead of a live mail client:
//!
//! 1. parse the dump (`dump`) and group its text nodes into paragraph blocks (`blocks`);
//! 2. group blocks into messages (sender, time, recipients, body), by Gmail's DOM classes
//!    when the browser exposes them and by header shape otherwise (`messages`);
//! 3. choose the reply target, the message holding the focused element else the latest, and
//!    render a bounded transcript that keeps the most recent messages, with every body line
//!    prefixed so message text can never forge a header line (`render`).
//!
//! Whether a given browser exposes Gmail's tree at all is a property of that browser and
//! cannot be established from this file; it needs a check on a real device.
mod blocks;
mod dump;
mod messages;
mod render;
mod text;

use crate::destination::{destination_facts, DestinationFacts};
use blocks::Ctx;
pub use dump::{AxDump, AxNode};
use messages::{raw_by_gmail_classes, raw_by_headers};
use render::{assemble, flat, is_gmail, Limits};

pub const DUMP_MAGIC: &str = "JARGON-AX1";
/// Largest rendered transcript. Sized so a small-context local model still fits the request.
pub const MAX_RENDER_BYTES: usize = 6 * 1024;
/// Smallest and largest transcript a caller may ask for.
pub const MIN_RENDER_BYTES: usize = 1536;
pub const MAX_RENDER_CEILING: usize = 8 * 1024;
const MAX_NODES: usize = 8000;
const MAX_FIELD: usize = 200;
const MAX_PARTICIPANTS: usize = 12;
const SPARSE_BODY_CHARS: usize = 12;
/// Prefix of every line of message text in the rendering. Header lines never start with it.
pub const BODY_PREFIX: &str = "| ";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Gmail,
    MailThread,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetBasis {
    /// The user's focus or selection was inside this message.
    FocusedMessage,
    /// The reply box the user has open sits directly under this message.
    ReplyBox,
    /// Nothing inside a message was focused; this is the last message of the thread.
    LatestMessage,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetMessage {
    /// 1-based position in the whole thread, not in the excerpt.
    pub index: u32,
    pub sender_name: Option<String>,
    pub sender_email: Option<String>,
    pub sent: Option<String>,
    pub recipients: Option<String>,
    pub from_user: bool,
    pub collapsed: bool,
    pub body: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExcerptMessage {
    pub index: u32,
    pub sender_name: Option<String>,
    pub sender_email: Option<String>,
    pub sent: Option<String>,
    pub from_user: bool,
    pub snippet: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Participant {
    pub name: Option<String>,
    pub email: Option<String>,
    pub is_user: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadFacts {
    pub source: SourceKind,
    pub subject: Option<String>,
    /// The signed-in account, when the window exposes it.
    pub user: Option<String>,
    pub target: TargetMessage,
    pub basis: TargetBasis,
    /// The other messages that fit the budget, oldest first, target excluded.
    pub excerpt: Vec<ExcerptMessage>,
    pub participants: Vec<Participant>,
    pub total_messages: u32,
    pub omitted_messages: u32,
    /// False when the tree walk was cut short, so a newer message may exist unseen.
    pub complete: bool,
}
impl Drop for ThreadFacts {
    /// Message text is memory-only and never outlives its capture lease.
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.subject.zeroize();
        self.user.zeroize();
        self.target.sender_name.zeroize();
        self.target.sender_email.zeroize();
        self.target.sent.zeroize();
        self.target.recipients.zeroize();
        self.target.body.zeroize();
        for m in &mut self.excerpt {
            m.sender_name.zeroize();
            m.sender_email.zeroize();
            m.sent.zeroize();
            m.snippet.zeroize();
        }
        for p in &mut self.participants {
            p.name.zeroize();
            p.email.zeroize();
        }
    }
}
#[derive(Clone, Debug)]
pub struct Rendered {
    pub text: String,
    /// `None` for windows that are not recognizable as a message thread.
    pub facts: Option<ThreadFacts>,
    /// The focused field that will receive the result, when the window exposed one.
    pub destination: Option<DestinationFacts>,
    pub truncated: bool,
}

/// Entry point: a thread transcript with reply facts when the window is one, else flat text.
pub fn extract(dump: &AxDump) -> Option<Rendered> {
    extract_within(dump, MAX_RENDER_BYTES)
}
/// As [`extract`], sized for a route that can take roughly `render_bytes` of transcript.
pub fn extract_within(dump: &AxDump, render_bytes: usize) -> Option<Rendered> {
    let lim = Limits::new(render_bytes);
    let ctx = Ctx::new(dump);
    let gmail = is_gmail(dump);
    let mut thread = None;
    if gmail {
        let by_class = raw_by_gmail_classes(&ctx);
        if !by_class.is_empty() {
            thread = assemble(&ctx, by_class, true, lim);
        }
    }
    if thread.is_none() {
        let by_header = raw_by_headers(&ctx);
        if !by_header.is_empty() {
            thread = assemble(&ctx, by_header, gmail, lim);
        }
    }
    let mut rendered = thread.or_else(|| flat(&ctx, lim)).or_else(|| {
        // A thin tree (a canvas or custom editor) can still expose the focused field itself.
        let field = destination_facts(dump, None).filter(|d| d.readable)?;
        let text = format!("{}{}", field.before, field.after);
        (!text.trim().is_empty()).then(|| Rendered {
            text,
            facts: None,
            destination: None,
            truncated: field.before_clipped || field.after_clipped || dump.clipped,
        })
    })?;
    rendered.destination = destination_facts(dump, rendered.facts.as_ref());
    Some(rendered)
}

#[cfg(test)]
mod fixtures;
