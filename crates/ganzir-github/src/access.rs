//! Restrict the operations and repositories that can form a Request.

use alloc::{collections::BTreeSet, vec::Vec};
use core::{any::TypeId, fmt};

use crate::{Allowable, Repositories, Repository, Request};

/// Explains why an operation or repository was outside an access handle.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccessError {
    /// The named operation is outside the handle's allowance.
    NotAllowed(&'static str),
    /// The repository is outside the handle's allowance.
    Repository(Repository),
}

impl fmt::Display for AccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAllowed(name) => write!(f, "{name} is outside the operation allowance"),
            Self::Repository(repo) => write!(f, "{repo} is outside the repository allowance"),
        }
    }
}
impl core::error::Error for AccessError {}

/// Builds Requests within a set of repository and operation allowances.
///
/// Each clone carries its own restrictions and can be passed to another thread.
#[derive(Clone, Debug)]
pub struct Access {
    repositories: Vec<Repositories>,
    allowances: Option<Allowances>,
}

#[derive(Debug, Default, Clone)]
struct Allowances {
    operations: BTreeSet<TypeId>,
}

// design-basis:ganzir-github/requests-use-narrowing-handles
impl Access {
    /// Grants ambient authority to build any operation's Request for any repository.
    pub fn full() -> Self {
        Self {
            repositories: Vec::new(),
            allowances: None,
        }
    }

    /// Begins a child handle restricted to the intersection of both repository filters.
    ///
    /// The child starts with no operation allowances.
    pub fn limited(&self, repositories: Repositories) -> Limit {
        let mut child = self.clone();
        child.repositories.push(repositories);
        Limit {
            child,
            allowances: Allowances::default(),
        }
    }

    /// Builds the typed Request after checking its operation and repository.
    ///
    /// # Errors
    ///
    /// Returns [AccessError] when the operation or repository is outside
    /// the handle.
    pub fn request<O: Allowable>(&self, operation: O) -> Result<Request<O>, AccessError> {
        self.check_operation::<O>()?;
        let repo = operation.repository();
        if !self.repositories.iter().all(|filter| filter.allows(repo)) {
            return Err(AccessError::Repository(repo.clone()));
        }
        let repo = repo.clone();
        Ok(Request::new(repo, operation))
    }

    fn check_operation<O: Allowable>(&self) -> Result<(), AccessError> {
        if self
            .allowances
            .as_ref()
            .is_some_and(|allowances| !allowances.operations.contains(&TypeId::of::<O>()))
        {
            return Err(AccessError::NotAllowed(O::REQUEST_NAME));
        }
        Ok(())
    }
}

/// Selects the operations a child access handle can request.
pub struct Limit {
    child: Access,
    allowances: Allowances,
}

impl Limit {
    /// Includes an operation type that the parent permits.
    ///
    /// # Errors
    ///
    /// Returns [AccessError::NotAllowed] if the parent lacks the operation type.
    pub fn allow<O: Allowable>(mut self) -> Result<Self, AccessError> {
        self.child.check_operation::<O>()?;
        self.allowances.operations.insert(TypeId::of::<O>());
        Ok(self)
    }

    /// Returns the narrowed handle with the allowances selected so far.
    pub fn build(mut self) -> Access {
        self.child.allowances = Some(self.allowances);
        self.child
    }
}
