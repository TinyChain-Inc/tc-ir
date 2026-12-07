use std::collections::BTreeSet;

use pathlink::{PathBuf, PathLabel};
use tc_error::{TCError, TCResult};

use crate::{Id, Map, Scalar, Subject};

/// The data defining a reference to a GET op.
pub type GetRef = (Subject, Scalar);

/// The data defining a reference to a PUT op.
pub type PutRef = (Subject, Scalar, Scalar);

/// The data defining a reference to a POST op.
pub type PostRef = (Subject, Map<Scalar>);

/// The data defining a reference to a DELETE op.
pub type DeleteRef = (Subject, Scalar);

/// A reference to an op.
///
/// Resolution and execution belong to the host kernel.
///
/// ## Wire representation
///
/// Encoded as a single-entry map:
///
/// - GET: `{ "<subject>": [<key>] }`
/// - PUT: `{ "<subject>": [<key>, <value>] }`
/// - POST: `{ "<subject>": { "<name>": <value>, ... } }`
/// - DELETE: `{ "/state/scalar/ref/op/delete": [<subject>, <key>] }`
///
/// Hostless `/state/...` subjects use the explicit reference tag for every
/// verb, with the subject as the first payload field, to distinguish invocation
/// from a typed State. POST's second field is its parameter map.
#[derive(Clone, Debug, PartialEq)]
pub enum OpRef {
    Get(GetRef),
    Put(PutRef),
    Post(PostRef),
    Delete(DeleteRef),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum OpDefType {
    Get,
    Put,
    Post,
    Delete,
}

impl OpDefType {
    pub(crate) fn from_path(path: &PathBuf) -> Option<Self> {
        let segments = path.as_ref();
        if segments.len() != 4 {
            return None;
        }

        if segments[..3] != crate::OPDEF_PREFIX[..] {
            return None;
        }

        match segments[3].as_str() {
            "get" => Some(Self::Get),
            "put" => Some(Self::Put),
            "post" => Some(Self::Post),
            "delete" => Some(Self::Delete),
            _ => None,
        }
    }

    pub(crate) fn path(&self) -> PathLabel {
        match self {
            Self::Get => crate::OPDEF_GET,
            Self::Put => crate::OPDEF_PUT,
            Self::Post => crate::OPDEF_POST,
            Self::Delete => crate::OPDEF_DELETE,
        }
    }
}

pub type GetOp = (Id, Vec<(Id, Scalar)>);
pub type PutOp = (Id, Id, Vec<(Id, Scalar)>);
pub type PostOp = Vec<(Id, Scalar)>;
pub type DeleteOp = (Id, Vec<(Id, Scalar)>);

#[derive(Clone, Debug, PartialEq)]
pub enum OpDef {
    Get(GetOp),
    Put(PutOp),
    Post(PostOp),
    Delete(DeleteOp),
}

impl get_size::GetSize for OpRef {
    fn get_heap_size(&self) -> usize {
        match self {
            Self::Get((subject, key)) | Self::Delete((subject, key)) => {
                subject.get_heap_size() + key.get_heap_size()
            }
            Self::Put((subject, key, value)) => {
                subject.get_heap_size() + key.get_heap_size() + value.get_heap_size()
            }
            Self::Post((subject, params)) => subject.get_heap_size() + params.get_heap_size(),
        }
    }
}

impl get_size::GetSize for OpDef {
    fn get_heap_size(&self) -> usize {
        match self {
            Self::Get((key, form)) | Self::Delete((key, form)) => {
                key.get_heap_size() + form.get_heap_size()
            }
            Self::Put((key, value, form)) => {
                key.get_heap_size() + value.get_heap_size() + form.get_heap_size()
            }
            Self::Post(form) => form.get_heap_size(),
        }
    }
}

impl OpDef {
    /// Bind concrete references beneath this resource to its native `$self`.
    /// Replicated methods use this so their local writes are not forwarded again.
    pub fn reference_self(mut self, resource: &pathlink::Link) -> Self {
        self.map_subjects(&mut |subject| {
            if let Subject::Link(link) = subject {
                if link.host() == resource.host() && link.path().starts_with(resource.path()) {
                    *subject = Subject::Ref(
                        crate::IdRef::new("self".parse().expect("self identifier")),
                        PathBuf::from_slice(&link.path()[resource.path().len()..]),
                    );
                }
            }
        });

        self
    }

