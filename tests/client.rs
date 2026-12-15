// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

use postgrest::{OrderOptions, Postgrest, http::StatusCode};

use serde_json::{Value, json};
use std::error::Error;

mod common;

use common::{REST_URL, postgrest_major};

#[tokio::test]
async fn basic_data() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("users")
        .select("username")
        .eq("status", "OFFLINE")
        .execute_raw()
        .await?;
    let body = resp.text().await?;
    let body = serde_json::from_str::<Value>(&body)?;

    assert_eq!(body[0]["username"], "kiwicopple");

    Ok(())
}

#[tokio::test]
async fn special_characters_eq() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("users")
        .select("username")
        .eq("username", "ihave.special,c:haracter(s)")
        .execute_raw()
        .await?;
    let body = resp.text().await?;
    let body = serde_json::from_str::<Value>(&body)?;

    assert_eq!(body[0]["username"], "ihave.special,c:haracter(s)");

    Ok(())
}

#[tokio::test]
async fn special_characters_neq() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("users")
        .select("username")
        .neq("username", "ihave.special,c:haracter(s)")
        .and("catchphrase.eq.fat bat")
        .execute_raw()
        .await?;
    let body = resp.text().await?;
    let body = serde_json::from_str::<Value>(&body)?;

    assert_eq!(body, json!([]));

    Ok(())
}

#[tokio::test]
async fn relational_join() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("channels")
        .select("slug, messages(message)")
        .eq("slug", "public")
        .execute_raw()
        .await?;
    let body = resp.text().await?;
    let body = serde_json::from_str::<Value>(&body)?;

    assert_eq!(body[0]["messages"][0]["message"], "Hello World 👋");
    assert_eq!(body[0]["slug"], "public");

    Ok(())
}

#[tokio::test]
async fn insert() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("messages")
        .insert_raw(r#"[{"message": "Test message 0", "channel_id": 1, "username": "kiwicopple"}]"#)
        .execute_raw()
        .await?;
    let status = resp.status();

    assert_eq!(status, 201);

    Ok(())
}

/// Writes the `users` row `username`, `OFFLINE` and with no `data`.
///
/// The write tests run in parallel, so each one writes only rows of its own:
/// two tests that lock the same rows in another order deadlock (`40P01`).
async fn with_user(username: &str) -> postgrest::Result<()> {
    Postgrest::new(REST_URL)
        .from("users")
        .upsert(&json!({"username": username, "status": "OFFLINE", "data": null}))
        .execute::<()>()
        .await
}

#[tokio::test]
async fn upsert() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("users")
        .upsert_raw(
            r#"[{"username": "client-upsert-1", "status": "OFFLINE"},
                {"username": "client-upsert-2", "status": "OFFLINE"}]"#,
        )
        .select("*")
        .execute_raw()
        .await?;
    let body = resp.text().await?;
    let body = serde_json::from_str::<Value>(&body)?;

    assert_eq!(body[0]["username"], "client-upsert-1");
    assert_eq!(body[1]["username"], "client-upsert-2");

    Ok(())
}

#[tokio::test]
async fn upsert_existing() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let username = "client-upsert-existing";
    with_user(username).await?;
    let resp = client
        .from("users")
        .upsert(&json!({"username": username, "data": {"upserted": true}}))
        .on_conflict("username")
        .select("*")
        .execute_raw()
        .await?;
    let body = resp.text().await?;
    let body = serde_json::from_str::<Value>(&body)?;

    assert_eq!(body[0]["username"], username);
    assert_eq!(body[0]["data"], json!({"upserted": true}));
    // The upsert updated the existing row, and kept its other columns.
    assert_eq!(body[0]["status"], "OFFLINE");

    Ok(())
}

#[tokio::test]
async fn upsert_nonexisting() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let username = "client-upsert-new";
    client
        .from("users")
        .delete()
        .eq("username", username)
        .execute::<()>()
        .await?;
    let resp = client
        .from("users")
        .upsert(&json!({"username": username, "status": "OFFLINE"}))
        .select("*")
        .execute_raw()
        .await?;
    let body = resp.text().await?;
    let body = serde_json::from_str::<Value>(&body)?;

    assert_eq!(body[0]["username"], username);
    assert_eq!(body[0]["status"], "OFFLINE");

    Ok(())
}

