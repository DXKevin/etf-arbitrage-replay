use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::get,
};
use quantstone_sdk::{QuantStoneClient, ReadOptions};
use serde_json::{Value, json};
use std::collections::HashMap;
mod execution;
mod fees;
mod iopv;
mod load_progress;
mod replay_buffer;
mod volume_reference;

type ApiResult = Result<Json<Value>, (StatusCode, Json<Value>)>;

#[cfg(test)]
mod tests {
    use super::*;
    use httpmock::prelude::*;

    #[tokio::test]
    async fn read_preserves_ranges_filters_and_upstream_error() {
        let server = MockServer::start_async().await;
        let mock = server.mock(|when, then| {
            when.method(GET)
                .path("/api/v1/datasets/tushare.cn.etf.etf_sh_cons/download")
                .query_param("start", "2025-11-01")
                .query_param("end", "2025-11-13")
                .query_param("ts_code", "*.SH")
                .query_param("format", "parquet");
            then.status(422)
                .json_body(json!({"detail": "partition unavailable"}));
        });
        let result = query(
            State(format!("{}/api/v1", server.base_url())),
            Path(("tushare.cn.etf.etf_sh_cons".into(), "read".into())),
            Query(HashMap::from([
                ("start".into(), "2025-11-01".into()),
                ("end".into(), "2025-11-13".into()),
                ("ts_code".into(), "*.SH".into()),
            ])),
        )
        .await;
        let (status, Json(body)) = result.unwrap_err();
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert_eq!(body["error"], "partition unavailable");
        mock.assert();
    }
}

// The SDK is synchronous: keep its HTTP and Arrow work off the async runtime.
async fn query(
    State(base): State<String>,
    Path((dataset, operation)): Path<(String, String)>,
    Query(mut params): Query<HashMap<String, String>>,
) -> ApiResult {
    let result = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let client = QuantStoneClient::new(&base).map_err(|e| e.to_string())?;
        match operation.as_str() {
            "coverage" => client.coverage(&dataset).map_err(|e| e.to_string()),
            "describe" => client.describe(&dataset).map_err(|e| e.to_string()),
            "read" => {
                let mut options = ReadOptions::new();
                options.start = params.remove("start");
                options.end = params.remove("end");
                options.time_field = params.remove("time_field");
                options.time_start = params.remove("time_start");
                options.time_end = params.remove("time_end");
                options.filters = params.into_iter().collect();
                let date = options.start.clone().unwrap_or_default();
                let kind = format!(
                    "read:{dataset}:{}",
                    options
                        .filters
                        .get("symbol")
                        .map(String::as_str)
                        .unwrap_or("")
                );
                load_progress::track(&base, &date, &kind, || {
                    load_progress::phase("读取行情", 0);
                    let table = client.read(&dataset, &options).map_err(|e| e.to_string())?;
                    load_progress::phase("准备响应", table.num_rows() as u64);
                    let mut writer = arrow_json::ArrayWriter::new(Vec::new());
                    for batch in table.batches() {
                        writer.write(batch).map_err(|e| e.to_string())?;
                        load_progress::advance(batch.num_rows() as u64);
                    }
                    writer.finish().map_err(|e| e.to_string())?;
                    let rows: Value =
                        serde_json::from_slice(&writer.into_inner()).map_err(|e| e.to_string())?;
                    Ok(json!({"dataset": dataset, "row_count": table.num_rows(), "rows": rows}))
                })
            }
            _ => Err("Unknown operation".into()),
        }
    })
    .await
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": e.to_string()})),
        )
    })?;
    result
        .map(Json)
        .map_err(|error| (StatusCode::BAD_GATEWAY, Json(json!({"error": error}))))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let base = std::env::var("QUANTSTONE_API_URL")?;
    let address = std::env::var("REPLAY_LISTEN").unwrap_or_else(|_| "127.0.0.1:5176".into());
    let app = Router::new()
        .route(
            "/api/health",
            get(|| async { Json(json!({"status": "ok"})) }),
        )
        .route("/api/data/{dataset}/{operation}", get(query))
        .route("/api/iopv", get(iopv::query))
        .route("/api/replay-buffer", get(replay_buffer::query))
        .route("/api/replay-depth", get(execution::depth_query))
        .route("/api/load-progress", get(load_progress::query))
        .route("/api/volume-reference", get(volume_reference::query))
        .route("/api/execution", axum::routing::post(execution::query))
        .with_state(base);
    let listener = tokio::net::TcpListener::bind(&address).await?;
    println!("Replay API listening on {address}");
    axum::serve(listener, app).await?;
    Ok(())
}
