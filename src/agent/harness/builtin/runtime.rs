//! Standard-library interface shared by the built-in and offline Rust programs.
//! A frame never carries credentials, system instructions or raw screenshots.
use std::fmt::Write;

pub const BASE_COMPACTION: u8 = 25;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(not(kea_guest), derive(serde::Deserialize, serde::Serialize))]
#[cfg_attr(not(kea_guest), serde(default, deny_unknown_fields))]
pub struct Frame {
    pub step: u32,
    /// The last temporary cue, empty at the start of every user request.
    #[cfg_attr(not(kea_guest), serde(skip_serializing_if = "String::is_empty"))]
    pub previous: String,
    pub persistent: bool,
    pub review: bool,
    /// The same missing requirement or answer recurred without new evidence.
    pub repeated: bool,
    /// Consecutive stalled checks. Fresh progress resets this to zero.
    pub idle: u32,
    pub tools: Vec<String>,
    /// Each record has an ID followed by a space and its untrusted text.
    /// h = retained history, s = summary, r = a complete tool round.
    pub items: Vec<String>,
}
impl Default for Frame {
    fn default() -> Self {
        Self {
            step: 1,
            previous: String::new(),
            persistent: false,
            review: false,
            repeated: false,
            idle: 0,
            tools: Vec::new(),
            items: Vec::new(),
        }
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Plan {
    /// None preserves all items. Some(vec![]) removes the entire working set.
    pub keep: Option<Vec<String>>,
    pub hide: Vec<String>,
    /// Percentage to compact after a real overflow. Zero uses the base rate.
    pub compact: u8,
    /// Pause an otherwise continuing Persistent review.
    pub pause: bool,
    /// A short working note. Always treated as untrusted data.
    pub note: String,
    /// Replaceable, untrusted working state for this request only.
    pub cue: String,
}
impl Plan {
    pub fn encode(&self) -> String {
        let mut fields = Vec::new();
        if let Some(keep) = &self.keep {
            fields.push(format!("keep={}", keep.join(",")));
        }
        if !self.hide.is_empty() {
            fields.push(format!("hide={}", self.hide.join(",")));
        }
        if self.compact != 0 && self.compact != BASE_COMPACTION {
            fields.push(format!("compact={}", self.compact));
        }
        if self.pause {
            fields.push("pause".to_string());
        }
        if !self.cue.is_empty() {
            assert!(
                self.note.is_empty(),
                "Choose a persistent note or a temporary cue"
            );
            fields.push(format!("cue={}", self.cue));
        }
        if !self.note.is_empty() {
            fields.push(format!("note={}", self.note));
        }
        fields.join(" ")
    }
}

impl Frame {
    // NUL separators preserve whitespace and multiline observations.
    #[allow(dead_code)]
    pub fn encode(&self) -> String {
        let mut out = String::new();
        write!(
            out,
            "{} {} {} {} {} {}",
            self.step,
            self.persistent,
            self.review,
            self.repeated,
            self.idle,
            self.tools.len()
        )
        .unwrap();
        // Keep the original six header fields for earlier checkout readers.
        if !self.previous.is_empty() {
            out.push('\n');
            out.push_str(&self.previous);
        }
        out.push('\0');
        for s in self.tools.iter().chain(&self.items) {
            out.push_str(&s.replace('\0', "\u{fffd}"));
            out.push('\0');
        }
        out
    }
    fn read(raw: &str) -> Self {
        let mut records = raw.split_terminator('\0');
        let first = records.next().unwrap();
        let (head, previous) = first.split_once('\n').unwrap_or((first, ""));
        let mut header = head.split_whitespace();
        Self {
            step: header.next().unwrap().parse().unwrap(),
            previous: previous.to_owned(),
            persistent: header.next().unwrap().parse().unwrap(),
            review: header.next().unwrap().parse().unwrap(),
            repeated: header.next().unwrap().parse().unwrap(),
            idle: header.next().unwrap().parse().unwrap(),
            tools: records
                .by_ref()
                .take(header.next().unwrap().parse().unwrap())
                .map(String::from)
                .collect(),
            items: records.map(String::from).collect(),
        }
    }
}

pub fn run(decide: fn(&str, &Frame) -> Plan) {
    let goal = std::io::read_to_string(std::io::stdin()).unwrap();
    if std::path::Path::new("frame").exists() {
        let raw = std::fs::read_to_string("frame").unwrap();
        println!("{}", decide(&goal, &Frame::read(&raw)).encode());
    }
}
