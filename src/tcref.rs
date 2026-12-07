use std::collections::BTreeSet;

use tc_error::TCResult;

use crate::{Id, IdRef, Scalar, Subject};

/// A reference to a scalar value, with ordinary recursive ownership.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, PartialEq)]
pub enum TCRef {
    Op(crate::OpRef),
    Id(IdRef),
    Cond(Box<Cond>),
    After(Box<After>),
    While(Box<While>),
    ForEach(Box<ForEach>),
}

impl std::fmt::Debug for TCRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Op(crate::OpRef::Post((subject, params))) => {
                write!(f, "Op(Post(({subject:?}, {:?})))", **params)
            }
            Self::Op(value) => write!(f, "Op({value:?})"),
            Self::Id(value) => write!(f, "Id({value:?})"),
            Self::Cond(value) => write!(f, "Cond({value:?})"),
            Self::After(value) => write!(f, "After({value:?})"),
            Self::While(value) => write!(f, "While({value:?})"),
            Self::ForEach(value) => write!(f, "ForEach({value:?})"),
        }
    }
}

/// A conditional reference with scalar branches.
#[derive(Clone, Debug, PartialEq)]
pub struct Cond {
    pub cond: TCRef,
    pub then: Scalar,
    pub or_else: Scalar,
}

impl Cond {
    pub fn new(cond: TCRef, then: Scalar, or_else: Scalar) -> Self {
        Self {
            cond,
            then,
            or_else,
        }
    }
}

/// Resolve `when` before resolving and returning `then`.
#[derive(Clone, Debug, PartialEq)]
pub struct After {
    pub when: Scalar,
    pub then: Scalar,
}

impl After {
    pub fn new(when: Scalar, then: Scalar) -> Self {
        Self { when, then }
    }
}

/// A `While` loop reference: repeatedly resolve `closure` while `cond` is `true`.
#[derive(Clone, Debug, PartialEq)]
pub struct While {
    pub cond: Scalar,
    pub closure: Scalar,
    pub state: Scalar,
}

impl While {
    pub fn new(cond: Scalar, closure: Scalar, state: Scalar) -> Self {
        Self {
            cond,
            closure,
            state,
        }
    }
}

/// A `ForEach` reference: apply `op` to each item in `items`.
#[derive(Clone, Debug, PartialEq)]
pub struct ForEach {
    pub items: Scalar,
    pub op: Scalar,
    pub item_name: Id,
}

impl ForEach {
    pub fn new(items: Scalar, op: Scalar, item_name: Id) -> Self {
        Self {
            items,
            op,
            item_name,
        }
    }
}

impl get_size::GetSize for TCRef {
    fn get_heap_size(&self) -> usize {
        match self {
            Self::Id(value) => value.get_heap_size(),
            Self::Op(value) => value.get_heap_size(),
            Self::Cond(value) => {
                std::mem::size_of::<Cond>()
                    + value.cond.get_heap_size()
                    + value.then.get_heap_size()
                    + value.or_else.get_heap_size()
            }
            Self::After(value) => {
                std::mem::size_of::<After>()
                    + value.when.get_heap_size()
                    + value.then.get_heap_size()
            }
            Self::While(value) => {
                std::mem::size_of::<While>()
                    + value.cond.get_heap_size()
                    + value.closure.get_heap_size()
                    + value.state.get_heap_size()
            }
            Self::ForEach(value) => {
                std::mem::size_of::<ForEach>()
                    + value.items.get_heap_size()
                    + value.op.get_heap_size()
                    + value.item_name.get_heap_size()
            }
        }
    }
}

impl TCRef {
    pub(crate) fn class_path(&self) -> pathlink::PathLabel {
        match self {
            Self::Cond(_) => crate::TCREF_COND,
            Self::After(_) => crate::TCREF_AFTER,
            Self::While(_) => crate::TCREF_WHILE,
            Self::ForEach(_) => crate::TCREF_FOR_EACH,
            Self::Id(_) => crate::SCALAR_REF_PREFIX,
            Self::Op(op) => op.class_path(),
        }
    }

    pub(crate) fn into_children(self) -> Vec<Scalar> {
        match self {
            Self::Id(_) => Vec::new(),
            Self::Op(op) => match op {
                crate::OpRef::Get((_, key)) | crate::OpRef::Delete((_, key)) => vec![key],
                crate::OpRef::Put((_, key, value)) => vec![key, value],
                crate::OpRef::Post((_, params)) => {
                    params.into_iter().map(|(_, value)| value).collect()
                }
            },
            Self::Cond(value) => vec![Scalar::from(value.cond), value.then, value.or_else],
            Self::After(value) => vec![value.when, value.then],
            Self::While(value) => vec![value.cond, value.closure, value.state],
            Self::ForEach(value) => vec![value.items, value.op],
        }
    }

    /// Move out the operands of a control reference for reflection.
    pub fn into_control_parts(self) -> Vec<Scalar> {
        match self {
            Self::Id(_) | Self::Op(_) => Vec::new(),
            Self::ForEach(value) => vec![
                value.items,
                value.op,
                Scalar::from(tc_value::Value::String(value.item_name.to_string())),
            ],
            _ => self.into_children(),
        }
    }

    /// Check the depth occupied by this reference's tagged representation.
    pub fn within_depth(&self, remaining: usize) -> bool {
        remaining
            .checked_sub(1)
            .is_some_and(|n| self.payload_within_depth(n))
    }

