//! Secondary-market turnover comparison only; never reports remaining creation/redemption quota.
use crate::iopv::{millis, number, visit_options};
use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
};
use quantstone_sdk::{QuantStoneClient, ReadOptions};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

type Slot = Arc<OnceLock<Result<Inputs, String>>>;
static CACHE: OnceLock<Mutex<HashMap<String, Slot>>> = OnceLock::new();
const WARNING_RATIO: f64 = 0.9;

pub async fn query(
    State(base): State<String>,
    Query(params): Query<HashMap<String, String>>,
) -> crate::ApiResult {
    let result = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let date = params.get("date").ok_or("缺少日期")?;
        let code = params.get("code").ok_or("缺少 ETF 代码")?;
        let clock = params
            .get("time")
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|t| *t < 86_400_000)
            .ok_or("无效回放时间")?;
        let units = params
            .get("units")
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|v| *v > 0)
            .ok_or("申赎单位数应为正整数")?;
        let key = format!("{base}/{date}/{code}");
        let slot = {
            let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
            if params.get("refresh").is_some_and(|v| v == "1")
                && cache.get(&key).is_some_and(|s| s.get().is_some())
            {
                cache.remove(&key);
            }
            cache
                .entry(key)
                .or_insert_with(|| Arc::new(OnceLock::new()))
                .clone()
        };
        let inputs = slot
            .get_or_init(|| Inputs::load(&base, date, code))
            .as_ref()
            .map_err(Clone::clone)?;
        Ok(inputs.calculate(code, date, clock, units))
    })
    .await
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":e.to_string()})),
        )
    })?;
    result
        .map(Json)
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error":e}))))
}

struct Inputs {
    pcf: Value,
    volumes: Vec<(u32, u64, f64)>,
    source_error: Option<String>,
}
impl Inputs {
    fn load(base: &str, date: &str, code: &str) -> Result<Self, String> {
        let market = if code.ends_with(".SH") {
            "sh"
        } else if code.ends_with(".SZ") {
            "sz"
        } else {
            return Err("不支持的 ETF 市场".into());
        };
        let client = QuantStoneClient::new(base).map_err(|e| e.to_string())?;
        let mut pcf = Value::Null;
        visit_options(
            &client,
            &format!("tushare.cn.etf.etf_bs_{market}_detail"),
            &ReadOptions::new()
                .start(date)
                .end(date)
                .filter("ts_code", code),
            &[
                "ann_date",
                "trade_date",
                "creation_limit",
                "redemption_limit",
                "creation_redemption_unit",
                "estimated_cash_component",
            ],
            |row| {
                if row["ann_date"].as_str() == Some(date)
                    && (pcf.is_null() || row["trade_date"].as_str() >= pcf["trade_date"].as_str())
                {
                    pcf = row;
                }
            },
        )?;
        let mut volumes = vec![];
        let source_error = visit_options(
            &client,
            &format!("zhongtai.cn.etf.l2_depth.{market}"),
            &ReadOptions::new()
                .start(date)
                .end(date)
                .filter("symbol", code.split('.').next().unwrap()),
            &[
                "snapshot_time",
                "send_time",
                "total_volume_trade",
                "source_row_no",
                "base_source_row_no",
            ],
            |row| {
                if let (Some(time), Some(volume)) = (
                    millis(&row),
                    number(&row, "total_volume_trade").filter(|v| *v >= 0.),
                ) {
                    let sequence = number(&row, "source_row_no")
                        .or_else(|| number(&row, "base_source_row_no"))
                        .unwrap_or(0.) as u64;
                    volumes.push((time, sequence, volume));
                }
            },
        )
        .err();
        // A failed partial load must not masquerade as complete turnover history.
        if source_error.is_some() {
            volumes.clear();
        }
        volumes.sort_by_key(|(time, seq, _)| (*time, *seq));
        Ok(Self {
            pcf,
            volumes,
            source_error,
        })
    }
    fn calculate(&self, code: &str, date: &str, clock: u32, units: u32) -> Value {
        let index = self.volumes.partition_point(|(time, _, _)| *time <= clock);
        let latest = index.checked_sub(1).map(|i| self.volumes[i]);
        let volume = latest.map(|v| v.2);
        json!({"code":code,"date":date,"time":clock,"units":units,"basis":"secondary_market_turnover_estimate","warning_threshold_percent":WARNING_RATIO*100.,
            "volume":volume,"volume_time":latest.map(|v|v.0),
            "creation":compare(&self.pcf["creation_limit"],volume),"redemption":compare(&self.pcf["redemption_limit"],volume),
            "quantity":number(&self.pcf,"creation_redemption_unit").map(|v|v*units as f64),
            "cash":number(&self.pcf,"estimated_cash_component").map(|v|v*units as f64),
            "source_error":self.source_error})
    }
}

