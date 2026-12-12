use postgrest::Postgrest;
use serde_json::Value;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Postgrest::new("http://localhost:3000");
    let todos: Vec<Value> = client.from("todos").select("*").execute().await?;
    println!("{todos:?}");
    Ok(())
}
