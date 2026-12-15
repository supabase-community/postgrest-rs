//! `spend`: a small multi-user expense tracker on top of PostgREST.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, bail};
use chrono::{Datelike, NaiveDate, Utc};
use clap::{Parser, Subcommand};
use postgrest::{OrderOptions, Postgrest, TextSearchOptions};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Parser)]
struct Cli {
    /// PostgREST URL.
    #[arg(long, env = "SPEND_URL", default_value = "http://localhost:3100")]
    url: String,
    /// Who is signed in (the JWT `sub`).
    #[arg(long, env = "SPEND_USER", default_value = "alice")]
    user: String,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Record an expense.
    Add {
        amount: Decimal,
        #[arg(long)]
        category: Category,
        #[arg(long)]
        merchant: String,
        #[arg(long)]
        note: Option<String>,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long)]
        date: Option<NaiveDate>,
    },
    /// List expenses, newest first.
    List {
        /// Month as YYYY-MM.
        #[arg(long)]
        month: Option<String>,
        #[arg(long)]
        category: Vec<Category>,
        #[arg(long)]
        tag: Option<String>,
        /// Full-text search in notes.
        #[arg(long)]
        search: Option<String>,
        #[arg(long)]
        min: Option<Decimal>,
        #[arg(long)]
        merchant: Option<String>,
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u64).range(1..))]
        page: u64,
        #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u64).range(1..))]
        per_page: u64,
    },
    /// Show one expense.
    Show { id: i64 },
    /// Change an expense.
    Edit {
        id: i64,
        #[arg(long)]
        amount: Option<Decimal>,
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        category: Option<Category>,
    },
    /// Delete an expense.
    Rm { id: i64 },
    /// Totals per category for a month.
    Summary {
        #[arg(long)]
        month: Option<String>,
    },
    /// Budgets.
    Budget {
        #[command(subcommand)]
        cmd: BudgetCmd,
    },
    /// Import a bank CSV export (external_id,date,amount,category,merchant,note,tags).
    Import {
        file: std::path::PathBuf,
        /// Validate the import without saving it.
        #[arg(long)]
        dry_run: bool,
    },
    /// Export a month as CSV to stdout.
    Export {
        #[arg(long)]
        month: Option<String>,
    },
    /// How many expenses does each user see? (Checks RLS.)
    Count,
    /// Month report: summary, budgets and count, fetched concurrently.
    Report,
    /// Resolve the same new merchant from many tasks at once.
    Race { name: String },
}

#[derive(Subcommand)]
enum BudgetCmd {
    Set {
        category: Category,
        limit: Decimal,
    },
    Check {
        #[arg(long)]
        month: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, clap::ValueEnum, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Category {
    Food,
    Travel,
    Software,
    Office,
    Other,
}

#[derive(Debug, Deserialize)]
struct Merchant {
    id: i64,
    name: String,
}

#[derive(Debug, Deserialize)]
struct MerchantRef {
    name: String,
}

#[derive(Debug, Deserialize)]
struct Expense {
    id: i64,
    spent_on: NaiveDate,
    amount: Decimal,
    currency: String,
    category: Category,
    merchant: Option<MerchantRef>,
    note: Option<String>,
    tags: Vec<String>,
}

#[derive(Serialize)]
struct NewExpense<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    external_id: Option<&'a str>,
    spent_on: NaiveDate,
    amount: Decimal,
    category: Category,
    merchant_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<&'a str>,
    tags: &'a [String],
}

#[derive(Serialize, Default)]
struct ExpensePatch<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    amount: Option<Decimal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    category: Option<Category>,
}

#[derive(Debug, Deserialize)]
struct CategoryTotal {
    category: Category,
    total: Decimal,
    n: i64,
}

#[derive(Debug, Deserialize)]
struct OverBudget {
    category: Category,
    spent: Decimal,
    monthly_limit: Decimal,
}

const EXPENSE_COLUMNS: &str =
    "id,spent_on,amount,currency,category,note,tags,merchant:merchants(name)";

/// Stands in for a real auth session: mints a short-lived JWT for `user`.
struct Session {
    user: String,
    calls: std::sync::atomic::AtomicUsize,
}

