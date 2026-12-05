use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use tower_http::{cors::CorsLayer, services::{ServeDir, ServeFile}};

type Db = Arc<Mutex<Connection>>;
type Price = Arc<RwLock<PriceState>>;

#[derive(Clone)]
struct AppState {
    db: Db,
    price: Price,
}

impl axum::extract::FromRef<AppState> for Db {
    fn from_ref(s: &AppState) -> Db { s.db.clone() }
}
impl axum::extract::FromRef<AppState> for Price {
    fn from_ref(s: &AppState) -> Price { s.price.clone() }
}

#[derive(Serialize, Clone, Default)]
struct PriceState {
    btc_idr: f64,
    usdt_idr: f64, // pendekatan kurs USD/IDR
    source: String,
    updated_at: i64, // waktu server saat terakhir berhasil diambil (epoch detik)
    ok: bool,
}

async fn get_price(State(p): State<Price>) -> Json<PriceState> {
    Json(p.read().unwrap().clone())
}

async fn fetch_last(c: &reqwest::Client, pair: &str) -> Result<f64, String> {
    let v: serde_json::Value = c
        .get(format!("https://indodax.com/api/ticker/{pair}"))
        .send().await.map_err(|e| e.to_string())?
        .json().await.map_err(|e| e.to_string())?;
    v["ticker"]["last"].as_str().and_then(|s| s.parse().ok()).ok_or_else(|| "format tidak dikenal".to_string())
}

async fn price_loop(price: Price) {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(8)).build().unwrap();
    loop {
        match tokio::try_join!(fetch_last(&client, "btcidr"), fetch_last(&client, "usdtidr")) {
            Ok((btc, usdt)) => {
                let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
                *price.write().unwrap() =
                    PriceState { btc_idr: btc, usdt_idr: usdt, source: "Indodax".into(), updated_at: now, ok: true };
            }
            Err(e) => {
                eprintln!("gagal ambil harga: {e}");
                price.write().unwrap().ok = false;
            }
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}
type ApiError = (StatusCode, Json<serde_json::Value>);

#[derive(Serialize)]
struct Holding {
    id: i64,
    kind: String, // "btc" | "cash"
    label: String,
    amount: f64, // BTC qty or IDR amount
    note: String,
    created_at: i64, // unix epoch (detik, UTC)
    updated_at: i64,
}

#[derive(Deserialize)]
struct HoldingInput {
    kind: String,
    label: String,
    amount: f64,
    #[serde(default)]
    note: String,
}

fn err(code: StatusCode, msg: &str) -> ApiError {
    (code, Json(serde_json::json!({ "error": msg })))
}

fn internal<E: std::fmt::Display>(e: E) -> ApiError {
    err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string())
}

fn validate(i: &HoldingInput) -> Result<(), ApiError> {
    if i.kind != "btc" && i.kind != "cash" {
        return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "kind harus 'btc' atau 'cash'"));
    }
    if i.label.trim().is_empty() {
        return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "label wajib diisi"));
    }
    if !i.amount.is_finite() || i.amount < 0.0 {
        return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "amount tidak valid"));
    }
    Ok(())
}

fn row_to_holding(r: &rusqlite::Row) -> rusqlite::Result<Holding> {
    Ok(Holding { id: r.get(0)?, kind: r.get(1)?, label: r.get(2)?, amount: r.get(3)?, note: r.get(4)?, created_at: r.get(5)?, updated_at: r.get(6)? })
}

const COLS: &str = "id, kind, label, amount, note, created_at, updated_at";

async fn list(State(db): State<Db>) -> Result<Json<Vec<Holding>>, ApiError> {
    let c = db.lock().unwrap();
    let mut st = c.prepare(&format!("SELECT {COLS} FROM holdings ORDER BY id")).map_err(internal)?;
    let rows = st.query_map([], row_to_holding).map_err(internal)?;
    Ok(Json(rows.collect::<Result<_, _>>().map_err(internal)?))
}

async fn get_one(State(db): State<Db>, Path(id): Path<i64>) -> Result<Json<Holding>, ApiError> {
    let c = db.lock().unwrap();
    c.query_row(&format!("SELECT {COLS} FROM holdings WHERE id=?1"), [id], row_to_holding)
        .map(Json)
        .map_err(|_| err(StatusCode::NOT_FOUND, "tidak ditemukan"))
}

