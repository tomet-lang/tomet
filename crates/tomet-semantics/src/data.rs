//! An element's value as data.
//!
//! `{...}` is the only data syntax cotomet has; `element_data` is the single
//! place every caller reads an element's `{...}` group through, so none of
//! them need to know `Group`'s shape themselves.

/// An element's value as data: a `{...}` group's `key: value` pairs, or
/// `None` if the element has no value group at all.
pub fn element_data(el: tomet_ast::ElementView<'_>) -> Option<tomet_ast::Value> {
    data_of(el.data)
}

/// The `name: value` entries a declaration is written with, as a tuple: `::meta(title: T)` is
/// `( title: T )`, `::meta()` is the empty tuple, and `::field(author: ( type: string ))` is
/// `( author: ( type: string ) )`. `None` when the declaration is not written as entries.
///
/// What the head, the parentheses and a trailing `[...]` come to is
/// [`tomet_attribute::Attribute::entries`]'s to say; this only asks it.
pub fn attribute_entries(declaration: &tomet_ast::Attribute) -> Option<tomet_ast::Value> {
    tomet_attribute::Attribute::from_ast(declaration)?
        .entries()
        .ok()
        .map(|entries| {
            tomet_ast::Value::Tuple(
                tomet_ast::Tuple::try_from_bindings(
                    entries
                        .into_iter()
                        .map(|(k, m)| (tomet_ast::EntryKey::Name(k), m)),
                )
                .expect("Attribute::entries keys are distinct"),
            )
        })
}

fn data_of(data: &tomet_ast::Data) -> Option<tomet_ast::Value> {
    data.meta.as_ref().map(|meta| {
        tomet_ast::Value::Tuple(
            tomet_ast::Tuple::try_from_bindings(meta.clone())
                .expect("Bindings keys are distinct"),
        )
    })
}