impl Session {
    async fn access_token(&self) -> anyhow::Result<String> {
        let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if std::env::var("SPEND_DEBUG").is_ok() {
            eprintln!("[session] token request #{}", n + 1);
        }
        #[derive(Serialize)]
        struct Claims<'a> {
            sub: &'a str,
            role: &'a str,
            exp: i64,
        }
        let claims = Claims {
            sub: &self.user,
            role: "app_user",
            // SPEND_EXPIRE_FIRST=1 hands out an expired token first, as a stale session would.
            exp: if n == 0 && std::env::var("SPEND_EXPIRE_FIRST").is_ok() {
                Utc::now().timestamp() - 120
            } else {
                Utc::now().timestamp() + 60
            },
        };
        let key =
            jsonwebtoken::EncodingKey::from_secret(b"spend-dev-secret-that-is-at-least-32-chars");
        Ok(jsonwebtoken::encode(&Default::default(), &claims, &key)?)
    }
}

fn client(url: &str, user: &str) -> Postgrest {
    let session = Arc::new(Session {
        user: user.to_string(),
        calls: Default::default(),
    });
    Postgrest::new(url)
        .timeout(Duration::from_secs(10))
        .access_token(move || {
            let session = Arc::clone(&session);
            async move { session.access_token().await }
        })
}

/// `YYYY-MM` (or the current month) to the first day of that month and the next.
fn month_bounds(month: Option<&str>) -> anyhow::Result<(NaiveDate, NaiveDate)> {
    let first = match month {
        Some(m) => NaiveDate::parse_from_str(&format!("{m}-01"), "%Y-%m-%d")
            .with_context(|| format!("bad month {m:?}, want YYYY-MM"))?,
        None => Utc::now().date_naive().with_day(1).unwrap(),
    };
    let next = first.checked_add_months(chrono::Months::new(1)).unwrap();
    Ok((first, next))
}

/// Finds the merchant by name, creating it if needed. Safe against a
/// concurrent insert of the same name.
async fn merchant_id_safe(db: &Postgrest, name: &str) -> anyhow::Result<i64> {
    match merchant_id(db, name).await {
        Ok(id) => Ok(id),
        Err(e) => {
            let unique_violation = e.downcast_ref::<postgrest::Error>().and_then(|e| e.code())
                == Some(postgrest::codes::UNIQUE_VIOLATION);
            if !unique_violation {
                return Err(e);
            }
            let m: Merchant = db
                .from("merchants")
                .select("id,name")
                .eq("name", name)
                .single()
                .execute()
                .await?;
            Ok(m.id)
        }
    }
}

/// Finds the merchant by name, creating it if needed.
async fn merchant_id(db: &Postgrest, name: &str) -> anyhow::Result<i64> {
    let existing: Option<Merchant> = db
        .from("merchants")
        .select("id,name")
        .eq("name", name)
        .maybe_single()
        .execute()
        .await?;
    if let Some(m) = existing {
        return Ok(m.id);
    }
    let created: Merchant = db
        .from("merchants")
        .insert(&serde_json::json!({ "name": name }))
        .select("id,name")
        .single()
        .execute()
        .await?;
    Ok(created.id)
}

