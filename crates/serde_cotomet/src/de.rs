use serde::de::{self, Deserialize, IntoDeserializer, Visitor};
use tomet_ast::cotomet::{Member, Scope, Tuple, Value};
use tomet_scalar::Scalar;

use crate::error::{Error, Result, Segment};

/// Deserialize a cotomet [`Value`] into `T`.
pub fn from_value<T: for<'de> Deserialize<'de>>(value: Value) -> Result<T> {
    from_member(Member::Value(value))
}

/// Deserialize a cotomet [`Scope`] into `T`.
pub fn from_scope<T: for<'de> Deserialize<'de>>(scope: Scope) -> Result<T> {
    from_member(Member::Scope(scope))
}

/// Deserialize a cotomet [`Member`] (either a closed [`Value`] or an open [`Scope`]) into `T`.
pub fn from_member<T: for<'de> Deserialize<'de>>(member: Member) -> Result<T> {
    T::deserialize(MemberDeserializer(member))
}

/// An integer target reads a [`Scalar::Number`](tomet_scalar::Scalar::Number) that is a whole number (`-0`, or
/// one past an `i64`) as the integer it spells, to the width the target has.
macro_rules! deserialize_integer {
    ($($method:ident)*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            match self.0 {
                // The narrowest visit that holds it: a primitive's visitor takes its own
                // width and the next one up, not `i128` for every width.
                Member::Value(Value::Scalar(Scalar::Number(text))) => {
                    if let Ok(n) = text.parse::<i64>() {
                        visitor.visit_i64(n)
                    } else if let Ok(n) = text.parse::<u64>() {
                        visitor.visit_u64(n)
                    } else if let Ok(n) = text.parse::<i128>() {
                        visitor.visit_i128(n)
                    } else if let Ok(n) = text.parse::<u128>() {
                        visitor.visit_u128(n)
                    } else {
                        Err(Error::msg(format!("`{text}` is not an integer")))
                    }
                }
                other => MemberDeserializer(other).deserialize_any(visitor),
            }
        }
    )*};
}

/// A float target reads a [`Scalar::Number`](tomet_scalar::Scalar::Number) as the number it spells.
macro_rules! deserialize_float {
    ($($method:ident)*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            match self.0 {
                Member::Value(Value::Scalar(Scalar::Number(text))) => match text.parse::<f64>() {
                    Ok(f) if f.is_finite() => visitor.visit_f64(f),
                    _ => Err(Error::msg(format!("`{text}` is out of range for a float"))),
                },
                other => MemberDeserializer(other).deserialize_any(visitor),
            }
        }
    )*};
}

/// A local newtype around [`Member`] -- `serde::Deserializer` is a foreign
/// trait and [`Member`] is a foreign type (defined in `tomet-ast`), so
/// the orphan rules require this wrapper to implement it here.
struct MemberDeserializer(Member);