#[tokio::test]
async fn update() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let username = "client-update";
    with_user(username).await?;
    let resp = client
        .from("users")
        .update_raw(r#"{"data": {"updated": true}}"#)
        .eq("username", username)
        .select("*")
        .execute_raw()
        .await?;
    let status = resp.status();
    let body = resp.text().await?;
    let body = serde_json::from_str::<Value>(&body)?;

    assert_eq!(status, 200);
    let rows = body.as_array().expect("an array of rows");
    assert_eq!(rows.len(), 1, "{body}");
    assert_eq!(rows[0]["username"], username);
    assert_eq!(rows[0]["data"], json!({"updated": true}));

    Ok(())
}

#[tokio::test]
async fn delete() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("messages")
        .delete()
        .neq("username", "supabot")
        .execute_raw()
        .await?;
    let status = resp.status();

    assert_eq!(status, 204);

    Ok(())
}

#[tokio::test]
async fn rpc() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .rpc_raw("get_status", r#"{"name_param": "leroyjenkins"}"#)
        .execute_raw()
        .await?;
    let body = resp.text().await?;
    let body = serde_json::from_str::<Value>(&body)?;

    assert!(body.is_null());

    Ok(())
}

#[tokio::test]
async fn csv_response() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("users")
        .select("username")
        .eq("username", "kiwicopple")
        .csv()
        .execute_raw()
        .await?;
    assert!(resp.is_success());
    assert!(resp.header("content-type").unwrap().starts_with("text/csv"));
    let body = resp.text().await?;
    assert_eq!(body.trim(), "username\nkiwicopple");

    Ok(())
}

/// In CSV, an embed is one cell of JSON. A spread embed (`...`, PostgREST
/// 11 and later) gives its columns their own CSV columns. A to-many spread
/// (checked on PostgREST 14) gives a cell with a JSON array.
#[tokio::test]
async fn csv_puts_an_embed_in_one_cell_and_a_spread_in_columns() -> Result<(), Box<dyn Error>> {
    let csv = |table: &'static str, select: &'static str, column, value| async move {
        Postgrest::new(REST_URL)
            .from(table)
            .select(select)
            .eq(column, value)
            .csv()
            .execute_raw()
            .await?
            .text()
            .await
    };

    let hello = |select| csv("messages", select, "message", "Hello World 👋");
    let embed = hello("message,users(status)").await?;
    let mut lines = embed.lines();
    assert_eq!(lines.next(), Some("message,users"));
    let row = lines.next().unwrap_or_default();
    assert!(row.contains("status") && row.contains("ONLINE"), "{embed}");

    let major = postgrest_major().await;
    if major >= 11 {
        let spread = hello("message,...users(status)").await?;
        let mut lines = spread.lines();
        assert_eq!(lines.next(), Some("message,status"));
        let row = lines.next().unwrap_or_default();
        assert!(row.ends_with(",ONLINE"), "{spread}");
    }
    if major >= 14 {
        let to_many = csv(
            "users",
            "username,...messages(message)",
            "username",
            "supabot",
        )
        .await?;
        let mut lines = to_many.lines();
        assert_eq!(lines.next(), Some("username,message"));
        let row = lines.next().unwrap_or_default();
        assert!(row.starts_with(r#"supabot,"[""Hello World"#), "{to_many}");
    }
    Ok(())
}

#[tokio::test]
async fn explain_plan() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("users")
        .select("username")
        .explain()
        .execute_raw()
        .await?;
    assert!(resp.is_success(), "status {}", resp.status());
    let body = serde_json::from_str::<Value>(&resp.text().await?)?;
    assert!(body[0]["Plan"].is_object());

    Ok(())
}

#[tokio::test]
async fn chained_order() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("messages")
        .select("id")
        .eq("username", "supabot")
        .order("username", OrderOptions::default())
        .order("id", OrderOptions::default().descending())
        .execute_raw()
        .await?;
    assert!(resp.is_success(), "status {}", resp.status());
    let body = serde_json::from_str::<Value>(&resp.text().await?)?;

    assert_eq!(body[0]["id"], 2);
    assert_eq!(body[1]["id"], 1);

    Ok(())
}

