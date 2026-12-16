use etf_arbitrage_replay::data::{DataReader, Market, ReadOptions, SecurityKind};
use httpmock::prelude::*;

#[test]
fn passes_date_ranges_and_filters_to_sdk() {
    let server = MockServer::start();
    let reader = DataReader::new(&format!("{}/api/v1", server.base_url())).unwrap();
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
                    format!("*.{exchange}"),
                ),
                1 => (
                    format!("tushare.cn.etf.etf_{suffix}_cons"),
                    "ts_code",
                    format!("*.{exchange}"),
                ),
                2 => (
                    format!("zhongtai.cn.etf.l2_depth.{suffix}"),
                    "symbol",
                    "*".into(),
                ),
                _ => (
                    format!("zhongtai.cn.stock.l2_depth.{suffix}"),
                    "symbol",
                    "*".into(),
                ),
            };
            let mock = server.mock(|when, then| {
                when.method(GET)
                    .path(format!("/api/v1/datasets/{dataset}/download"))
                    .query_param("start", "2026-12-01")
                    .query_param("end", "2026-12-11")
                    .query_param(key, &code)
                    .query_param("format", "parquet");
                then.status(422)
                    .header("content-type", "application/json")
                    .body(r#"{"detail":"sample error"}"#);
            });
            let options = ReadOptions::new()
                .start("2026-12-01")
                .end("2026-12-11")
                .filter(key, &code);
            let result = match kind {
                0 => reader.pcf(market, &options),
                1 => reader.basket(market, &options),
                2 => reader.depth(market, SecurityKind::Etf, &options),
                _ => reader.depth(market, SecurityKind::Stock, &options),
            };
            let error = result.unwrap_err();
            assert!(error.to_string().contains("sample error"));
            mock.assert();
        }
    }
}
