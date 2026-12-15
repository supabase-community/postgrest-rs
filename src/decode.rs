//! Reads PostgREST responses, for [`Builder::execute`] and for [`Decoder`].
//!
//! [`Builder::execute`]: crate::Builder::execute

use http::StatusCode;
use reqwest::header::HeaderMap;
use serde::de::{DeserializeOwned, Deserializer, Visitor};
use serde_json::Value;

use crate::{ApiError, Error};

/// Reads the response to a request from
/// [`Builder::into_http`](crate::Builder::into_http), as
/// [`Builder::execute`](crate::Builder::execute) reads its own response.
///
/// It keeps what the request asked for, such as
/// [`Builder::maybe_single`](crate::Builder::maybe_single), so use the
/// decoder that came with the request.
#[derive(Clone, Debug)]
pub struct Decoder {
    shape: Shape,
    /// Set by `head()` on a function call: read the body of a success as
    /// empty, also when the call was sent as a `POST`.
    without_rows: bool,
    /// Set by `dry_run()`: a success without a confirmed rollback is an
    /// error.
    dry_run: bool,
}

/// What the body of a successful response holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    /// JSON: the rows, or the result of a function.
    Json,
    /// A `maybe_single` read or function call: at most one row, counted
    /// on the client.
    MaybeSingleRead,
    /// A `maybe_single` write: one object, or PostgREST's error for no row.
    MaybeSingleWrite,
}

impl Decoder {
    pub(crate) fn new(maybe_single: bool, counted_on_client: bool) -> Self {
        let shape = match (maybe_single, counted_on_client) {
            (false, _) => Shape::Json,
            (true, true) => Shape::MaybeSingleRead,
            (true, false) => Shape::MaybeSingleWrite,
        };
        Decoder {
            shape,
            without_rows: false,
            dry_run: false,
        }
    }

    /// Reads a success whose rollback PostgREST did not confirm as
    /// [`Error::DryRunUnconfirmed`].
    pub(crate) fn dry_run(mut self) -> Self {
        self.dry_run = true;
        self
    }

    /// Reads the body of a success as empty, as for a `HEAD` request.
    pub(crate) fn without_rows(mut self) -> Self {
        self.without_rows = true;
        self
    }

    /// Deserializes the JSON body of `response` into `T`, as
    /// [`Builder::execute`](crate::Builder::execute) does: a non-success
    /// status code is [`Error::Api`], and an empty body has no rows: a
    /// `Vec<T>` is empty, an `Option<T>` is `None`, and any other type reads
    /// it as JSON `null`. An error body is read as UTF-8.
    pub fn decode<T, B>(&self, response: &http::Response<B>) -> crate::Result<T>
    where
        T: DeserializeOwned,
        B: AsRef<[u8]>,
    {
        Ok(self.decode_with_count(response)?.0)
    }

    /// Like [`Decoder::decode`], and also returns the total number of rows,
    /// as [`Builder::execute_with_count`](crate::Builder::execute_with_count)
    /// does.
    pub fn decode_with_count<T, B>(
        &self,
        response: &http::Response<B>,
    ) -> crate::Result<(T, Option<u64>)>
    where
        T: DeserializeOwned,
        B: AsRef<[u8]>,
    {
        self.read(
            response.status(),
            response.headers(),
            response.body().as_ref(),
        )
    }

    pub(crate) fn read<T: DeserializeOwned>(
        &self,
        status: StatusCode,
        headers: &HeaderMap,
        body: &[u8],
    ) -> crate::Result<(T, Option<u64>)> {
        let content_range = content_range(headers);
        if !status.is_success() {
            let error = api_error(status, body);
            if self.shape == Shape::MaybeSingleWrite && is_no_row(&error) {
                return Ok((null()?, None));
            }
            return Err(Error::Api(Box::new(error)));
        }
        if self.dry_run {
            check_rollback(headers)?;
        }
        let body = if self.without_rows { &[][..] } else { body };
        let rows = match self.shape {
            Shape::MaybeSingleRead => at_most_one(body, content_range.and_then(range_rows))?,
            Shape::Json | Shape::MaybeSingleWrite => rows_from_json(body)?,
        };
        Ok((rows, content_range.and_then(total)))
    }
}

