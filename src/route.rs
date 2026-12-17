//! Native routes for transaction-independent scalar operations.

use std::marker::PhantomData;

use number_general::{Number, NumberInstance};
use pathlink::{Link, PathSegment};
use safecast::{CastFrom, TryCastFrom};
use tc_error::{TCError, TCResult};
use tc_value::Value;

use crate::{GetHandler, Handler, Map, OpDef, PostHandler, Route, Scalar, StateInstance};

/// Built-in scalar routes under the `/state` namespace.
pub struct ScalarRoutes<S>(PhantomData<fn() -> S>);

impl<S> Default for ScalarRoutes<S> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<S> Route<S> for ScalarRoutes<S>
where
    S: StateInstance + From<Scalar>,
    Scalar: TryCastFrom<S>,
{
    fn route<'a>(&'a self, path: &[PathSegment]) -> Option<Box<dyn Handler<'a, S> + 'a>> {
        let [root, suffix @ ..] = path else {
            return None;
        };

        if root.as_str() != "scalar" {
            return None;
        }

        let handler: Box<dyn Handler<'a, S> + 'a> = match suffix {
            [value, dtype] if value.as_str() == "value" && dtype.as_str() == "tuple" => {
                Box::new(Tuple)
            }
            [value, number, op] if value.as_str() == "value" && number.as_str() == "number" => {
                match op.as_str() {
                    method @ ("add" | "gt") => Box::new(StaticNumber(binary_number(method)?)),
                    _ => return None,
                }
            }
            [reflect, op] if reflect.as_str() == "reflect" => match op.as_str() {
                "class" => Box::new(Reflect(|scalar: Scalar| {
                    Ok(Scalar::from(Value::Link(Link::from(scalar.class_path()))))
                })),
                "ref_parts" => Box::new(Reflect(|scalar| {
                    Ok(Scalar::Tuple(match scalar {
                        Scalar::Ref(reference) => reference.into_control_parts(),
                        _ => Vec::new(),
                    }))
                })),
                _ => return None,
            },
            [kind, reflect, op] if kind.as_str() == "op" && reflect.as_str() == "reflect" => {
                match op.as_str() {
                    "form" => Box::new(Reflect(|scalar| {
                        Ok(Scalar::Tuple(
                            opdef(scalar)?
                                .into_form()
                                .into_iter()
                                .map(|(id, scalar)| {
                                    Scalar::Tuple(vec![
                                        Value::String(id.to_string()).into(),
                                        scalar,
                                    ])
                                })
                                .collect(),
                        ))
                    })),
                    "last_id" => Box::new(Reflect(|scalar| {
                        Ok(Scalar::from(
                            opdef(scalar)?
                                .last_id()
                                .map(|id| Value::String(id.to_string()))
                                .unwrap_or(Value::None),
                        ))
                    })),
                    "scalars" => Box::new(Reflect(|scalar: Scalar| {
                        Ok(Scalar::Tuple(scalar.into_children()))
                    })),
                    _ => return None,
                }
            }
            _ => return None,
        };

        Some(handler)
    }
}

fn opdef(scalar: Scalar) -> TCResult<OpDef> {
    match scalar {
        Scalar::Op(op) => Ok(op),
        _ => Err(TCError::bad_request("expected OpDef scalar parameter")),
    }
}

fn scalar_from_state<S>(state: S) -> TCResult<Scalar>
where
    Scalar: TryCastFrom<S>,
{
    Scalar::try_cast_from(state, |_| {
        TCError::bad_request("expected a scalar state request")
    })
}

struct Tuple;

impl<'a, S: StateInstance + From<Scalar>> Handler<'a, S> for Tuple {
    fn get<'txn>(self: Box<Self>) -> Option<GetHandler<'a, 'txn, S>>
    where
        'txn: 'a,
    {
        Some(Box::new(|_, key| {
            Box::pin(async move {
                let Some(tuple @ Value::Tuple(_)) = Value::opt_cast_from(key) else {
                    return Err(TCError::bad_request("expected a tuple of values"));
                };

                Ok(S::from(Scalar::from(tuple)))
            })
        }))
    }
}