impl<'de> de::Deserializer<'de> for MemberDeserializer {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        use tomet_scalar::Scalar;
        match self.0 {
            Member::Scope(scope) => visitor.visit_map(MapAccess {
                iter: scope.into_entries(),
                value: None,
            }),
            Member::Value(Value::Scalar(s)) => match s {
                Scalar::None => visitor.visit_unit(),
                Scalar::Auto => Err(Error::msg("`auto` has no serde equivalent")),
                Scalar::Bool(b) => visitor.visit_bool(b),
                Scalar::Int(i) => visitor.visit_i64(i),
                Scalar::Float(f) => visitor.visit_f64(f),
                // A target that does not say what it wants gets the number it is, as
                // `serde_json` gives an `f64`; one too large to be one gets its text.
                Scalar::Number(text) => match text.parse::<f64>() {
                    Ok(f) if f.is_finite() => visitor.visit_f64(f),
                    _ => visitor.visit_string(text),
                },
                Scalar::Text(s) => visitor.visit_string(s),
            },
            Member::Value(Value::Tuple(tuple)) => {
                if tuple.is_empty() {
                    visitor.visit_map(MapAccess {
                        iter: Vec::new().into_iter(),
                        value: None,
                    })
                } else if tuple.has_no_bindings() {
                    visitor.visit_seq(SeqAccess {
                        iter: tuple.into_unnamed(),
                        index: 0,
                    })
                } else {
                    let (items, bindings) = tuple.into_parts();
                    let mut entries = Vec::with_capacity(items.len() + bindings.len());
                    for (pos, value) in items.into_iter().enumerate() {
                        entries.push((pos.to_string(), Member::Value(value)));
                    }
                    entries.extend(bindings.into_entries());
                    visitor.visit_map(MapAccess {
                        iter: entries.into_iter(),
                        value: None,
                    })
                }
            }
            Member::Value(Value::Constructor(name, args)) => Err(Error::msg(format!(
                "call syntax `{name}(...)` has no serde equivalent (got {} arg(s))",
                args.len()
            ))),
            Member::Value(Value::Element(el)) => Err(Error::msg(format!(
                "an embedded element (`@{}(...)`) has no serde equivalent",
                el.name
            ))),
            Member::Value(Value::Blocks(blocks)) => visitor.visit_string(content_text(&blocks)),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self.0 {
            Member::Value(Value::Scalar(Scalar::None)) => visitor.visit_none(),
            other => visitor.visit_some(MemberDeserializer(other)),
        }
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self.0 {
            Member::Value(Value::Tuple(tuple)) => visitor.visit_seq(SeqAccess {
                iter: tuple.into_unnamed(),
                index: 0,
            }),
            other => MemberDeserializer(other).deserialize_any(visitor),
        }
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self.0 {
            Member::Scope(scope) => visitor.visit_map(MapAccess {
                iter: scope.into_entries(),
                value: None,
            }),
            Member::Value(Value::Tuple(tuple)) => visitor.visit_map(MapAccess {
                iter: tuple.into_parts().1.into_entries(),
                value: None,
            }),
            other => MemberDeserializer(other).deserialize_any(visitor),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        match self.0 {
            Member::Scope(scope) => visitor.visit_map(MapAccess {
                iter: scope.into_entries(),
                value: None,
            }),
            Member::Value(Value::Tuple(tuple)) => {
                let entries = bind_struct_entries(tuple, fields)?;
                visitor.visit_map(MapAccess {
                    iter: entries.into_iter(),
                    value: None,
                })
            }
            other => MemberDeserializer(other).deserialize_any(visitor),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        match self.0 {
            Member::Value(Value::Scalar(Scalar::Text(s))) => {
                visitor.visit_enum(s.into_deserializer())
            }
            Member::Value(Value::Constructor(variant, args)) => {
                visitor.visit_enum(EnumAccess { variant, args })
            }
            other => Err(Error::msg(format!(
                "expected a variant name or call `Variant(...)` for an enum, got {}",
                describe_member(&other)
            ))),
        }
    }

    /// A `String` target is given the text a scalar was written as: `2024`, `true`
    /// and `1.10` are each the text they were typed as. Nothing is lost on the
    /// way, which is what a number that is really a version or a revision needs.
    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self
            .0
            .as_value()
            .and_then(Value::as_scalar)
            .and_then(|s| s.text())
            .map(std::borrow::Cow::into_owned)
        {
            Some(text) => visitor.visit_string(text),
            None => self.deserialize_any(visitor),
        }
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.deserialize_string(visitor)
    }

    deserialize_integer!(
        deserialize_i8 deserialize_i16 deserialize_i32 deserialize_i64 deserialize_i128
        deserialize_u8 deserialize_u16 deserialize_u32 deserialize_u64 deserialize_u128
    );

    deserialize_float!(deserialize_f32 deserialize_f64);

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        visitor.visit_unit()
    }

    serde::forward_to_deserialize_any! {
        bool char unit unit_struct identifier
    }
}

struct SeqAccess {
    iter: std::vec::IntoIter<Value>,
    index: usize,
}

