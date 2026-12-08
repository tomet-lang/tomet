//! AST tree merging and path-based lookup utilities for configuration.

use tomet_ast::{Tuple, Value};
use tomet_tree::ValueExt;

/// Traverses nested `Value::Tuple` nodes along `path`, returning the referenced value if found.
pub fn get_path<'a>(mut current: &'a Value, path: &[&str]) -> Option<&'a Value> {
    for &segment in path {
        current = current.get(segment)?;
    }
    Some(current)
}

/// Reads a declared list of paths. A single string is accepted as a
/// one-element list shorthand.
pub fn collect_paths(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Tuple(tuple) if tuple.has_no_bindings() => {
            for item in tuple.unnamed() {
                if let Some(path) = item.as_str()
                    && !out.iter().any(|p| p == path)
                {
                    out.push(path.to_string());
                }
            }
        }
        other => {
            if let Some(path) = other.as_str()
                && !out.iter().any(|p| p == path)
            {
                out.push(path.to_string());
            }
        }
    }
}

/// Retrieves or creates an empty `Value::Tuple` (named) entry at `key` in `target`.
fn get_or_insert_map<'a>(target: &'a mut Tuple, key: &str) -> &'a mut Tuple {
    if !target.contains_key(key) {
        target.set(key, Value::Tuple(Tuple::new()));
    }
    let val = target.get_mut(key).unwrap();
    if !matches!(val, Value::Tuple(_)) {
        *val = Value::Tuple(Tuple::new());
    }
    match target.get_mut(key).unwrap() {
        Value::Tuple(m) => m,
        _ => unreachable!(),
    }
}

/// Recursively merges `key` and `value` into `target`.
///
/// A named `Value::Tuple` merges recursively into an existing map at `key`;
/// unnamed tuples and scalars overwrite `key`. Literal keys containing `.`
/// (from quoted strings) stay unsplit because bare dotted keys are expanded
/// during AST lowering.
pub fn merge_entry(target: &mut Tuple, key: &str, value: &Value) {
    if let Value::Tuple(incoming_tuple) = value {
        if !incoming_tuple.has_no_bindings() {
            let existing_map = get_or_insert_map(target, key);
            for (sub_k, sub_m) in incoming_tuple.bindings().named() {
                match sub_m {
                    tomet_ast::Member::Value(sub_v) => merge_entry(existing_map, sub_k, sub_v),
                    tomet_ast::Member::Scope(scope) => {
                        let nested = Value::Tuple(
                            Tuple::try_from_bindings(scope.bindings().clone())
                                .expect("scope keys are distinct"),
                        );
                        merge_entry(existing_map, sub_k, &nested);
                    }
                }
            }
        } else {
            target.set(key, value.clone());
        }
    } else {
        target.set(key, value.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_scalar::Scalar;

    #[test]
    fn merge_entry_merges_nested_maps_and_preserves_literal_dotted_keys() {
        let mut root = Tuple::new();
        let nested_a = Value::Tuple(Tuple::from_named([(
            "first".to_string(),
            Value::Scalar(Scalar::Int(1)),
        )]));
        let nested_b = Value::Tuple(Tuple::from_named([(
            "second".to_string(),
            Value::Scalar(Scalar::Int(2)),
        )]));
        merge_entry(&mut root, "group", &nested_a);
        merge_entry(&mut root, "group", &nested_b);
        merge_entry(
            &mut root,
            "a.b",
            &Value::Scalar(Scalar::Text("literal".into())),
        );

        let group = root.get("group").expect("group exists");
        assert_eq!(group.get("first"), Some(&Value::Scalar(Scalar::Int(1))));
        assert_eq!(group.get("second"), Some(&Value::Scalar(Scalar::Int(2))));
        assert_eq!(
            root.get("a.b"),
            Some(&Value::Scalar(Scalar::Text("literal".into())))
        );
        assert_eq!(root.get("a"), None);
    }
}
