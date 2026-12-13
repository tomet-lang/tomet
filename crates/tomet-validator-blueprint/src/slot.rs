//! Type slot decoding (`SlotSpec`, `SlotType`, `EnumVariant`) for `.blueprint.ctmt` schemas.
//!
//! Translates AST [`TypeSlot`] expressions into structured schema specifications:
//! built-in [`tomet_type::Type`]s, namespaced constructors (`namespace.name`),
//! `enum(...)` unions (including nested `enum(...)` and tuple `Seq` variants),
//! and tuple/map schemas, while separating blueprint-level `optional: true`
//! from pure base-type evaluation.

use std::collections::{HashMap, HashSet};
use std::fmt;

use tomet_ast::{Expr, ExprKind, TypeSlot};
use tomet_expr::{DocRef, EvalContext, EvalValue, NoResolver, evaluate_type};
use tomet_scalar::Scalar;
use tomet_semantics::Bindings;
use tomet_semantics_core::{admits, admits_default, datum_value};
use tomet_span::Span;
use tomet_spelling::scalar_spelling;
use tomet_type::{Datum, Kind, Type};

use crate::ctmt::{
    MapEntrySchema, MapSchema, MemberSchema, TupleSchema, ValueSchema, value_matches_tuple,
    value_schema_is_optional,
};

/// A decoded type slot specification in a `.blueprint.ctmt` document.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotSpec {
    pub ty: SlotType,
    pub optional: bool,
    pub default: Option<Datum>,
    pub span: Span,
}

/// The value constraint expressed by a [`SlotSpec`].
#[derive(Debug, Clone, PartialEq)]
pub enum SlotType {
    /// A built-in [`tomet_type::Type`] (`string`, `int`, `list(...)`, `uuid(...)`, etc.).
    Builtin(Type),
    /// A reference to a locally declared `::type(...)` name.
    Named(String),
    /// A namespaced constructor call (`catasto.git`, etc.).
    Constructor { namespace: String, name: String },
    /// An enumeration of allowed variants (`enum("follow", "copy", catasto.git, ...)`).
    Enum(Vec<EnumVariant>),
    /// A positional and/or named tuple schema (`(catasto.git, executable: bool(optional: true))`).
    Tuple(Box<TupleSchema>),
    /// A homogeneous list whose item type is a blueprint schema (e.g. `list(entry)` or
    /// `list(catasto.git, length: 2)`).
    List {
        item: Box<ValueSchema>,
        length: Option<usize>,
    },
}

/// A single allowed alternative inside `enum(...)`.
#[derive(Debug, Clone, PartialEq)]
pub enum EnumVariant {
    /// A literal scalar value (`"follow"`, `42`, `true`, `none`, `auto`).
    Literal(Scalar),
    /// A reference to a locally declared `::type(...)` name.
    Named(String),
    /// A namespaced constructor call (`catasto.git`).
    Constructor { namespace: String, name: String },
    /// A built-in type (`string`, `int`, `list(...)`, etc.).
    Type(Type),
    /// A nested `enum(...)` union.
    Enum(Vec<EnumVariant>),
    /// A positional and/or named tuple (`(enum(...), executable: bool(optional: true))`).
    Tuple(Box<TupleSchema>),
    /// A homogeneous list whose item type is a blueprint schema (`list(entry)`).
    List {
        item: Box<ValueSchema>,
        length: Option<usize>,
    },
}

impl fmt::Display for EnumVariant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EnumVariant::Literal(s) => write!(f, "`{}`", scalar_spelling(s)),
            EnumVariant::Named(name) => write!(f, "`{name}`"),
            EnumVariant::Constructor { namespace, name } => write!(f, "`{namespace}.{name}(...)`"),
            EnumVariant::Type(ty) => write!(f, "`{ty}`"),
            EnumVariant::Enum(variants) => {
                write!(f, "enum(")?;
                for (i, v) in variants.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{v}")?;
                }
                write!(f, ")")
            }
            EnumVariant::Tuple(tuple) => write!(f, "{tuple}"),
            EnumVariant::List { item, length } => format_list_display(f, item, *length),
        }
    }
}

