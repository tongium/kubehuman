//! Applying watch changes to a list ([live-updates spec](../../../intent/live-updates/spec.md)
//! Design → Apply).

use std::sync::Arc;

use crate::browse::RawObject;

/// One change the cluster reported.
#[derive(Clone, Debug)]
pub enum Change {
    /// Added or modified: the object as it is now.
    Set(Arc<RawObject>),
    Gone {
        namespace: Option<String>,
        name: String,
    },
}

/// Applies `changes`, in order, to `items`, which stay sorted by namespace and name.
/// Repeats are harmless: a known object is replaced, and an unknown one going is ignored.
pub fn apply(items: &mut Vec<Arc<RawObject>>, changes: Vec<Change>) {
    for c in changes {
        match c {
            Change::Set(o) => match find(items, &o.namespace, &o.name) {
                Ok(i) => items[i] = o,
                Err(i) => items.insert(i, o),
            },
            Change::Gone { namespace, name } => {
                if let Ok(i) = find(items, &namespace, &name) {
                    items.remove(i);
                }
            }
        }
    }
}

fn find(items: &[Arc<RawObject>], ns: &Option<String>, name: &str) -> Result<usize, usize> {
    items.binary_search_by(|o| (&o.namespace, o.name.as_str()).cmp(&(ns, name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj(ns: &str, name: &str, rv: &str) -> Arc<RawObject> {
        let body = json!({"metadata": {"namespace": ns, "name": name, "resourceVersion": rv}});
        Arc::new(RawObject::from_json(body, "Pod", "v1").unwrap())
    }

    fn gone(ns: &str, name: &str) -> Change {
        Change::Gone {
            namespace: Some(ns.into()),
            name: name.into(),
        }
    }

    fn show(items: &[Arc<RawObject>]) -> Vec<String> {
        items
            .iter()
            .map(|o| {
                let rv = o.body.pointer("/metadata/resourceVersion").unwrap();
                format!("{}@{}", o.key(), rv.as_str().unwrap())
            })
            .collect()
    }

    #[test]
    fn adds_in_order_replaces_and_removes() {
        let mut items = vec![obj("a", "x", "1"), obj("b", "a", "1")];
        apply(
            &mut items,
            vec![
                Change::Set(obj("a", "z", "2")),
                Change::Set(obj("a", "b", "3")),
                Change::Set(obj("a", "x", "4")),
                gone("b", "a"),
            ],
        );
        assert_eq!(show(&items), ["a/b@3", "a/x@4", "a/z@2"]);
    }

    #[test]
    fn repeats_are_harmless() {
        let mut items = vec![obj("a", "x", "1")];
        apply(
            &mut items,
            vec![
                Change::Set(obj("a", "x", "1")),
                Change::Set(obj("a", "x", "1")),
                gone("a", "nope"),
                gone("a", "x"),
                gone("a", "x"),
            ],
        );
        assert!(items.is_empty());
    }

    #[test]
    fn a_recreated_object_comes_back() {
        let mut items = vec![obj("a", "x", "1")];
        apply(
            &mut items,
            vec![gone("a", "x"), Change::Set(obj("a", "x", "9"))],
        );
        assert_eq!(show(&items), ["a/x@9"]);
    }
}
