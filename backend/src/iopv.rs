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
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

type Slot = Arc<OnceLock<Result<Day, String>>>;
static CACHE: OnceLock<Mutex<HashMap<String, Slot>>> = OnceLock::new();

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
        let key = format!("{base}/{date}");
        let slot = {
            let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
            if params.get("refresh").is_some_and(|v| v == "1")
                && cache.get(&key).is_some_and(|slot| slot.get().is_some())
            {
                cache.remove(&key);
            }
            cache
                .entry(key)
                .or_insert_with(|| Arc::new(OnceLock::new()))
                .clone()
        };
        match slot.get_or_init(|| Day::load(&base, date)) {
            Ok(day) => {
                let mut result = day.calculate(date, clock);
                if params.get("details").is_none_or(|v| v != "1") {
                    for row in result["rows"].as_array_mut().unwrap() {
                        row["missing_count"] = json!(row["missing"].as_array().unwrap().len());
                        row["missing"].as_array_mut().unwrap().truncate(3);
                    }
                }
                Ok(result)
            }
            Err(e) => Err(e.clone()),
        }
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

fn visit_parquet(
    file: File,
    fields: &[&str],
    mut consume: impl FnMut(Value),
) -> Result<(), String> {
    let builder = ParquetRecordBatchReaderBuilder::try_new(file).map_err(|e| e.to_string())?;
    let indices = fields
        .iter()
        .filter_map(|f| builder.schema().index_of(f).ok())
        .collect::<Vec<_>>();
    let projection = ProjectionMask::roots(builder.parquet_schema(), indices);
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
        for row in rows {
            consume(row);
        }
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
    reference: Option<f64>,
    ticks: Vec<(u32, f64)>,
    has_feed: bool,
}
impl Prices {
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
struct Day {
    funds: Vec<Fund>,
    prices: HashMap<String, Prices>,
    suspended: HashSet<String>,
    errors: Vec<String>,
}

impl Day {
    fn load(base: &str, date: &str) -> Result<Self, String> {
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
                if !text(r, "sub_flag").ends_with("必须") && number(r, "qty") != Some(0.) {
                    prices.entry(text(r, "con_code").into()).or_default();
                }
            }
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
        for market in ["sh", "sz"] {
            let mut raw: HashMap<String, Vec<(u32, u64, Option<f64>, bool)>> = HashMap::new();
            if let Err(e) = visit(
                &client,
                &format!("zhongtai.cn.stock.l2_depth.{market}"),
                date,
                &[
                    "symbol",
                    "snapshot_time",
                    "send_time",
                    "last_px",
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
            for (code, mut rows) in raw {
                rows.sort_by_key(|r| (r.0, r.1));
                let p = prices.get_mut(&code).unwrap();
                p.has_feed = true;
                let mut traded = false;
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
        Ok(Self {
            funds,
            prices,
            suspended,
            errors,
        })
    }

    fn calculate(&self, date: &str, clock: u32) -> Value {
        let prices: HashMap<_, _> = self
            .prices
            .iter()
            .map(|(code, p)| (code.as_str(), p.at(clock, self.suspended.contains(code))))
            .collect();
        let rows: Vec<_> = self.funds.iter().map(|f| {
            let mut missing = vec![];
            let mut value = 0.;
            for r in &f.basket {
                let code = text(r,"con_code");
                match component(r, prices.get(code).copied().flatten()) {
                    Ok(v) => value += v,
                    Err(reason) => missing.push(json!({"code":code,"reason":reason})),
                }
            }
            let iopv = if missing.is_empty() && !f.basket.is_empty() { f.units.zip(f.cash).map(|(u,c)| (value+c)/u) } else { None };
            json!({"ts_code":f.code,"calculated_iopv":iopv,"premarket_cash_component":f.cash,"basket_value":if iopv.is_some(){Some(value)}else{None},"missing":missing,"status":if f.basket.is_empty(){"缺少当日篮子"}else if f.units.is_none()||f.cash.is_none(){"缺少申赎单位或现金差额"}else if iopv.is_none(){"缺少成分估值"}else{"ok"}})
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
    fn seeking_never_uses_future_trade_and_suspension_keeps_last_trade() {
        let p = Prices {
            reference: Some(10.),
            ticks: vec![(1000, 11.), (2000, 12.)],
            has_feed: true,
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
            errors: vec![],
        };
        assert_eq!(
            day.calculate("2025-11-13", 0)["rows"][0]["calculated_iopv"],
            2.9
        );
        day.prices.clear();
        assert!(day.calculate("2025-11-13", 0)["rows"][0]["calculated_iopv"].is_null());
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
