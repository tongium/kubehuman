//! Namespace scope (R13, R14).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NamespaceScope {
    All,
    Selected(BTreeSet<String>),
}

impl NamespaceScope {
    /// Default scope for a context: its namespace, or `default` (R13).
    pub fn for_context(namespace: Option<&str>) -> Self {
        let ns = namespace.filter(|s| !s.is_empty()).unwrap_or("default");
        Self::Selected(BTreeSet::from([ns.to_string()]))
    }

    pub fn includes(&self, ns: &str) -> bool {
        match self {
            Self::All => true,
            Self::Selected(set) => set.contains(ns),
        }
    }

    pub fn is_all(&self) -> bool {
        matches!(self, Self::All)
    }

    /// Adds or removes one namespace. Toggling from `All` selects just that one.
    pub fn toggle(&mut self, ns: &str) {
        match self {
            Self::All => *self = Self::Selected(BTreeSet::from([ns.to_string()])),
            Self::Selected(set) => {
                if !set.remove(ns) {
                    set.insert(ns.to_string());
                }
            }
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::All => "All namespaces".into(),
            Self::Selected(set) => match set.len() {
                0 => "No namespace".into(),
                1 => set.iter().next().cloned().unwrap_or_default(),
                n => format!("{n} namespaces"),
            },
        }
    }

    pub fn namespaces(&self) -> Vec<String> {
        match self {
            Self::All => Vec::new(),
            Self::Selected(set) => set.iter().cloned().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_context_namespace() {
        assert_eq!(
            NamespaceScope::for_context(Some("auth")).label(),
            "auth".to_string()
        );
        assert_eq!(NamespaceScope::for_context(None).label(), "default");
        assert_eq!(NamespaceScope::for_context(Some("")).label(), "default");
    }

    #[test]
    fn toggle() {
        let mut s = NamespaceScope::All;
        s.toggle("a");
        assert!(s.includes("a") && !s.includes("b"));
        s.toggle("b");
        assert_eq!(s.label(), "2 namespaces");
        s.toggle("a");
        assert_eq!(s.namespaces(), vec!["b".to_string()]);
    }

    #[test]
    fn serde_roundtrip() {
        let s = NamespaceScope::Selected(BTreeSet::from(["x".into()]));
        let j = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<NamespaceScope>(&j).unwrap(), s);
        let a = serde_json::to_string(&NamespaceScope::All).unwrap();
        assert_eq!(a, "\"all\"");
    }
}