#[tokio::test]
async fn insert_with_count_keeps_representation() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("messages")
        .insert_raw(r#"[{"message": "counted", "channel_id": 1, "username": "kiwicopple"}]"#)
        .exact_count()
        .select("*")
        .execute_raw()
        .await?;
    assert_eq!(resp.status(), 201);
    assert_eq!(resp.count(), Some(1));
    let body = serde_json::from_str::<Value>(&resp.text().await?)?;

    assert_eq!(body[0]["message"], "counted");

    Ok(())
}

#[tokio::test]
async fn select_with_count_returns_all_rows() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("channels")
        .select("slug")
        .order("id", OrderOptions::default())
        .exact_count()
        .execute_raw()
        .await?;
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.count(), Some(2));
    let body = serde_json::from_str::<Value>(&resp.text().await?)?;

    assert_eq!(body.as_array().map(Vec::len), Some(2));

    Ok(())
}

#[tokio::test]
async fn select_with_limit_and_count() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("channels")
        .select("slug")
        .order("id", OrderOptions::default())
        .limit(1)
        .exact_count()
        .execute_raw()
        .await?;
    assert!(resp.is_success(), "status {}", resp.status());
    assert_eq!(resp.count(), Some(2));
    let body = serde_json::from_str::<Value>(&resp.text().await?)?;

    assert_eq!(body.as_array().map(Vec::len), Some(1));

    Ok(())
}

#[tokio::test]
async fn update_and_delete_with_count() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let update = client
        .from("messages")
        .update_raw(r#"{"message": "still none"}"#)
        .eq("message", "no such message")
        .exact_count()
        .execute_raw()
        .await?;
    assert_eq!(update.status(), 204, "update");
    assert_eq!(update.count(), Some(0));

    let delete = client
        .from("messages")
        .delete()
        .eq("message", "no such message")
        .exact_count()
        .execute_raw()
        .await?;
    assert_eq!(delete.status(), 204, "delete");
    assert_eq!(delete.count(), Some(0));

    Ok(())
}

#[tokio::test]
async fn limit_zero_returns_no_rows() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("channels")
        .select("slug")
        .limit(0)
        .execute_raw()
        .await?;
    assert_eq!(resp.status(), 200);
    let body = serde_json::from_str::<Value>(&resp.text().await?)?;

    assert_eq!(body, json!([]));

    Ok(())
}

#[tokio::test]
async fn range_returns_rows_in_range() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("channels")
        .select("slug")
        .order("id", OrderOptions::default())
        .range(1, 1)
        .execute_raw()
        .await?;
    assert_eq!(resp.status(), 200);
    let body = serde_json::from_str::<Value>(&resp.text().await?)?;

    assert_eq!(body.as_array().map(Vec::len), Some(1));
    assert_eq!(body[0]["slug"], "random");

    Ok(())
}

#[tokio::test]
async fn invalid_auth_token_is_an_execute_error() {
    let result = Postgrest::new(REST_URL)
        .from("users")
        .auth("bad\ntoken")
        .select("*")
        .execute_raw()
        .await;

    assert!(
        matches!(&result, Err(postgrest::Error::Request(e)) if e.is_builder()),
        "{result:?}"
    );
}

#[tokio::test]
async fn in_filter_with_reserved_characters() -> Result<(), Box<dyn Error>> {
    const QUOTED_USER: &str = r#"say "hi" \there"#;
    let client = Postgrest::new(REST_URL);
    let row = serde_json::json!([{ "username": QUOTED_USER, "status": "OFFLINE" }]);
    let upsert = client
        .from("users")
        .upsert_raw(row.to_string())
        .execute_raw()
        .await?;
    assert!(upsert.is_success(), "upsert {}", upsert.status());

    let resp = client
        .from("users")
        .select("username")
        .in_(
            "username",
            ["ihave.special,c:haracter(s)", "supabot", QUOTED_USER],
        )
        .execute_raw()
        .await?;
    assert_eq!(resp.status(), 200);
    let body = serde_json::from_str::<Value>(&resp.text().await?)?;
    let mut usernames: Vec<String> = body
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["username"].as_str().unwrap().to_owned())
        .collect();
    usernames.sort();

    let mut expected = vec!["ihave.special,c:haracter(s)", "supabot", QUOTED_USER];
    expected.sort();
    assert_eq!(usernames, expected);

    Ok(())
}