struct Reflect<F>(F);

impl<'a, S, F> Handler<'a, S> for Reflect<F>
where
    S: StateInstance + From<Scalar>,
    Scalar: TryCastFrom<S>,
    F: FnOnce(Scalar) -> TCResult<Scalar> + Send + 'a,
{
    fn post<'txn>(self: Box<Self>) -> Option<PostHandler<'a, 'txn, S>>
    where
        'txn: 'a,
    {
        Some(Box::new(move |_, mut params| {
            Box::pin(async move {
                if !params.values().all(Scalar::can_cast_from) {
                    return Err(TCError::bad_request("expected a scalar state request"));
                }

                let scalar = params
                    .remove("scalar")
                    .or_else(|| params.remove("op"))
                    .ok_or_else(|| TCError::bad_request("missing scalar parameter"))?;

                (self.0)(scalar_from_state(scalar)?).map(S::from)
            })
        }))
    }
}

struct StaticNumber<F>(F);

impl<'a, S, F> Handler<'a, S> for StaticNumber<F>
where
    S: StateInstance + From<Scalar>,
    Scalar: TryCastFrom<S>,
    F: FnOnce(Number, Number) -> Result<Number, number_general::Error> + Send + 'a,
{
    fn get<'txn>(self: Box<Self>) -> Option<GetHandler<'a, 'txn, S>>
    where
        'txn: 'a,
    {
        Some(Box::new(move |_, key| {
            Box::pin(async move { static_number(key, self.0).map(S::from) })
        }))
    }

    fn post<'txn>(self: Box<Self>) -> Option<PostHandler<'a, 'txn, S>>
    where
        'txn: 'a,
    {
        Some(Box::new(move |_, params| {
            Box::pin(async move {
                let params = params
                    .into_iter()
                    .map(|(id, state)| scalar_from_state(state).map(|scalar| (id, scalar)))
                    .collect::<TCResult<_>>()?;

                static_number(Scalar::Map(params), self.0).map(S::from)
            })
        }))
    }
}

fn static_number(
    input: Scalar,
    apply: impl FnOnce(Number, Number) -> Result<Number, number_general::Error>,
) -> TCResult<Scalar> {
    let (left, right) = match &input {
        Scalar::Map(params) => (
            scalar_number(parameter(params, "l")?, "l")?,
            scalar_number(parameter(params, "r")?, "r")?,
        ),
        Scalar::Tuple(items) if items.len() == 2 => (
            scalar_number(&items[0], "l")?,
            scalar_number(&items[1], "r")?,
        ),
        _ => return Err(TCError::bad_request("expected numeric parameters")),
    };

    Ok(Value::from(apply(left, right).map_err(TCError::bad_request)?).into())
}

fn parameter<'a, S>(params: &'a Map<S>, name: &str) -> TCResult<&'a S> {
    params
        .get(name)
        .ok_or_else(|| TCError::bad_request(format!("missing {name} parameter")))
}

fn scalar_number(scalar: &Scalar, name: &str) -> TCResult<Number> {
    match scalar {
        Scalar::Value(value) => Number::opt_cast_from(value),
        _ => None,
    }
    .ok_or_else(|| TCError::bad_request(format!("expected {name} to be a number")))
}

type BinaryNumber = fn(Number, Number) -> Result<Number, number_general::Error>;

/// Select the checked operation used for routed and literal numeric operands.
pub fn binary_number(method: &str) -> Option<BinaryNumber> {
    Some(match method {
        "add" => Number::try_add,
        "sub" => Number::try_sub,
        "mul" => Number::try_mul,
        "div" => Number::try_true_div,
        "gt" => |left, right| Ok((left > right).into()),
        "ge" => |left, right| Ok((left >= right).into()),
        "lt" => |left, right| Ok((left < right).into()),
        "le" => |left, right| Ok((left <= right).into()),
        _ => return None,
    })
}