    fn payload_within_depth(&self, remaining: usize) -> bool {
        match self {
            Self::Id(_) => true,
            Self::Op(op) => remaining.checked_sub(2).is_some_and(|n| match op {
                crate::OpRef::Get((_, key)) | crate::OpRef::Delete((_, key)) => key.within_depth(n),
                crate::OpRef::Put((_, key, value)) => key.within_depth(n) && value.within_depth(n),
                crate::OpRef::Post((_, values)) => values.values().all(|v| v.within_depth(n)),
            }),
            Self::After(value) => remaining
                .checked_sub(1)
                .is_some_and(|n| value.when.within_depth(n) && value.then.within_depth(n)),
            Self::Cond(value) => remaining.checked_sub(1).is_some_and(|n| {
                value.cond.payload_within_depth(n)
                    && value.then.within_depth(n)
                    && value.or_else.within_depth(n)
            }),
            Self::While(value) => remaining.checked_sub(1).is_some_and(|n| {
                value.cond.within_depth(n)
                    && value.closure.within_depth(n)
                    && value.state.within_depth(n)
            }),
            Self::ForEach(value) => remaining
                .checked_sub(1)
                .is_some_and(|n| value.items.within_depth(n) && value.op.within_depth(n)),
        }
    }

    pub fn requires(&self, required: &mut BTreeSet<Id>) {
        self.requires_in(&BTreeSet::new(), required)
    }

    pub(crate) fn requires_in(&self, bound: &BTreeSet<Id>, required: &mut BTreeSet<Id>) {
        match self {
            Self::Id(id) => {
                if id.as_str() != "self" && !bound.contains(id.id()) {
                    required.insert(id.id().clone());
                }
            }
            Self::Op(op) => op.requires_in(bound, required),
            Self::Cond(value) => {
                value.cond.requires_in(bound, required);
                value.then.requires_in(bound, required);
                value.or_else.requires_in(bound, required);
            }
            Self::After(value) => {
                value.when.requires_in(bound, required);
                value.then.requires_in(bound, required);
            }
            Self::While(value) => {
                let mut callback = bound.clone();
                callback.insert("state".parse().expect("reserved callback Id"));
                value.cond.requires_in(&callback, required);
                value.closure.requires_in(&callback, required);
                value.state.requires_in(bound, required);
            }
            Self::ForEach(value) => {
                let mut body = bound.clone();
                body.insert(value.item_name.clone());
                value.op.requires_in(&body, required);
                value.items.requires_in(bound, required);
            }
        }
    }

    pub(crate) fn validate_in(&self, visible: &BTreeSet<Id>) -> TCResult<()> {
        match self {
            Self::Id(_) => {}
            Self::Op(op) => op.validate_in(visible)?,
            Self::Cond(value) => {
                value.cond.validate_in(visible)?;
                value.then.validate_in(visible)?;
                value.or_else.validate_in(visible)?;
            }
            Self::After(value) => {
                value.when.validate_in(visible)?;
                value.then.validate_in(visible)?;
            }
            Self::While(value) => {
                let mut callback = visible.clone();
                crate::op::bind(
                    &mut callback,
                    &mut BTreeSet::new(),
                    &"state".parse().expect("reserved callback Id"),
                    "While callback parameter",
                )?;

                value.cond.validate_in(&callback)?;
                value.closure.validate_in(&callback)?;
                value.state.validate_in(visible)?;
            }
            Self::ForEach(value) => {
                let mut body = visible.clone();
                crate::op::bind(
                    &mut body,
                    &mut BTreeSet::new(),
                    &value.item_name,
                    "ForEach item",
                )?;

                value.op.validate_in(&body)?;
                value.items.validate_in(visible)?;
            }
        }

        Ok(())
    }

    pub(crate) fn map_subjects(&mut self, visitor: &mut impl FnMut(&mut Subject)) {
        match self {
            Self::Id(_) => {}
            Self::Op(op) => op.map_subjects(visitor),
            Self::Cond(value) => {
                value.or_else.map_subjects(visitor);
                value.then.map_subjects(visitor);
                value.cond.map_subjects(visitor);
            }
            Self::After(value) => {
                value.then.map_subjects(visitor);
                value.when.map_subjects(visitor);
            }
            Self::While(value) => {
                value.state.map_subjects(visitor);
                value.closure.map_subjects(visitor);
                value.cond.map_subjects(visitor);
            }
            Self::ForEach(value) => {
                value.op.map_subjects(visitor);
                value.items.map_subjects(visitor);
            }
        }
    }

    pub(crate) fn visit_referenced_methods(
        &self,
        visitor: &mut impl FnMut(&pathlink::Link, crate::Method),
    ) {
        match self {
            Self::Id(_) => {}
            Self::Op(op) => op.visit_referenced_methods(visitor),
            Self::Cond(value) => {
                value.cond.visit_referenced_methods(visitor);
                value.then.visit_referenced_methods(visitor);
                value.or_else.visit_referenced_methods(visitor);
            }
            Self::After(value) => {
                value.when.visit_referenced_methods(visitor);
                value.then.visit_referenced_methods(visitor);
            }
            Self::While(value) => {
                value.cond.visit_referenced_methods(visitor);
                value.closure.visit_referenced_methods(visitor);
                value.state.visit_referenced_methods(visitor);
            }
            Self::ForEach(value) => {
                value.items.visit_referenced_methods(visitor);
                value.op.visit_referenced_methods(visitor);
            }
        }
    }
}