/// The PostgREST error of a response with a non-success `status`.
pub(crate) fn api_error(status: StatusCode, body: &[u8]) -> ApiError {
    ApiError::new(status, String::from_utf8_lossy(body).into_owned())
}

/// The first value of header `name`, if it is visible ASCII.
pub(crate) fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

/// The `Content-Range` header, such as `0-24/3573`.
pub(crate) fn content_range(headers: &HeaderMap) -> Option<&str> {
    header(headers, "content-range")
}

/// [`Error::DryRunUnconfirmed`] unless the `Preference-Applied` header,
/// such as `return=representation, tx=rollback`, confirms the rollback of a
/// dry run. Every line counts, in case a proxy splits the header.
pub(crate) fn check_rollback(headers: &HeaderMap) -> crate::Result<()> {
    let rolled_back = headers
        .get_all("preference-applied")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|preference| preference.trim() == "tx=rollback");
    if rolled_back {
        Ok(())
    } else {
        Err(Error::DryRunUnconfirmed)
    }
}

/// The total number of rows in a `Content-Range` (`0-24/3573` or `*/3573`).
pub(crate) fn total(content_range: &str) -> Option<u64> {
    let (_, total) = content_range.split_once('/')?;
    total.parse().ok()
}

/// Deserializes a JSON body. An empty body deserializes as JSON `null`.
pub(crate) fn from_json<T: DeserializeOwned>(body: &[u8]) -> crate::Result<T> {
    let json: &[u8] = if body.is_empty() { b"null" } else { body };
    serde_json::from_slice(json).map_err(Error::Deserialize)
}

/// Deserializes the JSON body of a success. An empty body, such as the body
/// of a `HEAD` request or of a write without `select`, has no rows: see
/// [`NoRows`].
fn rows_from_json<T: DeserializeOwned>(body: &[u8]) -> crate::Result<T> {
    if body.is_empty() {
        T::deserialize(NoRows).map_err(Error::Deserialize)
    } else {
        from_json(body)
    }
}

/// An empty body: an empty list for a list, and JSON `null` for any other
/// type, so `Vec<T>` is empty, `Option<T>` is `None`, and a struct is the
/// error it is for `null`.
struct NoRows;

/// JSON `null`, to read as anything but a list.
fn json_null() -> serde_json::Deserializer<serde_json::de::SliceRead<'static>> {
    serde_json::Deserializer::from_slice(b"null")
}

macro_rules! like_null {
    ($($method:ident($($arg:ident: $ty:ty),*)),* $(,)?) => {$(
        fn $method<V: Visitor<'de>>(self, $($arg: $ty,)* visitor: V) -> Result<V::Value, Self::Error> {
            json_null().$method($($arg,)* visitor)
        }
    )*};
}