async fn create(
    State(db): State<Db>,
    Json(i): Json<HoldingInput>,
) -> Result<(StatusCode, Json<Holding>), ApiError> {
    validate(&i)?;
    let c = db.lock().unwrap();
    c.execute(
        "INSERT INTO holdings (kind, label, amount, note, created_at, updated_at) VALUES (?1,?2,?3,?4,strftime('%s','now'),strftime('%s','now'))",
        params![i.kind, i.label.trim(), i.amount, i.note],
    )
    .map_err(internal)?;
    let id = c.last_insert_rowid();
    let h = c
        .query_row(&format!("SELECT {COLS} FROM holdings WHERE id=?1"), [id], row_to_holding)
        .map_err(internal)?;
    Ok((StatusCode::CREATED, Json(h)))
}

async fn update(
    State(db): State<Db>,
    Path(id): Path<i64>,
    Json(i): Json<HoldingInput>,
) -> Result<Json<Holding>, ApiError> {
    validate(&i)?;
    let c = db.lock().unwrap();
    let n = c
        .execute(
            "UPDATE holdings SET kind=?1, label=?2, amount=?3, note=?4, updated_at=strftime('%s','now') WHERE id=?5",
            params![i.kind, i.label.trim(), i.amount, i.note, id],
        )
        .map_err(internal)?;
    if n == 0 {
        return Err(err(StatusCode::NOT_FOUND, "tidak ditemukan"));
    }
    let h = c
        .query_row(&format!("SELECT {COLS} FROM holdings WHERE id=?1"), [id], row_to_holding)
        .map_err(internal)?;
    Ok(Json(h))
}

#[derive(Serialize)]
struct Trade {
    id: i64,
    side: String, // "sell" | "buy"
    btc_id: i64,
    cash_id: i64,
    btc_label: String,
    cash_label: String,
    qty: f64,
    price_idr: f64,
    fee_idr: f64,
    net_idr: f64, // sell: kas diterima (qty*price - fee); buy: kas dibayar (qty*price + fee)
    note: String,
    created_at: i64,
}

#[derive(Deserialize)]
struct TradeInput {
    side: String,
    btc_id: i64,
    cash_id: i64,
    qty: f64,
    price_idr: f64,
    #[serde(default)]
    fee_idr: f64,
    #[serde(default)]
    note: String,
}

const TRADE_COLS: &str = "id, side, btc_id, cash_id, btc_label, cash_label, qty, price_idr, fee_idr, net_idr, note, created_at";

fn row_to_trade(r: &rusqlite::Row) -> rusqlite::Result<Trade> {
    Ok(Trade {
        id: r.get(0)?, side: r.get(1)?, btc_id: r.get(2)?, cash_id: r.get(3)?, btc_label: r.get(4)?,
        cash_label: r.get(5)?, qty: r.get(6)?, price_idr: r.get(7)?, fee_idr: r.get(8)?, net_idr: r.get(9)?,
        note: r.get(10)?, created_at: r.get(11)?,
    })
}

fn round8(x: f64) -> f64 { (x * 1e8).round() / 1e8 }

async fn list_trades(State(db): State<Db>) -> Result<Json<Vec<Trade>>, ApiError> {
    let c = db.lock().unwrap();
    let mut st = c
        .prepare(&format!("SELECT {TRADE_COLS} FROM trades ORDER BY created_at DESC, id DESC"))
        .map_err(internal)?;
    let rows = st.query_map([], row_to_trade).map_err(internal)?;
    Ok(Json(rows.collect::<Result<_, _>>().map_err(internal)?))
}