impl fmt::Display for SlotType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SlotType::Builtin(ty) => write!(f, "`{ty}`"),
            SlotType::Named(name) => write!(f, "`{name}`"),
            SlotType::Constructor { namespace, name } => write!(f, "`{namespace}.{name}(...)`"),
            SlotType::Enum(variants) => {
                write!(f, "one of ")?;
                for (i, v) in variants.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{v}")?;
                }
                Ok(())
            }
            SlotType::Tuple(tuple) => write!(f, "{tuple}"),
            SlotType::List { item, length } => format_list_display(f, item, *length),
        }
    }
}

fn format_list_display(
    f: &mut fmt::Formatter<'_>,
    item: &ValueSchema,
    length: Option<usize>,
) -> fmt::Result {
    match length {
        Some(n) => write!(f, "list({item}, length: {n})"),
        None => write!(f, "list({item})"),
    }
}

impl SlotSpec {
    /// Decodes a [`TypeSlot`] AST node into a [`SlotSpec`] without local `::type` names.
    pub fn from_type_slot(seat: &TypeSlot) -> Result<Self, String> {
        Self::from_type_slot_in(seat, &HashSet::new())
    }

    /// Decodes a [`TypeSlot`] AST node into a [`SlotSpec`], resolving local `::type` names
    /// against `known_types`.
    pub fn from_type_slot_in(
        seat: &TypeSlot,
        known_types: &HashSet<String>,
    ) -> Result<Self, String> {
        Self::from_expr_in(&seat.expr, seat.span, known_types)
    }

    /// Decodes an [`Expr`] in slot position into a [`SlotSpec`] without local `::type` names.
    #[cfg(test)]
    pub(crate) fn from_expr(expr: &Expr, span: Span) -> Result<Self, String> {
        Self::from_expr_in(expr, span, &HashSet::new())
    }

    /// Decodes an [`Expr`] in slot position into a [`SlotSpec`], resolving local `::type` names
    /// against `known_types`.
    pub(crate) fn from_expr_in(
        expr: &Expr,
        span: Span,
        known_types: &HashSet<String>,
    ) -> Result<Self, String> {
        match &expr.kind {
            ExprKind::Identifier(name) => {
                if name == "enum" {
                    return Err("`enum` requires at least one variant".to_string());
                }
                if known_types.contains(name) {
                    return Ok(SlotSpec {
                        ty: SlotType::Named(name.clone()),
                        optional: false,
                        default: None,
                        span,
                    });
                }
                let ty = eval_builtin_type(expr)?;
                Ok(SlotSpec {
                    ty: SlotType::Builtin(ty),
                    optional: false,
                    default: None,
                    span,
                })
            }
            ExprKind::Member { object, member } => {
                let ns = single_namespace(object)?;
                Ok(SlotSpec {
                    ty: SlotType::Constructor {
                        namespace: ns,
                        name: member.clone(),
                    },
                    optional: false,
                    default: None,
                    span,
                })
            }
            ExprKind::Call { callee, args } => {
                let (optional, remaining) = extract_optional_arg(args)?;
                match &callee.kind {
                    ExprKind::Identifier(name) if name == "enum" => {
                        decode_enum_slot(&remaining, optional, span, known_types)
                    }
                    ExprKind::Identifier(name) if known_types.contains(name) => {
                        let default = extract_default_arg(&remaining, name)?;
                        Ok(SlotSpec {
                            ty: SlotType::Named(name.clone()),
                            optional,
                            default,
                            span,
                        })
                    }
                    ExprKind::Identifier(name) if name == "list" && !remaining.is_empty() => {
                        let stripped = Expr {
                            kind: ExprKind::Call {
                                callee: callee.clone(),
                                args: remaining.clone(),
                            },
                            span: expr.span,
                        };
                        match eval_builtin_type(&stripped) {
                            Ok(ty) => {
                                let default = ty.default().cloned();
                                Ok(SlotSpec {
                                    ty: SlotType::Builtin(ty),
                                    optional,
                                    default,
                                    span,
                                })
                            }
                            Err(builtin_err) => decode_custom_list_slot(
                                &remaining,
                                optional,
                                span,
                                known_types,
                                builtin_err,
                            ),
                        }
                    }
                    ExprKind::Identifier(_) => {
                        let stripped = if remaining.is_empty() {
                            callee.as_ref().clone()
                        } else {
                            Expr {
                                kind: ExprKind::Call {
                                    callee: callee.clone(),
                                    args: remaining,
                                },
                                span: expr.span,
                            }
                        };
                        let ty = eval_builtin_type(&stripped)?;
                        let default = ty.default().cloned();
                        Ok(SlotSpec {
                            ty: SlotType::Builtin(ty),
                            optional,
                            default,
                            span,
                        })
                    }
                    ExprKind::Member { object, member } => {
                        let ns = single_namespace(object)?;
                        let default = extract_default_arg(&remaining, &format!("{ns}.{member}"))?;
                        Ok(SlotSpec {
                            ty: SlotType::Constructor {
                                namespace: ns,
                                name: member.clone(),
                            },
                            optional,
                            default,
                            span,
                        })
                    }
                    _ => Err(format!("`{expr}` is not a valid type slot")),
                }
            }
            ExprKind::Seq(items) => {
                let tuple = decode_interp_tuple(items, known_types)?;
                Ok(SlotSpec {
                    ty: SlotType::Tuple(Box::new(tuple)),
                    optional: false,
                    default: None,
                    span,
                })
            }
            ExprKind::Group(inner) => {
                if matches!(&inner.kind, ExprKind::NamedArg { .. }) {
                    let tuple =
                        decode_interp_tuple(std::slice::from_ref(inner.as_ref()), known_types)?;
                    Ok(SlotSpec {
                        ty: SlotType::Tuple(Box::new(tuple)),
                        optional: false,
                        default: None,
                        span,
                    })
                } else {
                    Self::from_expr_in(inner, span, known_types)
                }
            }
            _ => Err(format!("`{expr}` is not a valid type slot")),
        }
    }
}

