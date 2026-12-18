//! Original basket IOPV. Source IOPV and ETF NAV are deliberately not inputs.
use axum::{
    Json,
    extract::{Query, State},
};
use parquet::arrow::{ProjectionMask, arrow_reader::ParquetRecordBatchReaderBuilder};
use quantstone_sdk::{DownloadOptions, QuantStoneClient, ReadOptions};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

pub async fn query(
    State(base): State<String>,
    Query(params): Query<HashMap<String, String>>,
) -> super::ApiResult {
    let result = tokio::task::spawn_blocking(move || {
        let date = params.get("date").ok_or("缺少回放日期")?;
        let clock = params
            .get("time")
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|t| *t < 86_400_000)
            .ok_or("无效回放时间")?;
        crate::replay_buffer::with_day(&base, date, clock, |day| {
            if let Some(kind) = params.get("limits") {
                return day.limit_details(params.get("code").ok_or("缺少 ETF 代码")?, clock, kind);
            }
            if params.get("series").is_some_and(|v| v == "1") {
                return day.series(date, params.get("code").ok_or("缺少 ETF 代码")?, clock);
            }
            let mut result = day.calculate(date, clock);
            if let Some(code) = params.get("code") {
                let units = params
                    .get("units")
                    .and_then(|v| v.parse::<u32>().ok())
                    .filter(|v| *v > 0)
                    .ok_or("申赎单位数应为正整数")?;
                let rows = result["rows"].as_array_mut().unwrap();
                rows.retain(|row| row["ts_code"].as_str() == Some(code.as_str()));
                for row in rows {
                    add_order_totals(row, units);
                    if let Some(config) = params.get("fees") {
                        super::fees::apply(row, config)?;
                    }
                }
            }
            if params.get("details").is_none_or(|v| v != "1") {
                for row in result["rows"].as_array_mut().unwrap() {
                    row["missing_count"] = json!(row["missing"].as_array().unwrap().len());
                    row["missing"].as_array_mut().unwrap().truncate(3);
                }
            }
            Ok(result)
        })
    })
    .await
    .map_err(|e| {
        (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":e.to_string()})),
        )
    })?;
    result.map(Json).map_err(|e| {
        (
            axum::http::StatusCode::BAD_GATEWAY,
            Json(json!({"error":e})),
        )
    })
}

pub(crate) fn number(row: &Value, key: &str) -> Option<f64> {
    row[key]
        .as_f64()
        .or_else(|| row[key].as_str()?.parse().ok())
        .filter(|n| n.is_finite())
}

fn add_order_totals(row: &mut Value, units: u32) {
    for (source, target) in [
        ("adjusted_premium_expected_profit", "order_premium_profit"),
        ("adjusted_discount_expected_profit", "order_discount_profit"),
        ("basket_value", "order_basket_value"),
        ("calculated_cash_component", "order_cash"),
        ("creation_redemption_unit", "order_quantity"),
    ] {
        row[target] = json!(number(row, source).map(|v| v * units as f64));
    }
    row["order_units"] = json!(units);
}
fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or("")
}

