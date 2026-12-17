use std::collections::BTreeMap;
use std::str::FromStr;

use number_general::Number;
use pathlink::{Link, PathBuf};
use tc_value::Value;

use super::*;

#[derive(Clone)]
struct FakeTxn;

#[test]
fn self_binding_recurses_through_operation_arguments() {
    let resource: Link = "/service/example/counter/1.0.0".parse().unwrap();
    let local = resource.clone().append("data".parse::<Id>().unwrap());
    let external: Link = "/service/other/counter/1.0.0/data".parse().unwrap();
    let op = OpDef::Put((
        "key".parse().unwrap(),
        "value".parse().unwrap(),
        vec![(
            "result".parse().unwrap(),
            Scalar::from(TCRef::Op(OpRef::Put((
                Subject::Ref(
                    "$self".parse().unwrap(),
                    pathlink::path_label(&["data"]).into(),
                ),
                Scalar::default(),
                Scalar::from(TCRef::Op(OpRef::Get((
                    Subject::Link(external.clone()),
                    Scalar::default(),
                )))),
            )))),
        )],
    ));

    let bound = op.dereference_self(&resource);
    let mut targets = Vec::new();
    bound.form()[0]
        .1
        .visit_referenced_methods(&mut |link, _| targets.push(link.clone()));

    assert_eq!(targets, vec![external, local]);
}

impl FakeTxn {
    fn new() -> Self {
        Self
    }
}

impl Transaction for FakeTxn {
    fn id(&self) -> TxnId {
        TxnId::from_parts(NetworkTime::from_nanos(42), 7)
    }
}

#[derive(Clone)]
struct HelloHandler;

struct HelloRoute;

#[derive(Clone, Debug)]
struct FakeState(String);

impl StateInstance for FakeState {
    type Transaction = FakeTxn;
}

impl<'a> Handler<'a, FakeState> for HelloHandler {
    fn get<'txn>(self: Box<Self>) -> Option<GetHandler<'a, 'txn, FakeState>>
    where
        'txn: 'a,
    {
        Some(Box::new(|_txn, request| {
            Box::pin(async move {
                let Scalar::Value(request) = request else {
                    return Err(tc_error::TCError::bad_request("expected a string"));
                };

                let Value::String(request) = request else {
                    return Err(tc_error::TCError::bad_request("expected a string"));
                };

                Ok(FakeState(format!("hello {request}")))
            })
        }))
    }
}

