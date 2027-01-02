//! Between a crash and an explicit resume, remember a context selection
//! without copying any original conversation text into the checkpoint.
use super::{Context, Memory};
use crate::error::{Result, STORAGE};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};

impl Context {
    pub(in crate::agent) fn selection(&self, prior: &[Memory]) -> Result<Value> {
        let positions: HashMap<_, _> = prior.iter().enumerate().map(|(i, m)| (m, i)).collect();
        let mut items = Vec::new();
        for item in &self.blocks.history {
            if let Some(index) = positions.get(item) {
                items.push(json!(index));
            } else if let Memory::Note { text } = item {
                items.push(json!(text));
            } else {
                return Err(STORAGE);
            }
        }
        Ok(json!({"history":items,"summary":self.blocks.summary}))
    }

    pub(in crate::agent) fn restore_selection(&mut self, saved: &Value) -> Result<()> {
        if saved.is_null() {
            return Ok(());
        }
        let mut selected = VecDeque::new();
        for item in saved["history"].as_array().ok_or(STORAGE)? {
            selected.push_back(if let Some(text) = item.as_str() {
                Memory::Note {
                    text: text.to_owned(),
                }
            } else {
                let i = usize::try_from(item.as_u64().ok_or(STORAGE)?).map_err(|_| STORAGE)?;
                self.blocks.history.get(i).ok_or(STORAGE)?.clone()
            });
        }
        self.blocks.summary =
            serde_json::from_value(saved["summary"].clone()).map_err(|_| STORAGE)?;
        self.blocks.history = selected;
        Ok(())
    }
}
