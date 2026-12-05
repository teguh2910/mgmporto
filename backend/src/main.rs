use std::sync::{Arc, Mutex};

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

    let static_dir = std::env::var("STATIC_DIR").unwrap_or_else(|_| "../frontend/dist".into());
    let spa = ServeDir::new(&static_dir).fallback(ServeFile::new(format!("{static_dir}/index.html")));

    let app = Router::new()
        .route("/api/holdings", get(list).post(create))
        .route("/api/holdings/{id}", get(get_one).put(update).delete(delete))
        .fallback_service(spa)
        .layer(CorsLayer::permissive())
        .with_state(db);

    let addr = std::env::var("ADDR").unwrap_or_else(|_| "127.0.0.1:3000".into());
    println!("Server berjalan di http://{addr}");
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
