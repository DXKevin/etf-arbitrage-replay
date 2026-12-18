//! Refundable substitution. Explicit post-close settlement can consult future settlement data.
use super::*;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(super) struct Settlement {
    id: String,
    origin_date: String,
    due_date: String,
    etf: String,
    code: String,
    direction: String,
    quantity: u64,
    base: f64,
    margin: f64,
    pub(super) prepaid: f64,
    frozen_margin: bool,
    fee_rate: f64,
    close: Option<f64>,
    final_amount: Option<f64>,
    adjustment: Option<f64>,
    status: String,
}
impl Settlement {
    pub(super) fn prepare(
        row: &Value,
        plan: &Plan,
        id: u64,
        etf: &str,
        date: &str,
        create: bool,
        units: u64,
        fees: Option<&str>,
    ) -> Result<Self, String> {
        let code = string(row, "con_code")?;
        let base = number(row, "sca")
            .filter(|v| *v >= 0.)
            .ok_or("缺少退补现金替代金额")?
            * units as f64;
        let ratio = number(row, if create { "cpr" } else { "rdr" })
            .filter(|v| *v >= 0.)
            .ok_or("缺少退补溢价比例")?
            / 100.;
        if !create && ratio > 1. {
            return Err("赎回折价比例超过 100%".into());
        }
        let margin = base * ratio;
        let settings: Value = fees
            .filter(|f| !f.trim().is_empty())
            .map(serde_json::from_str)
            .transpose()
            .map_err(|_| "费用配置格式错误")?
            .unwrap_or(json!({"stock_buy":0,"stock_sell":0,"stamp":0}));
        let rate = |key| {
            number(&settings, key)
                .filter(|v| *v >= 0.)
                .ok_or_else(|| format!("费用参数 {key} 无效"))
        };
        let fee_rate = if create {
            rate("stock_buy")?
        } else {
            rate("stock_sell")? + rate("stamp")?
        } / 10_000.;
        Ok(Self {
            id: format!("{date}/{id}/{code}"),
            origin_date: date.into(),
            due_date: string(&plan.pcf, "settlement_date")?.into(),
            etf: etf.into(),
            code: code.into(),
            direction: if create { "申购" } else { "赎回" }.into(),
            quantity: integer(row, "qty")?
                .checked_mul(units)
                .ok_or("替代数量溢出")?,
            base,
            margin,
            prepaid: base,
            frozen_margin: true,
            fee_rate,
            close: None,
            final_amount: None,
            adjustment: None,
            status: "待结算".into(),
        })
    }
    pub(super) fn latest_price(
        row: &Value,
        plan: &Plan,
        id: u64,
        etf: &str,
        date: &str,
        quantity: u64,
        latest: f64,
        fees: Option<&str>,
    ) -> Result<Self, String> {
        if row["sub_flag"] != "允许" {
            return Err("该成分不允许可选现金替代".into());
        }
        if quantity == 0 || !latest.is_finite() || latest <= 0. {
            return Err("缺少有效替代数量或最新成交价".into());
        }
        let mut cash_row = row.clone();
        cash_row["qty"] = json!(quantity);
        cash_row["sca"] = json!(latest * quantity as f64);
        Self::prepare(&cash_row, plan, id, etf, date, true, 1, fees)
    }
    pub(super) fn is_settled(&self) -> bool {
        self.status == "已结算"
    }
    pub(super) fn frozen(&self) -> u128 {
        if self.frozen_margin && self.status != "已结算" {
            (self.margin * SCALE).round() as u128
        } else {
            0
        }
    }
    fn create(&self) -> bool {
        self.direction == "申购"
    }
    pub(super) fn pending(&self) -> f64 {
        if self.status == "已结算" {
            0.
        } else {
            self.adjustment
                .unwrap_or(if self.frozen_margin { 0. } else { self.margin })
        }
    }
    fn mature(&self, date: &str, time: u32) -> bool {
        date > self.due_date.as_str() || (date == self.due_date && time >= 54_000_000)
    }
    fn price(&mut self, close: f64) {
        let gross = close * self.quantity as f64;
        let final_amount = gross
            * (1.
                + if self.create() {
                    self.fee_rate
                } else {
                    -self.fee_rate
                });
        self.close = Some(close);
        self.final_amount = Some(final_amount);
        self.adjustment = Some(if self.create() {
            self.prepaid - final_amount
        } else {
            final_amount - self.prepaid
        });
    }
}
pub(super) fn due_date(base: &str, date: &str) -> Result<String, String> {
    trading_day_after(base, date, 2)
}
fn trading_day_after(base: &str, date: &str, offset: usize) -> Result<String, String> {
    static CALENDARS: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    let mut cache = CALENDARS.get_or_init(Default::default).lock().unwrap();
    if !cache.contains_key(base) {
        let client = QuantStoneClient::new(base).map_err(|e| e.to_string())?;
        let mut days = vec![];
        visit_options(
            &client,
            "tushare.cn.stock.trade_cal",
            &ReadOptions::new().filter("exchange", "SSE"),
            &["cal_date", "is_open"],
            |r| {
                if number(&r, "is_open") == Some(1.) {
                    if let Some(d) = r["cal_date"].as_str() {
                        days.push(d.to_string());
                    }
                }
            },
        )?;
        days.sort();
        days.dedup();
        cache.insert(base.into(), days);
    }
    cache[base]
        .iter()
        .filter(|d| d.as_str() > date)
        .nth(offset - 1)
        .cloned()
        .ok_or_else(|| format!("交易日历缺少 T+{offset} 日期"))
}
fn closing_price(base: &str, date: &str, code: &str) -> Result<f64, String> {
    static CLOSES: OnceLock<Mutex<HashMap<String, HashMap<String, f64>>>> = OnceLock::new();
    let key = format!("{base}/{date}");
    let mut cache = CLOSES.get_or_init(Default::default).lock().unwrap();
    if !cache.contains_key(&key) {
        let client = QuantStoneClient::new(base).map_err(|e| e.to_string())?;
        let mut prices = HashMap::new();
        visit_options(
            &client,
            "tushare.cn.stock.daily",
            &ReadOptions::new().start(date).end(date),
            &["ts_code", "trade_date", "close"],
            |r| {
                if r["trade_date"] == date {
                    if let (Some(c), Some(v)) = (
                        r["ts_code"].as_str(),
                        number(&r, "close").filter(|v| *v > 0.),
                    ) {
                        prices.insert(c.to_string(), v);
                    }
                }
            },
        )?;
        if prices.is_empty() {
            return Err("缺少 T+2 日线数据".into());
        }
        cache.insert(key.clone(), prices);
    }
    cache[&key]
        .get(code)
        .copied()
        .ok_or("缺少 T+2 收盘价".into())
}