impl<'de> Deserializer<'de> for NoRows {
    type Error = serde_json::Error;

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        Value::Array(Vec::new()).deserialize_seq(visitor)
    }

    /// A wrapper, such as `struct Rows(Vec<Row>)`, reads what it wraps.
    /// serde_json's own types, such as `RawValue`, read JSON `null`: their
    /// names start with `$serde_json::`.
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        if name.starts_with("$serde_json::") {
            json_null().deserialize_newtype_struct(name, visitor)
        } else {
            visitor.visit_newtype_struct(self)
        }
    }

    like_null!(
        deserialize_any(),
        deserialize_bool(),
        deserialize_i8(),
        deserialize_i16(),
        deserialize_i32(),
        deserialize_i64(),
        deserialize_i128(),
        deserialize_u8(),
        deserialize_u16(),
        deserialize_u32(),
        deserialize_u64(),
        deserialize_u128(),
        deserialize_f32(),
        deserialize_f64(),
        deserialize_char(),
        deserialize_str(),
        deserialize_string(),
        deserialize_bytes(),
        deserialize_byte_buf(),
        deserialize_option(),
        deserialize_unit(),
        deserialize_unit_struct(name: &'static str),
        deserialize_tuple(len: usize),
        deserialize_tuple_struct(name: &'static str, len: usize),
        deserialize_map(),
        deserialize_struct(name: &'static str, fields: &'static [&'static str]),
        deserialize_enum(name: &'static str, variants: &'static [&'static str]),
        deserialize_identifier(),
        deserialize_ignored_any(),
    );
}

/// Whether `error` is PostgREST's answer to a single-object request that
/// matched no row. Its details read "The result contains 0 rows" (v10:
/// "Results contain 0 rows, ...").
fn is_no_row(error: &ApiError) -> bool {
    error.status == StatusCode::NOT_ACCEPTABLE
        && error.code.as_deref() == Some(crate::codes::NOT_ONE_ROW)
        && error
            .details
            .as_deref()
            .is_some_and(|details| details.contains(" 0 rows"))
}

/// JSON `null` as `T`.
fn null<T: DeserializeOwned>() -> crate::Result<T> {
    from_json(b"")
}

/// The number of rows in a `Content-Range`: `3-5/*` is 3 rows and `*/0` is
/// none.
fn range_rows(content_range: &str) -> Option<u64> {
    let (rows, _) = content_range.split_once('/')?;
    if rows == "*" {
        return Some(0);
    }
    let (first, last) = rows.split_once('-')?;
    let (first, last): (u64, u64) = (first.parse().ok()?, last.parse().ok()?);
    last.checked_sub(first)?.checked_add(1)
}

/// The one row of a [`Builder::maybe_single`](crate::Builder::maybe_single)
/// read, or `null` for none, as the maybe_single_row spec reads it. The row
/// count comes from `rows` (`Content-Range`), or else from the body: the
/// elements of an array, or one row. One row is the single element of an
/// array of one, or else the body itself (a function that returns `int[]`).
/// More than one row is the error PostgREST gives for a single object.
fn at_most_one<T: DeserializeOwned>(body: &[u8], rows: Option<u64>) -> crate::Result<T> {
    match rows {
        Some(0) => return null(),
        Some(2..) => return Err(more_than_one_row()),
        _ => {}
    }
    let value: Value = from_json(body)?;
    let rows = rows.unwrap_or(match &value {
        Value::Null => 0,
        Value::Array(items) => items.len() as u64,
        _ => 1,
    });
    let row = match (rows, value) {
        (0, _) => Value::Null,
        (1, Value::Array(mut items)) if items.len() == 1 => items.remove(0),
        (1, value) => value,
        _ => return Err(more_than_one_row()),
    };
    serde_json::from_value(row).map_err(Error::Deserialize)
}

/// The error PostgREST gives when more than one row matches a request for
/// one object.
fn more_than_one_row() -> Error {
    let body = serde_json::json!({
        "code": "PGRST116",
        "message": "Cannot coerce the result to a single JSON object",
        "details": "The result contains more than one row",
    });
    Error::Api(Box::new(ApiError::new(
        StatusCode::NOT_ACCEPTABLE,
        body.to_string(),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn response(status: u16, headers: &[(&str, &str)], body: &str) -> http::Response<String> {
        let mut response = http::Response::builder().status(status);
        for (name, value) in headers {
            response = response.header(*name, *value);
        }
        response.body(body.to_owned()).unwrap()
    }

    const TABLE: Decoder = Decoder {
        shape: Shape::Json,
        without_rows: false,
        dry_run: false,
    };

    /// PostgREST lists `tx=rollback` in `Preference-Applied` only when it
    /// rolled back; with `db-tx-end = commit`, it commits.
    #[test]
    fn a_dry_run_without_a_rollback_is_an_error() {
        let dry_run = TABLE.dry_run();
        let rolled_back = response(
            201,
            &[("preference-applied", "return=representation, tx=rollback")],
            "[]",
        );
        let committed = response(
            201,
            &[("preference-applied", "return=representation")],
            "[]",
        );

        assert!(dry_run.decode::<Value, _>(&rolled_back).is_ok());
        let error = dry_run.decode::<Value, _>(&committed).unwrap_err();
        assert!(matches!(error, Error::DryRunUnconfirmed), "{error:?}");
        assert!(matches!(
            dry_run.decode::<Value, _>(&response(201, &[], "[]")),
            Err(Error::DryRunUnconfirmed)
        ));
        // A proxy may split the header into lines.
        let split = response(
            201,
            &[
                ("preference-applied", "return=representation"),
                ("preference-applied", "tx=rollback"),
            ],
            "[]",
        );
        assert!(dry_run.decode::<Value, _>(&split).is_ok());
        // Without `dry_run`, the header does not matter.
        assert!(TABLE.decode::<Value, _>(&committed).is_ok());
        // An error response is the API error, as without `dry_run`.
        let failed = dry_run.decode::<Value, _>(&response(400, &[], "{}"));
        assert!(matches!(failed, Err(Error::Api(_))));
    }

    #[test]
    fn decodes_json_rows() {
        let rows: Vec<Value> = TABLE.decode(&response(200, &[], r#"[{"id": 1}]"#)).unwrap();
        assert_eq!(rows, [json!({"id": 1})]);
    }

    #[test]
    fn empty_body_is_null() {
        let rows: Option<Vec<Value>> = TABLE.decode(&response(204, &[], "")).unwrap();
        assert_eq!(rows, None);
        let value: Value = TABLE.decode(&response(204, &[], "")).unwrap();
        assert_eq!(value, Value::Null);
        let () = TABLE.decode(&response(204, &[], "")).unwrap();
    }

    /// An empty body has no rows, so a list of rows reads it as empty.
    #[test]
    fn empty_body_is_an_empty_list() {
        let rows: Vec<Value> = TABLE.decode(&response(204, &[], "")).unwrap();
        assert!(rows.is_empty());
        let rows: Box<[u8]> = TABLE.decode(&response(204, &[], "")).unwrap();
        assert!(rows.is_empty());

        #[derive(serde::Deserialize)]
        struct Rows(Vec<Value>);
        let Rows(rows) = TABLE.decode(&response(204, &[], "")).unwrap();
        assert!(rows.is_empty());
    }

    /// serde_json's own types still read the empty body as `null`.
    #[test]
    fn empty_body_is_a_null_raw_value() {
        let raw: Box<serde_json::value::RawValue> = TABLE.decode(&response(204, &[], "")).unwrap();
        assert_eq!(raw.get(), "null");
    }

    /// A type that takes JSON `null` still reads the empty body as `null`.
    #[test]
    fn empty_body_is_null_for_a_newtype_of_null() {
        #[derive(serde::Deserialize)]
        struct Meta(Value);
        let Meta(value) = TABLE.decode(&response(204, &[], "")).unwrap();
        assert_eq!(value, Value::Null);
    }

    /// A struct that has defaults for every field does not read an empty
    /// body as a row.
    #[test]
    fn empty_body_is_not_a_row_with_defaults() {
        #[derive(Debug, Default, serde::Deserialize)]
        #[serde(default)]
        #[allow(dead_code)]
        struct Row {
            id: i64,
        }
        assert!(TABLE.decode::<Row, _>(&response(204, &[], "")).is_err());
    }

    /// A type that is not a list or an `Option` still fails, as for `null`.
    #[test]
    fn empty_body_is_not_a_struct_or_a_number() {
        #[derive(Debug, serde::Deserialize)]
        #[allow(dead_code)]
        struct Row {
            id: i64,
        }
        assert!(TABLE.decode::<Row, _>(&response(204, &[], "")).is_err());
        assert!(TABLE.decode::<i64, _>(&response(204, &[], "")).is_err());
    }

    #[test]
    fn decodes_the_count() {
        let decode = |range| {
            let response = response(206, &[("content-range", range)], "[]");
            TABLE
                .decode_with_count::<Vec<Value>, _>(&response)
                .unwrap()
                .1
        };
        assert_eq!(decode("0-24/3573"), Some(3573));
        assert_eq!(decode("*/0"), Some(0));
        assert_eq!(decode("0-24/*"), None);
        let no_header = TABLE.decode_with_count::<Vec<Value>, _>(&response(200, &[], "[]"));
        assert_eq!(no_header.unwrap().1, None);
    }

    #[test]
    fn error_status_is_an_api_error() {
        let body = r#"{"code": "42P01", "message": "relation does not exist"}"#;
        let error = TABLE
            .decode::<Value, _>(&response(404, &[], body))
            .unwrap_err();
        let error = error.api().unwrap();
        assert_eq!(error.status, 404);
        assert_eq!(error.code.as_deref(), Some("42P01"));
        assert_eq!(error.body, body);
    }

    #[test]
    fn body_that_is_not_json_is_a_deserialize_error() {
        let error = TABLE
            .decode::<Value, _>(&response(200, &[], "id\n1"))
            .unwrap_err();
        assert!(matches!(error, Error::Deserialize(_)), "{error:?}");
    }

    #[test]
    fn maybe_single_read_takes_at_most_one_row() {
        let decoder = Decoder::new(true, true);
        let decode = |body| decoder.decode::<Option<Value>, _>(&response(200, &[], body));
        assert_eq!(decode("").unwrap(), None);
        assert_eq!(decode("[]").unwrap(), None);
        assert_eq!(decode(r#"[{"id": 1}]"#).unwrap(), Some(json!({"id": 1})));
        let error = decode(r#"[{"id": 1}, {"id": 2}]"#).unwrap_err();
        let error = error.api().unwrap();
        assert_eq!(error.status, 406);
        assert_eq!(error.code.as_deref(), Some("PGRST116"));
    }

    /// No row is JSON `null`, whether `Content-Range` or the body counts
    /// the rows, so a `Vec<T>` fails both ways.
    #[test]
    fn maybe_single_no_row_is_null() {
        let decoder = Decoder::new(true, true);
        let counted = response(200, &[("content-range", "*/0")], "[]");
        assert!(decoder.decode::<Vec<i32>, _>(&counted).is_err());
        let uncounted = response(200, &[], "[]");
        assert!(decoder.decode::<Vec<i32>, _>(&uncounted).is_err());
    }

    #[test]
    fn maybe_single_read_counts_the_rows_from_content_range() {
        let decoder = Decoder::new(true, true);
        let decode = |range, body| {
            let headers: &[(&str, &str)] = match range {
                Some(range) => &[("content-range", range)],
                None => &[],
            };
            decoder.decode::<Option<Value>, _>(&response(200, headers, body))
        };
        // One row whose value is an array: a function that returns `int[]`.
        assert_eq!(decode(Some("0-0/*"), "[1,2]").unwrap(), Some(json!([1, 2])));
        assert_eq!(
            decode(Some("0-0/*"), "[[1,2]]").unwrap(),
            Some(json!([1, 2]))
        );
        assert_eq!(
            decode(Some("0-0/*"), r#""ONLINE""#).unwrap(),
            Some(json!("ONLINE"))
        );
        assert_eq!(decode(Some("*/0"), "[]").unwrap(), None);
        // A `HEAD` response has no body.
        assert_eq!(decode(Some("0-0/*"), "").unwrap(), None);
        let error = decode(Some("0-1/*"), "").unwrap_err();
        assert_eq!(error.api().unwrap().code.as_deref(), Some("PGRST116"));
        // Without the header, the body counts.
        assert_eq!(decode(None, "5").unwrap(), Some(json!(5)));
        assert!(decode(None, "[1,2]").is_err());
    }

    #[test]
    fn maybe_single_write_reads_no_row_as_null() {
        let decoder = Decoder::new(true, false);
        let no_row = json!({"code": "PGRST116", "details": "The result contains 0 rows"});
        let (row, count) = decoder
            .decode_with_count::<Option<Value>, _>(&response(406, &[], &no_row.to_string()))
            .unwrap();
        assert_eq!((row, count), (None, None));

        let two_rows = json!({"code": "PGRST116", "details": "The result contains 2 rows"});
        let error = decoder
            .decode::<Option<Value>, _>(&response(406, &[], &two_rows.to_string()))
            .unwrap_err();
        assert_eq!(error.api().unwrap().status, 406);
    }

    #[test]
    fn is_no_row_reads_the_row_count_in_details() {
        let error = |status: StatusCode, details: &str| {
            ApiError::new(
                status,
                json!({"code": "PGRST116", "details": details}).to_string(),
            )
        };
        assert!(is_no_row(&error(
            StatusCode::NOT_ACCEPTABLE,
            "The result contains 0 rows"
        )));
        assert!(is_no_row(&error(
            StatusCode::NOT_ACCEPTABLE,
            "Results contain 0 rows, application/vnd.pgrst.object+json requires 1 row"
        )));
        assert!(!is_no_row(&error(
            StatusCode::NOT_ACCEPTABLE,
            "The result contains 10 rows"
        )));
        assert!(!is_no_row(&error(
            StatusCode::NOT_ACCEPTABLE,
            "The result contains 2 rows"
        )));
        assert!(!is_no_row(&error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The result contains 0 rows"
        )));
    }
}