#[tokio::test]
async fn base_url_with_trailing_slash() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(format!("{REST_URL}/"));
    let resp = client
        .from("users")
        .select("username")
        .eq("username", "supabot")
        .execute_raw()
        .await?;
    assert_eq!(resp.status(), 200);
    let body = serde_json::from_str::<Value>(&resp.text().await?)?;

    assert_eq!(body[0]["username"], "supabot");

    Ok(())
}

#[tokio::test]
async fn referenced_options_apply_to_the_embedded_rows() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let rows: Value = client
        .from("channels")
        .select("id,messages(id)")
        .order("id", OrderOptions::default())
        .referenced_order("messages", "id", OrderOptions::default())
        .referenced_range("messages", 0, 0)
        .execute()
        .await?;

    assert_eq!(
        rows,
        json!([
            {"id": 1, "messages": [{"id": 1}]},
            {"id": 2, "messages": [{"id": 2}]},
        ])
    );

    Ok(())
}

/// The `HEAD` response has no body, which reads as no rows.
#[tokio::test]
async fn head_with_count_reads_the_rows_as_an_empty_list() -> Result<(), Box<dyn Error>> {
    let (rows, total): (Vec<Value>, _) = Postgrest::new(REST_URL)
        .from("channels")
        .select("*")
        .exact_count()
        .head()
        .execute_with_count()
        .await?;

    assert!(rows.is_empty());
    assert_eq!(total, Some(2));
    Ok(())
}

/// Without `select`, a write returns no body, which reads as no rows.
#[tokio::test]
async fn a_write_without_select_reads_as_an_empty_list() -> Result<(), Box<dyn Error>> {
    let rows: Vec<Value> = Postgrest::new(REST_URL)
        .from("channels")
        .delete()
        .eq("id", "-1")
        .execute()
        .await?;

    assert!(rows.is_empty());
    Ok(())
}

#[tokio::test]
async fn head_with_count_returns_only_the_count() -> Result<(), Box<dyn Error>> {
    let ((), total) = Postgrest::new(REST_URL)
        .from("channels")
        .select("*")
        .exact_count()
        .head()
        .execute_with_count()
        .await?;

    assert_eq!(total, Some(2));
    Ok(())
}

#[tokio::test]
async fn execute_with_count_returns_rows_and_total() -> Result<(), Box<dyn Error>> {
    let (rows, total): (Vec<Value>, _) = Postgrest::new(REST_URL)
        .from("channels")
        .select("id")
        .order("id", OrderOptions::default())
        .limit(1)
        .exact_count()
        .execute_with_count()
        .await?;

    assert_eq!(rows, [json!({"id": 1})]);
    assert_eq!(total, Some(2));
    Ok(())
}

#[tokio::test]
async fn filter_and_match_find_the_rows() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let by_filter: Value = client
        .from("users")
        .select("username")
        .filter("username", "in", "(supabot,kiwicopple)")
        .filter("status", "neq", "OFFLINE")
        .execute()
        .await?;
    assert_eq!(by_filter, json!([{"username": "supabot"}]));

    let by_match: Value = client
        .from("users")
        .select("username")
        .match_([("username", "kiwicopple"), ("status", "OFFLINE")])
        .execute()
        .await?;
    assert_eq!(by_match, json!([{"username": "kiwicopple"}]));
    Ok(())
}

#[tokio::test]
async fn rpc_with_get_takes_filters_and_counts() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let status: String = client
        .rpc("get_status", &json!({"name_param": "supabot"}))
        .get()
        .execute()
        .await?;
    assert_eq!(status, "ONLINE");

    let (users, total): (Value, _) = client
        .rpc(
            "users_with_status",
            // An array literal as text: a JSON array would make it a POST.
            &json!({"statuses": "{ONLINE,OFFLINE}"}),
        )
        .get()
        .select("username")
        .in_("username", ["supabot", "kiwicopple"])
        .order("username", OrderOptions::default())
        .exact_count()
        .execute_with_count()
        .await?;
    assert_eq!(
        users,
        json!([{"username": "kiwicopple"}, {"username": "supabot"}])
    );
    assert_eq!(total, Some(2));
    Ok(())
}