impl Runtime {
    pub(super) fn settle(&mut self, base: &str, date: &str, time: u32) {
        self.settle_with(date, time, |date, code| closing_price(base, date, code));
    }
    fn settle_with(
        &mut self,
        date: &str,
        time: u32,
        mut quote: impl FnMut(&str, &str) -> Result<f64, String>,
    ) {
        for i in 0..self.settlements.len() {
            let s = &mut self.settlements[i];
            if s.status == "已结算" || !s.mature(date, time) {
                continue;
            }
            if s.close.is_none() {
                match quote(&s.due_date, &s.code) {
                    Ok(close) => s.price(close),
                    Err(_) => {
                        s.status = "待收盘数据".into();
                        continue;
                    }
                }
            }
            let adjustment = s.adjustment.unwrap();
            let money = (adjustment.abs() * SCALE).round() as u128;
            if adjustment < 0. && money > self.available_cash() + self.settlements[i].frozen() {
                self.settlements[i].status = "待补款".into();
                continue;
            }
            if adjustment < 0. {
                self.spent += money;
            } else {
                self.received += money;
            }
            let s = &mut self.settlements[i];
            s.status = "已结算".into();
            self.logs.push(json!({"time":time,"message":format!("{} {} 现金替代退补：{adjustment:.2} 元（T+2 收盘价）",s.etf,s.code)}));
        }
    }
}

