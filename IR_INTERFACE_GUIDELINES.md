# TinyChain IR interface guidelines

This is the sole normative contract for `tc-ir`. The crate owns transport-neutral
syntax and the minimal invocation and lifecycle interfaces shared by native
runtimes. Application, storage, execution, authorization, and transport policy
belongs downstream.

## Ownership

| Concern | Owner |
| --- | --- |
| Scalar, reference, and operation representation | `tc-ir` |
| Intrinsic syntactic queries and structural hashing | `tc-ir` |
| Shared routing, invocation, view, and transaction interfaces | `tc-ir` |
| Universal State interpretation, native routing, and Classes | `tc-state` |
| Application grammar, installation, dependency policy, digests, and graph scheduling | `tc-server` |

## Algebra

`Scalar`, `TCRef`, `OpRef`, and `OpDef` are the canonical graph vocabulary.
These types are ordinary enums; match their variants directly. Native ownership,
cloning, equality, hashing, formatting, and destruction recurse normally.
Codecs enforce at most 16 structural levels, carrying the remaining allowance
across nested IR and Value decoding. Wire envelopes and sibling counts do not
consume structural depth. Trusted native constructors and runtime composition
must respect this contract; codec validation alone does not bound program-generated
nesting. Execution and streaming traversal retain their separate stack-safety mechanisms.

URI-valued subjects use canonical segment escaping. Symbolic references keep
identifier text in their receiver and member suffixes; they are not decoded or
formatted as URI escapes.

Maps and tuples compose these forms recursively. Control flow is expressed by
ordinary `TCRef` variants; no adapter or application-specific scalar variant is
permitted.

Lexical-requirement discovery and referenced-method visitation are intrinsic
recursive queries on these owning values. Subject rewriting and lexical validation
use the same owner-local delegation, borrowing scopes and cloning only when
introducing bindings. These synchronous inspections rely on the structural
nesting contract, not an arbitrary-depth traversal guarantee. `requires` reports identifiers used
but not bound by the inspected form; it neither creates nor mutates a runtime
namespace and is not an execution plan. The reference visitor reports
individual Link/verb occurrences without classification or aggregation; they
are not application dependencies or authorization grants. Scheduling,
missing-provider and cycle errors, bounded concurrency, deadlines, and `OpDef`
execution belong to the runtime which consumes them.

`OpDef::dereference_self` recursively binds `$self` subjects to the owning
application Link, including in operation arguments. Other subjects are unchanged.
`Scalar::is_ref` distinguishes expressions from literal scalars and operation
definitions, including expressions nested inside maps and tuples.

`Scalar::within_value_depth` checks eligibility for Value conversion with a
remaining tuple allowance capped at `MAX_VALUE_DEPTH`. Scalar tuples and embedded
Value tuples share that allowance; maps, references, and operations are rejected.
`TryCastFrom<Scalar> for Value` checks the complete shape before constructing the
converted tuple containers. Enclosing State conversions reuse this check.

## Lexical scope

An `OpDef` is an immutable, single-assignment lexical graph. Invocation inputs
and an optional bound `$self` form its outer frame; form entries are immutable
providers. Every provider is visible throughout its form, so forward references
are valid. Resolution never escapes this frame into an application, filesystem,
process-global, or mutable namespace.

Every `OpDef` must contain at least one provider; the last provider is its
capture. Empty read and write operations are rejected uniformly rather than
having verb-dependent defaults. Independent ready providers may execute
concurrently. Any required ordering, including ordering between effects, must be
represented by a lexical dependency or `After`.

| Form | Bindings introduced |
| --- | --- |
| GET | key parameter |
| PUT | key and value parameters |
| POST | request-map entries supplied at invocation |
| DELETE | key parameter |
| Form entry | one provider, visible throughout that form |
| `ForEach` | `item_name`, visible only in its body |
| `While` | reserved `$state`, visible only in its condition and body |
| `Cond`, `After` | none |

