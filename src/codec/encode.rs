use destream::en::{EncodeMap, IntoStream, MapStream, SeqStream, ToStream, self};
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

impl<'en> IntoStream<'en> for TCRef {
    fn into_stream<E: en::Encoder<'en>>(self, encoder: E) -> Result<E::Ok, E::Error> {
        let class_path = self.class_path();
        match self {
            Self::Op(value) => value.into_stream(encoder),
            Self::Id(value) => tagged(encoder, value, SeqStream::from(stream::empty::<Scalar>())),
            Self::Cond(value) => {
                let crate::Cond {
                    cond,
                    then,
                    or_else,
                } = *value;

                tagged(encoder, class_path, (cond, then, or_else))
            }
            Self::After(value) => {
                let crate::After { when, then } = *value;
                tagged(encoder, class_path, (when, then))
            }
            Self::While(value) => {
                let crate::While {
                    cond,
                    closure,
                    state,
                } = *value;

                tagged(encoder, class_path, (cond, closure, state))
            }
            Self::ForEach(value) => {
                let crate::ForEach {
                    items,
                    op,
                    item_name,
                } = *value;

                tagged(encoder, class_path, (items, op, item_name))
            }
        }
    }
}

impl<'en> ToStream<'en> for TCRef {
    fn to_stream<E: en::Encoder<'en>>(&'en self, encoder: E) -> Result<E::Ok, E::Error> {
        let class_path = self.class_path();
        match self {
            Self::Op(value) => value.to_stream(encoder),
            Self::Id(value) => tagged(encoder, value, SeqStream::from(stream::empty::<Scalar>())),
            Self::Cond(value) => tagged(
                encoder,
                class_path,
                (&value.cond, &value.then, &value.or_else),
            ),
            Self::After(value) => tagged(encoder, class_path, (&value.when, &value.then)),
            Self::While(value) => tagged(
                encoder,
                class_path,
                (&value.cond, &value.closure, &value.state),
            ),
            Self::ForEach(value) => tagged(
                encoder,
                class_path,
                (&value.items, &value.op, &value.item_name),
            ),
        }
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
