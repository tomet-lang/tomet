//! What the vault adds to the evaluator's view of a document: the settings'
//! `type:` declarations applied to its `::meta`, and the document being
//! prepared standing in for its own path.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use tomet_ast::{Bindings, Block, Document, EntryKey, Member, Scope, Tuple, Value};
use tomet_config::{FieldConfig, PrinterConfig};
use tomet_expr::{
    CacheRequest, DirRef, DocRef, EvalError, EvalValue, PreparedBlocks, Resolver, typed_value,
};
use tomet_scalar::Scalar;
use tomet_type::{Kind, Type};

/// The document's `::meta`, typed by the settings' `meta` declarations.
///
/// -| a `list` field is a list: a lone value is wrapped, and the list is
///  | empty when the document lacks the field;
/// -| a `datetime` field is a datetime when its text reads as one, and stays
///  | text when it does not (`tomet check` is what reports the bad one, by
///  | the same `parse_datetime`);
/// -| a field whose type is text (`string`, `version`, `uuid`, `nanoid`) is the
///  | text it was written as, so `rev: 1.10` is `"1.10"` and not `1.1`;
/// -| every other declared field is `None` when the document lacks it;
/// -| a key that is neither declared nor written is absent from the map, so
///  | reading it is an error and a typo cannot turn into an answer of "no".
///
/// Keys the document writes without declaring them are kept as written.
pub fn typed_meta(config: &PrinterConfig, doc: &Document, doc_ref: &DocRef) -> EvalValue {
    let written = match tomet_attribute::document_meta(doc) {
        Some(Value::Tuple(tuple)) => tuple,
        _ => Tuple::new(),
    };
    let mut covered = BTreeSet::new();
    let mut root = typed_tuple(&written, None, &config.meta.fields, doc_ref, &mut covered);

    for (key, field) in &config.meta.fields {
        if covered.contains(key)
            || (field.field_type.is_none() && has_child_field(&config.meta.fields, key))
        {
            continue;
        }
        let segments: Vec<&str> = key.split('.').collect();
        insert_missing_field(&mut root, &segments, typed(field, None));
    }
    EvalValue::Tuple(root)
}

fn typed_tuple(
    tuple: &Tuple,
    prefix: Option<&str>,
    fields: &BTreeMap<String, FieldConfig>,
    doc_ref: &DocRef,
    covered: &mut BTreeSet<String>,
) -> Tuple<EvalValue> {
    let bindings = typed_bindings(tuple.bindings(), prefix, fields, doc_ref, covered);
    Tuple::try_from_bindings(bindings).expect("meta keys are unique")
}

fn typed_bindings(
    bindings: &Bindings,
    prefix: Option<&str>,
    fields: &BTreeMap<String, FieldConfig>,
    doc_ref: &DocRef,
    covered: &mut BTreeSet<String>,
) -> Bindings<EvalValue> {
    let mut entries = Vec::with_capacity(bindings.len());
    for (key, member) in bindings.named() {
        let path = match prefix {
            Some(p) => format!("{p}.{key}"),
            None => key.to_string(),
        };
        let eval_member = match member {
            Member::Scope(scope) => {
                covered.insert(path.clone());
                Member::Scope(Scope::from_bindings(typed_bindings(
                    scope.bindings(),
                    Some(&path),
                    fields,
                    doc_ref,
                    covered,
                )))
            }
            Member::Value(Value::Tuple(sub)) if !sub.has_no_bindings() => {
                covered.insert(path.clone());
                Member::Value(EvalValue::Tuple(typed_tuple(
                    sub,
                    Some(&path),
                    fields,
                    doc_ref,
                    covered,
                )))
            }
            Member::Value(value) => {
                let eval_value = match fields.get(&path) {
                    Some(field) => {
                        covered.insert(path);
                        typed(field, Some((value, doc_ref)))
                    }
                    None => EvalValue::from_ast(value, doc_ref),
                };
                Member::Value(eval_value)
            }
        };
        entries.push((EntryKey::Name(key.to_string()), eval_member));
    }
    Bindings::try_from_entries(entries).expect("meta keys are unique")
}

fn has_child_field(fields: &BTreeMap<String, FieldConfig>, key: &str) -> bool {
    let prefix = format!("{key}.");
    fields.keys().any(|k| k.starts_with(&prefix))
}