fn single_namespace(object: &Expr) -> Result<String, String> {
    match &object.kind {
        ExprKind::Identifier(ns) => Ok(ns.clone()),
        _ => Err(format!(
            "constructor reference `{object}` must have the form `namespace.name`"
        )),
    }
}

fn eval_builtin_type(expr: &Expr) -> Result<Type, String> {
    let cx = EvalContext {
        resolver: &NoResolver,
        self_doc: DocRef(String::new()),
        macros: &HashMap::new(),
        var: &EvalValue::Scalar(Scalar::None),
        var_unset: &[],
        includes: &[],
        heading_level: 0,
        notes: Default::default(),
    };
    let ty = evaluate_type(expr, &cx).map_err(|e| e.to_string())?;
    if let Err(mismatch) = admits_default(&ty) {
        return Err(format!("`default`: {mismatch}"));
    }
    Ok(ty)
}

fn extract_optional_arg(args: &[Expr]) -> Result<(bool, Vec<Expr>), String> {
    let mut optional: Option<bool> = None;
    let mut remaining = Vec::with_capacity(args.len());
    for arg in args {
        if let ExprKind::NamedArg { name, value } = &arg.kind
            && name == "optional"
        {
            if optional.is_some() {
                return Err("duplicate `optional` argument".to_string());
            }
            match &value.kind {
                ExprKind::Literal(Scalar::Bool(b)) => optional = Some(*b),
                _ => return Err("`optional` must be a boolean (`true` or `false`)".to_string()),
            }
        } else {
            remaining.push(arg.clone());
        }
    }
    Ok((optional.unwrap_or(false), remaining))
}

fn extract_default_arg(args: &[Expr], head: &str) -> Result<Option<Datum>, String> {
    let mut default: Option<Datum> = None;
    for arg in args {
        match &arg.kind {
            ExprKind::NamedArg { name, value } if name == "default" => {
                if default.is_some() {
                    return Err(format!("`{head}`: duplicate `default` argument"));
                }
                default = Some(expr_to_datum(value)?);
            }
            ExprKind::NamedArg { name, .. } => {
                return Err(format!(
                    "`{head}` does not take blueprint argument `{name}`"
                ));
            }
            _ => {
                return Err(format!(
                    "`{head}` does not take positional blueprint arguments"
                ));
            }
        }
    }
    Ok(default)
}

