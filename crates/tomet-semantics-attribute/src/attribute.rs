use tomet_ast::{Document, Tuple, Value};
use tomet_semantics_core::TupleView;
use tomet_span::Span;

use crate::kind::{AttributeKind, REGISTRATION, Scope};

/// An attribute: its name, the `(args)` it was written with, and the `[prose]` after them.
///
/// A `.tmt` document gives one through [`Attribute::from_ast`]; a `.ctmt` file's header is the same
/// things. An attribute takes no `{...}`: that is the sugar of a `::meta(...)` connect, and an
/// attribute is attached to nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct Attribute {
    /// The name of the attribute, after `::`, namespace included as written
    /// (`catasto.upstream`).
    pub name: String,
    /// `(args)` as written: a positional argument is still unnamed
    /// ([`args_view`](Attribute::args_view) views it with its aliases).
    pub args: Option<Tuple>,
    /// `[prose]` as written, a [`Value::Blocks`].
    pub prose: Option<Value>,
}

/// Why an attribute's `(args)` and `[prose]` do not make entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntriesError {
    /// A value without a name where `name: value` entries are: `::macro(gh)`, `::meta(2, a: 1)`.
    ValueWithoutName,
    /// A `[prose]` where there is nothing it could be the prose of: on an attribute head
    /// (`::field[ x ]`).
    UnexpectedProse,
    /// A `[prose]` along with a value written some other way.
    ProseAndValue,
}

impl Attribute {
    /// An attribute built from its parts.
    pub fn new(name: impl AsRef<str>, args: Option<Tuple>) -> Attribute {
        Attribute::with_prose(name, args, None)
    }

    /// [`new`](Attribute::new), with the `[prose]` it was written with.
    pub fn with_prose(
        name: impl AsRef<str>,
        args: Option<Tuple>,
        prose: Option<Value>,
    ) -> Attribute {
        Attribute {
            name: name.as_ref().to_string(),
            args,
            prose,
        }
    }

    /// The declaration a written `::name` is. Written `@name`, an element is not an attribute,
    /// whatever the name -- the validator says so, and nothing reads it as one.
    ///
    /// Whether the name is a standard attribute is [`kind`](Attribute::kind).
    pub fn from_ast(attribute: &tomet_ast::Attribute) -> Option<Attribute> {
        Some(Attribute::with_prose(
            attribute.name.to_string(),
            attribute.args.clone(),
            attribute
                .content
                .as_ref()
                .map(|blocks| Value::Blocks(blocks.clone())),
        ))
    }

    /// The standard attribute this is, when its name is one: written bare, or in `std`
    /// (`::std.kind` is `::kind`). A name in any other namespace (`::catasto.upstream`) is a
    /// vocabulary's attribute and no standard attribute.
    pub fn kind(&self) -> Option<AttributeKind> {
        AttributeKind::from_name(self.std_name()?)
    }

    /// The name as `std` has it, when it is written in `std`: bare, or after `std.`.
    pub(crate) fn std_name(&self) -> Option<&str> {
        let name = self.name.strip_prefix("std.").unwrap_or(&self.name);
        (!name.contains('.')).then_some(name)
    }

    /// Whether this is the header a document names itself with, as against an entry of a registry:
    /// `::blueprint(daily)`, `::dictionary(name: tomet)`, and `::vocabulary(deck, version: "0.1.0")` are;
    /// `::blueprint(daily: @file(...))` and `::vocabulary(@file(...))` are not.
    /// Only an attribute with a header of its own ([`Spec::own_header`](crate::Spec::own_header)) can be one.
    pub fn is_own_header(&self) -> bool {
        let Some(kind) = self.kind() else {
            return false;
        };
        if !kind.spec().own_header {
            return false;
        }
        match (kind, &self.args) {
            (_, None) => true,
            (AttributeKind::Vocabulary, Some(tuple)) => {
                tuple
                    .bindings()
                    .named()
                    .any(|(name, _)| matches!(name, "namespace" | "version" | "open"))
                    || tuple
                        .nth_unnamed(0)
                        .is_some_and(|first| !matches!(first, Value::Element(_)))
            }
            (_, Some(tuple)) => {
                !tuple.has_no_items()
                    || tuple
                        .bindings()
                        .named()
                        .any(|(name, _)| kind.positional_keys().contains(&name))
            }
        }
    }

    /// Where this attribute may be written, by its form: a registration (an attribute with a header
    /// of its own, not written as that header) is the vault's ([`REGISTRATION`]); anything else is
    /// where its kind may be written ([`Spec::scope`](crate::Spec::scope)). `None` for an attribute
    /// that is not a standard one.
    pub fn scope(&self) -> Option<Scope> {
        let spec = self.kind()?.spec();
        Some(if spec.own_header && !self.is_own_header() {
            REGISTRATION
        } else {
            spec.scope
        })
    }

    /// A view over `(args)` and the attribute's signature: slot names alias the unnamed entries,
    /// without rewriting the tuple.
    pub fn args_view(&self) -> Option<TupleView<'_, '_>> {
        let args = self.args.as_ref()?;
        let keys = self.kind().map_or(&[][..], AttributeKind::positional_keys);
        Some(TupleView::new(args, keys))
    }

    /// What this attribute says, as `(name, member)` entries of its declaration.
    ///
    /// Keyed bindings are the entries: `::field(author: (type: string))` has a value entry
    /// `("author", Member::Value(...))`, while `::field(url.wiki { type: list })` has a scope entry
    /// `("url", Member::Scope(...))`. `::name()` has no entries, and is not an error.
    pub fn entries(&self) -> Result<Vec<(String, tomet_ast::Member)>, EntriesError> {
        if self.prose.is_some() {
            return Err(EntriesError::UnexpectedProse);
        }
        match &self.args {
            None => Ok(Vec::new()),
            Some(tuple) if tuple.has_no_items() => Ok(tuple
                .bindings()
                .named()
                .map(|(k, m)| (k.to_string(), m.clone()))
                .collect()),
            Some(_) => Err(EntriesError::ValueWithoutName),
        }
    }
}

