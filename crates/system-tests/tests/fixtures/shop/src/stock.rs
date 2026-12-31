use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use axum::extract::Path;

static STOCK: LazyLock<Mutex<HashMap<i64, u32>>> = LazyLock::new(Mutex::default);

async fn ask_supplier(id: i64) -> u32 {
    let answer = reqwest::get(format!("https://supplier.example/{id}")).await;
    answer.map_or(0, |answer| u32::from(answer.status().is_success()))
}

#[cfg(not(feature = "batch"))]
const PATIENCE: u64 = 5;
#[cfg(feature = "batch")]
const PATIENCE: u64 = 10 * 60;

pub async fn price(id: i64) -> reqwest::Result<String> {
    let patience = &Duration::from_secs(PATIENCE);
    let request = reqwest::Client::new().get(format!("https://supplier.example/{id}/price"));
    request.timeout(*patience).send().await?.text().await // expect: no-long-wait
}

pub async fn is_open() -> bool {
    let soon = Duration::from_secs(5);
    let request = reqwest::Client::new().get("https://supplier.example");
    request.timeout(soon).send().await.is_ok()
}

pub async fn order_more(Path(id): Path<i64>) -> String {
    let mut stock = STOCK.lock().unwrap(); // expect: no-await-with-lock
    let count = stock.entry(id).or_default();
    *count += ask_supplier(id).await;
    format!("{count} left")
}

pub async fn order_first(id: i64) -> u32 {
    let more = ask_supplier(id).await;
    let mut stock = STOCK.lock().unwrap();
    *stock.entry(id).or_default() += more;
    stock[&id]
}

pub async fn order_again(id: i64) -> u32 {
    let before = {
        let stock = STOCK.lock().unwrap();
        stock.get(&id).copied().unwrap_or_default()
    };
    before + ask_supplier(id).await
}

pub async fn order_once(id: i64) -> u32 {
    let stock = STOCK.lock().unwrap();
    if stock.contains_key(&id) {
        return 0;
    }
    drop(stock);
    ask_supplier(id).await
}

static LATER: tokio::sync::Mutex<Vec<i64>> = tokio::sync::Mutex::const_new(Vec::new());

pub async fn order_later(id: i64) -> Option<u32> {
    let mut later = tokio::select! {
        later = LATER.lock() => later, // expect: no-await-with-lock
        _ = tokio::time::sleep(Duration::from_secs(1)) => return None,
    };
    later.push(id);
    Some(ask_supplier(id).await)
}

pub async fn order_tomorrow(id: i64) -> Option<u32> {
    let mut later = tokio::select! {
        later = LATER.lock() => later,
        _ = tokio::time::sleep(Duration::from_secs(1)) => return None,
    };
    later.push(id);
    drop(later);
    Some(ask_supplier(id).await)
}

#[cfg(unix)]
pub fn protect(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

pub fn owner(path: &std::path::Path) -> std::io::Result<u32> {
    use std::os::unix::fs::MetadataExt; // expect: builds-on-windows
    Ok(std::fs::metadata(path)?.uid())
}