fn decode_custom_list_slot(
    args: &[Expr],
    optional: bool,
    span: Span,
    known_types: &HashSet<String>,
    builtin_err: String,
) -> Result<SlotSpec, String> {
    let (item, length, default) = decode_custom_list_args(args, known_types, builtin_err)?;
    Ok(SlotSpec {
        ty: SlotType::List {
            item: Box::new(item),
            length,
        },
        optional,
        default,
        span,
    })
}

fn decode_custom_list_args(
    args: &[Expr],
    known_types: &HashSet<String>,
    builtin_err: String,
) -> Result<(ValueSchema, Option<usize>, Option<Datum>), String> {
    let mut positional: Vec<&Expr> = Vec::new();
    let mut length: Option<usize> = None;
    let mut default: Option<Datum> = None;
    let mut overwrite: Option<bool> = None;

    for arg in args {
        match &arg.kind {
            ExprKind::NamedArg { name, value } if name == "length" => {
                if length.is_some() {
                    return Err("`list`: duplicate `length` argument".to_string());
                }
                match &value.kind {
                    ExprKind::Literal(Scalar::Int(n)) if *n >= 0 => {
                        length = Some(usize::try_from(*n).map_err(|_| {
                            "`list`: `length` is too large".to_string()
                        })?);
                    }
                    _ => {
                        return Err("`list`: `length` must be a non-negative integer".to_string());
                    }
                }
            }
            ExprKind::NamedArg { name, value } if name == "default" => {
                if default.is_some() {
                    return Err("`list`: duplicate `default` argument".to_string());
                }
                default = Some(expr_to_datum(value)?);
            }
            ExprKind::NamedArg { name, value } if name == "overwrite" => {
                if overwrite.is_some() {
                    return Err("`list`: duplicate `overwrite` argument".to_string());
                }
                match &value.kind {
                    ExprKind::Literal(Scalar::Bool(b)) => overwrite = Some(*b),
                    _ => {
                        return Err("`list`: `overwrite` must be `true` or `false`".to_string());
                    }
                }
            }
            ExprKind::NamedArg { name, .. } => {
                return Err(format!("`list` does not take argument `{name}`"));
            }
            _ => positional.push(arg),
        }
    }

    if positional.len() != 1 {
        return Err(builtin_err);
    }

    let item_expr = positional[0];
    // If the item itself is a valid built-in type, preserve the original `tomet-type` error
    // (for example, a bad `default:` or `length:` on `list(string, ...)`).
    if eval_builtin_type(item_expr).is_ok() {
        return Err(builtin_err);
    }

    let item_spec = SlotSpec::from_expr_in(item_expr, item_expr.span, known_types)?;
    if item_spec.default.is_some() {
        return Err(
            "`list` item type cannot carry a `default` (the default belongs on `list`)".to_string(),
        );
    }

    Ok((ValueSchema::Slot(item_spec), length, default))
}

fn decode_enum_slot(
    args: &[Expr],
    optional: bool,
    span: Span,
    known_types: &HashSet<String>,
) -> Result<SlotSpec, String> {
    let (variants, default) = decode_enum_variants(args, true, known_types)?;
    if let Some(d) = &default
        && !variants_contain_named(&variants)
    {
        let val = datum_value(d);
        let fits = variants.iter().any(|v| datum_fits_variant(&val, v));
        if !fits {
            return Err(format!(
                "`default` value does not match any variant of {}",
                SlotType::Enum(variants)
            ));
        }
    }
    Ok(SlotSpec {
        ty: SlotType::Enum(variants),
        optional,
        default,
        span,
    })
}