fn print_expense(e: &Expense) {
    let merchant = e.merchant.as_ref().map(|m| m.name.as_str()).unwrap_or("-");
    println!(
        "#{:<4} {}  {:>9} {}  {:<8?} {:<14} {}{}",
        e.id,
        e.spent_on,
        e.amount,
        e.currency,
        e.category,
        merchant,
        e.note.as_deref().unwrap_or(""),
        if e.tags.is_empty() {
            String::new()
        } else {
            format!("  [{}]", e.tags.join(", "))
        },
    );
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let db = client(&cli.url, &cli.user);

    match cli.cmd {
        Cmd::Add {
            amount,
            category,
            merchant,
            note,
            tags,
            date,
        } => {
            let merchant_id = merchant_id(&db, &merchant).await?;
            let row = NewExpense {
                external_id: None,
                spent_on: date.unwrap_or_else(|| Utc::now().date_naive()),
                amount,
                category,
                merchant_id: Some(merchant_id),
                note: note.as_deref(),
                tags: &tags,
            };
            let saved: Expense = db
                .from("expenses")
                .insert(&row)
                .select(EXPENSE_COLUMNS)
                .single()
                .execute()
                .await?;
            print_expense(&saved);
        }

        Cmd::List {
            month,
            category,
            tag,
            search,
            min,
            merchant,
            page,
            per_page,
        } => {
            let mut q = db.from("expenses").select(EXPENSE_COLUMNS);
            if let Some(m) = month {
                let (first, next) = month_bounds(Some(&m))?;
                q = q
                    .gte("spent_on", first.to_string())
                    .lt("spent_on", next.to_string());
            }
            if !category.is_empty() {
                let names: Vec<String> = category
                    .iter()
                    .map(|c| {
                        serde_json::to_value(c)
                            .unwrap()
                            .as_str()
                            .unwrap()
                            .to_string()
                    })
                    .collect();
                q = q.in_("category", names);
            }
            if let Some(tag) = tag {
                q = q.contains("tags", format!("{{{tag}}}"));
            }
            if let Some(words) = search {
                q = q.text_search(
                    "fts",
                    words,
                    TextSearchOptions::default().websearch().config("english"),
                );
            }
            if let Some(min) = min {
                q = q.gte("amount", min.to_string());
            }
            if let Some(merchant) = merchant {
                q = q
                    .select(format!("{EXPENSE_COLUMNS},m:merchants!inner()"))
                    .ilike("m.name", format!("%{merchant}%"));
            }
            let from = (page - 1) * per_page;
            let result = q
                .order("spent_on", OrderOptions::default().descending())
                .order("id", OrderOptions::default().descending())
                .range(from, from + per_page - 1)
                .exact_count()
                .execute_with_count::<Vec<Expense>>()
                .await;
            // Past the last row, an exact count makes PostgREST answer 416.
            let past_the_end = |e: &postgrest::Error| {
                e.api().map(|e| e.status)
                    == Some(postgrest::http::StatusCode::RANGE_NOT_SATISFIABLE)
            };
            let (rows, total) = match result {
                Err(e) if past_the_end(&e) => (Vec::new(), None),
                result => result?,
            };
            for e in &rows {
                print_expense(e);
            }
            let total = total.unwrap_or(0);
            println!(
                "-- page {page} of {}, {total} expenses",
                total.div_ceil(per_page).max(1)
            );
        }

        Cmd::Show { id } => {
            let found: Option<Expense> = db
                .from("expenses")
                .select(EXPENSE_COLUMNS)
                .eq("id", id.to_string())
                .maybe_single()
                .execute()
                .await?;
            match found {
                Some(e) => print_expense(&e),
                None => bail!("no expense #{id}"),
            }
        }

        Cmd::Edit {
            id,
            amount,
            note,
            category,
        } => {
            let patch = ExpensePatch {
                amount,
                note: note.as_deref(),
                category,
            };
            let updated: Option<Expense> = db
                .from("expenses")
                .update(&patch)
                .eq("id", id.to_string())
                .select(EXPENSE_COLUMNS)
                .maybe_single()
                .execute()
                .await?;
            match updated {
                Some(e) => print_expense(&e),
                None => bail!("no expense #{id}"),
            }
        }

        Cmd::Rm { id } => {
            let deleted: Vec<serde_json::Value> = db
                .from("expenses")
                .delete()
                .eq("id", id.to_string())
                .select("id")
                .execute()
                .await?;
            if deleted.is_empty() {
                bail!("no expense #{id}");
            }
            println!("deleted #{id}");
        }

        Cmd::Summary { month } => {
            let (first, _) = month_bounds(month.as_deref())?;
            let totals: Vec<CategoryTotal> = db
                .rpc("monthly_summary", &serde_json::json!({ "month": first }))
                .get()
                .execute()
                .await?;
            let mut grand = Decimal::ZERO;
            for t in &totals {
                println!("{:<10?} {:>10} ({} expenses)", t.category, t.total, t.n);
                grand += t.total;
            }
            println!("{:<10} {:>10}", "total", grand);
        }

        Cmd::Budget {
            cmd: BudgetCmd::Set { category, limit },
        } => {
            db.from("budgets")
                .upsert(&serde_json::json!({ "category": category, "monthly_limit": limit }))
                .on_conflict("owner,category")
                .execute::<()>()
                .await?;
            println!("budget for {category:?}: {limit}/month");
        }

        Cmd::Budget {
            cmd: BudgetCmd::Check { month },
        } => {
            let (first, _) = month_bounds(month.as_deref())?;
            let over: Vec<OverBudget> = db
                .rpc("over_budget", &serde_json::json!({ "month": first }))
                .execute()
                .await?;
            if over.is_empty() {
                println!("all budgets ok");
            }
            for o in over {
                println!(
                    "OVER {:?}: spent {} of {} ({} over)",
                    o.category,
                    o.spent,
                    o.monthly_limit,
                    o.spent - o.monthly_limit
                );
            }
        }

        Cmd::Import { file, dry_run } => {
            #[derive(Deserialize)]
            struct CsvRow {
                external_id: String,
                date: NaiveDate,
                amount: Decimal,
                category: Category,
                merchant: String,
                note: Option<String>,
                tags: String,
            }
            let mut reader = csv::Reader::from_path(&file)?;
            let rows: Vec<CsvRow> = reader.deserialize().collect::<Result<_, _>>()?;

            // Resolve every merchant in two requests: create missing ones, then read ids.
            // A dry run creates none, so its new merchants have no id yet.
            let mut names: Vec<&str> = rows.iter().map(|r| r.merchant.as_str()).collect();
            names.sort();
            names.dedup();
            if !dry_run {
                let new: Vec<serde_json::Value> = names
                    .iter()
                    .map(|n| serde_json::json!({ "name": n }))
                    .collect();
                db.from("merchants")
                    .upsert(&new)
                    .on_conflict("name")
                    .ignore_duplicates()
                    .execute::<()>()
                    .await?;
            }
            let merchants: Vec<Merchant> = db
                .from("merchants")
                .select("id,name")
                .in_("name", &names)
                .execute()
                .await?;
            let id_of = |name: &str| merchants.iter().find(|m| m.name == name).map(|m| m.id);

            let tags: Vec<Vec<String>> = rows
                .iter()
                .map(|r| {
                    r.tags
                        .split(';')
                        .filter(|t| !t.is_empty())
                        .map(String::from)
                        .collect()
                })
                .collect();
            let body: Vec<NewExpense> = rows
                .iter()
                .zip(&tags)
                .map(|(r, tags)| NewExpense {
                    external_id: Some(&r.external_id),
                    spent_on: r.date,
                    amount: r.amount,
                    category: r.category,
                    merchant_id: id_of(&r.merchant),
                    note: r.note.as_deref(),
                    tags,
                })
                .collect();

            let mut q = db
                .from("expenses")
                .upsert(&body)
                .on_conflict("owner,external_id")
                .select("id");
            if dry_run {
                q = q.dry_run();
            }
            let saved: Vec<serde_json::Value> = q.execute().await?;
            println!(
                "{} {} rows from {}",
                if dry_run { "would import" } else { "imported" },
                saved.len(),
                file.display()
            );
        }

        Cmd::Export { month } => {
            let (first, next) = month_bounds(month.as_deref())?;
            let csv = db
                .from("expenses")
                .select("spent_on,amount,currency,category,note,tags,merchant:merchants(name)")
                .gte("spent_on", first.to_string())
                .lt("spent_on", next.to_string())
                .order("spent_on", OrderOptions::default())
                .csv()
                .execute_raw()
                .await?
                .text()
                .await?;
            print!("{csv}");
        }

        Cmd::Report => {
            let (first, _) = month_bounds(None)?;
            let params = serde_json::json!({ "month": first });
            let summary = tokio::spawn(
                db.rpc("monthly_summary", &params)
                    .get()
                    .execute::<Vec<CategoryTotal>>(),
            );
            let over = tokio::spawn(
                db.rpc("over_budget", &params)
                    .get()
                    .execute::<Vec<OverBudget>>(),
            );
            let count = tokio::spawn(
                db.from("expenses")
                    .select("*")
                    .head()
                    .exact_count()
                    .execute_with_count::<()>(),
            );
            let (summary, over, count) = tokio::try_join!(summary, over, count)?;
            let (summary, over, ((), count)) = (summary?, over?, count?);
            println!("{} expenses this month", count.unwrap_or(0));
            for t in summary {
                println!("  {:?}: {}", t.category, t.total);
            }
            println!("{} budgets exceeded", over.len());
        }

        Cmd::Race { name } => {
            let mut tasks = Vec::new();
            for _ in 0..5 {
                let db = db.clone();
                let name = name.clone();
                tasks.push(tokio::spawn(
                    async move { merchant_id_safe(&db, &name).await },
                ));
            }
            for t in tasks {
                println!("{:?}", t.await?);
            }
        }

        Cmd::Count => {
            let ((), total) = db
                .from("expenses")
                .select("*")
                .head()
                .exact_count()
                .execute_with_count()
                .await?;
            println!("{} sees {} expenses", cli.user, total.unwrap_or(0));
        }
    }
    Ok(())
}