// Captured settlement inputs are commands: rewinding before the close cannot see them.
#[derive(Clone, Default)]
pub(super) struct PostClose {
    closes: HashMap<String, Result<f64, String>>,
    components: HashMap<String, Result<f64, String>>,
}
fn component_key(c: &Value) -> String {
    format!(
        "{}/{}",
        c["date"].as_str().unwrap_or(""),
        c["code"].as_str().unwrap_or("")
    )
}
fn final_component(base: &str, origin: &str, code: &str) -> Result<f64, String> {
    let next = trading_day_after(base, origin, 1)?;
    let client = QuantStoneClient::new(base).map_err(|e| e.to_string())?;
    let market = if code.ends_with(".SH") { "sh" } else { "sz" };
    let mut value = None;
    visit_options(
        &client,
        &format!("tushare.cn.etf.etf_bs_{market}_detail"),
        &ReadOptions::new()
            .start(&next)
            .end(&next)
            .filter("ts_code", code),
        &["ann_date", "trade_date", "pre_cash_component"],
        |r| {
            // The next PCF publishes the final component for the ORIGINAL trading day.
            if r["ann_date"] == next && r["trade_date"] == origin {
                value = number(&r, "pre_cash_component").filter(|v| v.is_finite());
            }
        },
    )?;
    value.ok_or_else(|| format!("{code} 缺少 {next} PCF 中对应 {origin} 的最终现金差额"))
}
impl PostClose {
    pub(super) fn load(base: &str, runtime: &Runtime) -> Self {
        let mut data = Self::default();
        for s in &runtime.settlements {
            if s.status != "已结算" && s.close.is_none() {
                data.closes
                    .entry(format!("{}/{}", s.due_date, s.code))
                    .or_insert_with(|| closing_price(base, &s.due_date, &s.code));
            }
        }
        for c in &runtime.conversions {
            if c["status"] == "已完成"
                && c["component_status"] != "已结算"
                && c["final_cash_component"].is_null()
            {
                data.components.entry(component_key(c)).or_insert_with(|| {
                    final_component(
                        base,
                        c["date"].as_str().unwrap_or(""),
                        c["code"].as_str().unwrap_or(""),
                    )
                });
            }
        }
        data
    }
}
impl Runtime {
    pub(super) fn pending_components(&self) -> f64 {
        self.conversions
            .iter()
            .filter(|c| c["status"] == "已完成" && c["component_status"] != "已结算")
            .filter_map(|c| number(c, "cash_adjustment"))
            .sum()
    }
    pub(super) fn post_close(&mut self, data: &PostClose, time: u32) {
        // Only this explicit command bypasses maturity. Regular replay still waits for T+2.
        self.settle_with("9999-12-31", time, |date, code| {
            data.closes
                .get(&format!("{date}/{code}"))
                .cloned()
                .unwrap_or_else(|| Err("缺少 T+2 收盘价".into()))
        });
        for i in 0..self.conversions.len() {
            let c = &mut self.conversions[i];
            if c["status"] != "已完成" || c["component_status"] == "已结算" {
                continue;
            }
            if c["final_cash_component"].is_null() {
                match data.components.get(&component_key(c)) {
                    Some(Ok(value)) => {
                        let total = value * number(c, "units").unwrap_or(0.);
                        let adjustment = (total - number(c, "cash_component").unwrap_or(0.))
                            * if c["direction"] == "申购" { -1. } else { 1. };
                        c["final_cash_component"] = json!(total);
                        c["cash_adjustment"] = json!(adjustment);
                    }
                    _ => {
                        c["component_status"] = json!("待最终现金差额");
                        c["component_reason"] = json!(
                            data.components
                                .get(&component_key(c))
                                .and_then(|r| r.as_ref().err())
                                .map(String::as_str)
                                .unwrap_or("缺少对应日最终现金差额")
                        );
                        continue;
                    }
                }
            }
            let adjustment = number(c, "cash_adjustment").unwrap();
            let money = (adjustment.abs() * SCALE).round() as u128;
            if adjustment < 0. && money > self.available_cash() {
                self.conversions[i]["component_status"] = json!("待补款");
                continue;
            }
            if adjustment < 0. {
                self.spent += money;
            } else {
                self.received += money;
            }
            self.conversions[i]["component_status"] = json!("已结算");
            self.conversions[i]["component_reason"] = Value::Null;
            self.logs.push(json!({"time":time,"message":format!("{} 最终现金差额结算：{adjustment:.2} 元", self.conversions[i]["code"].as_str().unwrap_or(""))}));
        }
        let pending = self
            .settlements
            .iter()
            .filter(|s| s.status != "已结算")
            .count()
            + self
                .conversions
                .iter()
                .filter(|c| c["status"] == "已完成" && c["component_status"] != "已结算")
                .count();
        self.logs.push(json!({"time":time,"message":format!("盘后提前结算完成（采用后续交易日结算数据），尚有 {pending} 项待结算")}));
    }
}

