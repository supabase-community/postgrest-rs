//! End-to-end tests: each one runs the `spend` binary against the stack of
//! `db/docker-compose.yml` (PostgREST on `SPEND_URL`, by default
//! `http://localhost:3100`).
//!
//! Each test signs in as a user of its own, so row level security keeps the
//! tests apart, also when they run again on the same database.

use std::{
    path::Path,
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

/// A user name that no other test or run uses.
fn new_user(test: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{test}-{nanos}")
}

fn run(user: &str, args: &[&str], envs: &[(&str, &str)]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_spend"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("SPEND_USER", user)
        .envs(envs.iter().copied())
        .args(args)
        .output()
        .expect("spend runs")
}

/// Runs `spend` as `user` and returns its output; panics if it fails.
fn spend(user: &str, args: &[&str]) -> String {
    let output = run(user, args, &[]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "spend {args:?} failed:\n{stdout}\n{stderr}"
    );
    stdout
}

/// Runs `spend` as `user`, expects it to fail, and returns its error output.
fn spend_fails(user: &str, args: &[&str]) -> String {
    let output = run(user, args, &[]);
    assert!(!output.status.success(), "spend {args:?} worked");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The id of the expense that `print_expense` printed: `#12   2026-...`.
fn id_of(line: &str) -> String {
    let id = line.trim_start_matches('#').split_whitespace().next();
    id.expect("an expense line").to_owned()
}

#[test]
fn add_show_edit_and_delete_an_expense() {
    let user = new_user("crud");
    let added = spend(
        &user,
        &[
            "add",
            "12.50",
            "--category",
            "food",
            "--merchant",
            "Lidl",
            "--tag",
            "home",
            "--date",
            "2026-12-01",
            "--note",
            "weekly shop",
        ],
    );
    assert!(added.contains("12.50") && added.contains("Lidl"), "{added}");
    assert!(added.contains("[home]"), "{added}");
    let id = id_of(&added);

    assert_eq!(spend(&user, &["show", &id]), added);
    let edited = spend(&user, &["edit", &id, "--amount", "13.00"]);
    assert!(edited.contains("13.00"), "{edited}");
    assert_eq!(spend(&user, &["rm", &id]).trim(), format!("deleted #{id}"));
    assert!(spend_fails(&user, &["show", &id]).contains(&format!("no expense #{id}")));
}

#[test]
fn list_filters_and_pages() {
    let user = new_user("list");
    for (amount, category, tag) in [
        ("5.00", "food", "home"),
        ("40.00", "travel", "work"),
        ("9.99", "software", "work"),
    ] {
        spend(
            &user,
            &[
                "add",
                amount,
                "--category",
                category,
                "--merchant",
                "Lidl",
                "--tag",
                tag,
                "--date",
                "2026-12-03",
            ],
        );
    }

    let work = spend(&user, &["list", "--tag", "work"]);
    assert!(
        work.contains("40.00") && work.contains("9.99") && !work.contains("5.00"),
        "{work}"
    );
    assert!(work.ends_with("-- page 1 of 1, 2 expenses\n"), "{work}");

    let page = spend(&user, &["list", "--per-page", "2", "--page", "2"]);
    assert!(page.ends_with("-- page 2 of 2, 3 expenses\n"), "{page}");

    // Past the last row: an empty page, not PostgREST's 416.
    let past = spend(&user, &["list", "--page", "99"]);
    assert_eq!(past, "-- page 99 of 1, 0 expenses\n");
}

#[test]
fn a_dry_run_import_saves_nothing() {
    let user = new_user("import");
    let file = Path::new("samples").join("bank-dec.csv");
    let file = file.to_str().unwrap();

    let dry = spend(&user, &["import", file, "--dry-run"]);
    assert!(dry.starts_with("would import "), "{dry}");
    assert!(spend(&user, &["count"]).ends_with("sees 0 expenses\n"));

    let rows = dry.split_whitespace().nth(2).unwrap().to_owned();
    let saved = spend(&user, &["import", file]);
    assert!(
        saved.starts_with(&format!("imported {rows} rows")),
        "{saved}"
    );
    assert!(spend(&user, &["count"]).ends_with(&format!("sees {rows} expenses\n")));

    // The same file again updates the same rows (on `owner,external_id`).
    spend(&user, &["import", file]);
    assert!(spend(&user, &["count"]).ends_with(&format!("sees {rows} expenses\n")));
}

/// Whether PostgREST has a merchant of this name. Merchants are public, so
/// the anonymous role can read them.
fn merchant_exists(name: &str) -> bool {
    let url = std::env::var("SPEND_URL").unwrap_or_else(|_| "http://localhost:3100".into());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let found: Vec<serde_json::Value> = runtime
        .block_on(
            postgrest::Postgrest::new(url)
                .from("merchants")
                .select("id")
                .eq("name", name)
                .execute(),
        )
        .unwrap();
    !found.is_empty()
}

#[test]
fn a_dry_run_import_creates_no_merchants() {
    let user = new_user("dry");
    let merchant = new_user("Kiosk");
    let file = std::env::temp_dir().join(format!("{merchant}.csv"));
    std::fs::write(
        &file,
        format!("external_id,date,amount,category,merchant,note,tags\nk-1,2026-12-10,2.50,food,{merchant},,\n"),
    )
    .unwrap();

    let dry = spend(&user, &["import", file.to_str().unwrap(), "--dry-run"]);
    assert!(dry.starts_with("would import 1 rows"), "{dry}");
    assert!(
        !merchant_exists(&merchant),
        "the dry run created {merchant}"
    );

    spend(&user, &["import", file.to_str().unwrap()]);
    assert!(merchant_exists(&merchant));
    std::fs::remove_file(file).unwrap();
}

/// A negative amount breaks a check constraint: the whole import fails.
#[test]
fn an_import_with_a_bad_row_saves_nothing() {
    let user = new_user("bad");
    let error = spend_fails(&user, &["import", "samples/bad.csv"]);
    assert!(error.contains("23514"), "{error}");
    assert!(spend(&user, &["count"]).ends_with("sees 0 expenses\n"));
}

#[test]
fn each_user_sees_only_their_expenses() {
    let alice = new_user("alice");
    let bob = new_user("bob");
    spend(
        &alice,
        &["add", "7.00", "--category", "food", "--merchant", "Lidl"],
    );

    assert_eq!(
        spend(&alice, &["count"]),
        format!("{alice} sees 1 expenses\n")
    );
    assert_eq!(spend(&bob, &["count"]), format!("{bob} sees 0 expenses\n"));
}

/// The first token has expired: PostgREST rejects it, and the client asks
/// the access token callback once more.
#[test]
fn an_expired_token_is_renewed() {
    let user = new_user("renew");
    let output = run(&user, &["count"], &[("SPEND_EXPIRE_FIRST", "1")]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(stdout, format!("{user} sees 0 expenses\n"));
}

/// Five tasks create the same new merchant at once; the unique violation
/// of the losers resolves to the winner's row.
#[test]
fn concurrent_creates_resolve_to_one_merchant() {
    let user = new_user("race");
    let merchant = new_user("Shop");
    let out = spend(&user, &["race", &merchant]);
    let ids: Vec<&str> = out.lines().collect();
    assert_eq!(ids.len(), 5, "{out}");
    assert!(
        ids.iter().all(|id| *id == ids[0] && id.starts_with("Ok(")),
        "{out}"
    );
}

#[test]
fn list_rejects_page_zero() {
    let user = new_user("zero");
    for flag in ["--page", "--per-page"] {
        let error = spend_fails(&user, &["list", flag, "0"]);
        assert!(
            error.contains(&format!("invalid value '0' for '{flag}")),
            "{error}"
        );
    }
}
