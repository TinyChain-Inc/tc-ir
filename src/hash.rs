use async_hash::{Digest, Hash, Output, SequenceHash};
use pathlink::PathLabel;
use tc_value::{NumberType, Value, ValueType};

use crate::{Id, Map, OpDef, OpRef, Scalar, TCRef, SCALAR_MAP, SCALAR_TUPLE};

/// Include canonical classes at polymorphic nodes when hashing data for an
/// integrity check or an immutable identity.
pub struct Typed<'a, T>(pub &'a T);

struct HashScalar<'a, const TYPED: bool>(&'a Scalar);

impl<D: Digest> Hash<D> for Typed<'_, Value> {
    fn hash(self) -> Output<D> {
        let (class, payload) = match self.0 {
            Value::Tuple(items) => {
                let mut digest = SequenceHash::<D>::default();
                for item in items {
                    digest.update_hash(&Hash::<D>::hash(Typed(item)));
                }

                (ValueType::Tuple, digest.finish())
            }
            // The numeric payload distinguishes families and normalizes widths.
            value @ Value::Number(_) => (
                ValueType::Number(NumberType::Number),
                Hash::<D>::hash(value),
            ),
            value => (value.class(), Hash::<D>::hash(value)),
        };

        let mut digest = D::new();
        digest.update(Hash::<D>::hash(class));
        digest.update(payload);
        digest.finalize()
    }
}

impl<D: Digest> Hash<D> for Typed<'_, Scalar> {
    fn hash(self) -> Output<D> {
        Hash::<D>::hash(HashScalar::<true>(self.0))
    }
}

impl<D: Digest> Hash<D> for Typed<'_, Map<Scalar>> {
    fn hash(self) -> Output<D> {
        hash_bindings::<D, true>(self.0.iter())
    }
}

impl<D: Digest> Hash<D> for Scalar {
    fn hash(self) -> Output<D> {
        Hash::<D>::hash(&self)
    }
}

impl<D: Digest> Hash<D> for &Scalar {
    fn hash(self) -> Output<D> {
        Hash::<D>::hash(HashScalar::<false>(self))
    }
}

impl<D: Digest, const TYPED: bool> Hash<D> for HashScalar<'_, TYPED> {
    fn hash(self) -> Output<D> {
        match self.0 {
            Scalar::Value(value) if TYPED => Hash::<D>::hash(Typed(value)),
            Scalar::Value(value) => Hash::<D>::hash(value),
            Scalar::Ref(reference) => hash_ref::<D, TYPED>(reference),
            Scalar::Op(op) => hash_op_def::<D, TYPED>(op),
            Scalar::Map(values) => {
                let payload = hash_bindings::<D, TYPED>(values.iter());
                with_class::<D, TYPED>(SCALAR_MAP, payload)
            }
            Scalar::Tuple(values) => {
                let mut digest = SequenceHash::<D>::default();
                for item in values {
                    digest.update_hash(&Hash::<D>::hash(HashScalar::<TYPED>(item)));
                }

                with_class::<D, TYPED>(SCALAR_TUPLE, digest.finish())
            }
        }
    }
}

impl<D: Digest> Hash<D> for &TCRef {
    fn hash(self) -> Output<D> {
        hash_ref::<D, false>(self)
    }
}

impl<D: Digest> Hash<D> for &OpRef {
    fn hash(self) -> Output<D> {
        hash_op_ref::<D, false>(self)
    }
}

impl<D: Digest> Hash<D> for &OpDef {
    fn hash(self) -> Output<D> {
        hash_op_def::<D, false>(self)
    }
}

fn hash_ref<D: Digest, const TYPED: bool>(reference: &TCRef) -> Output<D> {
    let payload = match reference {
        TCRef::Id(id) => Hash::<D>::hash(id),
        TCRef::Op(op) => hash_op_ref::<D, TYPED>(op),
        TCRef::Cond(value) => {
            let condition = hash_ref::<D, TYPED>(&value.cond);
            let mut digest = D::new();
            digest.update(condition);
            digest.update(Hash::<D>::hash(HashScalar::<TYPED>(&value.then)));
            digest.update(Hash::<D>::hash(HashScalar::<TYPED>(&value.or_else)));
            digest.finalize()
        }
        TCRef::After(value) => Hash::<D>::hash((
            HashScalar::<TYPED>(&value.when),
            HashScalar::<TYPED>(&value.then),
        )),
        TCRef::While(value) => Hash::<D>::hash((
            HashScalar::<TYPED>(&value.cond),
            HashScalar::<TYPED>(&value.closure),
            HashScalar::<TYPED>(&value.state),
        )),
        TCRef::ForEach(value) => Hash::<D>::hash((
            HashScalar::<TYPED>(&value.items),
            HashScalar::<TYPED>(&value.op),
            &value.item_name,
        )),
    };

    with_class::<D, TYPED>(reference.class_path(), payload)
}

fn hash_op_ref<D: Digest, const TYPED: bool>(op: &OpRef) -> Output<D> {
    match op {
        OpRef::Get((subject, key)) | OpRef::Delete((subject, key)) => {
            Hash::<D>::hash((subject, HashScalar::<TYPED>(key)))
        }
        OpRef::Put((subject, key, value)) => Hash::<D>::hash((
            subject,
            HashScalar::<TYPED>(key),
            HashScalar::<TYPED>(value),
        )),
        OpRef::Post((subject, params)) => {
            let mut digest = D::new();
            digest.update(Hash::<D>::hash(subject));
            digest.update(hash_bindings::<D, TYPED>(params.iter()));
            digest.finalize()
        }
    }
}

fn hash_op_def<D: Digest, const TYPED: bool>(op: &OpDef) -> Output<D> {
    let payload = match op {
        OpDef::Get((key, form)) | OpDef::Delete((key, form)) => {
            let mut digest = D::new();
            digest.update(Hash::<D>::hash(key));
            digest.update(hash_bindings::<D, TYPED>(
                form.iter().map(|(name, value)| (name, value)),
            ));
            digest.finalize()
        }
        OpDef::Put((key, value, form)) => {
            let mut digest = D::new();
            digest.update(Hash::<D>::hash(key));
            digest.update(Hash::<D>::hash(value));
            digest.update(hash_bindings::<D, TYPED>(
                form.iter().map(|(name, value)| (name, value)),
            ));
            digest.finalize()
        }
        OpDef::Post(form) => {
            hash_bindings::<D, TYPED>(form.iter().map(|(name, value)| (name, value)))
        }
    };

    with_class::<D, TYPED>(op.class().path(), payload)
}

fn hash_bindings<'a, D: Digest, const TYPED: bool>(
    bindings: impl IntoIterator<Item = (&'a Id, &'a Scalar)>,
) -> Output<D> {
    let mut digest = SequenceHash::<D>::default();
    for (name, value) in bindings {
        digest.update_hash(&Hash::<D>::hash((name, HashScalar::<TYPED>(value))));
    }

    digest.finish()
}

fn with_class<D: Digest, const TYPED: bool>(class: PathLabel, payload: Output<D>) -> Output<D> {
    if TYPED {
        let mut digest = D::new();
        digest.update(Hash::<D>::hash(format_args!("{class}")));
        digest.update(payload);
        digest.finalize()
    } else {
        payload
    }
}