/// A standard attribute found at the top of a document.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub kind: AttributeKind,
    pub attribute: Attribute,
    /// Where it is written.
    pub span: Span,
}

/// The standard attributes at the top level of `file`, in the order written.
pub fn attributes<B>(file: &Document<B>) -> Vec<Found> {
    attributes_from_header(&file.header)
}

/// The standard attributes from a file header, in the order written.
pub fn attributes_from_header(header: &[tomet_ast::Attribute]) -> Vec<Found> {
    let mut found = Vec::new();
    for written in header {
        if let Some(attribute) = Attribute::from_ast(written)
            && let Some(kind) = attribute.kind()
        {
            found.push(Found {
                kind,
                attribute,
                span: written.span,
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_scalar::Scalar;

    fn parse(src: &str) -> Document {
        tomet_ast_parser::parse_document(src).expect("parses")
    }

    #[test]
    fn a_double_colon_element_is_an_attribute() {
        let doc = parse("::kind(config, 2)\n::meta(id: x)\n\nBody.\n");
        let found = attributes(&doc);
        assert_eq!(
            found.iter().map(|f| f.kind).collect::<Vec<_>>(),
            [AttributeKind::Kind, AttributeKind::Meta]
        );
        let kind = &found[0].attribute;
        assert_eq!(kind.name, "kind");
        let view0 = kind.args_view().unwrap();
        assert_eq!(
            view0.get("kind"),
            Some(&Value::Scalar(Scalar::Text("config".into())))
        );
        assert_eq!(
            view0.get("0"),
            Some(&Value::Scalar(Scalar::Text("config".into())))
        );
        assert_eq!(view0.get("version"), Some(&Value::Scalar(Scalar::Int(2))));
        assert_eq!(view0.get("1"), Some(&Value::Scalar(Scalar::Int(2))));
        assert_eq!(
            kind.args.as_ref(),
            Some(&Tuple::from_unnamed([
                Value::Scalar(Scalar::Text("config".into())),
                Value::Scalar(Scalar::Int(2)),
            ]))
        );
        let view1 = found[1].attribute.args_view().unwrap();
        assert_eq!(
            view1.get("id"),
            Some(&Value::Scalar(Scalar::Text("x".into())))
        );
        assert_eq!(view1.get("0"), None);
    }

    #[test]
    fn an_at_element_is_not_an_attribute_whatever_its_name() {
        let doc = parse("@meta(id: x)\n");
        assert!(attributes(&doc).is_empty());
    }

    #[test]
    fn a_name_that_is_not_standard_is_not_found() {
        // a user vocabulary's preamble element is the vocabulary's, not this table's
        assert!(attributes(&parse("::character(birth: 1990)\n")).is_empty());
    }

    fn entries_of(src: &str) -> Vec<(String, tomet_ast::Member)> {
        let doc = parse(src);
        let mut all = Vec::new();
        for found in attributes(&doc) {
            all.extend(found.attribute.entries().expect("entries"));
        }
        all
    }

    fn text(s: &str) -> Value {
        Value::Scalar(Scalar::Text(s.into()))
    }

    #[test]
    fn a_dotted_head_is_namespaced() {
        let doc = parse("::field.author(type: string)\n::std.kind(config)\n");
        let found = attributes(&doc);
        assert_eq!(
            found.iter().map(|f| f.kind).collect::<Vec<_>>(),
            [AttributeKind::Kind]
        );
        assert_eq!(found[0].attribute.name, "std.kind");
    }

    #[test]
    fn the_grouped_form_produces_entries() {
        let grouped = entries_of("::macro(copyright: \"(C)\")\n");
        assert_eq!(
            grouped,
            [("copyright".to_string(), tomet_ast::Member::Value(text("(C)")))]
        );

        let grouped = entries_of("::field(author: (type: string, required: true))\n");
        assert_eq!(grouped[0].0, "author");

        assert_eq!(
            entries_of("::field(url.wiki: (type: list))\n"),
            [(
                "url".to_string(),
                tomet_ast::Member::Scope(tomet_ast::Scope::from_named([(
                    "wiki".to_string(),
                    Value::Tuple(Tuple::from_named([("type".to_string(), text("list"))]))
                )]))
            )]
        );
        assert_eq!(
            entries_of("::field(\"url.wiki\": (type: list))\n")[0].0,
            "url.wiki"
        );
    }

    #[test]
    fn several_positional_arguments_are_a_sequence() {
        assert_eq!(
            entries_of("::workspace(ignore: (\"target\", \".git\"))\n"),
            [(
                "ignore".to_string(),
                tomet_ast::Member::Value(Value::Tuple(Tuple::from_unnamed([
                    text("target"),
                    text(".git")
                ])))
            )]
        );
    }

    #[test]
    fn the_prose_of_a_macro_is_the_macro() {
        let entries = entries_of("::macro(card: [ @card[ $(1) ] ])\n");
        assert_eq!(entries[0].0, "card");
        assert!(matches!(
            entries[0].1,
            tomet_ast::Member::Value(Value::Blocks(_))
        ));
    }

    #[test]
    fn an_attribute_that_joined_a_paragraph_is_still_found() {
        let doc = parse("::kind(a)\n::use(deck)\n");
        assert_eq!(attributes(&doc).len(), 2);
    }
}