// Carry only financial state across days, not prior-day orders or market books.
#[derive(Clone, PartialEq)]
pub(super) struct Opening {
    capital: account::Capital,
    positions: BTreeMap<String, u64>,
    last_prices: HashMap<String, u64>,
    spent: u128,
    received: u128,
    conversions: Vec<Value>,
    settlements: Vec<Settlement>,
}
impl Opening {
    pub(super) fn equity(&self) -> Option<f64> {
        let mut value = amount(self.capital.0 + self.received - self.spent);
        for (code, qty) in self.positions.iter().filter(|(_, q)| **q > 0) {
            value += amount(*self.last_prices.get(code)? as u128 * *qty as u128);
        }
        Some(
            value
                + self.settlements.iter().map(|s| s.pending()).sum::<f64>()
                + self
                    .conversions
                    .iter()
                    .filter(|c| c["component_status"] != "已结算")
                    .filter_map(|c| number(c, "cash_adjustment"))
                    .sum::<f64>(),
        )
    }

    fn from_runtime(r: &Runtime) -> Self {
        Self {
            capital: r.capital,
            positions: r.positions.clone(),
            last_prices: r.last_prices.clone(),
            spent: r.spent,
            received: r.received,
            conversions: r.conversions.clone(),
            settlements: r.settlements.clone(),
        }
    }
    pub(super) fn runtime(&self) -> Runtime {
        Runtime {
            capital: self.capital,
            positions: self.positions.clone(),
            last_prices: self.last_prices.clone(),
            spent: self.spent,
            received: self.received,
            conversions: self.conversions.clone(),
            settlements: self.settlements.clone(),
            ..Default::default()
        }
    }
}
pub(super) fn account_lock(key: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(key.into())
        .or_default()
        .clone()
}
pub(super) fn opening(base: &str, session: &str, date: &str) -> Result<Option<Opening>, String> {
    let prefix = format!("{base}/{session}/");
    let mut days: Vec<_> = SESSIONS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .iter()
        .filter_map(|(key, slot)| {
            key.strip_prefix(&prefix)
                .filter(|d| *d < date)
                .map(|d| (d.to_string(), slot.clone()))
        })
        .collect();
    days.sort_by(|a, b| a.0.cmp(&b.0));
    let mut previous = None;
    for (day, slot) in days {
        let mut s = slot.lock().unwrap();
        if s.opening != previous {
            s.pnl.clear();
            s.revision += 1;
            s.runtime = previous
                .as_ref()
                .map(|o: &Opening| o.runtime())
                .unwrap_or_else(|| Runtime {
                    capital: s.runtime.capital,
                    ..Default::default()
                });
            s.opening = previous.clone();
            s.cursor = 0;
            s.clock = 0;
            s.started = false;
        }
        s.runtime.settle(base, &day, 0);
        s.refresh_markets(base, &day, 54_000_000)?;
        s.advance(54_000_000);
        s.runtime.settle(base, &day, 54_000_000);
        s.auto_close(base);
        if !s.commands.is_empty()
            || s.opening.is_some()
            || s.runtime.capital.0 != account::Capital::default().0
        {
            previous = Some(Opening::from_runtime(&s.runtime));
        }
    }
    Ok(previous)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn latest_substitution_freezes_cash_and_t2_can_use_its_own_margin() {
        let plan = Plan {
            pcf: json!({"settlement_date":"2025-11-17"}),
            ..Default::default()
        };
        let row = json!({"con_code":"A.SH","qty":100,"sca":999999,"sub_flag":"允许","cpr":20});
        let item = Settlement::latest_price(&row, &plan, 1, "ETF.SH", "2025-11-13", 37, 10., None)
            .unwrap();
        assert_eq!(item.base, 370.);
        assert_eq!(item.prepaid, 370.);
        assert_eq!(item.margin, 74.);
        let mut r = Runtime::default();
        r.capital = account::Capital(444_000_000);
        r.spent = 370_000_000;
        r.settlements.push(item);
        assert_eq!(r.available_cash(), 0);
        assert_eq!(amount(r.frozen_cash()), 74.);
        assert_eq!(r.account_view()["cash_balance"], 74.);
        assert_eq!(r.account_view()["pending_substitution_value"], 0.);
        r.settle_with("2025-11-17", 53_999_999, |_, _| panic!("future price"));
        assert_eq!(amount(r.frozen_cash()), 74.);
        r.settle_with("2025-11-17", 54_000_000, |_, _| Ok(11.));
        assert_eq!(r.settlements[0].status, "已结算");
        assert_eq!(r.settlements[0].adjustment, Some(-37.));
        assert_eq!(amount(r.available_cash()), 37.);
        assert_eq!(r.frozen_cash(), 0);
        r.settle_with("2025-11-18", 34_200_000, |_, _| panic!("duplicate"));
        assert_eq!(amount(r.available_cash()), 37.);
    }
    #[test]
    fn post_close_is_replayable_and_settles_both_component_directions_once() {
        let mut r = Runtime::default();
        let item = item(true, 1);
        r.spent = (item.prepaid * SCALE).round() as u128;
        r.settlements.push(item);
        r.conversions = vec![
            json!({"id":1,"date":"2025-11-13","code":"510300.SH","direction":"申购","status":"已完成","units":2,"cash_component":20}),
            json!({"id":2,"date":"2025-11-13","code":"510300.SH","direction":"赎回","status":"已完成","units":3,"cash_component":30}),
        ];
        let data = PostClose {
            closes: HashMap::from([("2025-11-17/302132.SZ".into(), Ok(81.))]),
            components: HashMap::from([("2025-11-13/510300.SH".into(), Ok(15.))]),
        };
        let before = r.account_view();
        let mut s = Session::default();
        s.opening = Some(Opening::from_runtime(&r));
        s.runtime = r;
        s.advance(54_000_000);
        s.append(Action::PostClose(data.clone()));
        assert_eq!(s.runtime.conversions[0]["cash_adjustment"], -10.);
        assert_eq!(s.runtime.conversions[1]["cash_adjustment"], 15.);
        assert_eq!(s.runtime.conversions[0]["final_cash_component"], 30.);
        assert_eq!(s.runtime.frozen_cash(), 0);
        let settled = s.runtime.account_view();
        assert_eq!(settled["cash_balance"], 9_991_904.19);
        s.advance(53_999_999);
        assert_eq!(s.runtime.account_view(), before);
        s.advance(54_000_000);
        assert_eq!(s.runtime.account_view(), settled);
        s.runtime.post_close(&data, 54_000_000);
        assert_eq!(s.runtime.account_view(), settled);
        let mut next = Opening::from_runtime(&s.runtime).runtime();
        next.settle_with("2025-11-17", 54_000_000, |_, _| {
            panic!("already settled early")
        });
        next.post_close(&PostClose::default(), 54_000_000);
        assert_eq!(next.account_view(), settled);
    }
    #[test]
    fn post_close_missing_data_and_insufficient_cash_remain_retryable() {
        let mut r = Runtime::default();
        r.capital = account::Capital(0);
        r.conversions.push(json!({"id":1,"date":"2025-11-13","code":"ETF.SH","direction":"申购","status":"已完成","units":1,"cash_component":0}));
        r.post_close(&PostClose::default(), 54_000_000);
        assert_eq!(r.conversions[0]["component_status"], "待最终现金差额");
        assert!(r.conversions[0]["cash_adjustment"].is_null());
        let data = PostClose {
            components: HashMap::from([("2025-11-13/ETF.SH".into(), Ok(5.))]),
            ..Default::default()
        };
        r.post_close(&data, 54_000_000);
        assert_eq!(r.conversions[0]["component_status"], "待补款");
        assert_eq!(r.spent, 0);
        assert_eq!(r.account_view()["equity"], -5.);
        r.received = 5_000_000;
        r.post_close(&PostClose::default(), 54_000_000);
        assert_eq!(r.conversions[0]["component_status"], "已结算");
        assert_eq!(r.account_view()["cash_balance"], 0.);
        assert_eq!(r.account_view()["equity"], 0.);
    }
    #[test]
    fn post_close_api_rejects_intraday_and_deduplicates_requests() {
        let mut body = json!({"session":"close-test","date":"2025-11-13","time":53_999_999,"action":"settle_close","request_id":"one"});
        assert!(
            handle("close-test", body.clone())
                .unwrap_err()
                .contains("收盘")
        );
        body["time"] = json!(54_000_000);
        let first = handle("close-test", body.clone()).unwrap();
        assert_eq!(handle("close-test", body).unwrap(), first);
    }

    #[test]
    fn automatic_close_updates_only_final_pnl_point_and_replays_once() {
        let mut r = Runtime::default();
        r.settlements.push(item(true, 1));
        r.spent = 8_089_000_000;
        r.conversions.push(json!({"id":1,"date":"2025-11-13","code":"510300.SH","direction":"申购","status":"已完成","units":2,"cash_component":20}));
        let data = PostClose {
            closes: HashMap::from([("2025-11-17/302132.SZ".into(), Ok(81.))]),
            components: HashMap::from([("2025-11-13/510300.SH".into(), Ok(15.))]),
        };
        let mut s = Session::default();
        s.opening = Some(Opening::from_runtime(&r));
        s.runtime = r;
        s.advance(53_999_999);
        s.auto_close_with(|_| panic!("must not fetch future settlement data intraday"));
        let intraday = s.pnl.clone();
        s.advance(54_000_000);
        s.auto_close_with(|_| data);
        assert_eq!(s.close_settlement_status(), Some("已结算"));
        assert!((s.pnl[&54_000_000].unwrap() + 21.81).abs() < 1e-6);
        for (time, pnl) in intraday {
            assert_eq!(s.pnl[&time], pnl);
        }
        let closed = s.view();
        s.auto_close_with(|_| panic!("duplicate settlement fetch"));
        assert_eq!(s.view(), closed);
        s.advance(53_999_999);
        assert_eq!(s.close_settlement_status(), None);
        assert_eq!(s.pnl_value(), Some(0.));
        s.advance(54_000_000);
        s.auto_close_with(|_| panic!("replay must reuse captured settlement inputs"));
        assert_eq!(s.view(), closed);
    }
    #[test]
    fn automatic_close_missing_data_stays_pending_without_polling_future_data() {
        let mut s = Session::default();
        s.runtime.conversions.push(json!({"id":1,"date":"2025-11-13","code":"ETF.SH","direction":"申购","status":"已完成","units":1,"cash_component":0}));
        s.advance(54_000_000);
        s.auto_close_with(|_| PostClose::default());
        assert_eq!(s.close_settlement_status(), Some("待结算"));
        s.auto_close_with(|_| panic!("do not repeatedly retry missing data"));
        assert_eq!(
            s.runtime.conversions[0]["component_status"],
            "待最终现金差额"
        );
    }
    #[test]
    fn advance_api_automatically_settles_at_close_without_manual_request() {
        let body = json!({"session":"auto-close-api","date":"2025-11-13","time":54_000_000,"action":"advance"});
        let first = handle("auto-close-api", body.clone()).unwrap();
        assert_eq!(first["close_settlement_status"], "已结算");
        assert_eq!(
            first["pnl_series"].as_array().unwrap().last().unwrap()["pnl"],
            0.
        );
        assert_eq!(handle("auto-close-api", body).unwrap(), first);
    }

    fn item(create: bool, units: u64) -> Settlement {
        Settlement::prepare(
            &json!({"con_code":"302132.SZ","qty":100,"sca":8089,"cpr":10,"rdr":5}),
            &Plan {
                pcf: json!({"settlement_date":"2025-11-17"}),
                ..Default::default()
            },
            1,
            "510300.SH",
            "2025-11-13",
            create,
            units,
            Some(r#"{"stock_buy":1,"stock_sell":2,"stamp":5}"#),
        )
        .unwrap()
    }
    #[test]
    fn pcf_amount_is_not_multiplied_by_quantity_and_margin_is_separate() {
        let mut s = item(true, 2);
        assert_eq!(s.base, 16178.);
        assert_eq!(s.quantity, 200);
        assert!((s.margin - 1617.8).abs() < 1e-8);
        assert!((s.prepaid - 16178.).abs() < 1e-8);
        s.price(81.);
        assert!((s.final_amount.unwrap() - 16201.62).abs() < 1e-8);
        assert!((s.adjustment.unwrap() + 23.62).abs() < 1e-8);
        let mut r = item(false, 2);
        r.price(81.);
        assert!((r.prepaid - 16178.).abs() < 1e-8);
        assert!((r.final_amount.unwrap() - 16188.66).abs() < 1e-8);
        assert!((r.adjustment.unwrap() - 10.66).abs() < 1e-8);
    }
    #[test]
    fn closes_are_not_requested_until_t2_close_and_settlement_is_idempotent() {
        let mut r = Runtime::default();
        r.settlements.push(item(true, 1));
        for (date, time) in [("2025-11-14", 54_000_000), ("2025-11-17", 53_999_999)] {
            r.settle_with(date, time, |_, _| panic!("future closing price read"));
            assert_eq!(r.received, 0);
            assert_eq!(r.settlements[0].status, "待结算");
        }
        r.settle_with("2025-11-17", 54_000_000, |d, c| {
            assert_eq!(d, "2025-11-17");
            assert_eq!(c, "302132.SZ");
            Ok(81.)
        });
        assert_eq!(amount(r.spent), 11.81);
        assert_eq!(r.settlements[0].pending(), 0.);
        r.settle_with("2025-11-18", 34_200_000, |_, _| panic!("already settled"));
        assert_eq!(amount(r.spent), 11.81);
    }
    #[test]
    fn missing_close_and_insufficient_cash_leave_outstanding_liability() {
        let mut r = Runtime::default();
        r.capital = account::Capital(0);
        r.settlements.push(item(true, 1));
        r.settle_with("2025-11-17", 54_000_000, |_, _| Err("missing".into()));
        assert_eq!(r.settlements[0].status, "待收盘数据");
        assert_eq!(r.spent, 0);
        r.settle_with("2025-11-17", 54_000_000, |_, _| Ok(100.));
        assert_eq!(r.settlements[0].status, "待补款");
        assert!(r.settlements[0].pending() < 0.);
        assert!(r.account_view()["equity"].as_f64().unwrap() < 0.);
        r.received = 2000_000_000;
        r.settle_with("2025-11-18", 34_200_000, |_, _| panic!("priced already"));
        assert_eq!(r.settlements[0].status, "已结算");
        assert_eq!(amount(r.spent), 1912.);
    }
    #[test]
    fn pending_margin_is_an_asset_and_opening_rebuild_does_not_duplicate_postings() {
        let mut r = Runtime::default();
        let s = item(true, 1);
        r.spent = (s.prepaid * SCALE).round() as u128;
        r.positions.insert("510300.SH".into(), 1);
        r.last_prices
            .insert("510300.SH".into(), price(s.base).unwrap());
        r.settlements.push(s);
        assert_eq!(r.account_view()["pnl"], 0.);
        let opening = Opening::from_runtime(&r);
        r.settle_with("2025-11-17", 54_000_000, |_, _| Ok(81.));
        let end = r.account_view();
        r = opening.runtime();
        assert_eq!(r.received, 0);
        assert_eq!(r.settlements[0].status, "待结算");
        r.settle_with("2025-11-17", 54_000_000, |_, _| Ok(81.));
        assert_eq!(r.account_view(), end);
    }
    #[test]
    fn api_carries_cash_across_dates_and_rewind_reset_rebuild_the_account() {
        let base = "cross-day-settlement";
        let p = Plan {
            unit: 1,
            pcf: json!({"creation_redemption":"申购和赎回皆允许","estimated_cash_component":0,"settlement_date":"2025-11-17"}),
            basket: vec![
                json!({"con_code":"302132.SZ","qty":100,"sub_flag":"深市或京市退补","sca":8089,"cpr":10,"rdr":5}),
            ],
            ..Default::default()
        };
        let mut origin = Session::default();
        origin.advance(34_200_000);
        origin.append(Action::Convert(Conversion::prepare(
            1,
            "510300.SH",
            true,
            1,
            &p,
            base,
            "2025-11-13",
            34_200_000,
            None,
        )));
        origin.append(Action::Convert(Conversion::prepare(
            2,
            "510300.SH",
            false,
            1,
            &p,
            base,
            "2025-11-13",
            34_200_000,
            None,
        )));
        for s in &mut origin.runtime.settlements {
            s.price(81.);
        }
        SESSIONS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(format!("{base}/s/2025-11-13"), Arc::new(Mutex::new(origin)));
        let request =
            |date: &str, time| json!({"session":"s","date":date,"time":time,"action":"advance"});
        let before = handle(base, request("2025-11-17", 53_999_999)).unwrap();
        assert_eq!(before["account"]["cash_balance"], 10_000_000.);
        assert_eq!(before["account"]["frozen_cash"], 0.);
        assert_eq!(before["account"]["available_cash"], 10_000_000.);
        assert_eq!(
            before["account"]["cash_substitutions"][0]["status"],
            "已结算"
        );
        let after = handle(base, request("2025-11-17", 54_000_000)).unwrap();
        assert_eq!(after["account"]["cash_balance"], 10_000_000.);
        assert_eq!(
            after["account"]["cash_substitutions"][0]["status"],
            "已结算"
        );
        assert_eq!(
            handle(base, request("2025-11-17", 53_999_999)).unwrap(),
            before
        );
        assert_eq!(
            handle(base, request("2025-11-17", 54_000_000)).unwrap(),
            after
        );
        let next = handle(base, request("2025-11-18", 34_200_000)).unwrap();
        assert_eq!(next["account"]["cash_balance"], 10_000_000.);
        handle(base,json!({"session":"s","date":"2025-11-13","time":34_200_000,"action":"reset","request_id":"reset"})).unwrap();
        let cleared = handle(base, request("2025-11-18", 34_200_000)).unwrap();
        assert_eq!(cleared["account"]["cash_substitutions"], json!([]));
        assert_eq!(cleared["account"]["cash_balance"], 10_000_000.);
    }
    #[test]
    fn daily_pnl_uses_carried_equity_instead_of_initial_capital() {
        let mut prior = Runtime::default();
        prior.received = 500_000_000;
        let mut s = Session::default();
        s.opening = Some(Opening::from_runtime(&prior));
        s.runtime = s.opening.as_ref().unwrap().runtime();
        assert_eq!(s.pnl_value(), Some(0.));
        s.runtime.received += 20_000_000;
        assert_eq!(s.pnl_value(), Some(20.));
        assert_eq!(s.runtime.account_view()["pnl"], 520.);
    }
}