fn compare(raw: &Value, volume: Option<f64>) -> Value {
    let text = raw
        .as_str()
        .map(str::trim)
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if raw.is_number() {
                raw.to_string()
            } else {
                String::new()
            }
        });
    let amount = text
        .replace([',', '，'], "")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.);
    // Both SH/SZ PCF definitions specify zero as no quantity control; permissions remain separate.
    let unlimited = amount == Some(0.) || text.contains("不限") || text == "无上限";
    let limit = amount.filter(|v| *v > 0.);
    let ratio = if unlimited {
        None
    } else {
        limit.zip(volume).map(|(l, v)| v / l)
    };
    let (status, label) = if unlimited {
        ("unlimited", "不限额")
    } else if limit.is_none() || volume.is_none() {
        ("unknown", "—")
    } else if ratio.unwrap() >= 1. {
        ("reached", "成交量已达到上限")
    } else if ratio.unwrap() >= WARNING_RATIO {
        ("near", "成交量接近上限")
    } else {
        ("normal", "未触发")
    };
    json!({"raw_limit":raw,"limit":limit,"unlimited":unlimited,"comparison_percent":ratio.map(|r|r*100.),"status":status,"label":label})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn threshold_boundaries_and_special_limits() {
        for (v, status) in [
            (89., "normal"),
            (90., "near"),
            (99., "near"),
            (100., "reached"),
            (120., "reached"),
        ] {
            assert_eq!(compare(&json!("100.0"), Some(v))["status"], status);
        }
        assert_eq!(
            compare(&json!("0.0"), Some(1_000_000.))["status"],
            "unlimited"
        );
        assert_eq!(compare(&json!("不限额"), None)["status"], "unlimited");
        assert_eq!(compare(&Value::Null, Some(100.))["status"], "unknown");
        assert_eq!(compare(&json!("100"), None)["status"], "unknown");
        assert_eq!(compare(&json!("1,000"), Some(900.))["status"], "near");
    }
    #[test]
    fn replay_uses_latest_cumulative_volume_without_summing_or_future_rows() {
        let data = Inputs {
            pcf: json!({"creation_limit":"100","redemption_limit":"200","creation_redemption_unit":10,"estimated_cash_component":-2}),
            volumes: vec![
                (1000, 1, 30.),
                (2000, 2, 90.),
                (2000, 3, 95.),
                (3000, 4, 110.),
            ],
            source_error: None,
        };
        assert!(data.calculate("X.SH", "2025-11-13", 999, 2)["volume"].is_null());
        let r = data.calculate("X.SH", "2025-11-13", 2000, 2);
        assert_eq!(r["volume"], 95.);
        assert_eq!(r["creation"]["status"], "near");
        assert_eq!(r["redemption"]["status"], "normal");
        assert_eq!(r["quantity"], 20.);
        assert_eq!(r["cash"], -4.);
        assert!(r.get("remaining").is_none());
        assert_eq!(
            data.calculate("X.SH", "2025-11-13", 3000, 2)["creation"]["status"],
            "reached"
        );
        assert_eq!(data.calculate("X.SH", "2025-11-13", 1000, 2)["volume"], 30.);
    }
}