impl<S> Route<S> for Value
where
    S: StateInstance + From<Value>,
    for<'a> &'a Value: TryCastFrom<&'a S>,
{
    fn route<'a>(&'a self, path: &[PathSegment]) -> Option<Box<dyn Handler<'a, S> + 'a>> {
        let [method] = path else { return None };
        let handler: Box<dyn Handler<'a, S> + 'a> = match (self, method.as_str()) {
            (Self::String(left), method) => Box::new(StringOrder(
                left,
                match method {
                    "gt" => str::gt,
                    "ge" => str::ge,
                    "lt" => str::lt,
                    "le" => str::le,
                    _ => return None,
                },
            )),
            (Self::Number(left), "and") => Box::new(NumberPost(*left, |l, r| {
                Ok((bool::cast_from(l) && bool::cast_from(r)).into())
            })),
            (Self::Number(left), "or") => Box::new(NumberPost(*left, |l, r| {
                Ok((bool::cast_from(l) || bool::cast_from(r)).into())
            })),
            (Self::Number(left), "xor") => Box::new(NumberPost(*left, |l, r| {
                Ok((bool::cast_from(l) ^ bool::cast_from(r)).into())
            })),
            (Self::Number(left), "not") => Box::new(Not(*left)),
            (Self::Number(left), method) => Box::new(NumberPost(*left, binary_number(method)?)),
            _ => return None,
        };

        Some(handler)
    }
}

fn right_value<S>(params: &Map<S>) -> TCResult<&Value>
where
    for<'a> &'a Value: TryCastFrom<&'a S>,
{
    <&Value>::try_cast_from(parameter(params, "r")?, |_| {
        TCError::bad_request("expected r to be a scalar value")
    })
}

struct StringOrder<'a>(&'a str, fn(&str, &str) -> bool);

impl<'a, S> Handler<'a, S> for StringOrder<'a>
where
    S: StateInstance + From<Value>,
    for<'r> &'r Value: TryCastFrom<&'r S>,
{
    fn post<'txn>(self: Box<Self>) -> Option<PostHandler<'a, 'txn, S>>
    where
        'txn: 'a,
    {
        Some(Box::new(move |_, params| {
            Box::pin(async move {
                let Value::String(right) = right_value(&params)? else {
                    return Err(TCError::bad_request("expected r to be a string"));
                };

                Ok(S::from(Value::from((self.1)(self.0, right))))
            })
        }))
    }
}

struct NumberPost<F>(Number, F);

impl<'a, S, F> Handler<'a, S> for NumberPost<F>
where
    S: StateInstance + From<Value>,
    for<'r> &'r Value: TryCastFrom<&'r S>,
    F: FnOnce(Number, Number) -> Result<Number, number_general::Error> + Send + 'a,
{
    fn post<'txn>(self: Box<Self>) -> Option<PostHandler<'a, 'txn, S>>
    where
        'txn: 'a,
    {
        Some(Box::new(move |_, params| {
            Box::pin(async move {
                let right = Number::try_cast_from(right_value(&params)?, |_| {
                    TCError::bad_request("expected r to be a number")
                })?;

                (self.1)(self.0, right)
                    .map(|number| S::from(Value::from(number)))
                    .map_err(TCError::bad_request)
            })
        }))
    }
}

struct Not(Number);

impl<'a, S: StateInstance + From<Value>> Handler<'a, S> for Not {
    fn post<'txn>(self: Box<Self>) -> Option<PostHandler<'a, 'txn, S>>
    where
        'txn: 'a,
    {
        Some(Box::new(move |_, _| {
            Box::pin(async move { Ok(S::from(Value::from(!bool::cast_from(self.0)))) })
        }))
    }
}
