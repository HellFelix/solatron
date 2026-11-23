//! Shadow copy of the instrument settings.
//!
//! The application keeps track of everything it has successfully sent.
//! Values are `None` (unknown) until set in this session, until a reset
//! establishes the defaults, or until `:sync` fills them from the 1260's replies.

use super::command::Command;
use super::fra1260;
use super::spec::CmdSpec;
use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub struct ShadowState {
    values: HashMap<&'static str, String>,
}

impl ShadowState {
    pub fn new() -> Self {
        Self::default()
    }

    /// State after reset / initialise: every setting at its manual default.
    pub fn defaults() -> Self {
        let mut s = Self::new();
        s.reset_to_defaults();
        s
    }

    pub fn reset_to_defaults(&mut self) {
        self.values.clear();
        for spec in fra1260::catalog::CATALOG.iter().filter(|s| s.setting) {
            if let Some(d) = spec.default {
                self.values.insert(spec.key, d.to_string());
            }
        }
    }

    pub fn clear(&mut self) {
        self.values.clear();
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    pub fn get_int(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(super::spec::parse_lenient_int)
    }

    pub fn get_f64(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(|v| v.trim().parse().ok())
    }

    pub fn set(&mut self, key: &'static str, value: impl Into<String>) {
        self.values.insert(key, value.into());
    }

    /// Forget a value: it shows as unknown.
    pub fn unset(&mut self, key: &str) {
        self.values.remove(key);
    }

    /// Display text for a setting.
    pub fn display(&self, spec: &CmdSpec) -> String {
        match self.get(spec.key) {
            Some(v) => spec.describe_arg(v),
            None => "?".to_string(),
        }
    }

    /// Record the effect of a command the instrument accepted.
    pub fn apply(&mut self, cmd: &Command) {
        if cmd.query || fra1260::side_effects(self, cmd) {
            return;
        }
        if cmd.spec.setting {
            self.set(cmd.spec.key, cmd.arg.clone());
        }
    }
}
