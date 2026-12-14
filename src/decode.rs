//! Reads PostgREST responses, for [`Builder::execute`] and for [`Decoder`].
//!
//! [`Builder::execute`]: crate::Builder::execute

use http::StatusCode;
use reqwest::header::HeaderMap;
use serde::de::DeserializeOwned;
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
    /// status code is [`Error::Api`], and an empty body
    /// deserializes as JSON `null`. An error body is read as UTF-8.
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
            Shape::Json | Shape::MaybeSingleWrite => from_json(body)?,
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
