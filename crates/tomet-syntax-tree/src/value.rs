//! Extension trait and helpers for [`tomet_ast::Value`].

use tomet_ast::{Tuple, Value};

/// Extension trait providing accessors and inspections on [`Value`].
pub trait ValueExt {
    /// Returns `true` if this value is [`Scalar::None`](tomet_scalar::Scalar::None).
    fn is_none(&self) -> bool;

    /// Returns the string slice if this value is a [`Scalar::Text`](tomet_scalar::Scalar::Text).
    fn as_str(&self) -> Option<&str>;

    /// Returns the `bool` value if this value is a [`Scalar::Bool`](tomet_scalar::Scalar::Bool).
    fn as_bool(&self) -> Option<bool>;

    /// Returns the `i64` value if this value is a [`Scalar::Int`](tomet_scalar::Scalar::Int), or a [`Scalar::Number`](tomet_scalar::Scalar::Number)
    /// that spells an integer an `i64` holds.
    fn as_i64(&self) -> Option<i64>;

    /// Returns the `f64` value if this value is a [`Scalar::Float`](tomet_scalar::Scalar::Float), or a [`Scalar::Number`](tomet_scalar::Scalar::Number)
    /// that spells one (`1.10` is `1.1` here; the text it was written as is
    /// [`Scalar::text`](tomet_scalar::Scalar::text)).
    fn as_f64(&self) -> Option<f64>;

    /// Returns the [`Tuple`] if this value is a `Value::Tuple`.
    fn as_tuple(&self) -> Option<&Tuple>;

    /// Returns a mutable reference to the [`Tuple`] if this value is a `Value::Tuple`.
    fn as_tuple_mut(&mut self) -> Option<&mut Tuple>;

    /// If this value is a `Value::Tuple`, returns the first value associated with `key`.
    fn get(&self, key: &str) -> Option<&Value>;

    /// If this value is a `Value::Tuple`, returns a mutable reference to the first value associated with `key`.
    fn get_mut(&mut self, key: &str) -> Option<&mut Value>;

    /// Returns `true` if a tuple is empty, or if string is empty, or if null.
    fn is_empty(&self) -> bool;

    /// Returns the flat scalar string projection of this value, joining unnamed tuple entries with `", "`,
    /// or `None` when this value (or any nested element) cannot project to text
    /// (such as named tuples, empty tuples, constructors, holes, type slots, or blocks).
    fn scalar_string(&self) -> Option<String>;

    /// Returns the plain text representation of this value, or an empty string if it cannot project.
    fn plain_text(&self) -> String;
}

impl ValueExt for Value {
    fn is_none(&self) -> bool {
        matches!(self, Value::Scalar(tomet_scalar::Scalar::None))
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Value::Scalar(tomet_scalar::Scalar::Text(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Scalar(tomet_scalar::Scalar::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Scalar(tomet_scalar::Scalar::Int(i)) => Some(*i),
            // `-0`: kept as written, and the integer it spells.
            Value::Scalar(tomet_scalar::Scalar::Number(text)) => text.parse().ok(),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        self.as_scalar().and_then(|s| s.as_number())
    }

    fn as_tuple(&self) -> Option<&Tuple> {
        match self {
            Value::Tuple(tuple) => Some(tuple),
            _ => None,
        }
    }

    fn as_tuple_mut(&mut self) -> Option<&mut Tuple> {
        match self {
            Value::Tuple(tuple) => Some(tuple),
            _ => None,
        }
    }

    fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Tuple(tuple) => tuple.get(key),
            _ => None,
        }
    }

    fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        match self {
            Value::Tuple(tuple) => tuple.get_mut(key),
            _ => None,
        }
    }

    fn is_empty(&self) -> bool {
        match self {
            Value::Scalar(tomet_scalar::Scalar::None) => true,
            Value::Scalar(tomet_scalar::Scalar::Text(s)) => s.is_empty(),
            Value::Tuple(tuple) => tuple.is_empty(),
            _ => false,
        }
    }

    fn scalar_string(&self) -> Option<String> {
        scalar_string(self)
    }