// Download to disk and project before decoding: no whole-day Arrow table in memory.
struct TemporaryParquet(PathBuf);
impl TemporaryParquet {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "etf-iopv-{}-{}-{}.parquet",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        File::create_new(&path).map_err(|e| e.to_string())?;
        Ok(Self(path))
    }
}
impl Drop for TemporaryParquet {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn visit(
    client: &QuantStoneClient,
    dataset: &str,
    date: &str,
    fields: &[&str],
    consume: impl FnMut(Value),
) -> Result<(), String> {
    visit_options(
        client,
        dataset,
        &ReadOptions::new().start(date).end(date),
        fields,
        consume,
    )
}

pub(crate) fn visit_options(
    client: &QuantStoneClient,
    dataset: &str,
    options: &ReadOptions,
    fields: &[&str],
    mut consume: impl FnMut(Value),
) -> Result<(), String> {
    super::load_progress::phase(format!("读取 {dataset}"), 0);
    let temp = TemporaryParquet::new()?;
    client
        .download(
            dataset,
            &temp.0,
            &DownloadOptions {
                read: options.clone(),
                ..Default::default()
            },
        )
        .map_err(|e| format!("{dataset}: {e}"))?;
    visit_parquet(
        File::open(&temp.0).map_err(|e| e.to_string())?,
        fields,
        &mut consume,
    )
}

pub(crate) fn visit_parquet(
    file: File,
    fields: &[&str],
    mut consume: impl FnMut(Value),
) -> Result<(), String> {
    visit_parquet_symbol(file, fields, None, &mut consume)
}
pub(crate) fn visit_parquet_symbol(
    file: File,
    fields: &[&str],
    symbol: Option<&str>,
    mut consume: impl FnMut(Value),
) -> Result<(), String> {
    let mut builder = ParquetRecordBatchReaderBuilder::try_new(file).map_err(|e| e.to_string())?;
    super::load_progress::phase(
        "解析行情",
        builder.metadata().file_metadata().num_rows() as u64,
    );
    let indices = fields
        .iter()
        .filter_map(|f| builder.schema().index_of(f).ok())
        .collect::<Vec<_>>();
    let projection = ProjectionMask::roots(builder.parquet_schema(), indices);
    if let Some(symbol) = symbol {
        use arrow_array::{Array, BooleanArray, StringArray};
        use parquet::arrow::arrow_reader::{ArrowPredicateFn, RowFilter};
        let index = builder
            .schema()
            .index_of("symbol")
            .map_err(|e| e.to_string())?;
        let mask = ProjectionMask::roots(builder.parquet_schema(), [index]);
        let symbol = symbol.to_owned();
        let predicate = ArrowPredicateFn::new(mask, move |batch| {
            let values = batch
                .column(0)
                .as_any()
                .downcast_ref::<StringArray>()
                .ok_or_else(|| {
                    arrow_schema::ArrowError::ParseError("symbol 字段不是字符串".into())
                })?;
            Ok(BooleanArray::from(
                (0..values.len())
                    .map(|i| !values.is_null(i) && values.value(i) == symbol)
                    .collect::<Vec<_>>(),
            ))
        });
        builder = builder.with_row_filter(RowFilter::new(vec![Box::new(predicate)]));
    }
    let reader = builder
        .with_projection(projection)
        .with_batch_size(8192)
        .build()
        .map_err(|e| e.to_string())?;
    for batch in reader {
        let batch = batch.map_err(|e| e.to_string())?;
        let mut writer = arrow_json::ArrayWriter::new(Vec::new());
        writer.write(&batch).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
        let rows: Vec<Value> =
            serde_json::from_slice(&writer.into_inner()).map_err(|e| e.to_string())?;
        let count = rows.len();
        for row in rows {
            consume(row);
        }
        super::load_progress::advance(count as u64);
    }
    Ok(())
}

fn adjusted_reference(close: f64, old_factor: f64, current_factor: f64) -> Option<f64> {
    (close > 0. && old_factor > 0. && current_factor > 0.)
        .then_some(close * old_factor / current_factor)
}

fn suspended_reference(
    client: &QuantStoneClient,
    code: &str,
    date: &str,
) -> Result<Option<f64>, String> {
    let mut last: Option<Value> = None;
    visit_options(
        client,
        "tushare.cn.stock.daily",
        &ReadOptions::new().end(date).filter("ts_code", code),
        &["trade_date", "close"],
        |row| {
            if text(&row, "trade_date") < date
                && number(&row, "close").is_some_and(|v| v > 0.)
                && last
                    .as_ref()
                    .is_none_or(|old| text(old, "trade_date") < text(&row, "trade_date"))
            {
                last = Some(row);
            }
        },
    )?;
    let Some(last) = last else {
        return Ok(None);
    };
    let mut old_factor = None;
    let mut current_factor = None;
    visit_options(
        client,
        "tushare.cn.stock.adj_factor",
        &ReadOptions::new()
            .start(text(&last, "trade_date"))
            .end(date)
            .filter("ts_code", code),
        &["trade_date", "adj_factor"],
        |row| {
            if text(&row, "trade_date") == text(&last, "trade_date") {
                old_factor = number(&row, "adj_factor");
            }
            if text(&row, "trade_date") == date {
                current_factor = number(&row, "adj_factor");
            }
        },
    )?;
    Ok(old_factor.zip(current_factor).and_then(|(old, current)| {
        adjusted_reference(number(&last, "close").unwrap(), old, current)
    }))
}

pub(crate) fn millis(row: &Value) -> Option<u32> {
    let s = if let Some(t) = row["snapshot_time"].as_i64() {
        t.to_string()
    } else {
        text(row, "send_time").replace(['-', ':', 'T', ' '], "")
    };
    let h: u32 = s.get(8..10)?.parse().ok()?;
    let m: u32 = s.get(10..12)?.parse().ok()?;
    let sec: u32 = s.get(12..14)?.parse().ok()?;
    let fraction = s.get(14..).unwrap_or("").strip_prefix('.').unwrap_or("");
    let ms: u32 = format!("{fraction:0<3}").get(..3)?.parse().ok()?;
    (h < 24 && m < 60 && sec < 60).then_some((h * 3600 + m * 60 + sec) * 1000 + ms)
}

#[derive(Default)]
struct Prices {
    limits: Option<(f64, f64)>,
    reference: Option<f64>,
    ticks: Vec<(u32, f64)>,
    has_feed: bool,
}
impl Prices {
    fn limit_state(&self, clock: u32) -> Option<(bool, bool)> {
        let (up, down) = self.limits?;
        let index = self.ticks.partition_point(|(time, _)| *time <= clock);
        let last = self.ticks.get(index.checked_sub(1)?)?.1;
        // Compare in price units, avoiding binary floating point differences.
        let units = |value: f64| (value * 1_000_000.).round() as i64;
        Some((units(last) == units(up), units(last) == units(down)))
    }
    fn at(&self, clock: u32, suspended: bool) -> Option<f64> {
        let index = self.ticks.partition_point(|(time, _)| *time <= clock);
        if index > 0 {
            Some(self.ticks[index - 1].1)
        } else if self.has_feed || suspended {
            self.reference
        } else {
            None
        }
    }
}

struct Fund {
    code: String,
    units: Option<f64>,
    cash: Option<f64>,
    basket: Vec<Value>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Quote {
    volume: Option<f64>,
    bid: Option<f64>,
    ask: Option<f64>,
    last: Option<f64>,
    has_trades: bool,
    pre_close: Option<f64>,
}
#[derive(Default)]
struct Quotes(Vec<(u32, u64, Quote)>);
impl Quotes {
    fn at(&self, clock: u32) -> Option<Quote> {
        let index = self.0.partition_point(|(time, _, _)| *time <= clock);
        index.checked_sub(1).map(|i| self.0[i].2)
    }
}

fn profits(
    iopv: Option<f64>,
    units: Option<f64>,
    quote: Option<Quote>,
) -> (Option<f64>, Option<f64>) {
    let basis = iopv.zip(units);
    (
        basis
            .zip(quote.and_then(|q| q.bid))
            .map(|((value, units), bid)| (bid - value) * units),
        basis
            .zip(quote.and_then(|q| q.ask))
            .map(|((value, units), ask)| (value - ask) * units),
    )
}

fn premium_rate(price: Option<f64>, iopv: Option<f64>) -> Option<f64> {
    price
        .filter(|v| v.is_finite() && *v > 0.)
        .zip(iopv.filter(|v| v.is_finite() && *v > 0.))
        .map(|(price, iopv)| (price / iopv - 1.) * 100.)
}

// Both price and percentage axes use the same previous-close baseline.
fn chart_axis(points: &[Value], reference: Option<f64>) -> Vec<Value> {
    let values: Vec<f64> = points
        .iter()
        .flat_map(|p| [p["price"].as_f64(), p["iopv"].as_f64()])
        .flatten()
        .collect();
    if values.is_empty() && reference.is_none() {
        return vec![];
    }
    let low = values
        .iter()
        .copied()
        .reduce(f64::min)
        .unwrap_or(reference.unwrap_or(0.));
    let high = values
        .iter()
        .copied()
        .reduce(f64::max)
        .unwrap_or(reference.unwrap_or(1.));
    let (min, max) = if let Some(base) = reference {
        let span = (high - base)
            .abs()
            .max((low - base).abs())
            .max(base * 0.001)
            * 1.1;
        (base - span, base + span)
    } else {
        let pad = ((high - low) * 0.1).max(high * 0.0001);
        (low - pad, high + pad)
    };
    (0..=4)
        .map(|i| {
            let price = min + (max - min) * i as f64 / 4.;
            json!({"price":price,"percent":reference.map(|base| (price / base - 1.) * 100.)})
        })
        .collect()
}

pub(crate) struct Day {
    funds: Vec<Fund>,
    prices: HashMap<String, Prices>,
    quotes: HashMap<String, Quotes>,
    suspended: HashSet<String>,
    errors: Vec<String>,
}

impl Day {
    pub(crate) fn load(base: &str, date: &str) -> Result<Self, String> {
        let client = QuantStoneClient::new(base).map_err(|e| e.to_string())?;
        let mut pcfs: HashMap<String, Value> = HashMap::new();
        let mut baskets: HashMap<String, Vec<Value>> = HashMap::new();
        let mut errors = vec![];
        for market in ["sh", "sz"] {
            if let Err(e) = visit(
                &client,
                &format!("tushare.cn.etf.etf_bs_{market}_detail"),
                date,
                &[
                    "ts_code",
                    "trade_date",
                    "ann_date",
                    "creation_redemption_unit",
                    "estimated_cash_component",
                ],
                |r| {
                    if text(&r, "ann_date") != date {
                        return;
                    }
                    let code = text(&r, "ts_code").to_owned();
                    if pcfs
                        .get(&code)
                        .is_none_or(|old| text(old, "trade_date") <= text(&r, "trade_date"))
                    {
                        pcfs.insert(code, r);
                    }
                },
            ) {
                errors.push(e);
            }
            if let Err(e) = visit(
                &client,
                &format!("tushare.cn.etf.etf_{market}_cons"),
                date,
                &[
                    "ts_code",
                    "con_code",
                    "con_name",
                    "exchange",
                    "cpr",
                    "rdr",
                    "qty",
                    "sub_flag",
                    "sca",
                    "sub_cc",
                    "red_cc",
                    "trade_date",
                ],
                |r| {
                    if text(&r, "trade_date") == date {
                        baskets
                            .entry(text(&r, "ts_code").into())
                            .or_default()
                            .push(r);
                    }
                },
            ) {
                errors.push(e);
            }
        }
        let funds: Vec<_> = pcfs
            .into_iter()
            .map(|(code, pcf)| Fund {
                units: number(&pcf, "creation_redemption_unit").filter(|n| *n > 0.),
                cash: number(&pcf, "estimated_cash_component"),
                basket: baskets.remove(&code).unwrap_or_default(),
                code,
            })
            .collect();
        let mut prices: HashMap<String, Prices> = HashMap::new();
        for fund in &funds {
            for r in &fund.basket {
                if number(r, "qty").is_some_and(|q| q > 0.) {
                    prices.entry(text(r, "con_code").into()).or_default();
                }
            }
        }
        if let Err(e) = visit(
            &client,
            "tushare.cn.stock.stk_limit",
            date,
            &["ts_code", "trade_date", "up_limit", "down_limit"],
            |r| {
                if text(&r, "trade_date") != date {
                    return;
                }
                if let Some(p) = prices.get_mut(text(&r, "ts_code")) {
                    p.limits = number(&r, "up_limit")
                        .zip(number(&r, "down_limit"))
                        .filter(|(up, down)| *down > 0. && *up > *down);
                }
            },
        ) {
            errors.push(e);
        }
        // daily.pre_close is the ex-rights reference, not today's close or a historical adjusted series.
        if let Err(e) = visit(
            &client,
            "tushare.cn.stock.daily",
            date,
            &["ts_code", "pre_close"],
            |r| {
                if let Some(p) = prices.get_mut(text(&r, "ts_code")) {
                    p.reference = number(&r, "pre_close").filter(|v| *v > 0.);
                }
            },
        ) {
            errors.push(e);
        }
        let mut suspended = HashSet::new();
        if let Err(e) = visit(
            &client,
            "tushare.cn.stock.suspend_d",
            date,
            &["ts_code", "suspend_type", "suspend_timing"],
            |r| {
                if text(&r, "suspend_type") == "S" && text(&r, "suspend_timing").is_empty() {
                    suspended.insert(text(&r, "ts_code").to_owned());
                }
            },
        ) {
            errors.push(e);
        }
        // Suspended stocks have no daily bar: adjust their last actual close to today's basis.
        for code in &suspended {
            if let Some(p) = prices.get_mut(code) {
                if p.reference.is_none() {
                    match suspended_reference(&client, code, date) {
                        Ok(reference) => p.reference = reference,
                        Err(e) => errors.push(format!("{code}: {e}")),
                    }
                }
            }
        }
        if let Some(error) = errors
            .iter()
            .find(|e| e.contains("无法访问 QuantStone API") || e.contains("error sending request"))
        {
            return Err(error.clone());
        }
        let quotes = funds
            .iter()
            .map(|f| (f.code.clone(), Quotes::default()))
            .collect();
        Ok(Self {
            funds,
            prices,
            quotes,
            suspended,
            errors,
        })
    }