    /// Bind `$self` operations to the owning resource's public invocation boundary.
    /// Composed methods use this so nested writes participate in replication.
    pub fn dereference_self(mut self, resource: &pathlink::Link) -> Self {
        self.map_subjects(&mut |subject| {
            if let Subject::Ref(id, suffix) = subject {
                if id.as_str() == "self" {
                    let mut link = resource.clone();
                    for segment in suffix.iter() {
                        link = link.append(segment.clone());
                    }
                    *subject = Subject::Link(link);
                }
            }
        });

        self
    }

    pub fn form(&self) -> &[(Id, Scalar)] {
        match self {
            Self::Get((_, form)) => form,
            Self::Put((_, _, form)) => form,
            Self::Post(form) => form,
            Self::Delete((_, form)) => form,
        }
    }

    pub fn last_id(&self) -> Option<&Id> {
        self.form().last().map(|(id, _)| id)
    }

    /// Move the providers out in lexical order.
    pub fn into_form(self) -> Vec<(Id, Scalar)> {
        match self {
            Self::Get((_, form)) | Self::Delete((_, form)) => form,
            Self::Put((_, _, form)) | Self::Post(form) => form,
        }
    }

    /// Check the depth occupied by this operation's tagged representation.
    pub fn within_depth(&self, remaining: usize) -> bool {
        remaining
            .checked_sub(2)
            .is_some_and(|n| self.form().iter().all(|(_, value)| value.within_depth(n)))
    }

    pub(crate) fn class(&self) -> OpDefType {
        match self {
            Self::Get(_) => OpDefType::Get,
            Self::Put(_) => OpDefType::Put,
            Self::Post(_) => OpDefType::Post,
            Self::Delete(_) => OpDefType::Delete,
        }
    }

    /// Bind the supplied lexical captures ahead of the operation's providers.
    pub fn capture(
        mut self,
        mut lookup: impl FnMut(&Id) -> TCResult<Option<Scalar>>,
    ) -> TCResult<Self> {
        self.validate()?;
        let mut required = BTreeSet::new();
        self.requires(&mut required);
        let mut captures = Vec::new();
        for id in required {
            if let Some(value) = lookup(&id)? {
                captures.push((id, value));
            }
        }

        if !captures.is_empty() {
            let form = match &mut self {
                Self::Get((_, form))
                | Self::Put((_, _, form))
                | Self::Post(form)
                | Self::Delete((_, form)) => form,
            };

            form.splice(..0, captures);
            self.validate()?;
        }

        Ok(self)
    }

    pub fn requires(&self, required: &mut BTreeSet<Id>) {
        self.requires_in(&BTreeSet::new(), required)
    }

    /// Validate that this operation is a single-assignment lexical scope.
    pub fn validate(&self) -> TCResult<()> {
        self.validate_in(&BTreeSet::new())
    }

    pub(crate) fn requires_in(&self, bound: &BTreeSet<Id>, required: &mut BTreeSet<Id>) {
        let mut local = bound.clone();
        match self {
            Self::Get((key, _)) | Self::Delete((key, _)) => {
                local.insert(key.clone());
            }
            Self::Put((key, value, _)) => {
                local.insert(key.clone());
                local.insert(value.clone());
            }
            Self::Post(_) => {}
        }

        local.extend(self.form().iter().map(|(id, _)| id.clone()));
        for (_, value) in self.form() {
            value.requires_in(&local, required);
        }
    }

    pub(crate) fn validate_in(&self, visible: &BTreeSet<Id>) -> TCResult<()> {
        if self.form().is_empty() {
            return Err(TCError::bad_request(
                "an OpDef must define at least one provider",
            ));
        }

        let mut scope = visible.clone();
        let mut local = BTreeSet::new();
        match self {
            Self::Get((key, _)) | Self::Delete((key, _)) => {
                bind(&mut scope, &mut local, key, "parameter")?;
            }
            Self::Put((key, value, _)) => {
                bind(&mut scope, &mut local, key, "parameter")?;
                bind(&mut scope, &mut local, value, "parameter")?;
            }
            Self::Post(_) => {}
        }

        for (id, _) in self.form() {
            bind(&mut scope, &mut local, id, "provider")?;
        }

        for (_, value) in self.form() {
            value.validate_in(&scope)?;
        }

        Ok(())
    }