    fn plain_text(&self) -> String {
        scalar_string(self).unwrap_or_default()
    }
}

/// The flat string a value projects to, joining a non-empty unnamed tuple with `", "`, or `None` when it cannot project.
///
/// Bare scalars delegate to [`tomet_scalar::Scalar::text`]; `Scalar::None` projects to an empty string.
/// Unnamed tuples project if every element projects. Named or empty tuples, constructors, elements, blocks,
/// expressions, holes, and type slots return `None`.
pub fn scalar_string(v: &Value) -> Option<String> {
    match v {
        Value::Scalar(tomet_scalar::Scalar::None) => Some(String::new()),
        Value::Scalar(s) => s.text().map(|text| text.into_owned()),
        Value::Tuple(tuple) if !tuple.is_empty() && tuple.has_no_bindings() => {
            let parts: Option<Vec<String>> = tuple.unnamed().map(scalar_string).collect();
            Some(parts?.join(", "))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scalar_string_and_plain_text() {
        use tomet_scalar::Scalar;

        assert_eq!(
            Value::Scalar(Scalar::None).scalar_string(),
            Some("".to_string())
        );
        assert_eq!(Value::Scalar(Scalar::None).plain_text(), "");
        assert_eq!(
            Value::Scalar(Scalar::Auto).scalar_string(),
            Some("auto".to_string())
        );
        assert_eq!(Value::Scalar(Scalar::Auto).plain_text(), "auto");

        assert_eq!(
            Value::Scalar(Scalar::Bool(true)).scalar_string(),
            Some("true".to_string())
        );
        assert_eq!(
            Value::Scalar(Scalar::Int(42)).scalar_string(),
            Some("42".to_string())
        );
        assert_eq!(
            Value::Scalar(Scalar::Float(3.14)).scalar_string(),
            Some("3.14".to_string())
        );
        assert_eq!(
            Value::Scalar(Scalar::Number("1.10".into())).scalar_string(),
            Some("1.10".to_string())
        );
        assert_eq!(
            Value::Scalar(Scalar::Text("hello".into())).scalar_string(),
            Some("hello".to_string())
        );

        let seq = Value::Tuple(Tuple::from_unnamed([
            Value::Scalar(Scalar::Text("a".into())),
            Value::Scalar(Scalar::Int(1)),
            Value::Scalar(Scalar::Bool(false)),
        ]));
        assert_eq!(seq.scalar_string(), Some("a, 1, false".to_string()));
        assert_eq!(seq.plain_text(), "a, 1, false");

        let map = Value::Tuple(Tuple::from_named([(
            "k".into(),
            Value::Scalar(Scalar::Int(1)),
        )]));
        assert_eq!(map.scalar_string(), None);
        assert_eq!(map.plain_text(), "");

        let seq_with_map = Value::Tuple(Tuple::from_unnamed([
            Value::Scalar(Scalar::Text("a".into())),
            map,
        ]));
        assert_eq!(seq_with_map.scalar_string(), None);
        assert_eq!(seq_with_map.plain_text(), "");
    }

    #[test]
    fn a_kept_number_is_read_as_the_number_it_spells() {
        use tomet_scalar::Scalar;

        let one_ten = Value::Scalar(Scalar::Number("1.10".to_string()));
        assert_eq!(one_ten.as_f64(), Some(1.1));
        assert_eq!(one_ten.as_i64(), None);
        assert_eq!(
            Value::Scalar(Scalar::Number("-0".to_string())).as_i64(),
            Some(0)
        );
        let big = Value::Scalar(Scalar::Number("12345678901234567890".to_string()));
        assert_eq!(big.as_i64(), None);
        assert_eq!(big.as_f64(), Some(1.2345678901234567e19));
        // too large for an f64: there is no number to read, only the text
        let huge = Value::Scalar(Scalar::Number("1e999".to_string()));
        assert_eq!(huge.as_f64(), None);
        assert_eq!(
            huge.as_scalar().and_then(|s| s.text()).as_deref(),
            Some("1e999")
        );
        // and it is not a string
        assert_eq!(one_ten.as_str(), None);
    }
}