    pub(crate) fn append_chunk(
        &mut self,
        chunk: &crate::replay_buffer::Chunk,
    ) -> Result<(), String> {
        let price_checkpoint: HashMap<_, _> = self
            .prices
            .iter()
            .map(|(c, p)| (c.clone(), (p.ticks.len(), p.has_feed)))
            .collect();
        let quote_checkpoint: HashMap<_, _> = self
            .quotes
            .iter()
            .map(|(c, q)| (c.clone(), q.0.len()))
            .collect();
        let errors_before = self.errors.len();
        let prices = &mut self.prices;
        let quotes = &mut self.quotes;
        let errors = &mut self.errors;
        for market in ["sh", "sz"] {
            let mut raw: HashMap<String, Vec<(u32, u64, Option<f64>, bool)>> = HashMap::new();
            if let Err(e) = crate::replay_buffer::visit_chunk(
                chunk,
                &format!("zhongtai.cn.stock.l2_depth.{market}"),
                &[
                    "symbol",
                    "snapshot_time",
                    "send_time",
                    "last_px",
                    "pre_close_px",
                    "total_volume_trade",
                    "source_row_no",
                    "base_source_row_no",
                ],
                |r| {
                    let code = format!("{}.{}", text(&r, "symbol"), market.to_uppercase());
                    if prices.contains_key(&code) {
                        if let Some(time) = millis(&r) {
                            raw.entry(code).or_default().push((
                                time,
                                number(&r, "source_row_no")
                                    .or_else(|| number(&r, "base_source_row_no"))
                                    .unwrap_or(0.) as u64,
                                number(&r, "last_px").filter(|v| *v > 0.),
                                number(&r, "total_volume_trade").is_some_and(|v| v > 0.),
                            ));
                        }
                    }
                },
            ) {
                errors.push(e);
            }
            super::load_progress::phase("构建股票行情缓存", raw.len() as u64);
            for (code, mut rows) in raw {
                super::load_progress::advance(1);
                rows.sort_by_key(|r| (r.0, r.1));
                let p = prices.get_mut(&code).unwrap();
                p.has_feed = true;
                let mut traded = !p.ticks.is_empty();
                for (time, _, price, has_trades) in rows {
                    if has_trades {
                        traded = true;
                    }
                    if traded {
                        if let Some(px) = price {
                            if p.ticks.last().is_none_or(|(_, old)| *old != px) {
                                p.ticks.push((time, px));
                            }
                        }
                    }
                }
            }
        }
        for market in ["sh", "sz"] {
            let result = crate::replay_buffer::visit_chunk(
                chunk,
                &format!("zhongtai.cn.etf.l2_depth.{market}"),
                &[
                    "symbol",
                    "snapshot_time",
                    "send_time",
                    "bid_price_1",
                    "offer_price_1",
                    "last_px",
                    "pre_close_px",
                    "total_volume_trade",
                    "source_row_no",
                    "base_source_row_no",
                ],
                |r| {
                    let code = format!("{}.{}", text(&r, "symbol"), market.to_uppercase());
                    if let (Some(series), Some(time)) = (quotes.get_mut(&code), millis(&r)) {
                        series.0.push((
                            time,
                            number(&r, "source_row_no")
                                .or_else(|| number(&r, "base_source_row_no"))
                                .unwrap_or(0.) as u64,
                            Quote {
                                bid: number(&r, "bid_price_1").filter(|v| *v > 0.),
                                ask: number(&r, "offer_price_1").filter(|v| *v > 0.),
                                pre_close: number(&r, "pre_close_px").filter(|v| *v > 0.),
                                last: number(&r, "last_px").filter(|v| *v > 0.),
                                volume: number(&r, "total_volume_trade"),
                                has_trades: number(&r, "total_volume_trade")
                                    .is_some_and(|v| v > 0.),
                            },
                        ));
                    }
                },
            );
            if let Err(e) = result {
                errors.push(e);
            }
        }
        super::load_progress::phase("构建 ETF 行情缓存", quotes.len() as u64);
        for series in quotes.values_mut() {
            super::load_progress::advance(1);
            series.0.sort_by_key(|r| (r.0, r.1));
            let mut traded = false;
            let mut last = None;
            for (_, _, quote) in &mut series.0 {
                traded |= quote.has_trades;
                if traded && quote.last.is_some() {
                    last = quote.last;
                }
                quote.last = last;
            }
        }
        if let Some(error) = errors[errors_before..]
            .iter()
            .find(|e| !crate::replay_buffer::missing(e))
            .cloned()
        {
            for (code, (len, has_feed)) in price_checkpoint {
                let p = prices.get_mut(&code).unwrap();
                p.ticks.truncate(len);
                p.has_feed = has_feed;
            }
            for (code, len) in quote_checkpoint {
                quotes.get_mut(&code).unwrap().0.truncate(len);
            }
            errors.truncate(errors_before);
            return Err(error);
        }
        errors.sort();
        errors.dedup();
        Ok(())
    }

