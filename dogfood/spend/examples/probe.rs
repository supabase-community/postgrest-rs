//! Small probes a user writes while debugging.
use postgrest::{OrderOptions, Postgrest};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct Wrong {
    id: i64,
    amount: i64, // numeric(12,2) in the db
}

#[tokio::main]
async fn main() {
    let token = || async { Ok::<_, std::io::Error>(std::env::var("TOKEN").unwrap()) };
    let db = Postgrest::new("http://localhost:3100/").access_token(token);

    let q = db
        .from("expenses")
        .select("id,amount")
        .eq("category", "food")
        .order("id", OrderOptions::default())
        .limit(2);
    println!("1. Debug of builder:\n{q:?}\n");
    println!(
        "2. into_http with access_token client: {:?}\n",
        q.clone().into_http().map(|(r, _)| r.uri().to_string())
    );
    println!(
        "3. build(): {:?}\n",
        q.clone()
            .build()
            .map(|r| r.build().map(|r| r.url().to_string()))
    );

    let r = q.clone().execute::<Vec<Wrong>>().await;
    println!("4. decode into wrong type: {}\n", r.unwrap_err());

    let r = q.clone().explain().execute_raw().await;
    match r {
        Ok(resp) => println!("5. explain: {}", resp.text().await.unwrap()),
        Err(e) => println!("5. explain error: {e}"),
    }

    let r = db
        .from("expenses")
        .select("id")
        .maybe_single()
        .execute::<Option<serde_json::Value>>()
        .await;
    println!(
        "\n6. maybe_single with many rows: {:?}",
        r.map_err(|e| e.to_string())
    );

    let r = db
        .from("expenses")
        .select("nope")
        .execute::<Vec<serde_json::Value>>()
        .await;
    println!("\n7. unknown column: {}", r.unwrap_err());

    let r = db
        .from("expenses")
        .gte("amount", "1")
        .delete()
        .max_affected(1)
        .execute::<()>()
        .await;
    println!(
        "\n8. delete max_affected(1) over many rows: {:?}",
        r.map_err(|e| e.to_string())
    );

    let r: Result<Vec<serde_json::Value>, _> = db
        .from("expenses")
        .select("id")
        .eq("id", "1 or 1=1")
        .execute()
        .await;
    println!(
        "\n9. eq with junk value: {:?}",
        r.map_err(|e| e.to_string())
    );
}