fn insert_missing_field(tuple: &mut Tuple<EvalValue>, segments: &[&str], value: EvalValue) {
    let [head, rest @ ..] = segments else {
        return;
    };
    if rest.is_empty() {
        if !tuple.contains_key(head) {
            let _ = tuple.try_push_named(*head, value);
        }
        return;
    }
    if !tuple.contains_key(head) {
        let _ = tuple.try_push_named(*head, EvalValue::Tuple(Tuple::new()));
    }
    if let Some(EvalValue::Tuple(sub)) = tuple.get_mut(head)
        && (sub.is_empty() || !sub.has_no_bindings())
    {
        insert_missing_field(sub, rest, value);
    } else if let Some(sub_scope) = tuple.get_scope_mut(head) {
        insert_missing_field_in_bindings(sub_scope.bindings_mut(), rest, value);
    }
}

fn insert_missing_field_in_bindings(
    bindings: &mut Bindings<EvalValue>,
    segments: &[&str],
    value: EvalValue,
) {
    let [head, rest @ ..] = segments else {
        return;
    };
    if rest.is_empty() {
        if !bindings.contains_key(head) {
            bindings.set_value(head, value);
        }
        return;
    }
    if !bindings.contains_key(head) {
        bindings.set_scope(head, Scope::new());
    }
    if let Some(sub_scope) = bindings.get_scope_mut(head) {
        insert_missing_field_in_bindings(sub_scope.bindings_mut(), rest, value);
    } else if let Some(EvalValue::Tuple(sub)) = bindings.get_value_mut(head)
        && (sub.is_empty() || !sub.has_no_bindings())
    {
        insert_missing_field(sub, rest, value);
    }
}

fn typed(field: &FieldConfig, value: Option<(&Value, &DocRef)>) -> EvalValue {
    let ty = field
        .field_type
        .as_deref()
        .and_then(|s| s.parse::<Type>().ok());
    match (ty, value) {
        (Some(ty), None) if ty.kind() == Kind::List => EvalValue::Tuple(Tuple::new()),
        (Some(ty), Some((value, doc))) => typed_value(&ty, value, doc),
        (None, Some((value, doc))) => EvalValue::from_ast(value, doc),
        (_, None) => EvalValue::Scalar(Scalar::None),
    }
}

/// A resolver in which one document -- the one being prepared -- is what its
/// own path says it is, and everything else is asked of `inner`.
///
/// This is how a reference is answered from the document **as written**:
/// `prepare` rewrites the document in place, and the evaluator must not see
/// a half-rewritten one when `$(#intro)` is resolved.
pub struct Overlay<'a> {
    pub path: DocRef,
    pub snapshot: Arc<Document>,
    pub meta: EvalValue,
    pub inner: &'a dyn Resolver,
}