    pub(crate) fn volume(&self, code: &str, clock: u32) -> Option<(u32, f64)> {
        let quotes = &self.quotes.get(code)?.0;
        let index = quotes
            .partition_point(|(time, _, _)| *time <= clock)
            .checked_sub(1)?;
        Some((quotes[index].0, quotes[index].2.volume?))
    }

    fn series(&self, date: &str, code: &str, clock: u32) -> Result<Value, String> {
        let fund = self
            .funds
            .iter()
            .find(|f| f.code == code)
            .ok_or("该 ETF 缺少当日 PCF")?;
        let mut times: Vec<u32> = (34_200_000..=41_400_000)
            .step_by(60_000)
            .chain((46_800_000..=54_000_000).step_by(60_000))
            .filter(|t| *t <= clock)
            .collect();
        if ((34_200_000..=41_400_000).contains(&clock)
            || (46_800_000..=54_000_000).contains(&clock))
            && times.last() != Some(&clock)
        {
            times.push(clock);
        }
        let points: Vec<_> = times
            .into_iter()
            .map(|time| {
                let value = if fund.basket.is_empty() {
                    None
                } else {
                    fund.basket
                        .iter()
                        .map(|r| {
                            let code = text(r, "con_code");
                            component(
                                r,
                                self.prices
                                    .get(code)
                                    .and_then(|p| p.at(time, self.suspended.contains(code))),
                            )
                            .ok()
                        })
                        .sum::<Option<f64>>()
                };
                let iopv = value
                    .zip(fund.cash)
                    .zip(fund.units)
                    .map(|((v, c), u)| (v + c) / u);
                let last = self
                    .quotes
                    .get(code)
                    .and_then(|q| q.at(time))
                    .and_then(|q| q.last);
                json!({"time":time,"price":last,"iopv":iopv,"premium_rate":premium_rate(last, iopv)})
            })
            .collect();
        let reference = self
            .quotes
            .get(code)
            .and_then(|q| q.at(clock))
            .and_then(|q| q.pre_close);
        let axis = chart_axis(&points, reference);
        Ok(
            json!({"code":code,"date":date,"time":clock,"points":points,"pre_close":reference,"axis":axis}),
        )
    }

