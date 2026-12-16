use chrono::NaiveDate;
use etf_arbitrage_replay::data::{DataError, DataReader, Market, SecurityKind};
use httpmock::prelude::*;

#[test]
fn routes_single_day_queries_and_preserves_api_errors() {
    let server = MockServer::start();
    let reader = DataReader::new(&format!("{}/api/v1", server.base_url())).unwrap();
    let date = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
    for market in [Market::Shanghai, Market::Shenzhen] {
        let (suffix, exchange) = match market {
            Market::Shanghai => ("sh", "SH"),
            Market::Shenzhen => ("sz", "SZ"),
        };
        for kind in 0..4 {
            let (dataset, key, code) = match kind {
                0 => (
                    format!("tushare.cn.etf.etf_bs_{suffix}_detail"),
                    "ts_code",
                    format!("510300.{exchange}"),
                ),
                1 => (
                    format!("tushare.cn.etf.etf_{suffix}_cons"),
                    "ts_code",
                    format!("510300.{exchange}"),
                ),
                2 => (
                    format!("zhongtai.cn.etf.l2_depth.{suffix}"),
                    "symbol",
                    "510300".into(),
                ),
                _ => (
                    format!("zhongtai.cn.stock.l2_depth.{suffix}"),
                    "symbol",
                    "510300".into(),
                ),
            };
            let mock = server.mock(|when, then| {
                when.method(GET)
                    .path(format!("/api/v1/datasets/{dataset}/download"))
                    .query_param("start", "2026-12-11")
                    .query_param("end", "2026-12-11")
                    .query_param(key, &code)
                    .query_param("format", "parquet");
                then.status(422)
                    .header("content-type", "application/json")
                    .body(r#"{"detail":"sample error"}"#);
            });
            let result = match kind {
                0 => reader.pcf(market, "510300", date),
                1 => reader.basket(market, "510300", date),
                2 => reader.depth(market, SecurityKind::Etf, "510300", date),
                _ => reader.depth(market, SecurityKind::Stock, "510300", date),
            };
            let error = result.unwrap_err();
            assert!(matches!(error, DataError::Read { .. }));
            assert!(error.to_string().contains("sample error"));
            mock.assert();
        }
    }
}

#[test]
fn rejects_wildcards_and_unbounded_symbol_filters() {
    let reader = DataReader::new("http://127.0.0.1:1/api/v1").unwrap();
    let date = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
    for symbol in ["", "*", "51030?", "510300.SH", " 510300"] {
        assert!(matches!(
            reader.basket(Market::Shanghai, symbol, date),
            Err(DataError::InvalidSymbol(_))
        ));
    }
}