impl Resolver for Overlay<'_> {
    fn document(&self, doc: &DocRef) -> Result<Arc<Document>, String> {
        if *doc == self.path {
            Ok(self.snapshot.clone())
        } else {
            self.inner.document(doc)
        }
    }

    fn note(&self, name: &str) -> Result<DocRef, String> {
        self.inner.note(name)
    }

    fn dir_docs(&self, dir: &DirRef) -> Result<Vec<DocRef>, String> {
        self.inner.dir_docs(dir)
    }

    fn meta(&self, doc: &DocRef) -> Result<EvalValue, String> {
        if *doc == self.path {
            Ok(self.meta.clone())
        } else {
            self.inner.meta(doc)
        }
    }

    fn source(&self, doc: &DocRef) -> Result<String, String> {
        self.inner.source(doc)
    }

    fn prepare_blocks(
        &self,
        doc: &DocRef,
        blocks: Vec<Block>,
        includes: &[DocRef],
    ) -> Result<PreparedBlocks, String> {
        self.inner.prepare_blocks(doc, blocks, includes)
    }

    fn rebase_links(&self, blocks: Vec<Block>, from: &DocRef, to: &DocRef) -> Vec<Block> {
        tomet_semantics::rebase_relative_links(blocks, &from.0, &to.0)
    }

    fn cache(&self, req: &CacheRequest) -> Result<EvalValue, EvalError> {
        self.inner.cache(req)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_expr::MemoryResolver;

    fn config(settings: &str) -> PrinterConfig {
        tomet_config::load_config_from_str(settings).expect("valid settings")
    }

    const SETTINGS: &str = "::field(
  tags: (type: list)
  created: (type: datetime, format: rfc3339)
  title: (type: string)
  rev: (type: version)
  note: (always_newline: true)
)
";

    fn meta_of(src: &str) -> EvalValue {
        let doc = tomet_ast_parser::parse_document(src).unwrap();
        typed_meta(&config(SETTINGS), &doc, &DocRef("a.tmt".into()))
    }

    fn field<'a>(meta: &'a EvalValue, key: &str) -> Option<&'a EvalValue> {
        match meta {
            EvalValue::Tuple(tuple) => tuple.get(key),
            _ => None,
        }
    }

    #[test]
    fn a_list_field_the_document_lacks_is_an_empty_list() {
        let meta = meta_of("::meta(title: A)\n");
        assert_eq!(field(&meta, "tags"), Some(&EvalValue::Tuple(Tuple::new())));
    }

    #[test]
    fn a_list_field_written_as_one_value_is_a_list_of_one() {
        let meta = meta_of("::meta(tags: rust)\n");
        assert_eq!(
            field(&meta, "tags"),
            Some(&EvalValue::Tuple(Tuple::from_unnamed(vec![
                EvalValue::Scalar(Scalar::Text("rust".into()))
            ])))
        );
        let meta = meta_of("::meta(tags: (a, b))\n");
        assert_eq!(
            field(&meta, "tags"),
            Some(&EvalValue::Tuple(Tuple::from_unnamed(vec![
                EvalValue::Scalar(Scalar::Text("a".into())),
                EvalValue::Scalar(Scalar::Text("b".into()))
            ])))
        );
    }

    /// A field whose type is text is the text it was written as: a bare `1.10` is the
    /// version `1.10`, not the number `1.1`; and a `title` of `2024` is `"2024"`.
    #[test]
    fn a_text_field_is_the_text_it_was_written_as() {
        let meta = meta_of("::meta(rev: 1.10, title: 2024)\n");
        assert_eq!(
            field(&meta, "rev"),
            Some(&EvalValue::Scalar(Scalar::Text("1.10".into())))
        );
        assert_eq!(
            field(&meta, "title"),
            Some(&EvalValue::Scalar(Scalar::Text("2024".into())))
        );
        // not declared: read as it is, preserving the written number
        let meta = meta_of("::meta(other: 1.10)\n");
        assert_eq!(
            field(&meta, "other"),
            Some(&EvalValue::Scalar(Scalar::Number("1.10".into())))
        );
    }

    #[test]
    fn a_declared_field_the_document_lacks_is_none() {
        let meta = meta_of("::meta(tags: a)\n");
        assert_eq!(
            field(&meta, "title"),
            Some(&EvalValue::Scalar(Scalar::None))
        );
        assert_eq!(
            field(&meta, "created"),
            Some(&EvalValue::Scalar(Scalar::None))
        );
        assert_eq!(field(&meta, "note"), Some(&EvalValue::Scalar(Scalar::None)));
    }

    #[test]
    fn a_datetime_field_becomes_a_datetime_and_bad_text_stays_text() {
        let meta = meta_of("::meta(created: \"2026-10-17T09:00:00+09:00\")\n");
        assert!(matches!(
            field(&meta, "created"),
            Some(EvalValue::DateTime(_))
        ));
        let meta = meta_of("::meta(created: yesterday)\n");
        assert_eq!(
            field(&meta, "created"),
            Some(&EvalValue::Scalar(Scalar::Text("yesterday".into())))
        );
    }

    /// The forms `tomet format` rewrites as RFC 3339 are datetimes here too;
    /// a missing offset is UTC.
    #[test]
    fn the_looser_iso_8601_forms_are_datetimes_too() {
        for text in ["2026-10-17", "2026-10-17T09:00", "2026-10-17 09:00:00"] {
            let meta = meta_of(&format!("::meta(created: \"{text}\")\n"));
            assert!(
                matches!(field(&meta, "created"), Some(EvalValue::DateTime(_))),
                "{text}"
            );
        }
    }

    #[test]
    fn an_undeclared_key_is_absent_unless_written() {
        let meta = meta_of("::meta(title: A)\n");
        assert_eq!(field(&meta, "draft"), None);
        let meta = meta_of("::meta(draft: true)\n");
        assert_eq!(
            field(&meta, "draft"),
            Some(&EvalValue::Scalar(Scalar::Bool(true)))
        );
    }

    #[test]
    fn a_document_without_meta_still_has_the_declared_fields() {
        let meta = meta_of("Just text.\n");
        assert_eq!(field(&meta, "tags"), Some(&EvalValue::Tuple(Tuple::new())));
        assert_eq!(
            field(&meta, "title"),
            Some(&EvalValue::Scalar(Scalar::None))
        );
    }

    #[test]
    fn the_overlay_answers_for_its_own_path_and_defers_for_the_rest() {
        let inner = MemoryResolver::new()
            .with_source("a.tmt", "::meta(title: from-inner)\n")
            .unwrap()
            .with_source("b.tmt", "::meta(title: B)\n")
            .unwrap();
        let rewritten =
            Arc::new(tomet_ast_parser::parse_document("::meta(title: mine)\n").unwrap());
        let overlay = Overlay {
            path: DocRef("a.tmt".into()),
            snapshot: rewritten.clone(),
            meta: EvalValue::Scalar(Scalar::Text("overlaid".into())),
            inner: &inner,
        };
        assert!(Arc::ptr_eq(
            &overlay.document(&DocRef("a.tmt".into())).unwrap(),
            &rewritten
        ));
        assert_eq!(
            overlay.meta(&DocRef("a.tmt".into())),
            Ok(EvalValue::Scalar(Scalar::Text("overlaid".into())))
        );
        assert!(overlay.document(&DocRef("b.tmt".into())).is_ok());
        assert_ne!(
            overlay.meta(&DocRef("b.tmt".into())),
            Ok(EvalValue::Scalar(Scalar::Text("overlaid".into())))
        );
    }

    #[test]
    fn the_overlay_forwards_cache_requests_to_inner() {
        let inner = MemoryResolver::new().with_cache(
            "command",
            "whoami",
            EvalValue::Scalar(Scalar::Text("alice".into())),
        );
        let snapshot = Arc::new(tomet_ast_parser::parse_document("hello\n").unwrap());
        let overlay = Overlay {
            path: DocRef("a.tmt".into()),
            snapshot,
            meta: EvalValue::Tuple(Tuple::new()),
            inner: &inner,
        };
        let req = CacheRequest {
            kind: "command".into(),
            key: "whoami".into(),
            local: false,
            inputs: vec![],
        };
        assert_eq!(
            overlay.cache(&req),
            Ok(EvalValue::Scalar(Scalar::Text("alice".into())))
        );
    }

    #[test]
    fn dotted_and_nested_meta_fields_are_typed_in_place_without_flat_duplicates() {
        let cfg = config(
            "::field(\n  url.wiki: (type: list)\n  url.meta.created: (type: datetime, format: rfc3339)\n  url.rev: (type: version)\n)\n",
        );
        let typed_of = |src: &str| {
            let doc = tomet_ast_parser::parse_document(src).unwrap();
            typed_meta(&cfg, &doc, &DocRef("a.tmt".into()))
        };

        for src in [
            "::meta(url.wiki: \"https://example.test\", url.meta.created: \"2026-10-17T09:00:00+09:00\", url.rev: 1.10)\n",
            "::meta(url { wiki: \"https://example.test\", meta { created: \"2026-10-17T09:00:00+09:00\" }, rev: 1.10 })\n",
        ] {
            let meta = typed_of(src);
            assert_eq!(field(&meta, "url.wiki"), None, "{src}");
            assert_eq!(field(&meta, "url.meta.created"), None, "{src}");
            assert_eq!(field(&meta, "url.rev"), None, "{src}");

            let EvalValue::Tuple(root) = &meta else {
                panic!("expected tuple root");
            };
            let url = root.get_scope("url").expect("nested url scope");
            assert_eq!(
                url.get_value("wiki"),
                Some(&EvalValue::Tuple(Tuple::from_unnamed(vec![
                    EvalValue::Scalar(Scalar::Text("https://example.test".into())),
                ]))),
                "{src}"
            );
            assert_eq!(
                url.get_value("rev"),
                Some(&EvalValue::Scalar(Scalar::Text("1.10".into()))),
                "{src}"
            );
            let nested_meta = url.get_scope("meta").expect("nested url.meta scope");
            assert!(
                matches!(nested_meta.get_value("created"), Some(EvalValue::DateTime(_))),
                "{src}"
            );
        }

        // Missing declared dotted fields populate nested maps rather than flat dotted keys.
        let missing = typed_of("::meta(title: A)\n");
        assert_eq!(field(&missing, "url.wiki"), None);
        let url = field(&missing, "url").expect("nested url defaults");
        assert_eq!(field(url, "wiki"), Some(&EvalValue::Tuple(Tuple::new())));
        assert_eq!(field(url, "rev"), Some(&EvalValue::Scalar(Scalar::None)));
        let nested_meta = field(url, "meta").expect("nested url.meta defaults");
        assert_eq!(
            field(nested_meta, "created"),
            Some(&EvalValue::Scalar(Scalar::None))
        );

        // Partial sibling under `url` merges missing declared subfields cleanly.
        let partial = typed_of("::meta(url.main: \"https://main.test\")\n");
        let EvalValue::Tuple(partial_root) = &partial else {
            panic!("expected tuple root");
        };
        let url = partial_root.get_scope("url").expect("nested url scope");
        assert_eq!(
            url.get_value("main"),
            Some(&EvalValue::Scalar(Scalar::Text("https://main.test".into())))
        );
        assert_eq!(url.get_value("wiki"), Some(&EvalValue::Tuple(Tuple::new())));

        // A document writing a scalar at `url` keeps it intact without panicking.
        let scalar_url = typed_of("::meta(url: \"https://flat.test\")\n");
        assert_eq!(
            field(&scalar_url, "url"),
            Some(&EvalValue::Scalar(Scalar::Text("https://flat.test".into())))
        );
    }
}
