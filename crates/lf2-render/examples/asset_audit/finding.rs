//! One line of the audit's result.

use crate::report::ISSUES;
use lf2_core::Edition;
use serde_json::{json, Map, Value};

/// Who is to blame when something looks wrong on screen.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    /// The port reads or draws it differently from the original.
    Port,
    /// Neither the data nor the original's code settles it.
    Unsure,
    /// The files say so, the original shows the same.
    Data,
}

impl Cause {
    pub const fn as_str(self) -> &'static str {
        match self {
            Cause::Port => "port",
            Cause::Unsure => "unsure",
            Cause::Data => "data",
        }
    }
}

/// How much of it a player would notice.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Something is missing or clearly in the wrong place.
    High,
    /// Worth a look on screen.
    Medium,
    /// Out of reach, barely visible or probably meant that way.
    Low,
}

impl Severity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Severity::High => "high",
            Severity::Medium => "medium",
            Severity::Low => "low",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub issue: &'static str,
    pub cause: Cause,
    pub severity: Severity,
    /// Where it has been reported or decided before.
    pub known: Option<&'static str>,
    /// Everything that identifies the place, then the numbers behind the verdict.
    pub detail: Map<String, Value>,
}

impl Finding {
    /// `detail` must be a JSON object.
    pub fn new(issue: &'static str, cause: Cause, severity: Severity, detail: Value) -> Self {
        debug_assert!(
            ISSUES.iter().any(|(name, _)| *name == issue),
            "{issue} needs a title"
        );
        let Value::Object(detail) = detail else {
            panic!("{issue}: the detail of a finding is an object");
        };
        Self {
            issue,
            cause,
            severity,
            known: None,
            detail,
        }
    }

    pub fn known(mut self, reference: &'static str) -> Self {
        self.known = Some(reference);
        self
    }

    /// Adds the fields of `place` in front of the ones already there.
    pub fn at(mut self, place: &Value) -> Self {
        let mut detail = place.as_object().cloned().unwrap_or_default();
        detail.extend(std::mem::take(&mut self.detail));
        self.detail = detail;
        self
    }

    pub fn to_json(&self, edition: Edition) -> Value {
        json!({
            "edition": edition.as_str(),
            "issue": self.issue,
            "cause": self.cause.as_str(),
            "severity": self.severity.as_str(),
            "known": self.known,
            "detail": self.detail,
        })
    }

    #[cfg(test)]
    pub fn number(&self, key: &str) -> Option<i64> {
        self.detail.get(key)?.as_i64()
    }
}