    pub(crate) fn map_subjects(&mut self, visitor: &mut impl FnMut(&mut Subject)) {
        let form = match self {
            Self::Get((_, form)) | Self::Delete((_, form)) => form,
            Self::Put((_, _, form)) | Self::Post(form) => form,
        };

        for (_, value) in form.iter_mut().rev() {
            value.map_subjects(visitor);
        }
    }

    pub(crate) fn visit_referenced_methods(
        &self,
        visitor: &mut impl FnMut(&pathlink::Link, crate::Method),
    ) {
        for (_, value) in self.form() {
            value.visit_referenced_methods(visitor);
        }
    }
}

pub(crate) fn bind(
    scope: &mut BTreeSet<Id>,
    local: &mut BTreeSet<Id>,
    id: &Id,
    role: &str,
) -> TCResult<()> {
    if id.as_str() == "self" {
        return Err(TCError::bad_request(format!(
            "cannot bind reserved identifier $self as an OpDef {role}"
        )));
    }

    if scope.contains(id) {
        let collision = if local.contains(id) {
            "duplicate"
        } else {
            "shadowed"
        };
        return Err(TCError::bad_request(format!(
            "{collision} OpDef binding ${id}"
        )));
    }

    local.insert(id.clone());
    scope.insert(id.clone());
    Ok(())
}

impl OpRef {
    pub(crate) fn class_path(&self) -> PathLabel {
        match self {
            Self::Get(_) => crate::OPREF_GET,
            Self::Put(_) => crate::OPREF_PUT,
            Self::Post(_) => crate::OPREF_POST,
            Self::Delete(_) => crate::OPREF_DELETE,
        }
    }

    pub fn requires(&self, required: &mut BTreeSet<Id>) {
        self.requires_in(&BTreeSet::new(), required)
    }

    pub(crate) fn requires_in(&self, bound: &BTreeSet<Id>, required: &mut BTreeSet<Id>) {
        let subject = match self {
            Self::Get((subject, key)) | Self::Delete((subject, key)) => {
                key.requires_in(bound, required);
                subject
            }
            Self::Put((subject, key, value)) => {
                key.requires_in(bound, required);
                value.requires_in(bound, required);
                subject
            }
            Self::Post((subject, params)) => {
                for value in params.values() {
                    value.requires_in(bound, required);
                }

                subject
            }
        };

        if let Subject::Ref(id, _) = subject {
            if id.as_str() != "self" && !bound.contains(id.id()) {
                required.insert(id.id().clone());
            }
        }
    }

    pub(crate) fn validate_in(&self, visible: &BTreeSet<Id>) -> TCResult<()> {
        match self {
            Self::Get((_, key)) | Self::Delete((_, key)) => key.validate_in(visible)?,
            Self::Put((_, key, value)) => {
                key.validate_in(visible)?;
                value.validate_in(visible)?;
            }
            Self::Post((_, params)) => {
                for value in params.values() {
                    value.validate_in(visible)?;
                }
            }
        }

        Ok(())
    }

    pub(crate) fn map_subjects(&mut self, visitor: &mut impl FnMut(&mut Subject)) {
        // Preserve subject-first rewriting and reverse argument visitation.
        match self {
            Self::Get((subject, key)) | Self::Delete((subject, key)) => {
                visitor(subject);
                key.map_subjects(visitor);
            }
            Self::Put((subject, key, value)) => {
                visitor(subject);
                value.map_subjects(visitor);
                key.map_subjects(visitor);
            }
            Self::Post((subject, params)) => {
                visitor(subject);
                for value in params.values_mut().rev() {
                    value.map_subjects(visitor);
                }
            }
        }
    }

    pub(crate) fn visit_referenced_methods(
        &self,
        visitor: &mut impl FnMut(&pathlink::Link, crate::Method),
    ) {
        // Report the enclosing call after its arguments, in source order.
        let (subject, method) = match self {
            Self::Get((subject, key)) => {
                key.visit_referenced_methods(visitor);
                (subject, crate::Method::Get)
            }
            Self::Delete((subject, key)) => {
                key.visit_referenced_methods(visitor);
                (subject, crate::Method::Delete)
            }
            Self::Put((subject, key, value)) => {
                key.visit_referenced_methods(visitor);
                value.visit_referenced_methods(visitor);
                (subject, crate::Method::Put)
            }
            Self::Post((subject, params)) => {
                for value in params.values() {
                    value.visit_referenced_methods(visitor);
                }

                (subject, crate::Method::Post)
            }
        };

        if let Subject::Link(link) = subject {
            visitor(link, method);
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/op.rs"]
mod tests;