fn variants_contain_named(variants: &[EnumVariant]) -> bool {
    variants.iter().any(|v| match v {
        EnumVariant::Named(_) => true,
        EnumVariant::Enum(nested) => variants_contain_named(nested),
        EnumVariant::List { .. } => true,
        _ => false,
    })
}

fn decode_enum_variants(
    args: &[Expr],
    allow_default: bool,
    known_types: &HashSet<String>,
) -> Result<(Vec<EnumVariant>, Option<Datum>), String> {
    let mut variants = Vec::new();
    let mut default: Option<Datum> = None;
    for arg in args {
        match &arg.kind {
            ExprKind::NamedArg { name, value } if allow_default && name == "default" => {
                if default.is_some() {
                    return Err("`enum`: duplicate `default` argument".to_string());
                }
                default = Some(expr_to_datum(value)?);
            }
            ExprKind::NamedArg { name, .. } => {
                return Err(format!("`enum` does not take argument `{name}`"));
            }
            _ => {
                variants.push(decode_enum_variant(arg, known_types)?);
            }
        }
    }
    if variants.is_empty() {
        return Err("`enum` requires at least one variant".to_string());
    }
    Ok((variants, default))
}

fn datum_fits_variant(val: &tomet_ast::Value, variant: &EnumVariant) -> bool {
    match variant {
        EnumVariant::Literal(s) => matches!(val, tomet_ast::Value::Scalar(vs) if vs == s),
        EnumVariant::Type(ty) => admits(ty, val).is_ok(),
        EnumVariant::Constructor { .. } | EnumVariant::Named(_) | EnumVariant::List { .. } => false,
        EnumVariant::Enum(nested) => nested.iter().any(|v| datum_fits_variant(val, v)),
        EnumVariant::Tuple(tuple) => {
            value_matches_tuple(val, tuple, "", "", Span::dummy(), &Bindings::default())
        }
    }
}

fn decode_enum_variant(expr: &Expr, known_types: &HashSet<String>) -> Result<EnumVariant, String> {
    match &expr.kind {
        ExprKind::Literal(scalar) => Ok(EnumVariant::Literal(scalar.clone())),
        ExprKind::Member { object, member } => {
            let ns = single_namespace(object)?;
            Ok(EnumVariant::Constructor {
                namespace: ns,
                name: member.clone(),
            })
        }
        ExprKind::Identifier(name) => {
            if name == "enum" {
                Err("`enum` requires at least one variant".to_string())
            } else if known_types.contains(name) {
                Ok(EnumVariant::Named(name.clone()))
            } else if let Some(kind) = Kind::from_name(name) {
                Ok(EnumVariant::Type(Type::bare(kind)))
            } else {
                Err(format!(
                    "unknown enum variant `{name}` (quote string literals like `\"{name}\"`)"
                ))
            }
        }
        ExprKind::Call { callee, args } => {
            if matches!(&callee.kind, ExprKind::Identifier(name) if name == "enum") {
                let (variants, _) = decode_enum_variants(args, false, known_types)?;
                Ok(EnumVariant::Enum(variants))
            } else if matches!(&callee.kind, ExprKind::Identifier(name) if name == "list") {
                match eval_builtin_type(expr) {
                    Ok(ty) => Ok(EnumVariant::Type(ty)),
                    Err(builtin_err) => {
                        let (item, length, _) =
                            decode_custom_list_args(args, known_types, builtin_err)?;
                        Ok(EnumVariant::List {
                            item: Box::new(item),
                            length,
                        })
                    }
                }
            } else {
                let ty = eval_builtin_type(expr)?;
                Ok(EnumVariant::Type(ty))
            }
        }
        ExprKind::Seq(items) => Ok(EnumVariant::Tuple(Box::new(decode_interp_tuple(
            items,
            known_types,
        )?))),
        ExprKind::Group(inner) => {
            if matches!(&inner.kind, ExprKind::NamedArg { .. }) {
                Ok(EnumVariant::Tuple(Box::new(decode_interp_tuple(
                    std::slice::from_ref(inner.as_ref()),
                    known_types,
                )?)))
            } else {
                decode_enum_variant(inner, known_types)
            }
        }
        _ => Err(format!("unsupported `enum` variant `{expr}`")),
    }
}

