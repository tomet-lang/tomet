//! Decodes a `::rule(allow:(...), direct:@bool)` connect's own
//! `args` into a usable [`RuleArgs`].

use tomet_ast::{Connect, Name, Value};
use tomet_scalar::Scalar;

/// The decoded arguments of one `::rule(...)` connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleArgs {
    /// The names `allow:(...)` named, in source order. Never checked
    /// against declared vocabulary here -- only compared against what a
    /// descendant actually classifies as.
    pub allow: Vec<Name>,
    /// `direct:@bool` -- restrict the check to immediate children only.
    /// Defaults to `false` (every descendant, any depth).
    pub direct: bool,
}

/// Reads `connect.data.args` for a `::rule(...)` connect, or `None` if the
/// shape isn't recognized.
pub fn decode_rule_args(connect: &Connect) -> Option<RuleArgs> {
    let args = connect.data.args.as_ref()?;
    let allow_value = args.get("allow")?;
    let items_tuple = match allow_value {
        Value::Tuple(t) if t.has_no_bindings() => t,
        // `enum(...)` is written the same way, but means nothing of its own yet.
        Value::Constructor(callee, t) if callee == "enum" && t.has_no_bindings() => t,
        _ => return None,
    };
    let mut allow = Vec::with_capacity(items_tuple.len());
    for item in items_tuple.unnamed() {
        let Value::Scalar(Scalar::Text(s)) = item else {
            return None;
        };
        allow.push(name_from_dotted(s));
    }

    let direct = match args.get("direct") {
        Some(Value::Scalar(Scalar::Bool(b))) => *b,
        Some(_) => return None,
        None => false,
    };

    Some(RuleArgs { allow, direct })
}

/// `"ns.mycard"` -> a namespaced [`Name`]; `"card"` -> a bare one.
fn name_from_dotted(s: &str) -> Name {
    match s.split_once('.') {
        Some((namespace, name)) => Name::namespaced(namespace, name),
        None => Name::bare(s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_ast::Data;
    use tomet_span::Span;

    fn parse_connect(src: &str) -> Connect {
        let doc = tomet_ast_parser::parse_document(src).expect("valid Tomet source");
        let el = match &doc.body[0] {
            tomet_ast::Block::Element(el) => el,
            other => panic!("expected an element, got {other:?}"),
        };
        el.connects
            .first()
            .cloned()
            .expect("expected exactly one connect")
    }

    #[test]
    fn decodes_allow_and_defaults_direct_to_false() {
        let connect = parse_connect("@x[a]::rule(allow: (card))\n");
        assert_eq!(
            decode_rule_args(&connect),
            Some(RuleArgs {
                allow: vec![Name::bare("card")],
                direct: false,
            })
        );
    }

    #[test]
    fn decodes_multiple_allow_entries_including_namespaced_ones() {
        let connect = parse_connect("@x[a]::rule(allow: (card, ns.mycard), direct: true)\n");
        assert_eq!(
            decode_rule_args(&connect),
            Some(RuleArgs {
                allow: vec![Name::bare("card"), Name::namespaced("ns", "mycard")],
                direct: true,
            })
        );
    }

    #[test]
    fn named_field_in_enum_is_an_error() {
        let connect = parse_connect("@x[a]::rule(allow: enum(card, pkg: lucide))\n");
        assert_eq!(decode_rule_args(&connect), None);
    }

    #[test]
    fn missing_allow_is_none() {
        let connect = parse_connect("@x[a]::rule(direct: true)\n");
        assert_eq!(decode_rule_args(&connect), None);
    }

    #[test]
    fn no_args_at_all_is_none() {
        let connect = Connect {
            name: Name::bare("rule"),
            data: Data::default(),
            content: None,
            span: Span::default(),
        };
        assert_eq!(decode_rule_args(&connect), None);
    }

    #[test]
    fn enum_is_written_the_same_way_as_list() {
        let connect = parse_connect("@x[a]::rule(allow: enum(card))\n");
        assert_eq!(
            decode_rule_args(&connect),
            Some(RuleArgs {
                allow: vec![Name::bare("card")],
                direct: false,
            })
        );
    }

    #[test]
    fn allow_with_another_callee_is_none() {
        let connect = parse_connect("@x[a]::rule(allow: lst(card))\n");
        assert_eq!(decode_rule_args(&connect), None);
    }

    #[test]
    fn allow_not_a_call_is_none() {
        let connect = parse_connect("@x[a]::rule(allow: card)\n");
        assert_eq!(decode_rule_args(&connect), None);
    }
}
