//! PCF refundable substitution. Daily closing prices are consulted only after T+2 close.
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
            prepaid: base + if create { margin } else { -margin },
            frozen_margin: false,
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
        let mut item = Self::prepare(&cash_row, plan, id, etf, date, true, 1, fees)?;
        // Optional substitution pays the base; the guarantee remains cash but is unavailable.
        item.frozen_margin = true;
        item.prepaid = item.base;
        Ok(item)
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
        .nth(1)
        .cloned()
        .ok_or("交易日历缺少 T+2 日期".into())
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
        Some(value + self.settlements.iter().map(|s| s.pending()).sum::<f64>())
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
        assert!((s.prepaid - 17795.8).abs() < 1e-8);
        s.price(81.);
        assert!((s.final_amount.unwrap() - 16201.62).abs() < 1e-8);
        assert!((s.adjustment.unwrap() - 1594.18).abs() < 1e-8);
        let mut r = item(false, 2);
        r.price(81.);
        assert!((r.prepaid - 15369.1).abs() < 1e-8);
        assert!((r.final_amount.unwrap() - 16188.66).abs() < 1e-8);
        assert!((r.adjustment.unwrap() - 819.56).abs() < 1e-8);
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
        assert_eq!(amount(r.received), 797.09);
        assert_eq!(r.settlements[0].pending(), 0.);
        r.settle_with("2025-11-18", 34_200_000, |_, _| panic!("already settled"));
        assert_eq!(amount(r.received), 797.09);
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
        assert_eq!(amount(r.spent), 1103.1);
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
        assert_eq!(before["account"]["cash_balance"], 9_998_786.65);
        assert_eq!(
            before["account"]["cash_substitutions"][0]["status"],
            "待结算"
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