#[tokio::test]
async fn not_negates_a_filter() -> Result<(), Box<dyn Error>> {
    let rows: Vec<Value> = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .not("username", "eq", "supabot")
        .execute()
        .await?;

    assert!(!rows.is_empty());
    assert!(
        rows.iter().all(|row| row["username"] != "supabot"),
        "{rows:?}"
    );
    Ok(())
}

/// Over `GET`, PostgREST reads `eq.supabot` as a filter and the argument is
/// lost (404, `PGRST202`), so the call falls back to `POST`.
#[tokio::test]
async fn rpc_get_with_a_filter_like_argument_falls_back_to_post() -> Result<(), Box<dyn Error>> {
    let status: Option<String> = Postgrest::new(REST_URL)
        .rpc("get_status", &json!({"name_param": "eq.supabot"}))
        .get()
        .execute()
        .await?;
    assert_eq!(status, None);
    Ok(())
}

/// A query param cannot carry `null`, so the call falls back to `POST`.
#[tokio::test]
async fn rpc_get_with_a_null_argument_falls_back_to_post() -> Result<(), Box<dyn Error>> {
    let status: Option<String> = Postgrest::new(REST_URL)
        .rpc("get_status", &json!({"name_param": null}))
        .get()
        .execute()
        .await?;
    assert_eq!(status, None);
    Ok(())
}

/// An array argument makes the call a `POST`, but `head()` still returns
/// only the count.
#[tokio::test]
async fn rpc_head_that_falls_back_to_post_returns_only_the_count() -> Result<(), Box<dyn Error>> {
    // Only seed users that no test writes, so a parallel write cannot change
    // the count between the two requests.
    let seed = ["supabot", "awailas", "dragarcia"];
    // One client per request. PostgREST v10 answers a `HEAD` without
    // `Content-Length` and then closes the connection, so a second request
    // on the same pooled connection can fail with `IncompleteMessage`.
    let ((), online) = Postgrest::new(REST_URL)
        .from("users")
        .select("*")
        .eq("status", "ONLINE")
        .in_("username", seed)
        .exact_count()
        .head()
        .execute_with_count()
        .await?;

    let ((), total) = Postgrest::new(REST_URL)
        .rpc("users_with_status", &json!({"statuses": ["ONLINE"]}))
        .in_("username", seed)
        .exact_count()
        .head()
        .execute_with_count()
        .await?;

    assert!(online.is_some());
    assert_eq!(total, online);
    Ok(())
}

#[tokio::test]
async fn a_later_select_replaces_the_earlier_one() -> Result<(), Box<dyn Error>> {
    let rows: Vec<Value> = Postgrest::new(REST_URL)
        .from("users")
        .select("username,status")
        .eq("username", "supabot")
        .select("username")
        .execute()
        .await?;

    assert_eq!(rows, [json!({"username": "supabot"})]);
    Ok(())
}

/// `status` has no unique constraint, so PostgREST rejects an upsert on it.
/// The upsert sets only the key, so the row does not change.
#[tokio::test]
async fn a_later_on_conflict_replaces_the_earlier_one() -> Result<(), Box<dyn Error>> {
    let rows: Vec<Value> = Postgrest::new(REST_URL)
        .from("users")
        .upsert(&json!({"username": "supabot"}))
        .on_conflict("status")
        .on_conflict("username")
        .select("username")
        .execute()
        .await?;

    assert_eq!(rows, [json!({"username": "supabot"})]);
    Ok(())
}

/// Row numbers are `u64`, the type of the counts, on every target.
#[tokio::test]
async fn limit_and_range_take_u64() -> Result<(), Box<dyn Error>> {
    let (first, rows_per_page): (u64, u64) = (1, 2);
    let page: Vec<Value> = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .order("username", OrderOptions::default())
        .range(first, first + rows_per_page - 1)
        .execute()
        .await?;
    assert_eq!(page.len() as u64, rows_per_page);

    let one: Vec<Value> = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .limit(rows_per_page - 1)
        .execute()
        .await?;
    assert_eq!(one.len(), 1);
    Ok(())
}

