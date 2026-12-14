#![forbid(unsafe_code)]

//! TinyChain's scalar and operation algebra, plus its shared transaction,
//! routing, and view contracts.

mod codec;
mod hash;
mod map;
mod op;
mod public;
mod route;
mod scalar;
mod tcref;
mod txn;
mod view;

pub use hr_id::Id;

pub use self::codec::{decode_scalar, decode_scalar_entry};
pub use self::hash::Typed;
pub use self::map::Map;
pub use self::op::*;
pub use self::public::*;
pub use self::route::{binary_number, ScalarRoutes};
pub use self::scalar::*;
pub use self::tcref::*;
pub use self::txn::*;
pub use self::view::*;

/// A fixed-size SHA-256 digest, shared by semantic hash producers and consumers.
pub type Sha256Hash = async_hash::Output<async_hash::Sha256>;

/// Maximum decoded structural nesting, shared with enclosing State decoders.
///
/// Typed recursive decoding uses a conservative limit on normal worker stacks;
/// Normal-stack regressions cover the public limit of 16 and rejection above it.
/// Boxing alone does not bound recursive polling. Native constructors must respect
/// this contract; codec checks do not bound program-generated structures.
pub const MAX_SCALAR_DEPTH: usize = 16;

#[cfg(test)]
#[path = "../tests/unit/stack_tests.rs"]
mod stack_tests;
#[cfg(test)]
#[path = "../tests/unit/tests.rs"]
mod tests;
