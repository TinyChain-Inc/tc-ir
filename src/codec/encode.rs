use destream::en::{self, EncodeMap, IntoStream, MapStream, SeqStream, ToStream};
use futures::stream;
use tc_value::class::NativeClass;
use tc_value::{Value, ValueType};

use crate::{OpDef, OpRef, Scalar, TCRef};

fn tagged<'en, E: en::Encoder<'en>, T: IntoStream<'en> + 'en>(
    encoder: E,
    key: impl IntoStream<'en> + 'en,
    value: T,
) -> Result<E::Ok, E::Error> {
    let mut map = encoder.encode_map(Some(1))?;
    map.encode_entry(key, value)?;
    map.end()
}

impl<'en> IntoStream<'en> for Scalar {
    fn into_stream<E: en::Encoder<'en>>(self, encoder: E) -> Result<E::Ok, E::Error> {
        match self {
            Self::Value(value @ Value::Tuple(_)) => tagged(encoder, ValueType::Tuple.path(), value),
            Self::Value(value) => value.into_stream(encoder),
            Self::Ref(value) => (*value).into_stream(encoder),
            Self::Op(value) => value.into_stream(encoder),
            Self::Map(values) => encoder.encode_map_stream(stream::iter(values)),
            Self::Tuple(values) => encoder.encode_seq_stream(stream::iter(values)),
        }
    }
}

impl<'en> ToStream<'en> for Scalar {
    fn to_stream<E: en::Encoder<'en>>(&'en self, encoder: E) -> Result<E::Ok, E::Error> {
        match self {
            Self::Value(value @ Value::Tuple(_)) => tagged(encoder, ValueType::Tuple.path(), value),
            Self::Value(value) => value.to_stream(encoder),
            Self::Ref(value) => value.to_stream(encoder),
            Self::Op(value) => value.to_stream(encoder),
            Self::Map(values) => encoder.encode_map_stream(stream::iter(values)),
            Self::Tuple(values) => encoder.encode_seq_stream(stream::iter(values)),
        }
    }
}

macro_rules! encode_reference {
    ($reference:expr, $encoder:expr, $access:ident) => {{
        let reference = $reference;
        let class_path = reference.class_path();
        match reference {
            Self::Op(value) => IntoStream::into_stream(value, $encoder),
            Self::Id(value) => tagged($encoder, value, SeqStream::from(stream::empty::<Scalar>())),
            Self::Cond(value) => encode_reference!(@control $access value, $encoder, class_path,
                Cond { cond, then, or_else }),
            Self::After(value) => encode_reference!(@control $access value, $encoder, class_path,
                After { when, then }),
            Self::While(value) => encode_reference!(@control $access value, $encoder, class_path,
                While { cond, closure, state }),
            Self::ForEach(value) => encode_reference!(@control $access value, $encoder, class_path,
                ForEach { items, op, item_name }),
        }
    }};
    (@control $access:ident $value:ident, $encoder:expr, $path:expr,
        $variant:ident { $($field:ident),+ }) => {{
        let crate::$variant { $($field),+ } = encode_reference!(@access $access $value);
        tagged($encoder, $path, ($($field),+))
    }};
    (@access owned $value:ident) => { *$value };
    (@access borrowed $value:ident) => { $value.as_ref() };
}

impl<'en> IntoStream<'en> for TCRef {
    fn into_stream<E: en::Encoder<'en>>(self, encoder: E) -> Result<E::Ok, E::Error> {
        encode_reference!(self, encoder, owned)
    }
}

impl<'en> ToStream<'en> for TCRef {
    fn to_stream<E: en::Encoder<'en>>(&'en self, encoder: E) -> Result<E::Ok, E::Error> {
        encode_reference!(self, encoder, borrowed)
    }
}

// Native type paths overlap constructor tags. Their calls use the existing
// explicit OpRef representation; other subjects retain the concise form.
macro_rules! encode_call {
    ($value:expr, $encoder:expr) => {{
        let class_path = $value.class_path();
        match $value {
            Self::Get((subject, key)) => {
                if matches!(&subject, crate::Subject::Link(link) if link.host().is_none() && link.path().first().is_some_and(|id| id.as_str() == "state")) {
                    tagged($encoder, class_path, (subject, key))
                } else { tagged($encoder, subject, (key,)) }
            }
            Self::Put((subject, key, value)) => {
                if matches!(&subject, crate::Subject::Link(link) if link.host().is_none() && link.path().first().is_some_and(|id| id.as_str() == "state")) {
                    tagged($encoder, class_path, (subject, key, value))
                } else { tagged($encoder, subject, (key, value)) }
            }
            Self::Post((subject, params)) => {
                if matches!(&subject, crate::Subject::Link(link) if link.host().is_none() && link.path().first().is_some_and(|id| id.as_str() == "state")) {
                    tagged($encoder, class_path, (subject, MapStream::from(stream::iter(params))))
                } else { tagged($encoder, subject, MapStream::from(stream::iter(params))) }
            }
            Self::Delete((subject, key)) => tagged($encoder, class_path, (subject, key)),
        }
    }};
}

impl<'en> IntoStream<'en> for OpRef {
    fn into_stream<E: en::Encoder<'en>>(self, encoder: E) -> Result<E::Ok, E::Error> {
        encode_call!(self, encoder)
    }
}

impl<'en> ToStream<'en> for OpRef {
    fn to_stream<E: en::Encoder<'en>>(&'en self, encoder: E) -> Result<E::Ok, E::Error> {
        encode_call!(self, encoder)
    }
}

impl<'en> IntoStream<'en> for OpDef {
    fn into_stream<E: en::Encoder<'en>>(self, encoder: E) -> Result<E::Ok, E::Error> {
        let tag = self.class().path();
        match self {
            Self::Get((key, form)) | Self::Delete((key, form)) => {
                tagged(encoder, tag, (key, SeqStream::from(stream::iter(form))))
            }
            Self::Put((key, value, form)) => tagged(
                encoder,
                tag,
                (key, value, SeqStream::from(stream::iter(form))),
            ),
            Self::Post(form) => tagged(encoder, tag, SeqStream::from(stream::iter(form))),
        }
    }
}

impl<'en> ToStream<'en> for OpDef {
    fn to_stream<E: en::Encoder<'en>>(&'en self, encoder: E) -> Result<E::Ok, E::Error> {
        let tag = self.class().path();
        match self {
            Self::Get((key, form)) | Self::Delete((key, form)) => {
                tagged(encoder, tag, (key, SeqStream::from(stream::iter(form))))
            }
            Self::Put((key, value, form)) => tagged(
                encoder,
                tag,
                (key, value, SeqStream::from(stream::iter(form))),
            ),
            Self::Post(form) => tagged(encoder, tag, SeqStream::from(stream::iter(form))),
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/codec/encode.rs"]
mod tests;