impl<'de> de::SeqAccess<'de> for SeqAccess {
    type Error = Error;
    fn next_element_seed<T: de::DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>> {
        match self.iter.next() {
            Some(v) => {
                let index = self.index;
                self.index += 1;
                seed.deserialize(MemberDeserializer(Member::Value(v)))
                    .map(Some)
                    .map_err(|e| e.within(Segment::Index(index)))
            }
            None => Ok(None),
        }
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

struct MapAccess {
    iter: std::vec::IntoIter<(String, Member)>,
    /// The entry whose key was just handed out, until its value is asked for.
    value: Option<(String, Member)>,
}

impl<'de> de::MapAccess<'de> for MapAccess {
    type Error = Error;
    fn next_key_seed<K: de::DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
        match self.iter.next() {
            Some((k, m)) => {
                self.value = Some((k.clone(), m));
                seed.deserialize(MemberDeserializer(Member::Value(Value::Scalar(
                    Scalar::Text(k),
                ))))
                .map(Some)
            }
            None => Ok(None),
        }
    }
    fn next_value_seed<V: de::DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
        let (key, m) = self
            .value
            .take()
            .ok_or_else(|| Error::msg("value requested before key"))?;
        seed.deserialize(MemberDeserializer(m))
            .map_err(|e| e.within(Segment::Key(key)))
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

/// Binds positional (unnamed) items in `tuple` to `fields[0..items.len()]`
/// and appends keyed bindings, rejecting excess positional items and
/// keyed bindings that collide with an already-bound positional field.
fn bind_struct_entries(
    tuple: Tuple,
    fields: &'static [&'static str],
) -> Result<Vec<(String, Member)>> {
    let (items, bindings) = tuple.into_parts();
    let positional_count = items.len();
    if positional_count > fields.len() {
        return Err(Error::msg(format!(
            "too many positional fields: expected at most {}, got {}",
            fields.len(),
            positional_count
        )));
    }
    let positional_fields = &fields[..positional_count];
    let mut out = Vec::with_capacity(positional_count + bindings.len());
    for (pos, value) in items.into_iter().enumerate() {
        out.push((fields[pos].to_string(), Member::Value(value)));
    }
    for (key, member) in bindings.into_entries() {
        if positional_fields.contains(&key.as_str()) {
            return Err(Error::msg(format!(
                "duplicate field `{key}`: already set by positional argument"
            )));
        }
        out.push((key, member));
    }
    Ok(out)
}

fn describe_member(m: &Member) -> String {
    match m {
        Member::Scope(_) => "a scope `{ ... }`".to_string(),
        Member::Value(v) => match v {
            Value::Scalar(s) => s.describe(),
            Value::Tuple(_) => "a tuple `(...)`".to_string(),
            Value::Constructor(name, _) => format!("call syntax `{name}(...)`"),
            Value::Element(el) => format!("an element `@{}(...)`", el.name),
            Value::Blocks(_) => "content `[...]`".to_string(),
        },
    }
}

/// Content as the string it reads as: the Tomet text it holds.
fn content_text(blocks: &[tomet_ast::Block]) -> String {
    tomet_printer::content_to_tmt(blocks, &tomet_config::PrinterConfig::default())
}

struct EnumAccess {
    variant: String,
    args: Tuple,
}

impl<'de> de::EnumAccess<'de> for EnumAccess {
    type Error = Error;
    type Variant = VariantAccess;
    fn variant_seed<S: de::DeserializeSeed<'de>>(
        self,
        seed: S,
    ) -> Result<(S::Value, VariantAccess)> {
        let v = seed.deserialize(MemberDeserializer(Member::Value(Value::Scalar(
            Scalar::Text(self.variant.clone()),
        ))))?;
        Ok((
            v,
            VariantAccess {
                variant: self.variant,
                args: self.args,
            },
        ))
    }
}

/// The payload of a `Constructor`-encoded enum variant (`Variant(...)`), so its
/// errors are reported under `Segment::Key(variant)`.
struct VariantAccess {
    variant: String,
    args: Tuple,
}

impl<'de> de::VariantAccess<'de> for VariantAccess {
    type Error = Error;

    fn unit_variant(self) -> Result<()> {
        if self.args.is_empty() {
            Ok(())
        } else {
            Err(Error::msg(format!(
                "expected no arguments for unit variant, got {} arg(s)",
                self.args.len()
            ))
            .within(Segment::Key(self.variant)))
        }
    }

    fn newtype_variant_seed<T: de::DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value> {
        if !self.args.has_no_bindings() {
            return Err(Error::msg(
                "expected 1 positional argument for newtype variant, got named argument(s)",
            )
            .within(Segment::Key(self.variant)));
        }
        if self.args.len() != 1 {
            return Err(Error::msg(format!(
                "expected 1 positional argument for newtype variant, got {}",
                self.args.len()
            ))
            .within(Segment::Key(self.variant)));
        }
        let value = self.args.into_unnamed().next().unwrap();
        seed.deserialize(MemberDeserializer(Member::Value(value)))
            .map_err(|e| e.within(Segment::Key(self.variant)))
    }

    fn tuple_variant<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value> {
        if let Some((key, _)) = self.args.bindings().entries().next() {
            return Err(Error::msg(format!(
                "expected positional arguments for tuple variant, got named argument `{key}`"
            ))
            .within(Segment::Key(self.variant)));
        }
        visitor
            .visit_seq(SeqAccess {
                iter: self.args.into_unnamed(),
                index: 0,
            })
            .map_err(|e| e.within(Segment::Key(self.variant)))
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        let entries = bind_struct_entries(self.args, fields)
            .map_err(|e| e.within(Segment::Key(self.variant.clone())))?;
        visitor
            .visit_map(MapAccess {
                iter: entries.into_iter(),
                value: None,
            })
            .map_err(|e| e.within(Segment::Key(self.variant)))
    }
}