/// Why the client checks the body: PostgREST takes a body that is not an
/// object or an array as no rows, and answers with a success.
#[tokio::test]
async fn postgrest_writes_no_rows_for_a_scalar_body() -> Result<(), Box<dyn Error>> {
    for body in [r#""[{\"username\": \"json-text\"}]""#, "null", "42", "true"] {
        let rows: Vec<Value> = Postgrest::new(REST_URL)
            .from("users")
            .insert_raw(body)
            .select("username")
            .execute()
            .await?;

        assert_eq!(rows, Vec::<Value>::new(), "{body}");
    }
    Ok(())
}

/// `url()` with an access token callback: the URL alone, fetched without
/// the token, gets the rows of the query.
#[tokio::test]
async fn url_gets_the_rows_of_the_query() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL)
        .access_token(|| async { Ok::<_, std::convert::Infallible>("not called by url()") });
    let url = client
        .from("users")
        .select("username")
        .eq("username", "supabot")
        .url()?;

    let body = reqwest::get(url.to_string()).await?.text().await?;
    let rows: Vec<Value> = serde_json::from_str(&body)?;
    assert_eq!(rows, [json!({"username": "supabot"})]);
    Ok(())
}

/// Past the end, a page is empty. With an exact count, PostgREST knows the
/// end and rejects the range instead (`416`, `PGRST103`), so an app turns
/// that error into an empty page.
#[tokio::test]
async fn a_range_past_the_end() -> Result<(), Box<dyn Error>> {
    let page = || {
        Postgrest::new(REST_URL)
            .from("channels")
            .select("*")
            .range(100, 109)
    };

    let rows: Vec<Value> = page().execute().await?;
    assert!(rows.is_empty());

    let error = page()
        .exact_count()
        .execute::<Vec<Value>>()
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some(postgrest::codes::RANGE_NOT_SATISFIABLE));

    // The documented handling: an empty page. A `HEAD` response has no
    // body, so only the status says why.
    let past_the_end = |error: &postgrest::Error| {
        error.api().map(|e| e.status) == Some(StatusCode::RANGE_NOT_SATISFIABLE)
    };
    let page_or_empty = match page()
        .exact_count()
        .execute_with_count::<Vec<Value>>()
        .await
    {
        Err(error) if past_the_end(&error) => Vec::new(),
        result => result?.0,
    };
    assert!(page_or_empty.is_empty());
    let head = page()
        .exact_count()
        .head()
        .execute::<()>()
        .await
        .unwrap_err();
    assert_eq!(head.code(), None);
    assert!(past_the_end(&head));
    assert!(page_or_empty.is_empty());
    Ok(())
}

/// PostgREST sends a `numeric` as a JSON number. By default serde_json
/// reads it as an `f64`, which drops digits. With its `arbitrary_precision`
/// feature, which rust_decimal's `serde-with-arbitrary-precision` turns
/// on, every digit stays. CI runs the tests once with that feature.
#[tokio::test]
async fn numeric_keeps_its_digits_with_arbitrary_precision() -> Result<(), Box<dyn Error>> {
    let value: Value = Postgrest::new(REST_URL)
        .rpc("precise_number", &json!({}))
        .execute()
        .await?;

    let exact = "12345678901234567890.0123456789";
    let reparsed = serde_json::from_str::<Value>(exact)?.to_string();
    let arbitrary_precision = reparsed.as_str() == exact;
    if arbitrary_precision {
        assert_eq!(value.to_string(), exact);
    } else {
        assert!(value.is_f64(), "{value}");
    }
    Ok(())
}

/// The README's embed example: `!inner` keeps only the rows with a related
/// row that passes the filter on `table.column`. Only `supabot` wrote in
/// channel 2 (`tests/db/01-dummy-data.sql`); other tests write in channel 1.
#[tokio::test]
async fn an_inner_embed_filters_the_parent_rows() -> Result<(), Box<dyn Error>> {
    let users: Vec<Value> = Postgrest::new(REST_URL)
        .from("users")
        .select("username, messages!inner(channel_id)")
        .eq("messages.channel_id", "2")
        .execute()
        .await?;

    let usernames: Vec<&str> = users
        .iter()
        .filter_map(|u| u["username"].as_str())
        .collect();
    assert_eq!(usernames, ["supabot"]);
    assert!(
        users[0]["messages"]
            .as_array()
            .is_some_and(|m| m.iter().all(|m| m["channel_id"] == 2)),
        "{users:?}"
    );
    Ok(())
}