/// Jual/Beli BTC: pindahkan nilai antara holding BTC dan Cash + catat riwayat, atomik.
async fn create_trade(
    State(db): State<Db>,
    Json(i): Json<TradeInput>,
) -> Result<(StatusCode, Json<Trade>), ApiError> {
    let bad = |m: &str| err(StatusCode::UNPROCESSABLE_ENTITY, m);
    let sell = match i.side.as_str() {
        "sell" => true,
        "buy" => false,
        _ => return Err(bad("side harus 'sell' atau 'buy'")),
    };
    if !i.qty.is_finite() || i.qty <= 0.0 { return Err(bad("jumlah BTC harus lebih dari 0")); }
    if !i.price_idr.is_finite() || i.price_idr <= 0.0 { return Err(bad("harga harus lebih dari 0")); }
    if !i.fee_idr.is_finite() || i.fee_idr < 0.0 { return Err(bad("biaya tidak valid")); }
    let qty = round8(i.qty);
    let gross = qty * i.price_idr;
    let net = if sell { (gross - i.fee_idr).round() } else { (gross + i.fee_idr).round() };
    if net < 0.0 { return Err(bad("biaya melebihi hasil penjualan")); }

    let mut c = db.lock().unwrap();
    let tx = c.transaction().map_err(internal)?;
    let (btc_label, btc_amt): (String, f64) = tx
        .query_row("SELECT label, amount FROM holdings WHERE id=?1 AND kind='btc'", [i.btc_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|_| err(StatusCode::NOT_FOUND, "holding BTC tidak ditemukan"))?;
    let (cash_label, cash_amt): (String, f64) = tx
        .query_row("SELECT label, amount FROM holdings WHERE id=?1 AND kind='cash'", [i.cash_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|_| err(StatusCode::NOT_FOUND, "holding Cash tidak ditemukan"))?;
    let (new_btc, new_cash) = if sell {
        if qty > btc_amt + 1e-9 {
            return Err(err(StatusCode::CONFLICT, &format!("saldo BTC tidak cukup (tersedia {btc_amt})")));
        }
        (round8((btc_amt - qty).max(0.0)), cash_amt + net)
    } else {
        if net > cash_amt + 0.5 {
            return Err(err(StatusCode::CONFLICT, &format!("saldo Cash tidak cukup (tersedia {cash_amt})")));
        }
        (round8(btc_amt + qty), (cash_amt - net).max(0.0))
    };
    tx.execute("UPDATE holdings SET amount=?1, updated_at=strftime('%s','now') WHERE id=?2", params![new_btc, i.btc_id]).map_err(internal)?;
    tx.execute("UPDATE holdings SET amount=?1, updated_at=strftime('%s','now') WHERE id=?2", params![new_cash, i.cash_id]).map_err(internal)?;
    tx.execute(
        "INSERT INTO trades (side, btc_id, cash_id, btc_label, cash_label, qty, price_idr, fee_idr, net_idr, note, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,strftime('%s','now'))",
        params![i.side, i.btc_id, i.cash_id, btc_label, cash_label, qty, i.price_idr, i.fee_idr, net, i.note],
    ).map_err(internal)?;
    let id = tx.last_insert_rowid();
    let t = tx
        .query_row(&format!("SELECT {TRADE_COLS} FROM trades WHERE id=?1"), [id], row_to_trade)
        .map_err(internal)?;
    tx.commit().map_err(internal)?;
    Ok((StatusCode::CREATED, Json(t)))
}

/// Batalkan transaksi: balikkan saldo BTC & Cash, hapus dari riwayat.
async fn undo_trade(State(db): State<Db>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    let mut c = db.lock().unwrap();
    let tx = c.transaction().map_err(internal)?;
    let t = tx
        .query_row(&format!("SELECT {TRADE_COLS} FROM trades WHERE id=?1"), [id], row_to_trade)
        .map_err(|_| err(StatusCode::NOT_FOUND, "transaksi tidak ditemukan"))?;
    let gone = |m: &str| err(StatusCode::CONFLICT, m);
    let cash_amt: f64 = tx
        .query_row("SELECT amount FROM holdings WHERE id=?1 AND kind='cash'", [t.cash_id], |r| r.get(0))
        .map_err(|_| gone("holding Cash sudah dihapus, tidak bisa dibatalkan"))?;
    let btc_amt: f64 = tx
        .query_row("SELECT amount FROM holdings WHERE id=?1 AND kind='btc'", [t.btc_id], |r| r.get(0))
        .map_err(|_| gone("holding BTC sudah dihapus, tidak bisa dibatalkan"))?;
    let (new_btc, new_cash) = if t.side == "sell" {
        if cash_amt + 0.5 < t.net_idr {
            return Err(gone("saldo Cash saat ini kurang untuk membatalkan penjualan ini"));
        }
        (round8(btc_amt + t.qty), (cash_amt - t.net_idr).max(0.0))
    } else {
        if btc_amt + 1e-9 < t.qty {
            return Err(gone("saldo BTC saat ini kurang untuk membatalkan pembelian ini"));
        }
        (round8((btc_amt - t.qty).max(0.0)), cash_amt + t.net_idr)
    };
    tx.execute("UPDATE holdings SET amount=?1, updated_at=strftime('%s','now') WHERE id=?2", params![new_btc, t.btc_id]).map_err(internal)?;
    tx.execute("UPDATE holdings SET amount=?1, updated_at=strftime('%s','now') WHERE id=?2", params![new_cash, t.cash_id]).map_err(internal)?;
    tx.execute("DELETE FROM trades WHERE id=?1", [id]).map_err(internal)?;
    tx.commit().map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete(State(db): State<Db>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    let c = db.lock().unwrap();
    let n = c.execute("DELETE FROM holdings WHERE id=?1", [id]).map_err(internal)?;
    if n == 0 {
        return Err(err(StatusCode::NOT_FOUND, "tidak ditemukan"));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[tokio::main]
async fn main() {
    let path = std::env::var("DATABASE_PATH").unwrap_or_else(|_| "portfolio.db".into());
    let conn = Connection::open(&path).expect("gagal membuka database");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS holdings (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            kind TEXT NOT NULL CHECK (kind IN ('btc','cash')),
            label TEXT NOT NULL,
            amount REAL NOT NULL CHECK (amount >= 0),
            note TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL DEFAULT 0,
            updated_at INTEGER NOT NULL DEFAULT 0
        );",
    )
    .unwrap();
    // Migrasi: tabel `sales` lama diganti nama menjadi `trades` (+ kolom side)
    let old_sales: i64 = conn
        .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='sales'", [], |r| r.get(0))
        .unwrap();
    if old_sales == 1 {
        conn.execute_batch("ALTER TABLE sales RENAME TO trades; ALTER TABLE trades ADD COLUMN side TEXT NOT NULL DEFAULT 'sell';").unwrap();
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS trades (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            side TEXT NOT NULL DEFAULT 'sell' CHECK (side IN ('sell','buy')),
            btc_id INTEGER NOT NULL,
            cash_id INTEGER NOT NULL,
            btc_label TEXT NOT NULL,
            cash_label TEXT NOT NULL,
            qty REAL NOT NULL CHECK (qty > 0),
            price_idr REAL NOT NULL,
            fee_idr REAL NOT NULL DEFAULT 0,
            net_idr REAL NOT NULL,
            note TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL
        );",
    )
    .unwrap();
    // Migrasi untuk database lama yang belum punya kolom waktu
    let has_ts: i64 = conn
        .query_row("SELECT COUNT(*) FROM pragma_table_info('holdings') WHERE name='created_at'", [], |r| r.get(0))
        .unwrap();
    if has_ts == 0 {
        conn.execute_batch(
            "ALTER TABLE holdings ADD COLUMN created_at INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE holdings ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0;",
        )
        .unwrap();
    }
    conn.execute_batch(
        "UPDATE holdings SET created_at=strftime('%s','now') WHERE created_at=0;
         UPDATE holdings SET updated_at=created_at WHERE updated_at=0;",
    )
    .unwrap();
    // Seed data awal dari tracker HTML lama
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM holdings", [], |r| r.get(0)).unwrap();
    if count == 0 {
        conn.execute_batch(
            "INSERT INTO holdings (kind,label,amount,note) VALUES
             ('btc','Bitcoin (cold wallet/exchange)',0.1038,'Prefill awal'),
             ('cash','Kas likuid',85226835,'Dana darurat / rekening harian');
             UPDATE holdings SET created_at=strftime('%s','now'), updated_at=strftime('%s','now');",
        )
        .unwrap();
    }
    let db: Db = Arc::new(Mutex::new(conn));
    let price: Price = Arc::new(RwLock::new(PriceState::default()));
    tokio::spawn(price_loop(price.clone()));
    let state = AppState { db, price };

    let static_dir = std::env::var("STATIC_DIR").unwrap_or_else(|_| "../frontend/dist".into());
    let spa = ServeDir::new(&static_dir).fallback(ServeFile::new(format!("{static_dir}/index.html")));

    let app = Router::new()
        .route("/api/price", get(get_price))
        .route("/api/trades", get(list_trades).post(create_trade))
        .route("/api/trades/{id}", axum::routing::delete(undo_trade))
        .route("/api/holdings", get(list).post(create))
        .route("/api/holdings/{id}", get(get_one).put(update).delete(delete))
        .fallback_service(spa)
        .layer(CorsLayer::permissive())
        .with_state(state);

    let addr = std::env::var("ADDR").unwrap_or_else(|_| "127.0.0.1:3000".into());
    println!("Server berjalan di http://{addr}");
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