    pub(crate) fn is_suspended(&self, code: &str) -> bool {
        self.suspended.contains(code)
    }
    pub(crate) fn suspension_reference(&self, code: &str) -> Option<f64> {
        self.suspended
            .contains(code)
            .then(|| self.prices.get(code)?.reference)
            .flatten()
    }
    pub(crate) fn upper_limit(&self, code: &str) -> Option<f64> {
        self.prices.get(code)?.limits.map(|v| v.0)
    }
    pub(crate) fn signal(&self, code: &str, clock: u32) -> Option<f64> {
        let f = self.funds.iter().find(|f| f.code == code)?;
        if f.basket.is_empty() {
            return None;
        }
        let mut value = 0.;
        for r in &f.basket {
            let code = text(r, "con_code");
            value += component(
                r,
                self.prices
                    .get(code)
                    .and_then(|p| p.at(clock, self.suspended.contains(code))),
            )
            .ok()?;
        }
        premium_rate(
            self.quotes.get(code)?.at(clock)?.last,
            Some((value + f.cash?) / f.units?),
        )
    }
    fn limit_details(&self, code: &str, clock: u32, kind: &str) -> Result<Value, String> {
        if !["up", "down", "suspended", "unknown"].contains(&kind) {
            return Err("未知分类".into());
        }
        let fund = self
            .funds
            .iter()
            .find(|f| f.code == code)
            .ok_or("缺少 ETF 篮子")?;
        let mut seen = HashSet::new();
        let rows: Vec<_> = fund
            .basket
            .iter()
            .filter_map(|r| {
                let code = text(r, "con_code");
                if !number(r, "qty").is_some_and(|q| q > 0.)
                    || code.is_empty()
                    || !seen.insert(code)
                {
                    return None;
                }
                let p = self.prices.get(code);
                let state = p.and_then(|p| p.limit_state(clock));
                let suspended = self.suspended.contains(code);
                let matches = if suspended {
                    kind == "suspended"
                } else {
                    match kind {
                        "up" => state.is_some_and(|s| s.0),
                        "down" => state.is_some_and(|s| s.1),
                        "unknown" => state.is_none(),
                        _ => false,
                    }
                };
                if !matches {
                    return None;
                }
                let mut row = r.clone();
                row["last"] = json!(p.and_then(|p| {
                    p.ticks
                        .iter()
                        .rev()
                        .find(|(t, _)| *t <= clock)
                        .map(|(_, v)| *v)
                }));
                row["up_limit"] = json!(p.and_then(|p| p.limits.map(|v| v.0)));
                row["down_limit"] = json!(p.and_then(|p| p.limits.map(|v| v.1)));
                row["reference"] = json!(p.and_then(|p| p.reference));
                row["reason"] = json!(if suspended {
                    "全日停牌"
                } else if p.and_then(|p| p.limits).is_none() {
                    "缺少涨跌停价"
                } else if state.is_none() {
                    "当前时刻无成交价"
                } else {
                    ""
                });
                Some(row)
            })
            .collect();
        Ok(json!({"code":code,"time":clock,"rows":rows}))
    }
    fn calculate(&self, date: &str, clock: u32) -> Value {
        let prices: HashMap<_, _> = self
            .prices
            .iter()
            .map(|(code, p)| (code.as_str(), p.at(clock, self.suspended.contains(code))))
            .collect();
        let rows: Vec<_> = self.funds.iter().map(|f| {
            let mut seen = HashSet::new();
            let (mut limit_up, mut limit_down, mut limit_unknown, mut limit_suspended) = (0, 0, 0, 0);
            for r in &f.basket {
                let code = text(r, "con_code");
                if !number(r, "qty").is_some_and(|qty| qty > 0.) || code.is_empty() || !seen.insert(code) { continue; }
                if self.suspended.contains(code) { limit_suspended += 1; continue; }
                match self.prices.get(code).and_then(|p| p.limit_state(clock)) {
                    Some((up, down)) => { limit_up += usize::from(up); limit_down += usize::from(down); }
                    None => limit_unknown += 1,
                }
            }
            let mut missing = vec![];
            let mut value = 0.;
            let mut physical = Some(0.);
            for r in &f.basket {
                let code = text(r,"con_code");
                match component(r, prices.get(code).copied().flatten()) {
                    Ok(v) => { value += v; if !text(r,"sub_flag").ends_with("必须") { physical = physical.map(|p| p + v); } },
                    Err(reason) => { if !text(r,"sub_flag").ends_with("必须") { physical = None; } missing.push(json!({"code":code,"reason":reason})); },
                }
            }
            let iopv = if missing.is_empty() && !f.basket.is_empty() { f.units.zip(f.cash).map(|(u,c)| (value+c)/u) } else { None };
            // For now, the estimated cash component is the published premarket value.
            let estimated_cash = f.cash;
            let adjusted_iopv = if missing.is_empty() && !f.basket.is_empty() { f.units.zip(estimated_cash).map(|(u,c)| (value+c)/u) } else { None };
            let quote = self.quotes.get(&f.code).and_then(|q| q.at(clock));
            let (premium, discount) = profits(iopv, f.units, quote);
            let (adjusted_premium, adjusted_discount) = profits(adjusted_iopv, f.units, quote);
            json!({"ts_code":f.code,"basket_limit_up":if f.basket.is_empty(){None}else{Some(limit_up)},"basket_limit_down":if f.basket.is_empty(){None}else{Some(limit_down)},"basket_limit_unknown":limit_unknown,"basket_limit_suspended":limit_suspended,"calculated_iopv":iopv,"adjusted_iopv":adjusted_iopv,
                "premium_rate":premium_rate(quote.and_then(|q|q.last), iopv),
                "calculated_cash_component":estimated_cash,"premarket_cash_component":f.cash,
                "premium_expected_profit":premium,"discount_expected_profit":discount,
                "adjusted_premium_expected_profit":adjusted_premium,"adjusted_discount_expected_profit":adjusted_discount,
                "bid_price_1":quote.and_then(|q|q.bid),"offer_price_1":quote.and_then(|q|q.ask),
                "creation_redemption_unit":f.units,"physical_basket_value":if f.basket.is_empty(){None}else{physical},
                "basket_value":if iopv.is_some(){Some(value)}else{None},"missing":missing,"status":if f.basket.is_empty(){"缺少当日篮子"}else if f.units.is_none()||f.cash.is_none(){"缺少申赎单位或现金差额"}else if iopv.is_none(){"缺少成分估值"}else{"ok"}})
        }).collect();
        json!({"date":date,"time":clock,"rows":rows,"errors":self.errors})
    }
}

fn component(row: &Value, price: Option<f64>) -> Result<f64, &'static str> {
    let flag = text(row, "sub_flag");
    if flag.ends_with("必须") {
        if let Some(v) = number(row, "sca") {
            return Ok(v);
        }
        return match (number(row, "sub_cc"), number(row, "red_cc")) {
            (Some(a), Some(b)) if a == b => Ok(a),
            _ => Err("缺少一致的固定替代金额"),
        };
    }
    if !["允许", "禁止", "退补", "深市或京市退补", "港市退补"].contains(&flag) {
        return Err("未支持的现金替代标志");
    }
    let qty = number(row, "qty").ok_or("缺少成分数量")?;
    if qty == 0. {
        return Ok(0.);
    }
    price.map(|p| qty * p).ok_or("缺少成分价格")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    #[test]
    fn incremental_chunks_match_full_history_and_symbol_projection() {
        use arrow_array::{Float64Array, Int64Array, RecordBatch, StringArray};
        use arrow_schema::{DataType, Field, Schema};
        use parquet::arrow::ArrowWriter;
        fn chunk(times: Vec<i64>, values: Vec<f64>) -> crate::replay_buffer::Chunk {
            let file = TemporaryParquet::new().unwrap();
            let schema = Arc::new(Schema::new(vec![
                Field::new("symbol", DataType::Utf8, false),
                Field::new("snapshot_time", DataType::Int64, false),
                Field::new("last_px", DataType::Float64, false),
                Field::new("total_volume_trade", DataType::Float64, false),
            ]));
            let n = times.len();
            let batch = RecordBatch::try_new(
                schema.clone(),
                vec![
                    Arc::new(StringArray::from(vec!["A"; n])),
                    Arc::new(Int64Array::from(times)),
                    Arc::new(Float64Array::from(values)),
                    Arc::new(Float64Array::from(vec![1.; n])),
                ],
            )
            .unwrap();
            let mut writer =
                ArrowWriter::try_new(File::create(&file.0).unwrap(), schema, None).unwrap();
            writer.write(&batch).unwrap();
            writer.close().unwrap();
            let path = file.0.clone();
            std::mem::forget(file);
            crate::replay_buffer::Chunk::fixture(0, 54_000_001, path)
        }
        fn day() -> Day {
            Day {
                funds: vec![Fund {
                    code: "A.SH".into(),
                    units: Some(100.),
                    cash: Some(0.),
                    basket: vec![json!({"con_code":"A.SH","qty":100,"sub_flag":"允许"})],
                }],
                prices: HashMap::from([("A.SH".into(), Prices::default())]),
                quotes: HashMap::from([("A.SH".into(), Quotes::default())]),
                suspended: HashSet::new(),
                errors: vec![],
            }
        }
        let first = chunk(vec![20251113093000, 20251113093459], vec![10., 11.]);
        let second = chunk(vec![20251113093500, 20251113093959], vec![12., 13.]);
        let whole = chunk(
            vec![
                20251113093000,
                20251113093459,
                20251113093500,
                20251113093959,
            ],
            vec![10., 11., 12., 13.],
        );
        let mut incremental = day();
        incremental.append_chunk(&first).unwrap();
        let before = incremental.calculate("2025-11-13", 34_200_000);
        incremental.append_chunk(&second).unwrap();
        let mut full = day();
        full.append_chunk(&whole).unwrap();
        for clock in [34_200_000, 34_499_000, 34_500_000, 34_799_000, 34_200_000] {
            assert_eq!(
                incremental.calculate("2025-11-13", clock),
                full.calculate("2025-11-13", clock)
            );
        }
        assert_eq!(before, incremental.calculate("2025-11-13", 34_200_000));
        assert_eq!(incremental.prices["A.SH"].ticks.len(), 4);
        let mut rows = vec![];
        crate::replay_buffer::visit_symbol(
            &first,
            "zhongtai.cn.stock.l2_depth.sh",
            &["last_px"],
            "A",
            |r| rows.push(r),
        )
        .unwrap();
        assert_eq!(rows.len(), 2);
        crate::replay_buffer::visit_symbol(
            &first,
            "zhongtai.cn.stock.l2_depth.sh",
            &["last_px"],
            "B",
            |_| panic!("symbol filter leaked"),
        )
        .unwrap();
    }
    #[test]
    fn order_totals_scale_values_without_changing_per_unit_estimates() {
        let mut row = json!({"adjusted_premium_expected_profit":12.5,"adjusted_discount_expected_profit":-20.,"basket_value":100.,"calculated_cash_component":-2.,"creation_redemption_unit":10.});
        add_order_totals(&mut row, 3);
        assert_eq!(row["order_premium_profit"], 37.5);
        assert_eq!(row["order_discount_profit"], -60.);
        assert_eq!(row["order_basket_value"], 300.);
        assert_eq!(row["order_cash"], -6.);
        assert_eq!(row["order_quantity"], 30.);
        assert_eq!(row["adjusted_premium_expected_profit"], 12.5);
        row["basket_value"] = Value::Null;
        add_order_totals(&mut row, 2);
        assert!(row["order_basket_value"].is_null());
    }
    #[test]
    fn parquet_reader_projects_columns_across_batches_and_removes_temporary_file() {
        use arrow_array::{Int64Array, RecordBatch, StringArray};
        use arrow_schema::{DataType, Field, Schema};
        use parquet::arrow::ArrowWriter;
        let temp = TemporaryParquet::new().unwrap();
        let path = temp.0.clone();
        let schema = Arc::new(Schema::new(vec![
            Field::new("price", DataType::Int64, false),
            Field::new("unused_depth", DataType::Utf8, false),
        ]));
        let batch = RecordBatch::try_new(
            schema.clone(),
            vec![
                Arc::new(Int64Array::from_iter_values(0..20_000)),
                Arc::new(StringArray::from(vec!["unused"; 20_000])),
            ],
        )
        .unwrap();
        let mut writer = ArrowWriter::try_new(File::create(&path).unwrap(), schema, None).unwrap();
        writer.write(&batch).unwrap();
        writer.close().unwrap();
        let mut count = 0;
        visit_parquet(
            File::open(&path).unwrap(),
            &["price", "absent_optional_field"],
            |row| {
                assert_eq!(row.as_object().unwrap().len(), 1);
                assert_eq!(row["price"], count);
                count += 1;
            },
        )
        .unwrap();
        assert_eq!(count, 20_000);
        drop(temp);
        assert!(!path.exists());
    }
    #[test]
    fn suspended_reference_uses_current_adjustment_basis() {
        assert_eq!(adjusted_reference(20., 1., 2.), Some(10.));
        assert_eq!(adjusted_reference(20., 2., 2.), Some(20.));
        assert_eq!(adjusted_reference(20., 1., 0.), None);
    }
    #[test]
    fn fixed_cash_is_not_multiplied_and_zero_is_valid() {
        assert_eq!(
            component(&json!({"sub_flag":"必须","qty":200,"sca":123.}), Some(9.)),
            Ok(123.)
        );
        assert_eq!(
            component(&json!({"sub_flag":"深市或京市必须","sca":0}), None),
            Ok(0.)
        );
        assert_eq!(
            component(&json!({"sub_flag":"必须","sub_cc":12,"red_cc":12}), None),
            Ok(12.)
        );
        assert!(component(&json!({"sub_flag":"必须","sub_cc":12,"red_cc":13}), None).is_err());
        assert_eq!(
            component(
                &json!({"sub_flag":"深市或京市退补","qty":100,"sca":999}),
                Some(2.)
            ),
            Ok(200.)
        );
    }
    #[test]
    fn basket_limits_count_unique_components_and_report_unknown() {
        let mut day = Day {
            funds: vec![Fund {
                code: "ETF".into(),
                units: Some(100.),
                cash: Some(0.),
                basket: vec![
                    json!({"con_code":"A","qty":1}),
                    json!({"con_code":"A","qty":2}),
                    json!({"con_code":"B","qty":1,"sub_flag":"必须","sca":9}),
                    json!({"con_code":"C","qty":1}),
                    json!({"con_code":"D","qty":0}),
                ],
            }],
            prices: HashMap::from([
                (
                    "A".into(),
                    Prices {
                        limits: Some((11., 9.)),
                        ticks: vec![(1000, 11.)],
                        ..Default::default()
                    },
                ),
                (
                    "B".into(),
                    Prices {
                        limits: Some((11., 9.)),
                        ticks: vec![(1000, 9.)],
                        ..Default::default()
                    },
                ),
            ]),
            quotes: HashMap::new(),
            suspended: HashSet::new(),
            errors: vec![],
        };
        let result = day.calculate("2025-11-13", 1000);
        assert_eq!(result["rows"][0]["basket_limit_up"], 1);
        let up = day.limit_details(&day.funds[0].code, 1000, "up").unwrap();
        assert_eq!(up["rows"].as_array().unwrap().len(), 1);
        assert_eq!(up["rows"][0]["con_code"], "A");
        assert_eq!(up["rows"][0]["last"], 11.);
        let unknown = day
            .limit_details(&day.funds[0].code, 999, "unknown")
            .unwrap();
        assert_eq!(unknown["rows"].as_array().unwrap().len(), 3);
        assert!(
            day.limit_details(&day.funds[0].code, 1000, "invalid")
                .is_err()
        );
        assert_eq!(result["rows"][0]["basket_limit_down"], 1);
        assert_eq!(result["rows"][0]["basket_limit_unknown"], 1);
        assert_eq!(
            day.calculate("2025-11-13", 999)["rows"][0]["basket_limit_unknown"],
            3
        );
        day.suspended.insert("A".into());
        assert_eq!(
            day.calculate("2025-11-13", 1000)["rows"][0]["basket_limit_suspended"],
            1
        );
        assert_eq!(
            day.limit_details("ETF", 1000, "suspended").unwrap()["rows"][0]["con_code"],
            "A"
        );
        assert_eq!(
            day.limit_details("ETF", 999, "unknown").unwrap()["rows"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            day.calculate("2025-11-13", 1000)["rows"][0]["basket_limit_up"],
            0
        );
    }
    #[test]
    fn price_limits_follow_clock_without_reference_or_future_prices() {
        let mut p = Prices {
            limits: Some((11., 9.)),
            reference: Some(11.),
            ticks: vec![(1000, 11.), (2000, 10.), (3000, 9.)],
            has_feed: true,
        };
        assert_eq!(p.limit_state(999), None);
        assert_eq!(p.limit_state(1000), Some((true, false)));
        assert_eq!(p.limit_state(2000), Some((false, false)));
        assert_eq!(p.limit_state(3000), Some((false, true)));
        assert_eq!(p.limit_state(1500), Some((true, false)));
        p.limits = None;
        assert_eq!(p.limit_state(3000), None);
    }
    #[test]
    fn seeking_never_uses_future_trade_and_suspension_keeps_last_trade() {
        let p = Prices {
            reference: Some(10.),
            ticks: vec![(1000, 11.), (2000, 12.)],
            has_feed: true,
            ..Default::default()
        };
        assert_eq!(p.at(999, false), Some(10.));
        assert_eq!(p.at(1000, false), Some(11.));
        assert_eq!(p.at(3000, true), Some(12.));
        assert_eq!(p.at(1500, false), Some(11.));
        let absent = Prices {
            reference: Some(10.),
            ..Default::default()
        };
        assert_eq!(absent.at(1000, false), None);
        assert_eq!(absent.at(1000, true), Some(10.));
    }
    #[test]
    fn quotes_seek_both_directions_and_keep_missing_sides_missing() {
        let first = Quote {
            bid: Some(3.),
            ask: Some(3.1),
            ..Default::default()
        };
        let last = Quote {
            bid: None,
            ask: Some(3.2),
            ..Default::default()
        };
        let quotes = Quotes(vec![(1000, 1, first), (2000, 2, first), (2000, 3, last)]);
        assert_eq!(quotes.at(999), None);
        assert_eq!(quotes.at(1000), Some(first));
        assert_eq!(quotes.at(2000), Some(last));
        assert_eq!(quotes.at(1500), Some(first));
        let (premium, discount) = profits(Some(2.9), Some(100.), quotes.at(2000));
        assert_eq!(premium, None);
        assert!((discount.unwrap() + 30.).abs() < 1e-10);
        assert_eq!(profits(None, Some(100.), Some(first)), (None, None));
        assert_eq!(profits(Some(2.9), None, Some(first)), (None, None));
        assert_eq!(profits(Some(2.9), Some(100.), None), (None, None));
        let (premium, discount) = profits(Some(3.2), Some(100.), Some(first));
        assert!((premium.unwrap() + 20.).abs() < 1e-10);
        assert!((discount.unwrap() - 10.).abs() < 1e-10);
    }
    #[test]
    fn premium_rate_uses_iopv_and_requires_valid_prices() {
        assert!((premium_rate(Some(1.01), Some(1.)).unwrap() - 1.).abs() < 1e-10);
        assert!((premium_rate(Some(0.99), Some(1.)).unwrap() + 1.).abs() < 1e-10);
        assert_eq!(premium_rate(Some(1.), Some(1.)), Some(0.));
        assert_eq!(premium_rate(None, Some(1.)), None);
        assert_eq!(premium_rate(Some(1.), None), None);
        assert_eq!(premium_rate(Some(1.), Some(0.)), None);
    }
    #[test]
    fn chart_percentage_axis_uses_previous_close() {
        let axis = chart_axis(&[json!({"price":10.2,"iopv":9.9})], Some(10.));
        assert_eq!(axis.len(), 5);
        assert!((axis[2]["price"].as_f64().unwrap() - 10.).abs() < 1e-10);
        assert!(axis[2]["percent"].as_f64().unwrap().abs() < 1e-10);
        assert!((axis[4]["percent"].as_f64().unwrap() - 2.2).abs() < 1e-10);
        assert!(chart_axis(&[json!({"price":10.})], None)[0]["percent"].is_null());
    }
    #[test]
    fn formula_and_missing_component() {
        let mut day = Day {
            funds: vec![Fund {
                code: "test".into(),
                units: Some(100.),
                cash: Some(-10.),
                basket: vec![
                    json!({"sub_flag":"允许","qty":20,"con_code":"A"}),
                    json!({"sub_flag":"必须","sca":100}),
                ],
            }],
            prices: HashMap::from([(
                "A".into(),
                Prices {
                    reference: Some(10.),
                    has_feed: true,
                    ..Default::default()
                },
            )]),
            suspended: HashSet::new(),
            quotes: HashMap::from([(
                "test".into(),
                Quotes(vec![(
                    0,
                    0,
                    Quote {
                        bid: Some(3.),
                        ask: Some(3.1),
                        last: Some(3.),
                        ..Default::default()
                    },
                )]),
            )]),
            errors: vec![],
        };
        assert_eq!(
            day.calculate("2025-11-13", 0)["rows"][0]["calculated_iopv"],
            2.9
        );
        let result = day.calculate("2025-11-13", 0);
        let row = &result["rows"][0];
        assert_eq!(row["physical_basket_value"], 200.);
        assert_eq!(row["calculated_cash_component"], -10.);
        assert_eq!(
            row["premarket_cash_component"],
            row["calculated_cash_component"]
        );
        assert_eq!(row["adjusted_iopv"], row["calculated_iopv"]);
        assert!((row["premium_expected_profit"].as_f64().unwrap() - 10.).abs() < 1e-10);
        assert!((row["discount_expected_profit"].as_f64().unwrap() + 20.).abs() < 1e-10);
        assert_eq!(
            row["premium_expected_profit"],
            row["adjusted_premium_expected_profit"]
        );
        assert_eq!(
            row["discount_expected_profit"],
            row["adjusted_discount_expected_profit"]
        );
        let series = day.series("2025-11-13", "test", 34_290_000).unwrap();
        let points = series["points"].as_array().unwrap();
        assert_eq!(points.len(), 3);
        assert_eq!(points.last().unwrap()["time"], 34_290_000);
        for p in points {
            assert_eq!(
                p["iopv"],
                day.calculate("2025-11-13", p["time"].as_u64().unwrap() as u32)["rows"][0]["calculated_iopv"]
            );
            assert_eq!(p["price"], 3.);
        }
        assert_eq!(
            day.series("2025-11-13", "test", 33_000_000).unwrap()["points"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            day.series("2025-11-13", "test", 45_000_000).unwrap()["points"]
                .as_array()
                .unwrap()
                .len(),
            121
        );
        assert_eq!(
            day.series("2025-11-13", "test", 54_000_000).unwrap()["points"]
                .as_array()
                .unwrap()
                .len(),
            242
        );
        day.prices.clear();
        assert!(
            day.series("2025-11-13", "test", 34_200_000).unwrap()["points"][0]["iopv"].is_null()
        );
        let result = day.calculate("2025-11-13", 0);
        for field in [
            "calculated_iopv",
            "adjusted_iopv",
            "premium_expected_profit",
            "discount_expected_profit",
            "adjusted_premium_expected_profit",
            "adjusted_discount_expected_profit",
        ] {
            assert!(result["rows"][0][field].is_null(), "{field}");
        }
    }
    #[test]
    fn exchange_local_timestamps() {
        assert_eq!(
            millis(&json!({"snapshot_time":20251113093001_i64})),
            Some(34201000)
        );
        assert_eq!(
            millis(&json!({"send_time":"2025-11-13T09:30:01.123"})),
            Some(34201123)
        );
    }
}

// Conversion fees use the same backend valuation and fee basis as the estimate.
pub(crate) fn conversion_fee(
    base: &str,
    date: &str,
    code: &str,
    time: u32,
    units: u64,
    create: bool,
    config: &str,
) -> Result<f64, String> {
    let settings: Value = serde_json::from_str(config).map_err(|_| "费用配置格式错误")?;
    let key = if create { "creation" } else { "redemption" };
    let needs_value = settings[format!("{key}_mode")].as_str().unwrap_or("rate") == "rate"
        && number(&settings, key).is_some_and(|v| v > 0.);
    let mut row = json!({"order_units":units});
    if needs_value {
        row = crate::replay_buffer::with_day(base, date, time, |day| {
            day.calculate(date, time)["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["ts_code"] == code)
                .cloned()
                .ok_or("缺少 ETF 估值".into())
        })?;
        add_order_totals(
            &mut row,
            u32::try_from(units).map_err(|_| "申赎单位数过大")?,
        );
    }
    super::fees::apply(&mut row, config)?;
    number(
        &row,
        if create {
            "fee_creation"
        } else {
            "fee_redemption"
        },
    )
    .ok_or_else(|| "缺少申赎费用估值".into())
}