`$self` is reserved and exists only for bound execution. Explicit parameter,
provider, and control-binder names must be unique across every visible enclosing
scope: rebinding and shadowing are invalid. Sibling scopes do not see one
another's private bindings. Client compilers may generate deterministic unique
temporary names, but only before emitting IR; generated names obey the same IR
rules afterward. Validate the full set of POST parameter names at invocation,
including unused inputs, before scheduling any provider.

Nested operations may capture visible enclosing bindings. Standalone operations
may retain unresolved captures for a later invocation context. `requires(&mut
BTreeSet<Id>)` adds only syntactically referenced names not bound by the inspected
form. Mutating this caller-owned accumulator is dependency collection, not
namespace mutation. `ForEach` subtracts its item binding from body requirements;
`While` subtracts `$state` from its callbacks while retaining requirements of
its initial-state expression. Implementations must traverse untrusted recursive
syntax with an explicit work stack rather than relying on the native call stack.

At POST invocation, every required input must be present. Generic IR permits
additional request-map entries because a concrete handler may intentionally
accept them; an owning handler may impose a stricter schema. Before scheduling,
the executor rejects duplicate inputs, duplicate providers, input/provider
overlap, missing names, and cycles. Each resolved ID is cached once, and each
ready set observes an immutable snapshot of prior results.

## Native routing

`ScalarRoutes` selects transaction-independent scalar handlers. GET on the
Tuple value class accepts only a tuple of values, so a symbolic argument can
require a tuple before an operation interprets its shape. Native `Value` equality
and numeric routes use the same handler contract and borrow literal operands.
State supplies native conversions and owns routes that need execution,
transaction-scoped limits, or universal traversal.

An operation definition stored in an ordinary State map is data. Native methods
and explicit callback sites invoke definitions with the active transaction's
execution scope and bounds.

Use the verb and its arguments to express the operation on the addressed
resource. A keyed read is GET on the resource itself. Add a path segment when
it identifies a member or a distinct operation, such as an aggregate.

Equality and inequality compare resolved literal contents in either operand
order. The State owner compares maps and tuples recursively, including tuples
embedded in Values, and delegates leaf equality to Value. String ordering is
lexical and requires two strings. Collection operations such as elementwise
Tensor comparison belong to the collection.

GET is read-only. POST may compose effects, but every write must be an ordinary
PUT or DELETE invocation through the owning resource. Native POST implementations
must not mutate collection storage directly or bypass the owning Chain's write
boundary. A future MetricsChain policy may define recorded metrics effects for
GET; that exception is not implemented. A GET returning a native collection view
does not itself mutate the collection or introduce an ownership wrapper.

`Route<State>` resolves a suffix to one `Handler<State>`. A handler
synchronously selects an optional GET, PUT, POST, or DELETE closure; only that
selected closure erases its asynchronous future. An absent closure is the
structured unsupported-verb result. `Public<State>` is the shared
route-and-invoke helper. There is no second call enum carrying a method and its
arguments.

`Public` calls `Route::route` exactly once for the selected verb invocation.
After routing selects a `Handler`, that handler is terminal for the current
request: its verb closure executes the operation or delegates directly to an
already-selected leaf closure, but must not route the same path again. Recursive
namespace traversal belongs in `Route`. A genuinely new nested invocation uses
the runtime executor so its target, transaction scope, and authorization are
preserved.

Represent each selected operation with its concrete terminal handler. Such a
handler may borrow the common route owner; it does not need to clone or wrap an
owned copy of that resource. Do not replace these terminal types with an
operation tag or aggregate handler, because selecting that tag inside a verb
method creates a second dispatcher after `Route`.

`Transaction` is a native capability, not a serializable header. Real wire
boundaries carry the canonical `TxnId` through their protocol-defined channel;
authorization claims are server-owned policy and stay in that boundary's
authenticated mechanism. The shared transaction capability exposes only its
`TxnId`; it does not expose authorization, wall-clock time, or protocol state. Do not
mirror transaction identity, time, or claims in an IR envelope.

