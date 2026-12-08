//! Equality, ordering, and arithmetic on evaluated values.

use std::cmp::Ordering;

use tomet_scalar::Scalar;

use tomet_expr::{EvalError, EvalValue};

fn number(value: &EvalValue) -> Option<f64> {
    match value {
        EvalValue::Scalar(Scalar::Int(i)) => Some(*i as f64),
        EvalValue::Scalar(Scalar::Float(f)) => Some(*f),
        EvalValue::Scalar(Scalar::Number(text)) => text.parse::<f64>().ok(),
        _ => None,
    }
}

fn as_i64(value: &EvalValue) -> Option<i64> {
    match value {
        EvalValue::Scalar(Scalar::Int(i)) => Some(*i),
        EvalValue::Scalar(Scalar::Number(text)) => text.parse::<i64>().ok(),
        _ => None,
    }
}

/// `==`. Numbers compare as numbers, so `1 == 1.0`. Values of different
/// types are not equal; that is an answer, not an error, which is what lets
/// `d.meta.draft == true` be asked of a document with no `draft`.
pub(crate) fn values_equal(a: &EvalValue, b: &EvalValue) -> bool {
    use EvalValue as V;
    match (a, b) {
        _ if as_i64(a).is_some() && as_i64(b).is_some() => as_i64(a) == as_i64(b),
        _ if number(a).is_some() && number(b).is_some() => number(a) == number(b),
        (V::Scalar(x), V::Scalar(y)) => x == y,
        (V::Tuple(x), V::Tuple(y)) => tuples_equal(x, y),
        (V::Constructor(n1, a1), V::Constructor(n2, a2)) => n1 == n2 && tuples_equal(a1, a2),
        (V::DateTime(x), V::DateTime(y)) => x == y,
        (V::Version(x), V::Version(y)) => x == y,
        (V::Document(x), V::Document(y)) => x == y,
        (V::Directory(x), V::Directory(y)) => x == y,
        (V::Namespace(x), V::Namespace(y)) => x == y,
        (V::Type(x), V::Type(y)) => x == y,
        (V::Part { doc: d1, part: p1 }, V::Part { doc: d2, part: p2 }) => d1 == d2 && p1 == p2,
        (V::Fragment(x), V::Fragment(y)) => x == y,
        (V::Function(x), V::Function(y)) => x == y,
        _ => false,
    }
}

fn tuples_equal(x: &tomet_ast::Tuple<EvalValue>, y: &tomet_ast::Tuple<EvalValue>) -> bool {
    x.items().len() == y.items().len()
        && x.items()
            .iter()
            .zip(y.items().iter())
            .all(|(l, r)| values_equal(l, r))
        && bindings_equal(x.bindings(), y.bindings())
}

fn bindings_equal(x: &tomet_ast::Bindings<EvalValue>, y: &tomet_ast::Bindings<EvalValue>) -> bool {
    x.len() == y.len()
        && x.entries()
            .zip(y.entries())
            .all(|((lk, lm), (rk, rm))| lk == rk && members_equal(lm, rm))
}

fn members_equal(x: &tomet_ast::Member<EvalValue>, y: &tomet_ast::Member<EvalValue>) -> bool {
    match (x, y) {
        (tomet_ast::Member::Value(l), tomet_ast::Member::Value(r)) => values_equal(l, r),
        (tomet_ast::Member::Scope(l), tomet_ast::Member::Scope(r)) => {
            bindings_equal(l.bindings(), r.bindings())
        }
        _ => false,
    }
}