impl Route<FakeState> for HelloRoute {
    fn route<'a>(
        &'a self,
        path: &[pathlink::PathSegment],
    ) -> Option<Box<dyn Handler<'a, FakeState> + 'a>> {
        path.is_empty()
            .then_some(Box::new(HelloHandler) as Box<dyn Handler<'a, FakeState>>)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn native_route_invokes_its_concrete_handler() {
    let route = HelloRoute;
    let txn = FakeTxn::new();

    let out = Public::get(
        &route,
        &txn,
        &[],
        Scalar::from(Value::String("world".into())),
    )
    .await
    .unwrap();

    assert_eq!(out.0, "hello world");
}

#[tokio::test(flavor = "multi_thread")]
async fn native_route_rejects_an_unadvertised_verb() {
    let route = HelloRoute;
    let txn = FakeTxn::new();

    let err = Public::post(&route, &txn, &[], Map::new())
        .await
        .expect_err("POST is not advertised");

    assert_eq!(err.code(), tc_error::ErrorKind::MethodNotAllowed);
}

#[test]
fn txn_id_round_trips_with_trace() {
    let txn_id = TxnId::from_parts(NetworkTime::from_nanos(7), 1).with_trace([3; 32]);
    let parsed = TxnId::from_str(&txn_id.to_string()).expect("parse txn id");

    assert_eq!(parsed, txn_id);
}

#[test]
fn txn_id_rejects_partial_wire_id_without_trace() {
    assert!(TxnId::from_str("7-1").is_err());
}

#[test]
fn scalar_async_hash_is_deterministic() {
    use async_hash::{Hash, Sha256};

    let scalar = Scalar::Map(Map::from_iter([
        ("a".parse().unwrap(), Scalar::from(7_u64)),
        ("b".parse().unwrap(), Scalar::from(Value::from("tinychain"))),
    ]));

    let digest = Hash::<Sha256>::hash(Typed(&scalar));
    let digest = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();

    assert_eq!(
        digest,
        "7efb29d999d52dbb87ad1a5df02de5c2ea36192b8b35cee2ac087bd0eb9029fb"
    );
}

#[test]
fn typed_hashes_distinguish_nested_values_and_verbs() {
    use async_hash::{Hash, Sha256};

    let bytes = Value::Tuple(vec![Value::from(b"text".to_vec())]);
    let text = Value::Tuple(vec![Value::from("text")]);
    assert_eq!(Hash::<Sha256>::hash(&bytes), Hash::<Sha256>::hash(&text));
    assert_ne!(
        Hash::<Sha256>::hash(Typed(&bytes)),
        Hash::<Sha256>::hash(Typed(&text))
    );

    let empty_map = Scalar::Map(Map::new());
    let empty_tuple = Scalar::Tuple(Vec::new());
    assert_eq!(
        Hash::<Sha256>::hash(&empty_map),
        Hash::<Sha256>::hash(&empty_tuple)
    );

    assert_ne!(
        Hash::<Sha256>::hash(Typed(&empty_map)),
        Hash::<Sha256>::hash(Typed(&empty_tuple)),
    );

    let key: Id = "key".parse().unwrap();
    let form = vec![("result".parse().unwrap(), empty_map)];
    let get = OpDef::Get((key.clone(), form.clone()));
    let delete = OpDef::Delete((key, form));
    assert_eq!(Hash::<Sha256>::hash(&get), Hash::<Sha256>::hash(&delete));
    assert_ne!(
        Hash::<Sha256>::hash(Typed(&Scalar::from(get))),
        Hash::<Sha256>::hash(Typed(&Scalar::from(delete))),
    );

    const LIBRARY: pathlink::PathLabel =
        pathlink::path_label(&["lib", "example-devco", "example", "1.0.0"]);

    let subject = Subject::Link(LIBRARY.into());
    let args = (subject, empty_tuple);
    let get = Scalar::from(TCRef::Op(OpRef::Get(args.clone())));
    let delete = Scalar::from(TCRef::Op(OpRef::Delete(args)));
    assert_eq!(Hash::<Sha256>::hash(&get), Hash::<Sha256>::hash(&delete));
    assert_ne!(
        Hash::<Sha256>::hash(Typed(&get)),
        Hash::<Sha256>::hash(Typed(&delete)),
    );

    let id: IdRef = "$input".parse().unwrap();
    let input = Scalar::from(TCRef::Id(id.clone()));
    let cond = TCRef::Cond(Box::new(Cond::new(
        TCRef::Id(id),
        input.clone(),
        input.clone(),
    )));

    let repeat = TCRef::While(Box::new(While::new(input.clone(), input.clone(), input)));
    assert_ne!(
        Hash::<Sha256>::hash(Typed(&Scalar::from(cond))),
        Hash::<Sha256>::hash(Typed(&Scalar::from(repeat))),
    );

    let path: PathBuf = "/member".parse().unwrap();
    let link = Subject::Link(Link::from(path.clone()));
    let local = Subject::Ref("$self".parse().unwrap(), path);
    assert_ne!(Hash::<Sha256>::hash(&link), Hash::<Sha256>::hash(&local));
}

async fn assert_borrowed<T>(value: &T)
where
    T: Clone + for<'en> destream::en::IntoStream<'en> + for<'en> destream::en::ToStream<'en>,
{
    use futures::TryStreamExt;

    async fn bytes<'en>(value: impl destream::en::IntoStream<'en> + 'en) -> Vec<u8> {
        destream_json::encode(value)
            .unwrap()
            .try_fold(Vec::new(), |mut bytes, chunk| async move {
                bytes.extend_from_slice(&chunk);
                Ok(bytes)
            })
            .await
            .unwrap()
    }
    assert_eq!(bytes(value).await, bytes(value.clone()).await);
}