`TxnId` owns its format-neutral `destream` codecs. They encode its existing
string representation and delegate decoding to `FromStr`; composite codecs
use `TxnId` directly instead of repeating string conversion and parsing.

Handlers never receive codecs, HTTP bodies, Python objects, WASM memory, or host
storage. Native composition passes `State` directly. Serialization occurs only
at a transport, persistence, sandbox, or foreign-runtime boundary. The concrete
route owner constructs its handler directly. Blanket smart-pointer
or reference implementations are prohibited because they obscure the owning
route and duplicate delegation.

## Hashing and codecs

Owned and borrowed streaming codecs use the same representation. Borrowed codecs
traverse their semantic children without cloning the expression tree. Fixed
argument sequences retain their explicit field order and cardinality.

`Scalar::Value(Value::Tuple(..))` uses the existing explicit Value tuple tag;
`Scalar::Tuple(..)` remains an ordinary sequence. Literal Value links encode as
URI text, including links naming reserved semantic paths. A valid supported
URI in a bare value string decodes as a Link; a String containing such text
uses the explicit String tag. Typed strings and map keys do not infer Links.
These representations preserve native variants through persistence. Completed
decoded variable-length containers discard spare capacity once before publication.

State recognizes its exact type paths before delegating scalar entries to IR.
IR recognizes its exact value, operation-definition, and reference type paths
before interpreting other subject entries as invocations. A malformed recognized
type is an error, never a fallback invocation. Calls to hostless `/state/...`
subjects use the existing explicit `/state/scalar/ref/op/{verb}` tags, whose
payload includes the subject, to avoid ambiguity with typed states. Other GET,
PUT, and POST calls retain the concise subject-keyed representation. Link-keyed
empty maps are not literal Links; literal Links use URI text.

Typed-value, operation-definition, reference, and invocation envelopes contain
exactly one map entry. All readers reject additional entries, including directly
typed readers and readers reached through Scalar or State. Value payloads
delegate to `tc-value`'s codecs. Identifier-keyed data maps and POST parameter maps
reject duplicate keys before decoding the second payload. Recognized tags never
discard unwanted fields or reinterpret malformed payloads as invocations.

Entry decoding parses a type path once within IR and passes the borrowed path to
its owning payload codec. Structural depth allowances remain shared through that
delegation; a typed entrypoint does not reset a nested payload's allowance.

The algebra implements `async_hash::Hash` for content. Maps use deterministic
key order and sequences preserve their semantic order. Callers that need to
distinguish types or operation verbs wrap the input in `tc_ir::Typed` to compose
content hashes with canonical class paths at each polymorphic value. Both forms
hash native data independently of transport encoding.

IR decoding delegates to concrete typed functions over shallow containers. A
remaining-depth allowance bounds recursive polling before entering each native
structure; siblings and wire envelopes do not consume it. Recursive future edges
are boxed for finite future sizes, not as a substitute for the depth limit.
Encoding delegates each variant directly to typed codec APIs. Fixed fields use
ordinary tuples and tagged maps; variable-length containers consume native
iterators lazily through sequence/map streams. Framing remains with `destream`.

Every `FromStream` implementation accepts the form emitted by its `IntoStream`
implementation. Encoding must not implement equality, hashing, cloning,
validation, routing, or local delegation.

## Boundary rule

A one-entry application literal is decoded at the host or client boundary into
an ordinary PUT whose key is its identity `Link` and whose value is its ordinary
definition `State`. It is not an IR variant or envelope. Application roots,
semantic versions, installation rules, digest composition, immutable-version
policy, dependency enforcement, and graph scheduling are deliberately absent
from `tc-ir`.

## Review checklist

1. Is the change part of the reusable IR algebra or its native public contract?
2. Is recursive behavior implemented beside its owning value?
3. Is native execution independent of serialization and transport?
4. Are codecs symmetric and hashes deterministic?
5. Could this policy instead belong to a concrete runtime or adapter boundary?
6. Does every emitted operation obey single assignment and lexical no-shadowing?
