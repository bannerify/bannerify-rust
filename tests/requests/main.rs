//! Every request of `testdata/requests.json`, which comes from the spec of the API.

#[path = "../common/mod.rs"]
mod common;
mod dispatch_gen;

use std::collections::BTreeMap;

use bannerify::Modification;
use serde::Serialize;
use serde::de::{DeserializeOwned, Deserializer, Visitor};
use serde_json::{Map, Value, json as object};
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn argument<T: DeserializeOwned>(arguments: &Value, name: &str) -> T {
    parse(&arguments[name])
}

fn parse<T: DeserializeOwned>(value: &Value) -> T {
    serde_json::from_value(value.clone())
        .unwrap_or_else(|error| panic!("cannot read {value}: {error}"))
}

/// The answer of a method, to compare with the answer of the server.
fn json(value: impl Serialize) -> Value {
    serde_json::to_value(value).expect("an answer becomes JSON")
}

/// The answer of a method that gives a file.
fn text(bytes: Vec<u8>) -> Value {
    String::from_utf8(bytes)
        .expect("the file of a case is text")
        .into()
}

/// Equal as JSON, where 90 and 90.0 are the same number.
fn same(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => left.as_f64() == right.as_f64(),
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len() && left.iter().zip(right).all(|(l, r)| same(l, r))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .all(|(key, l)| right.get(key).is_some_and(|r| same(l, r)))
        }
        _ => left == right,
    }
}

fn cases() -> Value {
    serde_json::from_str(include_str!("../../testdata/requests.json")).expect("the cases are JSON")
}

#[tokio::test]
async fn every_method_sends_the_request_of_the_spec() {
    let data = cases();
    assert_eq!(data["apiKey"], common::API_KEY);

    for case in data["cases"].as_array().expect("a list of cases") {
        let operation_id = case["operationId"].as_str().expect("an operation id");
        let label = format!("{operation_id} ({})", case["name"]);
        let response = &case["response"];
        let file = response["body"] == "file";

        let server = MockServer::start().await;
        let status = response["status"].as_u64().expect("a status") as u16;
        let content_type = response["contentType"].as_str().expect("a content type");
        let body = if file {
            b"file".to_vec()
        } else {
            response["body"].to_string().into_bytes()
        };
        Mock::given(any())
            .respond_with(ResponseTemplate::new(status).set_body_raw(body, content_type))
            .mount(&server)
            .await;

        let client = common::client(&format!("{}/v1", server.uri()));
        let answer =
            dispatch_gen::call(&client, operation_id, &case["arguments"], &case["options"])
                .await
                .unwrap_or_else(|| panic!("{label}: the SDK has no method for it"))
                .unwrap_or_else(|error| panic!("{label}: {error}"));
        assert!(
            same(&answer, &response["body"]),
            "{label}: the answer {answer} is not {}",
            response["body"]
        );

        let requests = server.received_requests().await.expect("recorded requests");
        let [request] = requests.as_slice() else {
            panic!("{label}: {} requests", requests.len());
        };
        let want = &case["request"];
        assert_eq!(request.method.as_str(), want["method"], "{label}");
        assert_eq!(request.url.path(), want["path"], "{label}");

        let query: BTreeMap<String, String> = request.url.query_pairs().into_owned().collect();
        assert_eq!(
            query.len(),
            request.url.query_pairs().count(),
            "{label}: a parameter is sent twice"
        );
        assert_eq!(
            query,
            parse::<BTreeMap<String, String>>(&want["query"]),
            "{label}"
        );

        if want["body"].is_null() {
            assert!(request.body.is_empty(), "{label}: it sends a body");
            continue;
        }
        let sent: Map<String, Value> = serde_json::from_slice(&request.body).expect("a JSON body");
        let expected = want["body"].as_object().expect("a body");
        for (name, value) in expected {
            let got = sent.get(name).unwrap_or(&Value::Null);
            assert!(same(got, value), "{label}: {name} is {got}, not {value}");
        }
        for (name, value) in &sent {
            if !expected.contains_key(name) {
                let allowed = want["defaults"].get(name);
                assert!(
                    allowed.is_some_and(|allowed| same(allowed, value)),
                    "{label}: {name} is sent as {value}, and the caller left it out"
                );
            }
        }
    }
}

/// Reads the names of the fields that a type has, which serde gives to a deserializer.
struct FieldNames<'a>(&'a mut &'static [&'static str]);

impl<'de> Deserializer<'de> for FieldNames<'_> {
    type Error = serde::de::value::Error;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
        Err(serde::de::Error::custom("only the names are read"))
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        *self.0 = fields;
        self.deserialize_any(visitor)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map enum identifier
        ignored_any
    }
}

#[test]
fn a_modification_has_the_fields_of_the_spec_and_no_other() {
    let mut fields: &[&str] = &[];
    let _ = <Modification as serde::Deserialize>::deserialize(FieldNames(&mut fields));
    assert_eq!(object!(fields), cases()["modificationFields"]);
}
