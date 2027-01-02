//! Standard-library interface shared by the built-in and offline Rust programs.
//! A frame never carries credentials, system instructions or raw screenshots.
use std::fmt::Write;

pub const BASE_COMPACTION: u8 = 25;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(not(kea_guest), derive(serde::Deserialize, serde::Serialize))]
#[cfg_attr(not(kea_guest), serde(default, deny_unknown_fields))]
pub struct Frame {
    pub step: u32,
    pub persistent: bool,
    pub review: bool,
    pub repeated: bool,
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
            "{} {} {} {} {} {}\0",
            self.step,
            self.persistent,
            self.review,
            self.repeated,
            self.idle,
            self.tools.len()
        )
        .unwrap();
        for s in self.tools.iter().chain(&self.items) {
            out.push_str(&s.replace('\0', "\u{fffd}"));
            out.push('\0');
        }
        out
    }
    fn read(raw: &str) -> Self {
        let mut records = raw.split_terminator('\0');
        let mut header = records.next().unwrap().split_whitespace();
        Self {
            step: header.next().unwrap().parse().unwrap(),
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