#[tokio::test]
async fn borrowed_operation_variants_match_owned_encoding() {
    let subject = Subject::Link("/example".parse().unwrap());
    for op in [
        OpRef::Get((subject.clone(), Scalar::default())),
        OpRef::Put((subject.clone(), Scalar::default(), Scalar::Tuple(vec![]))),
        OpRef::Post((subject.clone(), Map::new())),
        OpRef::Delete((subject, Scalar::default())),
    ] {
        assert_borrowed(&op).await;
        assert_borrowed(&TCRef::Op(op.clone())).await;
        assert_borrowed(&Scalar::from(TCRef::Op(op))).await;
    }

    for op in [
        OpDef::Get(("key".parse().unwrap(), vec![])),
        OpDef::Put(("key".parse().unwrap(), "value".parse().unwrap(), vec![])),
        OpDef::Post(vec![]),
        OpDef::Delete(("key".parse().unwrap(), vec![])),
    ] {
        assert_borrowed(&op).await;
        assert_borrowed(&Scalar::Op(op)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn scalar_map_roundtrip() {
    let mut inner = Map::new();
    inner.insert(
        "signed".parse().expect("Id"),
        Scalar::from(Value::Number(Number::Bool(true.into()))),
    );

    inner.insert("bits".parse().expect("Id"), Scalar::from(16_u64));

    let mut outer = Map::new();
    outer.insert(
        "dtype".parse().expect("Id"),
        Scalar::from(Value::from("f32")),
    );

    outer.insert("encoding".parse().expect("Id"), Scalar::Map(inner));

    let scalar = Scalar::Map(outer);

    assert_borrowed(&scalar).await;
    let encoded = destream_json::encode(scalar.clone()).expect("encode scalar map");
    let decoded: Scalar = destream_json::try_decode((), encoded)
        .await
        .expect("decode scalar map");

    assert_eq!(decoded, scalar);

    for name in ["ordinary", "100%", "literal%2Fname", "雪", "http"] {
        let scalar = Scalar::Map(Map::from_iter([(
            name.parse().unwrap(),
            Scalar::from(7_u64),
        )]));

        assert_borrowed(&scalar).await;
        let encoded = destream_json::encode(scalar.clone()).unwrap();
        let decoded: Scalar = destream_json::try_decode((), encoded).await.unwrap();
        assert_eq!(decoded, scalar);
        let encoded = tbon::en::encode(&scalar).unwrap();
        let decoded: Scalar = tbon::de::try_decode((), encoded).await.unwrap();
        assert_eq!(decoded, scalar);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn scalar_maps_reject_invalid_input_names() {
    for key in ["", "$", "$bad name", "/bad%escape", "http://", "bad name"] {
        let input = BTreeMap::from([(key.to_owned(), Vec::<u64>::new())]);
        let encoded = destream_json::encode(input.clone()).unwrap();
        let decoded: Result<Scalar, _> = destream_json::try_decode((), encoded).await;
        assert!(decoded.is_err(), "accepted invalid key {key:?}");
        let encoded = tbon::en::encode(input).unwrap();
        let decoded: Result<Scalar, _> = tbon::de::try_decode((), encoded).await;
        assert!(decoded.is_err(), "accepted invalid key {key:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn scalar_tuple_roundtrip() {
    let scalar = Scalar::Tuple(vec![Scalar::from(7_u64), Scalar::from(Value::from("x"))]);

    assert_borrowed(&scalar).await;
    let encoded = destream_json::encode(scalar.clone()).expect("encode scalar tuple");
    let decoded: Scalar = destream_json::try_decode((), encoded)
        .await
        .expect("decode scalar tuple");

    assert_eq!(decoded, scalar);
}

#[tokio::test(flavor = "multi_thread")]
async fn scalar_opref_decodes_as_ref() {
    let path = PathBuf::from(pathlink::path_label(&["lib", "acme", "foo", "1.0.0"]));
    let remote = Link::new("http://127.0.0.1:8702".parse().unwrap(), path.clone());
    for link in [Link::from(path), remote] {
        let subject = Subject::Link(link.clone());
        let calls = [
            OpRef::Get((subject.clone(), Scalar::default())),
            OpRef::Put((subject.clone(), Scalar::default(), Scalar::from(7_u64))),
            OpRef::Post((
                subject.clone(),
                Map::from_iter([("value".parse().unwrap(), Scalar::from(7_u64))]),
            )),
            OpRef::Delete((subject, Scalar::default())),
        ];

        let values = std::iter::once(Scalar::from(Value::from(link)))
            .chain(calls.into_iter().map(TCRef::Op).map(Scalar::from));

        for scalar in values {
            assert_borrowed(&scalar).await;
            let encoded = destream_json::encode(scalar.clone()).expect("encode scalar subject");
            let decoded: Scalar = destream_json::try_decode((), encoded)
                .await
                .expect("decode scalar subject");

            assert_eq!(decoded, scalar);

            let encoded = tbon::en::encode(&scalar).expect("encode borrowed scalar subject");
            let decoded: Scalar = tbon::de::try_decode((), encoded)
                .await
                .expect("decode borrowed scalar subject");

            assert_eq!(decoded, scalar);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn scalar_typed_opref_get_key_decodes_as_ref() {
    let subject = Subject::Link(Link::from_str("/lib/acme/foo/1.0.0").expect("link"));
    let key = Scalar::from(Value::from("k"));
    let mut encoded_map = BTreeMap::new();
    encoded_map.insert(
        PathBuf::from(OPREF_GET).to_string(),
        (subject.clone(), key.clone()),
    );

    let encoded = destream_json::encode(encoded_map).expect("encode typed opref get");
    let decoded: Scalar = destream_json::try_decode((), encoded)
        .await
        .expect("decode typed opref get as scalar");

    assert_eq!(decoded, Scalar::from(TCRef::Op(OpRef::Get((subject, key)))));
}

#[tokio::test(flavor = "multi_thread")]
async fn opdef_roundtrip() {
    let form = vec![
        ("x".parse().expect("Id"), Scalar::from(7_u64)),
        ("y".parse().expect("Id"), Scalar::from(Value::from("z"))),
    ];

    let op = OpDef::Post(form);

    assert_borrowed(&op).await;
    let encoded = destream_json::encode(op.clone()).expect("encode opdef");
    let decoded: OpDef = destream_json::try_decode((), encoded)
        .await
        .expect("decode opdef");

    assert_eq!(decoded, op);
}

#[tokio::test(flavor = "multi_thread")]
async fn tcref_id_roundtrip() {
    let tcref = TCRef::Id("$foo".parse().expect("IdRef"));
    assert_borrowed(&tcref).await;
    let encoded = destream_json::encode(tcref.clone()).expect("encode tcref id");
    let decoded: TCRef = destream_json::try_decode((), encoded)
        .await
        .expect("decode tcref id");

    assert_eq!(decoded, tcref);
}

#[tokio::test(flavor = "multi_thread")]
async fn tcref_while_roundtrip() {
    let cond = Scalar::from(1_u64);
    let closure = Scalar::from(Value::from("step"));
    let state = Scalar::from(7_u64);
    let tcref = TCRef::While(Box::new(While::new(cond, closure, state)));
    assert_borrowed(&tcref).await;
    let encoded = destream_json::encode(tcref.clone()).expect("encode tcref while");
    let decoded: TCRef = destream_json::try_decode((), encoded)
        .await
        .expect("decode tcref while");

    assert_eq!(decoded, tcref);
}

#[tokio::test(flavor = "multi_thread")]
async fn tcref_cond_roundtrip() {
    let cond = TCRef::Id("$flag".parse().expect("IdRef"));
    let then = Scalar::Op(OpDef::Post(vec![(
        "result".parse().expect("Id"),
        Scalar::from(1_u64),
    )]));

    let or_else = Scalar::Op(OpDef::Post(vec![(
        "result".parse().expect("Id"),
        Scalar::from(0_u64),
    )]));

    let tcref = TCRef::Cond(Box::new(Cond::new(cond, then, or_else)));

    assert_borrowed(&tcref).await;
    let encoded = destream_json::encode(tcref.clone()).expect("encode tcref cond");
    let decoded: TCRef = destream_json::try_decode((), encoded)
        .await
        .expect("decode tcref cond");

    assert_eq!(decoded, tcref);
}

#[tokio::test(flavor = "multi_thread")]
async fn tcref_after_roundtrip() {
    let when = Scalar::from(TCRef::Id("$write".parse().expect("IdRef")));
    let then = Scalar::from(TCRef::Id("$read".parse().expect("IdRef")));
    let tcref = TCRef::After(Box::new(After::new(when, then)));

    assert_borrowed(&tcref).await;
    let encoded = destream_json::encode(tcref.clone()).expect("encode tcref after");
    let decoded: TCRef = destream_json::try_decode((), encoded)
        .await
        .expect("decode tcref after");

    assert_eq!(decoded, tcref);
}

#[tokio::test(flavor = "multi_thread")]
async fn tcref_for_each_roundtrip() {
    let items = Scalar::Tuple(vec![Scalar::from(1_u64), Scalar::from(2_u64)]);
    let op = Scalar::Op(OpDef::Post(vec![(
        "result".parse().expect("Id"),
        Scalar::from(TCRef::Id("$item".parse().expect("IdRef"))),
    )]));

    let item_name = "item".parse().expect("Id");
    let tcref = TCRef::ForEach(Box::new(ForEach::new(items, op, item_name)));

    assert_borrowed(&tcref).await;
    let encoded = destream_json::encode(tcref.clone()).expect("encode tcref for_each");
    let decoded: TCRef = destream_json::try_decode((), encoded)
        .await
        .expect("decode tcref for_each");

    assert_eq!(decoded, tcref);
}

#[test]
fn map_require() {
    let mut map: Map<u64> = Map::new();
    map.insert("answer".parse().expect("Id"), 42);

    assert_eq!(map.require("answer").expect("require"), 42);
    assert!(map.is_empty());

    let err = map.require("answer").unwrap_err();
    assert!(err.message().contains("missing answer parameter"));
}

#[test]
fn symbolic_subject_suffixes_are_not_uri_escapes() {
    for name in ["λ", "literal%name", "%2f"] {
        let subject = crate::Subject::Ref(
            "$receiver".parse().unwrap(),
            pathlink::PathBuf::from(name.parse::<crate::Id>().unwrap()),
        );

        let encoded = subject.to_string();
        let decoded = encoded.parse::<crate::Subject>().unwrap();
        assert_eq!(decoded, subject);
        assert!(encoded.ends_with(name));
    }
}

#[tokio::test]
async fn literal_paths_and_uri_links_keep_distinct_codec_meanings() {
    for name in ["λ", "literal%name", "%2f", "%", "release+build"] {
        let path = PathBuf::from(name.parse::<Id>().unwrap());
        let text = format!("/{name}");
        let encoded = destream_json::encode(path.clone()).unwrap();
        let decoded: String = destream_json::try_decode((), encoded).await.unwrap();
        assert_eq!(decoded, text);
        let encoded = tbon::en::encode(&path).unwrap();
        let decoded: PathBuf = tbon::de::try_decode((), encoded).await.unwrap();
        assert_eq!(decoded, path);
        let link = Link::from(path);
        let encoded = tbon::en::encode(&link).unwrap();
        let decoded: String = tbon::de::try_decode((), encoded).await.unwrap();
        assert_eq!(decoded, link.to_string());
        let map = BTreeMap::from([(name.parse::<Id>().unwrap(), 7u64)]);
        let encoded = destream_json::encode(map).unwrap();
        let decoded: BTreeMap<Id, u64> = destream_json::try_decode((), encoded).await.unwrap();
        assert_eq!(decoded.keys().next().unwrap().as_str(), name);
    }
}

#[tokio::test]
async fn identifier_strings_encode_owned_and_borrowed() {
    use destream::IntoStream;
    use futures::TryStreamExt;

    async fn json<'en>(value: impl IntoStream<'en> + 'en) -> Vec<u8> {
        destream_json::encode(value)
            .unwrap()
            .map_ok(|chunk| chunk.to_vec())
            .try_concat()
            .await
            .unwrap()
    }

    async fn tbon<'en>(value: impl IntoStream<'en> + 'en) -> Vec<u8> {
        tbon::en::encode(value)
            .unwrap()
            .map_ok(|chunk| chunk.to_vec())
            .try_concat()
            .await
            .unwrap()
    }

    let id: Id = "λ".parse().unwrap();
    let id_ref = IdRef::new(id.clone());
    assert_eq!(json(&id).await, "\"λ\"".as_bytes());
    assert_eq!(json(id.clone()).await, json(&id).await);
    assert_eq!(tbon(&id).await, "\"λ\"".as_bytes());
    assert_eq!(tbon(id).await, "\"λ\"".as_bytes());
    assert_eq!(json(&id_ref).await, "\"$λ\"".as_bytes());
    assert_eq!(json(id_ref.clone()).await, json(&id_ref).await);
    assert_eq!(tbon(&id_ref).await, "\"$λ\"".as_bytes());
    assert_eq!(tbon(id_ref).await, "\"$λ\"".as_bytes());
}