fn decode_interp_tuple(
    items: &[Expr],
    known_types: &HashSet<String>,
) -> Result<TupleSchema, String> {
    let mut positional = Vec::new();
    let mut fixed: Vec<(String, MapEntrySchema)> = Vec::new();

    for item in items {
        match &item.kind {
            ExprKind::NamedArg { name, value } => {
                if fixed.iter().any(|(k, _)| k == name) {
                    return Err(format!("duplicate key `{name}` in tuple"));
                }
                let schema = decode_interp_value_schema(value, known_types)?;
                let optional = value_schema_is_optional(&schema);
                fixed.push((
                    name.clone(),
                    MapEntrySchema {
                        schema: MemberSchema::Value(schema),
                        optional,
                        span: item.span,
                    },
                ));
            }
            _ => {
                positional.push(decode_interp_value_schema(item, known_types)?);
            }
        }
    }

    Ok(TupleSchema {
        positional,
        named: MapSchema {
            fixed,
            dynamic: None,
        },
    })
}

fn decode_interp_value_schema(
    expr: &Expr,
    known_types: &HashSet<String>,
) -> Result<ValueSchema, String> {
    match &expr.kind {
        ExprKind::Literal(s) => Ok(ValueSchema::Literal(s.clone())),
        ExprKind::Seq(items) => Ok(ValueSchema::Tuple(Box::new(decode_interp_tuple(
            items,
            known_types,
        )?))),
        ExprKind::Group(inner) => {
            if matches!(&inner.kind, ExprKind::NamedArg { .. }) {
                Ok(ValueSchema::Tuple(Box::new(decode_interp_tuple(
                    std::slice::from_ref(inner.as_ref()),
                    known_types,
                )?)))
            } else {
                decode_interp_value_schema(inner, known_types)
            }
        }
        ExprKind::Identifier(_) | ExprKind::Member { .. } | ExprKind::Call { .. } => {
            SlotSpec::from_expr_in(expr, expr.span, known_types).map(ValueSchema::Slot)
        }
        _ => Err(format!("unsupported item `{expr}` in blueprint tuple")),
    }
}