/// `<`, `<=`, `>`, `>=` and the key order of `.sort`: two numbers, two
/// strings (byte order, so an ISO 8601 date sorts as text), or two datetimes.
/// Anything else has no order.
pub(crate) fn compare(a: &EvalValue, b: &EvalValue) -> Result<Ordering, EvalError> {
    use EvalValue as V;
    let not_comparable = || EvalError::NotComparable {
        left: a.type_name(),
        right: b.type_name(),
    };
    match (a, b) {
        (V::Scalar(Scalar::Text(x)), V::Scalar(Scalar::Text(y))) => Ok(x.cmp(y)),
        (V::DateTime(x), V::DateTime(y)) => Ok(x.cmp(y)),
        (V::Version(x), V::Version(y)) => Ok(x.cmp(y)),
        _ => {
            if let (Some(x), Some(y)) = (as_i64(a), as_i64(b)) {
                return Ok(x.cmp(&y));
            }
            match (number(a), number(b)) {
                // `None` only for a NaN, which has no place in an order.
                (Some(x), Some(y)) => x.partial_cmp(&y).ok_or_else(not_comparable),
                _ => Err(not_comparable()),
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Number {
    Int(i64),
    Float(f64),
}

impl Number {
    fn of(function: &str, value: &EvalValue) -> Result<Number, EvalError> {
        match value {
            EvalValue::Scalar(Scalar::Int(i)) => Ok(Number::Int(*i)),
            EvalValue::Scalar(Scalar::Float(f)) => Ok(Number::Float(*f)),
            EvalValue::Scalar(Scalar::Number(text)) => {
                if let Ok(i) = text.parse::<i64>() {
                    Ok(Number::Int(i))
                } else if let Ok(f) = text.parse::<f64>() {
                    Ok(Number::Float(f))
                } else {
                    Err(EvalError::mismatch(
                        format!("`{function}`"),
                        "a number",
                        value.type_name(),
                    ))
                }
            }
            other => Err(EvalError::mismatch(
                format!("`{function}`"),
                "a number",
                other.type_name(),
            )),
        }
    }

    fn as_f64(self) -> f64 {
        match self {
            Number::Int(i) => i as f64,
            Number::Float(f) => f,
        }
    }
}

/// `add`, `sub`, `mul`: two integers stay an integer, falling back to a float
/// on overflow; a float on either side gives a float.
pub(crate) fn arithmetic(
    function: &str,
    a: &EvalValue,
    b: &EvalValue,
) -> Result<EvalValue, EvalError> {
    let (x, y) = (Number::of(function, a)?, Number::of(function, b)?);
    let float =
        |f: fn(f64, f64) -> f64| EvalValue::Scalar(Scalar::Float(f(x.as_f64(), y.as_f64())));
    Ok(match (function, x, y) {
        ("add", Number::Int(i), Number::Int(j)) => i
            .checked_add(j)
            .map(|n| EvalValue::Scalar(Scalar::Int(n)))
            .unwrap_or_else(|| float(|p, q| p + q)),
        ("sub", Number::Int(i), Number::Int(j)) => i
            .checked_sub(j)
            .map(|n| EvalValue::Scalar(Scalar::Int(n)))
            .unwrap_or_else(|| float(|p, q| p - q)),
        ("mul", Number::Int(i), Number::Int(j)) => i
            .checked_mul(j)
            .map(|n| EvalValue::Scalar(Scalar::Int(n)))
            .unwrap_or_else(|| float(|p, q| p * q)),
        ("add", ..) => float(|p, q| p + q),
        ("sub", ..) => float(|p, q| p - q),
        ("mul", ..) => float(|p, q| p * q),
        ("div", ..) => {
            if y.as_f64() == 0.0 {
                return Err(EvalError::DivisionByZero);
            }
            // True division even for two integers: `div(7, 2)` is `3.5`.
            float(|p, q| p / q)
        }
        ("mod", Number::Int(i), Number::Int(j)) => {
            if j == 0 {
                return Err(EvalError::DivisionByZero);
            }
            EvalValue::Scalar(Scalar::Int(i.wrapping_rem(j)))
        }
        ("mod", ..) => {
            if y.as_f64() == 0.0 {
                return Err(EvalError::DivisionByZero);
            }
            float(|p, q| p % q)
        }
        _ => unreachable!("arithmetic is called only for add, sub, mul, div and mod"),
    })
}