fn expr_to_datum(expr: &Expr) -> Result<Datum, String> {
    match &expr.kind {
        ExprKind::Literal(s) => Ok(Datum::Scalar(s.clone())),
        ExprKind::Group(inner) => expr_to_datum(inner),
        ExprKind::Seq(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(expr_to_datum(item)?);
            }
            Ok(Datum::Seq(out))
        }
        _ => Err(format!("`{expr}` is not a literal default value")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomet_ast::Value;

    fn decode_slot(expr_src: &str) -> Result<SlotSpec, String> {
        let src = format!("::kind(blueprint)\n::blueprint(test)\n\nv: <${expr_src}>\n");
        let file = tomet_ast_parser::parse_data_document(&src).expect("valid .ctmt");
        let Value::TypeSlot(seat) = file.body.get_value("v").expect("v entry") else {
            panic!("expected type slot");
        };
        SlotSpec::from_type_slot(seat)
    }

    #[test]
    fn decodes_nested_enum_and_seq_tuple_with_optional_named_arg() {
        let spec = decode_slot(
            "enum(catasto.repo, enum(catasto.git, catasto.upstream, catasto.local), (enum(catasto.git, catasto.upstream, catasto.local), executable: bool(optional: true)))",
        )
        .expect("should decode nested enum and tuple");

        assert!(!spec.optional);
        let SlotType::Enum(variants) = &spec.ty else {
            panic!("expected enum slot type, got {:?}", spec.ty);
        };
        assert_eq!(variants.len(), 3);
        assert!(matches!(
            &variants[0],
            EnumVariant::Constructor { namespace, name } if namespace == "catasto" && name == "repo"
        ));
        assert!(matches!(
            &variants[1],
            EnumVariant::Enum(inner) if inner.len() == 3
        ));
        let EnumVariant::Tuple(tuple) = &variants[2] else {
            panic!("expected tuple variant, got {:?}", variants[2]);
        };
        assert_eq!(tuple.positional.len(), 1);
        assert!(matches!(
            &tuple.positional[0],
            ValueSchema::Slot(SlotSpec { ty: SlotType::Enum(inner), optional: false, .. }) if inner.len() == 3
        ));
        assert_eq!(tuple.named.fixed.len(), 1);
        assert_eq!(tuple.named.fixed[0].0, "executable");
        assert!(tuple.named.fixed[0].1.optional);
        assert!(matches!(
            &tuple.named.fixed[0].1.schema,
            MemberSchema::Value(ValueSchema::Slot(SlotSpec {
                ty: SlotType::Builtin(_),
                optional: true,
                ..
            }))
        ));
    }

    #[test]
    fn decodes_single_named_group_and_seq_inside_enum() {
        let single_named =
            decode_slot("enum((executable: bool(optional: true)))").expect("named group in enum");
        let SlotType::Enum(variants) = &single_named.ty else {
            panic!("expected enum slot type, got {:?}", single_named.ty);
        };
        assert_eq!(variants.len(), 1);
        let EnumVariant::Tuple(named_tuple) = &variants[0] else {
            panic!("expected tuple variant, got {:?}", variants[0]);
        };
        assert!(named_tuple.positional.is_empty());
        assert_eq!(named_tuple.named.fixed.len(), 1);
        assert_eq!(named_tuple.named.fixed[0].0, "executable");
        assert!(named_tuple.named.fixed[0].1.optional);

        // Also verify `SlotSpec::from_expr` handles top-level `Seq` directly.
        let seq_expr = Expr {
            kind: ExprKind::Seq(vec![
                Expr {
                    kind: ExprKind::Identifier("string".to_string()),
                    span: Span::dummy(),
                },
                Expr {
                    kind: ExprKind::NamedArg {
                        name: "executable".to_string(),
                        value: Box::new(Expr {
                            kind: ExprKind::Call {
                                callee: Box::new(Expr {
                                    kind: ExprKind::Identifier("bool".to_string()),
                                    span: Span::dummy(),
                                }),
                                args: vec![Expr {
                                    kind: ExprKind::NamedArg {
                                        name: "optional".to_string(),
                                        value: Box::new(Expr {
                                            kind: ExprKind::Literal(Scalar::Bool(true)),
                                            span: Span::dummy(),
                                        }),
                                    },
                                    span: Span::dummy(),
                                }],
                            },
                            span: Span::dummy(),
                        }),
                    },
                    span: Span::dummy(),
                },
            ]),
            span: Span::dummy(),
        };
        let seq_spec = SlotSpec::from_expr(&seq_expr, Span::dummy()).expect("seq expr");
        let SlotType::Tuple(tuple) = &seq_spec.ty else {
            panic!("expected tuple slot type, got {:?}", seq_spec.ty);
        };
        assert_eq!(tuple.positional.len(), 1);
        assert_eq!(tuple.named.fixed.len(), 1);
        assert!(tuple.named.fixed[0].1.optional);
    }

    #[test]
    fn rejects_invalid_nested_enum_and_duplicate_seq_keys() {
        let empty_nested = decode_slot("enum(catasto.repo, enum())");
        assert!(empty_nested.is_err());

        let optional_nested = decode_slot("enum(catasto.repo, enum(catasto.git, optional: true))");
        assert!(optional_nested.is_err());

        let dup_key = decode_slot("enum((a: string, a: int))");
        assert!(dup_key.is_err());
    }

    #[test]
    fn displays_nested_enum_and_tuple_variants_cleanly() {
        let spec = decode_slot(
            "enum(catasto.repo, enum(catasto.git, catasto.upstream), (catasto.local, executable: bool(optional: true)))",
        )
        .expect("decode");
        let rendered = spec.ty.to_string();
        assert_eq!(
            rendered,
            "one of `catasto.repo(...)`, enum(`catasto.git(...)`, `catasto.upstream(...)`), (`catasto.local(...)`, executable: `bool` (optional))"
        );
    }
}
